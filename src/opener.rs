use crate::{cfg, win::wide};
use std::{collections::BTreeSet, fs, io, path::PathBuf};
use windows::{
    Win32::{
        Foundation::ERROR_SUCCESS,
        System::Registry::*,
        UI::Shell::{SHCNE_ASSOCCHANGED, SHCNF_IDLIST, SHChangeNotify},
    },
    core::PCWSTR,
};

const CLASSES: &str = r"Software\Classes";
const VERB: &str = "lumra-files";

#[derive(Clone, PartialEq, Debug)]
struct Text {
    text: String,
    expands: bool,
}

#[derive(Clone, PartialEq, Debug)]
struct Change {
    key: String,
    name: String,
    ours: String,
    before: Option<Text>,
}

#[derive(Default)]
struct Changes {
    all: Vec<Change>,
    new_keys: BTreeSet<String>,
}

pub fn apply() {
    if std::env::var_os("LUMRA_CONFIG").is_some() {
        return;
    }
    if cfg::Cfg::load().s("files.folders", "explorer") != "files" {
        return give_back();
    }
    if let Some(exe) = std::env::current_exe().ok().and_then(|e| e.to_str().map(String::from)) {
        tell_windows(take(CLASSES, &file(), &exe));
    }
}

pub fn give_back() {
    if std::env::var_os("LUMRA_CONFIG").is_none() {
        tell_windows(put_back(CLASSES, &file()));
    }
}

pub fn folder_of(argument: &str) -> PathBuf {
    match argument.strip_suffix('"') {
        Some(drive) => format!("{drive}\\").into(),
        None => argument.into(),
    }
}

fn file() -> PathBuf {
    cfg::dir().join("folders.before")
}

fn tell_windows(changed: io::Result<bool>) {
    if changed.unwrap_or(true) {
        unsafe { SHChangeNotify(SHCNE_ASSOCCHANGED, SHCNF_IDLIST, None, None) };
    }
}

fn wishes(exe: &str) -> Vec<(String, &'static str, String)> {
    let of = |class: &str| {
        [
            (format!(r"{class}\shell\{VERB}"), "MUIVerb", "Open in Files".to_string()),
            (format!(r"{class}\shell\{VERB}\command"), "", format!("\"{exe}\" files \"%1\"")),
            (format!(r"{class}\shell"), "", VERB.to_string()),
        ]
    };
    of("Directory").into_iter().chain(of("Drive")).collect()
}

fn take(root: &str, file: &PathBuf, exe: &str) -> io::Result<bool> {
    let wishes = wishes(exe);
    let is_set = |(key, name, value): &(String, &str, String)| read(&format!("{root}\\{key}"), name).is_some_and(|t| t.text == *value);
    let known = match fs::read_to_string(file) {
        Ok(t) => Changes::parse(&t),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Changes::default(),
        Err(e) => return Err(e),
    };
    if !known.all.is_empty() && wishes.iter().all(is_set) {
        return Ok(false);
    }
    let mut now = Changes { new_keys: known.new_keys.clone(), ..Default::default() };
    for (key, name, ours) in &wishes {
        let seen = known.all.iter().find(|c| c.key == *key && c.name == *name);
        let before = seen.map_or_else(|| read(&format!("{root}\\{key}"), name), |c| c.before.clone());
        now.new_keys.extend(parents(key).filter(|k| !exists(&format!("{root}\\{k}"))));
        now.all.push(Change { key: key.clone(), name: name.to_string(), ours: ours.clone(), before });
    }
    fs::write(file, now.write())?;
    for c in &now.all {
        write(&format!("{root}\\{}", c.key), &c.name, &Text { text: c.ours.clone(), expands: false })?;
    }
    Ok(true)
}

fn put_back(root: &str, file: &PathBuf) -> io::Result<bool> {
    let changes = match fs::read_to_string(file) {
        Ok(t) => Changes::parse(&t),
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
        Err(e) => return Err(e),
    };
    for c in changes.all.iter().rev() {
        let key = format!("{root}\\{}", c.key);
        if read(&key, &c.name).is_none_or(|t| t.text != c.ours) {
            continue;
        }
        match &c.before {
            Some(t) => write(&key, &c.name, t)?,
            None => remove(&key, &c.name)?,
        }
    }
    for k in changes.new_keys.iter().rev() {
        remove_if_empty(&format!("{root}\\{k}"));
    }
    fs::remove_file(file)?;
    Ok(true)
}

fn parents(key: &str) -> impl Iterator<Item = String> {
    key.match_indices('\\').map(|(i, _)| key[..i].to_string()).chain([key.to_string()])
}

impl Changes {
    fn write(&self) -> String {
        let keys = self.new_keys.iter().map(|k| format!("new\t{k}\n"));
        let all = self.all.iter().map(|c| {
            let (kind, before) = c.before.as_ref().map_or(("none", ""), |t| (if t.expands { "expands" } else { "text" }, t.text.as_str()));
            format!("value\t{}\t{}\t{}\t{kind}\t{before}\n", c.key, c.name, c.ours)
        });
        keys.chain(all).collect()
    }

    fn parse(t: &str) -> Self {
        let mut found = Self::default();
        for l in t.lines() {
            match l.splitn(6, '\t').collect::<Vec<_>>()[..] {
                ["new", key] => drop(found.new_keys.insert(key.into())),
                ["value", key, name, ours, kind, before] => {
                    let before = (kind != "none").then(|| Text { text: before.into(), expands: kind == "expands" });
                    found.all.push(Change { key: key.into(), name: name.into(), ours: ours.into(), before });
                }
                _ => {}
            }
        }
        found
    }
}

fn exists(key: &str) -> bool {
    open(key, KEY_READ).is_some_and(|k| {
        let _ = unsafe { RegCloseKey(k) };
        true
    })
}

fn open(key: &str, how: REG_SAM_FLAGS) -> Option<HKEY> {
    let mut k = HKEY::default();
    unsafe { RegOpenKeyExW(HKEY_CURRENT_USER, PCWSTR(wide(key).as_ptr()), None, how, &mut k) }.is_ok().then_some(k)
}

fn read(key: &str, name: &str) -> Option<Text> {
    let (key, name) = (wide(key), wide(name));
    let (mut kind, mut b) = (REG_VALUE_TYPE::default(), vec![0u16; 2048]);
    let mut n = (b.len() * 2) as u32;
    let how = RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ | RRF_NOEXPAND;
    unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), how, Some(&mut kind), Some(b.as_mut_ptr().cast()), Some(&mut n)) }.is_ok().then(|| {
        b.truncate((n as usize / 2).saturating_sub(1));
        Text { text: String::from_utf16_lossy(&b), expands: kind == REG_EXPAND_SZ }
    })
}

fn write(key: &str, name: &str, t: &Text) -> io::Result<()> {
    let (key, name, text) = (wide(key), wide(name), wide(&t.text));
    let kind = if t.expands { REG_EXPAND_SZ } else { REG_SZ };
    let r = unsafe { RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), kind.0, Some(text.as_ptr().cast()), size_of_val(&text[..]) as u32) };
    if r == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(r.0 as i32)) }
}

fn remove(key: &str, name: &str) -> io::Result<()> {
    let (key, name) = (wide(key), wide(name));
    let r = unsafe { RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr())) };
    if r == ERROR_SUCCESS { Ok(()) } else { Err(io::Error::from_raw_os_error(r.0 as i32)) }
}

fn remove_if_empty(key: &str) {
    let Some(k) = open(key, KEY_READ) else { return };
    let (mut keys, mut values) = (0, 0);
    let asked = unsafe { RegQueryInfoKeyW(k, None, None, None, Some(&mut keys), None, None, Some(&mut values), None, None, None, None) };
    unsafe {
        let _ = RegCloseKey(k);
        if asked == ERROR_SUCCESS && keys == 0 && values == 0 {
            let _ = RegDeleteKeyW(HKEY_CURRENT_USER, PCWSTR(wide(key).as_ptr()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::Temp;
    use windows::core::PWSTR;

    struct Practice(String);
    impl Practice {
        fn new(name: &str) -> Self {
            Self(format!(r"Software\lumra-test-{name}-{}", std::process::id()))
        }
        fn put(&self, key: &str, name: &str, text: &str, expands: bool) {
            write(&format!("{}\\{key}", self.0), name, &Text { text: text.into(), expands }).unwrap();
        }
        fn at(&self, key: &str, name: &str) -> Option<String> {
            read(&format!("{}\\{key}", self.0), name).map(|t| t.text)
        }
        fn all(&self) -> Vec<String> {
            let mut v = vec![];
            walk(&self.0, &mut v);
            v
        }
    }
    impl Drop for Practice {
        fn drop(&mut self) {
            assert!(self.0.starts_with(r"Software\lumra-test-"));
            let _ = unsafe { RegDeleteTreeW(HKEY_CURRENT_USER, PCWSTR(wide(&self.0).as_ptr())) };
        }
    }

    fn walk(key: &str, v: &mut Vec<String>) {
        let Some(k) = open(key, KEY_READ) else { return };
        v.push(key.into());
        for i in 0.. {
            let (mut b, mut n) = ([0u16; 256], 256);
            if unsafe { RegEnumValueW(k, i, Some(PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None) } != ERROR_SUCCESS {
                break;
            }
            let name = String::from_utf16_lossy(&b[..n as usize]);
            v.push(format!("{key} {name:?} {:?}", read(key, &name)));
        }
        for i in 0.. {
            let (mut b, mut n) = ([0u16; 256], 256);
            if unsafe { RegEnumKeyExW(k, i, Some(PWSTR(b.as_mut_ptr())), &mut n, None, None, None, None) } != ERROR_SUCCESS {
                break;
            }
            walk(&format!("{key}\\{}", String::from_utf16_lossy(&b[..n as usize])), v);
        }
        let _ = unsafe { RegCloseKey(k) };
    }

    const EXE: &str = r"C:\Users\A B\lumra.exe";

    #[test]
    fn nothing_is_left_behind() {
        let (p, t) = (Practice::new("clean"), Temp::new("opener"));
        let file = t.0.join("folders.before");
        p.put(r"Directory\shell\other", "", "Something else", false);
        p.put("Drive", "kept", "x", false);
        let before = p.all();
        assert!(!put_back(&p.0, &file).unwrap());
        assert!(take(&p.0, &file, EXE).unwrap());
        assert_eq!(p.at(r"Directory\shell", "").as_deref(), Some(VERB));
        assert_eq!(p.at(r"Drive\shell\lumra-files\command", "").as_deref(), Some(r#""C:\Users\A B\lumra.exe" files "%1""#));
        assert!(!take(&p.0, &file, EXE).unwrap(), "nothing to do a second time");
        assert!(put_back(&p.0, &file).unwrap());
        assert_eq!(p.all(), before);
        assert!(!file.exists());
    }

    #[test]
    fn what_another_program_chose_comes_back() {
        let (p, t) = (Practice::new("other"), Temp::new("opener-other"));
        let file = t.0.join("folders.before");
        p.put(r"Directory\shell", "", "another", false);
        p.put(r"Drive\shell\lumra-files\command", "", r"%ProgramFiles%\Another\a.exe", true);
        p.put(r"Drive\shell", "", "", false);
        let before = p.all();
        take(&p.0, &file, EXE).unwrap();
        take(&p.0, &file, r"D:\moved\lumra.exe").unwrap();
        assert!(p.at(r"Drive\shell\lumra-files\command", "").unwrap().contains(r"D:\moved"));
        put_back(&p.0, &file).unwrap();
        assert_eq!(p.all(), before);
    }

    #[test]
    fn a_later_choice_is_left_alone() {
        let (p, t) = (Practice::new("later"), Temp::new("opener-later"));
        let file = t.0.join("folders.before");
        take(&p.0, &file, EXE).unwrap();
        p.put(r"Directory\shell", "", "chosen later", false);
        put_back(&p.0, &file).unwrap();
        assert_eq!(p.at(r"Directory\shell", "").as_deref(), Some("chosen later"));
        assert_eq!((p.at(r"Drive\shell", ""), p.at(r"Drive\shell\lumra-files\command", "")), (None, None));
    }

    #[test]
    fn nothing_changes_when_the_old_values_cannot_be_saved() {
        let (p, t) = (Practice::new("unsaved"), Temp::new("opener-unsaved"));
        assert!(take(&p.0, &t.0.join("no such folder").join("folders.before"), EXE).is_err());
        assert!(p.all().is_empty());
    }

    #[test]
    fn a_drive_is_understood() {
        assert_eq!(folder_of("C:\""), PathBuf::from(r"C:\"));
        assert_eq!(folder_of(r"C:\Users\A B"), PathBuf::from(r"C:\Users\A B"));
    }
}
