use crate::{
    cfg::{self, Cfg},
    win::wide,
};
use std::path::{Path, PathBuf};
use windows::{
    Win32::{
        Foundation::HWND,
        System::Com::*,
        UI::Shell::{Common::COMDLG_FILTERSPEC, *},
    },
    core::*,
};

pub type Values = Vec<(String, String)>;

const PARTS: [&str; 11] = ["look.theme", "look.style", "look.glass", "look.blur", "look.bend", "look.shine", "look.corner", "dock.size", "dock.magnify", "dock.gap", "bar.height"];

type Look = (&'static str, &'static [(&'static str, &'static str)]);

pub const LOOKS: [Look; 5] = [
    ("Usual", &[]),
    ("Clear", &[("look.glass", "0.08"), ("look.blur", "0.16"), ("look.shine", "1.2")]),
    ("Frosted", &[("look.style", "frosted"), ("look.glass", "0.45")]),
    ("Dark", &[("look.theme", "dark"), ("look.glass", "0.7"), ("look.shine", "0.6")]),
    ("Compact", &[("look.corner", "12"), ("dock.size", "32"), ("dock.magnify", "1.25"), ("dock.gap", "3"), ("bar.height", "24")]),
];

pub fn usual() -> Cfg {
    Cfg::parse(cfg::DEFAULT)
}

pub fn same(a: &str, b: &str) -> bool {
    a == b || matches!((a.parse::<f32>(), b.parse::<f32>()), (Ok(a), Ok(b)) if (a - b).abs() < 0.0001)
}

pub fn values(look: &Look) -> Values {
    let u = usual();
    PARTS.iter().map(|k| (k.to_string(), look.1.iter().find(|p| p.0 == *k).map_or_else(|| u.s(k, ""), |p| p.1.into()))).collect()
}

pub fn current(c: &Cfg) -> Values {
    let u = usual();
    PARTS.iter().map(|k| (k.to_string(), c.s(k, &u.s(k, "")))).collect()
}

pub fn now(c: &Cfg) -> Option<usize> {
    let mine = current(c);
    LOOKS.iter().position(|l| values(l).iter().zip(&mine).all(|(a, b)| same(&a.1, &b.1)))
}

fn fits(key: &str, v: &str, usual: &str) -> bool {
    if matches!(usual, "true" | "false") {
        return matches!(v, "true" | "false");
    }
    if usual.parse::<f32>().is_ok() {
        return v.parse::<f32>().is_ok_and(f32::is_finite);
    }
    !v.contains(|c: char| c == '"' || c.is_control()) && (key != "search.web_address" || is_web(v))
}

pub fn is_web(address: &str) -> bool {
    address.starts_with("https://") || address.starts_with("http://")
}

pub fn taken(text: &str) -> Values {
    let (u, c) = (usual(), Cfg::parse(text));
    let mut v: Values = u.all().filter_map(|(k, usual)| c.all().find(|(key, v)| *key == k && fits(k, v, usual)).map(|(_, v)| (k.into(), v.into()))).collect();
    v.sort();
    v
}

pub fn whole(c: &Cfg) -> String {
    let u = usual();
    let v: Values = c.all().filter(|(k, _)| u.all().any(|o| o.0 == *k)).map(|(k, v)| (k.into(), v.into())).collect();
    cfg::with_all(cfg::DEFAULT, &v)
}

pub fn save_to(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let d: IFileSaveDialog = CoCreateInstance(&FileSaveDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        d.SetTitle(w!("Save a copy of the settings")).ok()?;
        d.SetFileName(w!("Lumra settings.toml")).ok()?;
        chosen(&d.cast().ok()?, owner)
    }
}

pub fn open_from(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        d.SetTitle(w!("Choose a saved copy of the settings")).ok()?;
        chosen(&d.cast().ok()?, owner)
    }
}

unsafe fn chosen(d: &IFileDialog, owner: HWND) -> Option<PathBuf> {
    unsafe {
        let kinds = wide("*.toml");
        d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Settings"), pszSpec: PCWSTR(kinds.as_ptr()) }]).ok()?;
        d.SetDefaultExtension(w!("toml")).ok()?;
        d.Show(Some(owner)).ok()?;
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from)
    }
}

pub fn read(file: &Path) -> Values {
    cfg::text_if_there(file).ok().flatten().map(|t| taken(&t)).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn put(v: &Values) -> Cfg {
        let mut c = usual();
        v.iter().for_each(|(k, v)| c.put(k, v));
        c
    }

    #[test]
    fn a_look_is_known_again_and_changes_only_its_parts() {
        let u = usual();
        for (i, l) in LOOKS.iter().enumerate() {
            assert!(l.1.iter().all(|(k, v)| PARTS.contains(k) && fits(k, v, &u.s(k, ""))), "{}", l.0);
            assert_eq!(now(&put(&values(l))), Some(i), "{}", l.0);
        }
        let mut c = usual();
        c.put("look.glass", "0.5");
        assert_eq!(now(&c), None);
        assert_eq!(now(&Cfg::parse("")), Some(0), "a file without these lines has the usual look");
    }

    #[test]
    fn a_copy_brings_everything_back() {
        let mut c = usual();
        for (k, v) in [("look.glass", "0.5"), ("dock.autohide", "true"), ("search.skip", "Games, Back#up"), ("bar.clock_time", "HH:mm"), ("search.hotkey", "")] {
            c.put(k, v);
        }
        c.put("not.known", "1");
        let text = whole(&c);
        let back = put(&taken(&text));
        assert!(c.all().filter(|(k, _)| *k != "not.known").all(|(k, v)| same(&back.s(k, "missing"), v)));
        assert!(!text.contains("not.known") && text.starts_with("# Lumra settings"));
    }

    #[test]
    fn a_strange_file_changes_nothing() {
        assert!(taken("hello\nthis = is not it").is_empty());
        assert!(taken("[bar]\nheight = tall\nenabled = 7\n[look]\nglass = NaN\n[search]\nweb_address = \"calc.exe\"\n[other]\nkey = 1").is_empty());
        assert_eq!(taken("[search]\nweb_address = \"https://duckduckgo.com/?q=\""), [("search.web_address".to_string(), "https://duckduckgo.com/?q=".to_string())]);
    }
}
