//! Pictures for the desktop: which ones there are, small copies of them for the settings window, and choosing one.
use crate::{cfg, lock, page, win::wide};
use std::{
    cell::RefCell,
    collections::HashMap,
    fs,
    path::{Path, PathBuf},
    sync::mpsc::{Sender, channel},
};
use windows::{
    Win32::{
        Foundation::*,
        System::{Com::*, Registry::HKEY_CURRENT_USER, Threading::*},
        UI::{
            Shell::{Common::COMDLG_FILTERSPEC, *},
            WindowsAndMessaging::{PostMessageW, WM_APP},
        },
    },
    core::*,
};

/// A small copy is ready, or a picture was set.
pub const READY: u32 = WM_APP + 1;
const KINDS: [&str; 9] = ["jpg", "jpeg", "jfif", "png", "bmp", "dib", "gif", "tif", "tiff"]; // what Windows takes
const HISTORY: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Wallpapers";

/// The pictures that were added here, the last one first.
fn added() -> PathBuf {
    cfg::dir().join("wallpapers.txt")
}

fn is_picture(p: &Path) -> bool {
    p.extension().is_some_and(|e| KINDS.contains(&e.to_string_lossy().to_lowercase().as_str()))
}

/// The pictures in a folder and the folders in it, by name. Tiny ones are not meant for a whole screen.
fn within(dir: &Path, deep: usize, all: &mut Vec<PathBuf>) {
    let mut v: Vec<PathBuf> = fs::read_dir(dir).into_iter().flatten().flatten().map(|e| e.path()).collect();
    v.sort();
    for p in v {
        if p.is_dir() {
            if deep > 0 {
                within(&p, deep - 1, all);
            }
        } else if is_picture(&p) && fs::metadata(&p).is_ok_and(|m| m.len() > 60_000) && !p.to_string_lossy().contains(" - Copy") {
            all.push(p);
        }
    }
}

/// Everything to choose from: the added ones, those next to our settings, the last ones used, and those of Windows.
pub fn list() -> Vec<PathBuf> {
    let mut all: Vec<PathBuf> = cfg::text_if_there(&added()).ok().flatten().unwrap_or_default().lines().map(Into::into).collect();
    within(&cfg::dir(), 0, &mut all);
    all.extend((0..5).filter_map(|i| lock::read(HKEY_CURRENT_USER, HISTORY, &format!("BackgroundHistoryPath{i}"))).map(Into::into));
    let web = PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into())).join("Web");
    within(&web.join("Wallpaper"), 2, &mut all);
    within(&web.join("Screen"), 0, &mut all);
    once(all.into_iter().filter(|p| is_picture(p) && p.is_file()))
}

/// Each path once, at its first place.
fn once(all: impl Iterator<Item = PathBuf>) -> Vec<PathBuf> {
    let mut seen = std::collections::HashSet::new();
    all.filter(|p| seen.insert(p.to_string_lossy().to_lowercase())).collect()
}

pub fn same(a: &Path, b: &Path) -> bool {
    a.to_string_lossy().eq_ignore_ascii_case(&b.to_string_lossy())
}

/// "Folds dark" for C:\...\folds-dark.png. Those of Windows are only numbered, so they get the name of their folder.
pub fn name(p: &Path) -> String {
    let words = |s: Option<&std::ffi::OsStr>| s.map_or(String::new(), |s| s.to_string_lossy().replace(['-', '_'], " "));
    let mut s = words(p.file_stem());
    if s.strip_prefix("img").is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit())) {
        s = words(p.parent().and_then(Path::file_name)).to_lowercase(); // Windows writes some paths in small letters
        if let Some(letter) = s.strip_prefix("theme") {
            s = format!("Theme {}", letter.to_uppercase());
        }
    }
    let mut c = s.trim().chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

/// Asks for a picture with Windows' own window for files.
pub fn ask(owner: HWND) -> Option<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let kinds = wide(&KINDS.map(|k| format!("*.{k}")).join(";"));
        d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Pictures"), pszSpec: PCWSTR(kinds.as_ptr()) }]).ok()?;
        d.SetTitle(w!("Choose a picture for the desktop")).ok()?;
        if let Ok(f) = SHGetKnownFolderItem::<IShellItem>(&FOLDERID_Pictures, KF_FLAG_DEFAULT, None) {
            let _ = d.SetDefaultFolder(&f);
        }
        d.Show(Some(owner)).ok()?; // an error is Cancel
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0.cast()));
        s.map(PathBuf::from).filter(|p| is_picture(p))
    }
}

/// Keeps a picture in the list.
pub fn remember(p: &Path) {
    let Ok(old) = cfg::text_if_there(&added()).map(Option::unwrap_or_default) else { return };
    let all = once(std::iter::once(p.to_path_buf()).chain(old.lines().map(Into::into)));
    let _ = fs::write(added(), all.iter().take(24).map(|p| p.display().to_string() + "\n").collect::<String>());
}

/// Makes this the picture of the desktop, filling the screen. Windows fades it in, and that takes a moment.
fn set(p: &Path) -> Result<()> {
    // A copy with its own settings folder is a test: it only writes down what it would have done.
    if std::env::var_os("LUMRA_CONFIG").is_some() {
        return Ok(fs::write(cfg::dir().join("wallpaper.txt"), p.display().to_string())?);
    }
    unsafe {
        let d: IDesktopWallpaper = CoCreateInstance(&DesktopWallpaper, None, CLSCTX_ALL)?;
        d.SetPosition(DWPOS_FILL)?;
        d.SetWallpaper(None, &HSTRING::from(p))
    }
}

type Shot = Option<Vec<u32>>;
enum Job {
    Shrink(PathBuf, u32, u32),
    Set(PathBuf),
}

/// Small copies, made by a thread of its own that ends with the window.
pub struct Shots {
    jobs: Sender<Job>,
    have: RefCell<HashMap<(PathBuf, u32), Shot>>, // none while it is being made, or when it cannot be read
}

impl Shots {
    pub fn new(owner: HWND) -> Self {
        let (jobs, rx) = channel::<Job>();
        let to = owner.0 as isize;
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            for job in rx {
                let done = match job {
                    Job::Shrink(p, w, h) => {
                        let px = fs::read(&p).ok().and_then(|f| page::picture(&f, w, h).ok());
                        Some((p, w, px))
                    }
                    Job::Set(p) => {
                        let _ = set(&p);
                        None
                    }
                };
                let b = Box::into_raw(Box::new(done));
                if PostMessageW(Some(HWND(to as *mut _)), READY, WPARAM(0), LPARAM(b as isize)).is_err() {
                    drop(Box::from_raw(b));
                }
            }
        });
        Self { jobs, have: Default::default() }
    }

    pub fn choose(&self, p: &Path) {
        let _ = self.jobs.send(Job::Set(p.into()));
    }

    /// Hands the pixels to `f` when they are there, and asks for them otherwise.
    pub fn with(&self, p: &Path, w: u32, h: u32, f: impl FnOnce(&[u32]) -> Result<()>) -> Result<()> {
        let mut have = self.have.borrow_mut();
        let one = have.entry((p.into(), w)).or_insert_with(|| {
            let _ = self.jobs.send(Job::Shrink(p.into(), w, h));
            None
        });
        one.as_ref().map_or(Ok(()), |px| f(px))
    }

    /// Takes what a READY message brings. False when that was not a picture.
    pub fn ready(&self, l: LPARAM) -> bool {
        let b = *unsafe { Box::from_raw(l.0 as *mut Option<(PathBuf, u32, Shot)>) };
        b.map(|(p, w, px)| self.have.borrow_mut().insert((p, w), px)).is_some()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn added_pictures_outlive_a_file_that_cannot_be_read() {
        cfg::tests::with_folder("walls::tests::added_pictures_outlive_a_file_that_cannot_be_read", || {
            fs::write(added(), cfg::tests::utf16("C:\\caf\u{e9}.png\nC:\\one.png\n")).unwrap();
            remember(Path::new("C:\\two.png"));
            let all = || fs::read_to_string(added()).unwrap();
            assert_eq!(all(), "C:\\two.png\nC:\\caf\u{e9}.png\nC:\\one.png\n");
            let (before, held) = (all(), cfg::tests::locked(&added()));
            remember(Path::new("C:\\three.png"));
            drop(held);
            assert_eq!(all(), before);
        });
    }

    #[test]
    fn names_are_easy_to_read() {
        assert_eq!(name(Path::new(r"C:\a\folds-dark.png")), "Folds dark");
        assert_eq!(name(Path::new(r"C:\a\IMG_2041.JPG")), "IMG 2041");
        assert_eq!(name(Path::new(r"C:\Windows\Web\Wallpaper\ThemeA\img20.jpg")), "Theme A");
        assert_eq!(name(Path::new(r"c:\windows\web\wallpaper\themeb\img24.jpg")), "Theme B");
        assert_eq!(name(Path::new(r"C:\Windows\Web\Wallpaper\Windows\img0.jpg")), "Windows");
        assert_eq!(name(Path::new("")), "");
    }

    #[test]
    fn only_pictures_and_each_once() {
        assert!(is_picture(Path::new("a.JPG")) && is_picture(Path::new("b.png")) && !is_picture(Path::new("c.exe")) && !is_picture(Path::new("png")));
        let v = once([r"C:\A.png", r"c:\a.PNG", r"C:\b.png", r"C:\A.png"].map(PathBuf::from).into_iter());
        assert_eq!(v, [r"C:\A.png", r"C:\b.png"].map(PathBuf::from));
    }

    #[test]
    fn windows_brings_some() {
        let mut v = vec![];
        within(Path::new(r"C:\Windows\Web\Wallpaper"), 2, &mut v);
        assert!(v.len() > 3 && v.iter().all(|p| is_picture(p) && !p.to_string_lossy().contains(" - Copy")));
    }
}
