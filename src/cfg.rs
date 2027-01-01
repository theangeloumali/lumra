//! Settings: a small text file the user can edit. Missing or broken values fall back to defaults.
use std::{
    cell::Cell,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    time::{Duration, SystemTime},
};
use windows::Win32::Globalization::{CP_ACP, MB_ERR_INVALID_CHARS, MultiByteToWideChar};

pub const DEFAULT: &str = include_str!("../config.default.toml");

#[derive(Clone, Default)]
pub struct Cfg {
    map: HashMap<String, String>,
    pub stamp: Option<(SystemTime, u64)>,
    settled: Cell<bool>,
}

pub fn dir() -> PathBuf {
    if let Some(d) = std::env::var_os("LUMRA_CONFIG") {
        return d.into();
    }
    PathBuf::from(std::env::var_os("USERPROFILE").unwrap_or_default()).join(".config").join("lumra")
}

pub fn file() -> PathBuf {
    dir().join("config.toml")
}

pub fn stamp() -> Option<(SystemTime, u64)> {
    fs::metadata(file()).and_then(|m| Ok((m.modified()?, m.len()))).ok()
}

const SAVING_TAKES: Duration = Duration::from_secs(2);
const LONGEST_CLOCK_TICK: Duration = Duration::from_millis(50);

fn saved_text() -> std::io::Result<Option<String>> {
    let text = text_if_there(&file())?;
    let just_changed = || stamp().is_some_and(|(at, _)| at.elapsed().is_ok_and(|ago| ago < SAVING_TAKES));
    if text.as_deref() == Some("") && just_changed() {
        return Err(std::io::ErrorKind::ResourceBusy.into());
    }
    Ok(text)
}

pub fn text_if_there(file: &Path) -> std::io::Result<Option<String>> {
    match fs::read(file) {
        Ok(bytes) => decoded(bytes).map(Some),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(None),
        Err(e) => Err(e),
    }
}

fn decoded(bytes: Vec<u8>) -> std::io::Result<String> {
    for (mark, unit) in [(b"\xff\xfe", u16::from_le_bytes as fn([u8; 2]) -> u16), (b"\xfe\xff", u16::from_be_bytes)] {
        if let Some(utf16) = bytes.strip_prefix(mark) {
            let (pairs, rest) = utf16.as_chunks();
            if !rest.is_empty() {
                return Err(std::io::ErrorKind::InvalidData.into());
            }
            return whole(&pairs.iter().map(|pair| unit(*pair)).collect::<Vec<_>>());
        }
    }
    String::from_utf8(bytes).or_else(|e| from_code_page(e.as_bytes(), CP_ACP))
}

fn from_code_page(bytes: &[u8], page: u32) -> std::io::Result<String> {
    let mut wide = vec![0; bytes.len()];
    match unsafe { MultiByteToWideChar(page, MB_ERR_INVALID_CHARS, bytes, Some(&mut wide)) } {
        0 => Err(std::io::Error::last_os_error()),
        n => whole(&wide[..n as usize]),
    }
}

fn whole(utf16: &[u16]) -> std::io::Result<String> {
    String::from_utf16(utf16).map_err(|e| std::io::Error::new(std::io::ErrorKind::InvalidData, e))
}

pub fn written(v: &str) -> String {
    if matches!(v, "true" | "false") || v.parse::<f32>().is_ok() { v.into() } else { format!("\"{v}\"") }
}

pub fn with_all(text: &str, values: &[(String, String)]) -> String {
    values.iter().filter_map(|(k, v)| Some((k.split_once('.')?, v))).fold(text.into(), |t, ((section, key), v)| with(&t, section, key, &written(v)))
}

pub fn set_all(values: &[(String, String)]) -> std::io::Result<()> {
    let text = saved_text()?.unwrap_or_else(|| DEFAULT.into());
    fs::write(file(), with_all(&text, values))
}

/// Changes one setting in the user's file. Everything else, comments included, stays as it is.
pub fn set(section: &str, key: &str, value: &str) -> std::io::Result<()> {
    let text = saved_text()?.unwrap_or_else(|| DEFAULT.into());
    fs::write(file(), with(&text, section, key, value))
}

fn with(text: &str, section: &str, key: &str, value: &str) -> String {
    let nl = if text.contains("\r\n") { "\r\n" } else { "\n" };
    let mut lines: Vec<String> = text.lines().map(Into::into).collect();
    let (mut here, mut head) = (false, None);
    for (i, line) in lines.iter_mut().enumerate() {
        let plain = strip_comment(line).trim_start_matches('\u{feff}').trim_end().to_string();
        if plain.trim().starts_with('[') {
            here = plain.trim() == format!("[{section}]");
            head = head.or(here.then_some(i));
        } else if here && plain.split_once('=').is_some_and(|(k, _)| k.trim() == key) {
            let rest = &line[plain.len()..]; // spaces and comment
            let new = format!("{key} = {value}");
            let pad = if rest.trim().is_empty() { 0 } else { (line.len() - rest.trim_start().len()).saturating_sub(new.len()).max(1) };
            *line = format!("{new}{}{}", " ".repeat(pad), rest.trim());
            return lines.join(nl) + nl;
        }
    }
    match head {
        Some(i) => lines.insert(i + 1, format!("{key} = {value}")),
        None => lines.extend([String::new(), format!("[{section}]"), format!("{key} = {value}")]),
    }
    lines.join(nl) + nl
}

impl Cfg {
    pub fn load() -> Self {
        Self::read().unwrap_or_else(|_| Self::parse(""))
    }

    pub fn read() -> std::io::Result<Self> {
        let f = file();
        if !f.exists() {
            let _ = fs::create_dir_all(dir());
            let _ = fs::write(&f, DEFAULT);
        }
        let stamp = stamp();
        let same_tick = stamp.is_some_and(|(at, _)| at.elapsed().is_ok_and(|ago| ago < LONGEST_CLOCK_TICK));
        Ok(Self { stamp, settled: Cell::new(!same_tick), ..Self::parse(&saved_text()?.unwrap_or_default()) })
    }

    pub fn parse(text: &str) -> Self {
        let mut map = HashMap::new();
        let mut section = String::new();
        for line in text.trim_start_matches('\u{feff}').lines() {
            let line = strip_comment(line).trim();
            if let Some(s) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
                section = s.trim().to_string();
            } else if let Some((k, v)) = line.split_once('=') {
                let v = v.trim();
                let v = v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v);
                map.insert(format!("{section}.{}", k.trim()), v.to_string());
            }
        }
        Self { map, ..Default::default() }
    }

    pub fn is_out_of_date(&self) -> bool {
        if self.stamp != stamp() {
            return true;
        }
        if !self.settled.get() {
            let Ok(now) = Self::read() else { return false };
            let same = now.map == self.map;
            self.settled.set(same && now.settled.get());
            return !same;
        }
        false
    }

    pub fn all(&self) -> impl Iterator<Item = (&str, &str)> {
        self.map.iter().map(|(k, v)| (k.as_str(), v.as_str()))
    }

    /// Changes a value only here, not in the file.
    pub fn put(&mut self, k: &str, v: &str) {
        self.map.insert(k.into(), v.into());
    }

    pub fn s(&self, k: &str, d: &str) -> String {
        self.map.get(k).cloned().unwrap_or_else(|| d.to_string())
    }
    /// A number, kept inside a safe range so a typo cannot break the desktop.
    pub fn n(&self, k: &str, d: f32, min: f32, max: f32) -> f32 {
        self.map.get(k).and_then(|v| v.parse::<f32>().ok()).filter(|v| v.is_finite()).unwrap_or(d).clamp(min, max)
    }
    pub fn b(&self, k: &str, d: bool) -> bool {
        match self.map.get(k).map(String::as_str) {
            Some("true" | "yes" | "on" | "1") => true,
            Some("false" | "no" | "off" | "0") => false,
            _ => d,
        }
    }
}

fn strip_comment(l: &str) -> &str {
    let mut quoted = false;
    for (i, c) in l.char_indices() {
        match c {
            '"' => quoted = !quoted,
            '#' if !quoted => return &l[..i],
            _ => {}
        }
    }
    l
}

#[cfg(test)]
pub mod tests {
    use super::*;

    #[test]
    fn reads_sections_strings_and_comments() {
        let c = Cfg::parse("# top\n[bar]\nheight = 28 # px\nclock = \"h:mm # tt\"\nshow = off\n");
        assert_eq!(c.n("bar.height", 30.0, 20.0, 60.0), 28.0);
        assert_eq!(c.s("bar.clock", ""), "h:mm # tt");
        assert!(!c.b("bar.show", true));
    }

    #[test]
    fn bad_values_fall_back_and_clamp() {
        let c = Cfg::parse("[dock]\nsize = huge\nmagnify = 900\nautohide = maybe\ngap = NaN");
        assert_eq!(c.n("dock.size", 52.0, 24.0, 128.0), 52.0);
        assert_eq!(c.n("dock.magnify", 1.5, 1.0, 2.5), 2.5);
        assert!(!c.b("dock.autohide", false));
        assert_eq!(c.n("dock.gap", 8.0, 0.0, 40.0), 8.0);
    }

    #[test]
    fn changes_one_value_and_keeps_the_rest() {
        let t = "# mine\r\n[bar]\r\nautohide = 1\r\n[dock]\r\nsize = 40\r\nautohide = false    # hide it\r\n";
        assert_eq!(with(t, "dock", "autohide", "true"), t.replace("autohide = false    #", "autohide = true     #"));
        assert_eq!(with("[dock]\nsize = 40\n", "dock", "autohide", "true"), "[dock]\nautohide = true\nsize = 40\n");
        assert!(Cfg::parse(&with("", "dock", "autohide", "true")).b("dock.autohide", false));
        let d = with(DEFAULT, "dock", "autohide", "true");
        assert!(Cfg::parse(&d).b("dock.autohide", false));
        assert_eq!(d.lines().filter(|l| !DEFAULT.lines().any(|o| o == *l)).count(), 1);
    }

    pub fn with_folder(name: &str, test: impl FnOnce()) {
        crate::reader::tests::apart(name, || {
            let d = crate::reader::tests::Folder::new("settings");
            unsafe { std::env::set_var("LUMRA_CONFIG", &d.0) };
            test();
        });
    }

    pub fn utf16(text: &str) -> Vec<u8> {
        format!("\u{feff}{text}").encode_utf16().flat_map(u16::to_le_bytes).collect()
    }

    pub fn locked(file: &Path) -> fs::File {
        use std::os::windows::fs::OpenOptionsExt;
        fs::File::options().read(true).share_mode(0).open(file).unwrap()
    }

    #[test]
    fn one_change_never_costs_the_other_settings() {
        with_folder("cfg::tests::one_change_never_costs_the_other_settings", || {
            fs::write(file(), utf16("# caf\u{e9}\r\n[dock]\r\nsize = 77\r\n")).unwrap();
            set("bar", "clock", "\"HH:mm\"").unwrap();
            let c = Cfg::load();
            assert_eq!((c.n("dock.size", 50.0, 24.0, 128.0), c.s("bar.clock", "")), (77.0, "HH:mm".into()));
            assert!(fs::read_to_string(file()).unwrap().contains("# caf\u{e9}"));
            let held = locked(&file());
            assert!(set("dock", "size", "30").is_err());
            assert_ne!(Cfg::load().stamp, stamp(), "it has to be read again");
            drop(held);
            assert_eq!(Cfg::load().n("dock.size", 50.0, 24.0, 128.0), 77.0);
            fs::remove_file(file()).unwrap();
            set("dock", "size", "30").unwrap();
            assert!(fs::read_to_string(file()).unwrap().lines().count() > 20);
        });
    }

    #[test]
    fn a_file_that_is_being_saved_is_read_again() {
        with_folder("cfg::tests::a_file_that_is_being_saved_is_read_again", || {
            let moment = SystemTime::now() - std::time::Duration::from_secs(60);
            let saved = |text: &str| {
                fs::write(file(), text).unwrap();
                fs::File::options().write(true).open(file()).unwrap().set_modified(moment).unwrap();
            };
            saved("");
            let emptied_long_ago = Cfg::read().unwrap();
            saved("[dock]\nsize = 77\n");
            assert_ne!(emptied_long_ago.stamp, stamp(), "both were saved in the same tick of the clock");
            fs::write(file(), "").unwrap();
            assert!(Cfg::read().is_err(), "emptied a moment ago, so the text is still to come");
            assert!(set("bar", "clock", "\"HH:mm\"").is_err());
            assert_eq!(fs::read(file()).unwrap(), b"");
        });
    }

    #[test]
    fn two_texts_saved_in_the_same_tick_of_the_clock_are_told_apart() {
        with_folder("cfg::tests::two_texts_saved_in_the_same_tick_of_the_clock_are_told_apart", || {
            let save = |size: u32, at: SystemTime| {
                fs::write(file(), format!("[dock]\nsize = {size}\n")).unwrap();
                fs::File::options().write(true).open(file()).unwrap().set_modified(at).unwrap();
            };
            let same_tick = SystemTime::now();
            save(40, same_tick);
            let first = Cfg::read().unwrap();
            save(77, same_tick);
            assert_eq!(first.stamp, stamp());
            save(77, same_tick - Duration::from_secs(60));
            let not_taken_over_yet = Cfg { stamp: stamp(), ..first.clone() };
            assert!(not_taken_over_yet.is_out_of_date() && not_taken_over_yet.is_out_of_date());
            save(77, same_tick);
            assert!(first.is_out_of_date());
            let second = Cfg::read().unwrap();
            assert!(!second.is_out_of_date() && !second.is_out_of_date());
            assert_eq!(second.n("dock.size", 50.0, 24.0, 128.0), 77.0);
            save(40, same_tick - Duration::from_secs(60));
            assert!(second.is_out_of_date());
            assert!(Cfg::read().unwrap().settled.get());
        });
    }

    #[test]
    fn what_was_read_is_never_taken_for_what_came_later() {
        with_folder("cfg::tests::what_was_read_is_never_taken_for_what_came_later", || {
            fs::write(file(), "[dock]\n").unwrap();
            for round in 1..400 {
                let saving = std::thread::spawn(move || fs::write(file(), format!("[dock]\nsize = {}\n{}", 30 + round % 90, "#".repeat(round))));
                let mut last = Cfg::default();
                while !saving.is_finished() {
                    last = Cfg::read().unwrap_or(last);
                }
                let saved = saving.join().unwrap().is_ok();
                let now = Cfg::parse(&fs::read_to_string(file()).unwrap());
                assert!(!saved || last.is_out_of_date() || last.map == now.map, "round {round}");
            }
        });
    }

    #[test]
    fn text_is_decoded_whole_or_not_at_all() {
        assert_eq!(from_code_page(b"C:\\caf\xe9.png", 1252).unwrap(), "C:\\caf\u{e9}.png");
        assert!(from_code_page(b"C:\\caf\xe9.png", 65001).is_err());
        assert!(decoded(b"\xff\xfe\x00\xd8".to_vec()).is_err());
        assert!(decoded(b"\xff\xfea\x00b".to_vec()).is_err());
        assert_eq!(decoded(b"\xff\xfe\xe9\x00".to_vec()).unwrap(), "\u{e9}");
        assert_eq!(decoded(b"\xfe\xff\x00\xe9".to_vec()).unwrap(), "\u{e9}");
        assert_eq!(decoded("caf\u{e9}".into()).unwrap(), "caf\u{e9}");
    }

    #[test]
    fn default_file_is_valid() {
        let c = Cfg::parse(DEFAULT);
        assert!(c.b("bar.enabled", false));
        assert!(c.b("dock.enabled", false));
        assert!(c.b("switcher.enabled", false));
        assert_eq!(c.s("search.hotkey", ""), "alt+space");
    }
}
