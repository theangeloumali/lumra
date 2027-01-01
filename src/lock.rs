//! Locking the PC, in two parts.
//!
//! "Lock Screen" shows our own screen (curtain.rs) as a screen saver with a password. Windows starts it, locks the PC and asks
//! for the password, so Lumra never sees that one. When our screen does not appear, or ends before Windows has locked,
//! the PC is locked in the normal way. The settings for the screen saver only hold while it runs.
//!
//! With the sign-in page of lumra-signin on, "Lock Screen" locks at once, and Windows shows that page.
//!
//! Windows' own lock screen (Win+L) shows the wallpaper. That is set by a short-lived process of its own (lumra
//! lock-picture), so the parts of Windows it needs do not stay in memory. Its clock and the password box belong to Windows.
use crate::{app::app, cfg, curtain, win::wide};
use std::{
    fs,
    path::{Path, PathBuf},
    sync::atomic::{AtomicBool, Ordering},
    thread::sleep,
    time::{Duration, UNIX_EPOCH},
};
use windows::{
    Foundation::Uri,
    Storage::StorageFile,
    System::UserProfile::LockScreen,
    Win32::{
        Foundation::*,
        System::{Registry::*, RemoteDesktop::*, Shutdown::LockWorkStation, Threading::*},
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

const DESKTOP: &str = "Control Panel\\Desktop";
const SAVER: &str = "SCRNSAVE.EXE";
const SECURE: &str = "ScreenSaverIsSecure";
const ACTIVE: &str = "ScreenSaveActive";
/// The message that starts the screen saver. The windows crate has no name for it.
pub const SC_SCREENSAVE: u32 = 0xF140;

/// Our screen is on its way or there. Locking twice does nothing.
static BUSY: AtomicBool = AtomicBool::new(false);

/// A text value of the registry.
pub fn read(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut b = [0u16; 1024];
    let mut n = size_of_val(&b) as u32;
    unsafe { RegGetValueW(root, PCWSTR(wide(key).as_ptr()), PCWSTR(wide(name).as_ptr()), RRF_RT_REG_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut n)) }.ok().ok()?;
    Some(String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0)?]))
}

fn write(name: &str, value: Option<&str>) {
    let (key, name) = (wide(DESKTOP), wide(name));
    unsafe {
        let _ = match value {
            Some(v) => {
                let v = wide(v);
                RegSetKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr()), REG_SZ.0, Some(v.as_ptr().cast()), v.len() as u32 * 2)
            }
            None => RegDeleteKeyValueW(HKEY_CURRENT_USER, PCWSTR(key.as_ptr()), PCWSTR(name.as_ptr())),
        };
    }
}

/// What these settings were before. Ours, left behind when Lumra was stopped half way, count as nothing.
fn earlier(old: [Option<String>; 3]) -> [Option<String>; 3] {
    let left = old[0].as_deref().is_some_and(|s| s.to_lowercase().ends_with("\\lumra.exe"));
    let [saver, secure, active] = old;
    if left { [None, None, active] } else { [saver, secure, active] }
}

/// Removes what is left when Lumra was stopped while our screen was there.
pub fn tidy() {
    unsafe {
        if let Ok(alive) = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, curtain::ALIVE) {
            let _ = CloseHandle(alive); // it is there right now
            return;
        }
    }
    let now = [SAVER, SECURE, ACTIVE].map(|n| read(HKEY_CURRENT_USER, DESKTOP, n));
    let old = earlier(now.clone());
    for (n, v) in [SAVER, SECURE, ACTIVE].iter().zip(&old).zip(&now).filter(|((_, a), b)| a != b).map(|(x, _)| x) {
        write(n, v.as_deref());
    }
}

/// Whether Windows says that this session is locked.
pub fn locked() -> bool {
    unsafe {
        let (mut p, mut n) = (PWSTR::null(), 0);
        if WTSQuerySessionInformationW(None, WTS_CURRENT_SESSION, WTSSessionInfoEx, &mut p, &mut n).is_err() || p.is_null() {
            return false; // then it gets locked, which is the safe side
        }
        let i = &*(p.0 as *const WTSINFOEXW);
        let yes = i.Level == 1 && i.Data.WTSInfoExLevel1.SessionFlags == WTS_SESSIONSTATE_LOCK as i32;
        WTSFreeMemory(p.0.cast());
        yes
    }
}

/// Windows' own way. It may refuse for a moment while it changes screens, so this goes on until the PC is really locked.
fn plain() {
    for _ in 0..50 {
        if locked() {
            return;
        }
        let _ = unsafe { LockWorkStation() };
        sleep(Duration::from_millis(100));
    }
}

/// Lets Windows show our screen, and waits until it is gone. False when it never appeared.
fn show_ours(main: HWND, secure: bool) -> Result<bool> {
    unsafe {
        let shown = CreateEventW(None, true, false, curtain::SHOWN)?;
        ResetEvent(shown)?;
        let exe = std::env::current_exe()?.display().to_string();
        let old = earlier([SAVER, SECURE, ACTIVE].map(|n| read(HKEY_CURRENT_USER, DESKTOP, n)));
        write(SAVER, Some(&exe));
        write(SECURE, Some(if secure { "1" } else { "0" }));
        write(ACTIVE, Some("1"));
        let asked = PostMessageW(Some(main), WM_SYSCOMMAND, WPARAM(SC_SCREENSAVE as usize), LPARAM(0));
        let there = asked.is_ok() && WaitForSingleObject(shown, 4000) == WAIT_OBJECT_0;
        if there && let Ok(alive) = OpenMutexW(SYNCHRONIZATION_SYNCHRONIZE, false, curtain::ALIVE) {
            WaitForSingleObject(alive, INFINITE); // free again when that process ends
            let _ = CloseHandle(alive);
        }
        for (n, v) in [SAVER, SECURE, ACTIVE].iter().zip(&old) {
            write(n, v.as_deref());
        }
        let _ = CloseHandle(shown);
        Ok(there)
    }
}

/// The sign-in page that looks like ours (lumra-signin, a program of its own) is on. Then Windows shows that one by itself,
/// and ours before it would only be the same screen twice.
fn page() -> bool {
    let key = wide("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Authentication\\Credential Providers\\{5B0E6C52-7C1D-4F0A-9A53-1F6F0F6F7A11}");
    unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, PCWSTR(key.as_ptr()), None, RRF_RT_ANY, None, None, None) }.is_ok()
}

/// Lock Screen in the menu, and the shortcut.
pub fn lock() {
    if crate::screens::pass(19, 0) {
        return;
    }
    let ours = app().cfg().b("lock.mac_style", true) && !page();
    // A copy with its own settings folder is a test: it never locks the PC.
    if std::env::var_os("LUMRA_CONFIG").is_some() {
        let _ = fs::write(cfg::dir().join("locked.txt"), if ours { "our own screen" } else if page() { "the sign-in page" } else { "Windows' lock screen" });
        return;
    }
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let main = app().main.0 as isize;
    std::thread::spawn(move || {
        if ours {
            let _ = show_ours(HWND(main as *mut _), true);
        }
        plain(); // does nothing when Windows has locked the PC, as it should have by now
        BUSY.store(false, Ordering::SeqCst);
    });
}

/// lumra lock-try: the same screen, started by Windows in the same way, but without locking anything.
pub fn try_out() {
    if BUSY.swap(true, Ordering::SeqCst) {
        return;
    }
    let main = app().main.0 as isize;
    std::thread::spawn(move || {
        let r = show_ours(HWND(main as *mut _), false);
        let _ = fs::write(cfg::dir().join("lock-try.txt"), format!("shown: {r:?}\nlocked: {}\n", locked()));
        BUSY.store(false, Ordering::SeqCst);
    });
}

/// The picture that is on the lock screen because of us, and the one that was there before.
fn note() -> PathBuf {
    cfg::dir().join("lock.txt")
}
fn before() -> PathBuf {
    cfg::dir().join("lock.before")
}

pub fn wallpaper() -> Option<PathBuf> {
    let mut b = [0u16; 1024];
    unsafe { SystemParametersInfoW(SPI_GETDESKWALLPAPER, b.len() as u32, Some(b.as_mut_ptr().cast()), Default::default()).ok()? };
    let s = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0)?]);
    (!s.is_empty()).then(|| s.into()) // empty for a plain colour
}

/// Changes when another picture is chosen, and also when the same file gets a new picture.
fn stamp(p: &Path) -> String {
    let t = fs::metadata(p).and_then(|m| m.modified()).ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs());
    format!("{}|{t}", p.display())
}

/// Gives the lock screen the wallpaper when that is a new one. A picture chosen in Windows' settings stays until then.
pub fn follow() {
    if !app().cfg().b("lock.wallpaper", true) {
        return;
    }
    let Some(now) = wallpaper().map(|p| stamp(&p)) else { return };
    if fs::read_to_string(note()).is_ok_and(|s| s == now) {
        return;
    }
    // A copy with its own settings folder is a test: it only writes down what it would have done.
    if std::env::var_os("LUMRA_CONFIG").is_some() {
        let _ = fs::write(note(), now);
    } else if let Ok(e) = std::env::current_exe() {
        let _ = std::process::Command::new(e).arg("lock-picture").spawn();
    }
}

fn show(p: &Path) -> Result<()> {
    let f = StorageFile::GetFileFromPathAsync(&HSTRING::from(p))?.join()?;
    LockScreen::SetImageFileAsync(&f)?.join()
}

/// C:\Folder\My picture.jpg for file:///C:/Folder/My%20picture.jpg
fn path(u: &Uri) -> Result<PathBuf> {
    let s = Uri::UnescapeComponent(&u.Path()?)?.to_string();
    Ok(s.trim_start_matches('/').replace('/', "\\").into())
}

/// lumra lock-picture
pub fn set() -> Result<()> {
    let Some(p) = wallpaper() else { return Ok(()) };
    if !before().exists() {
        let old = LockScreen::OriginalImageFile().and_then(|u| path(&u)).unwrap_or_default();
        fs::write(before(), old.to_string_lossy().as_bytes())?;
    }
    show(&p)?;
    Ok(fs::write(note(), stamp(&p))?)
}

/// lumra lock-restore: puts the earlier picture back, or Windows' own when that one is gone.
pub fn restore() -> Result<()> {
    tidy();
    let Ok(old) = fs::read_to_string(before()) else { return Ok(()) };
    let own = PathBuf::from(std::env::var_os("WINDIR").unwrap_or("C:\\Windows".into())).join("Web\\Screen\\img100.jpg");
    if !Path::new(&old).is_file() || show(Path::new(&old)).is_err() {
        show(&own)?;
    }
    let _ = fs::remove_file(note());
    Ok(fs::remove_file(before())?)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_new_picture_in_the_same_file_counts() {
        let f = std::env::temp_dir().join(format!("lumra-lock-{}.txt", std::process::id()));
        fs::write(&f, "a").unwrap();
        let a = stamp(&f);
        assert_eq!(a, stamp(&f));
        fs::File::options().write(true).open(&f).unwrap().set_modified(UNIX_EPOCH + std::time::Duration::from_secs(1000)).unwrap();
        assert_ne!(a, stamp(&f));
        fs::remove_file(&f).unwrap();
        assert!(stamp(&f).ends_with("|0"));
    }

    #[test]
    fn settings_left_by_a_crash_are_not_kept() {
        let s = |v: &str| Some(v.to_string());
        assert_eq!(earlier([None, None, s("1")]), [None, None, s("1")]);
        assert_eq!(earlier([s(r"c:\A\Lumra.exe"), s("1"), s("1")]), [None, None, s("1")]);
        assert_eq!(earlier([s(r"C:\Windows\bubbles.scr"), s("0"), s("0")]), [s(r"C:\Windows\bubbles.scr"), s("0"), s("0")]);
    }

    #[test]
    fn this_session_is_open() {
        assert!(!locked()); // somebody is running the tests
        assert!(read(HKEY_CURRENT_USER, "Control Panel\\Desktop", "WallPaper").is_some());
        assert_eq!(read(HKEY_CURRENT_USER, "Control Panel\\Desktop", "No such value"), None);
    }

    #[test]
    fn addresses_become_paths() {
        let u = |s: &str| path(&Uri::CreateUri(&HSTRING::from(s)).unwrap()).unwrap();
        assert_eq!(u("file:///C:/WINDOWS/Web/Screen/img100.jpg"), Path::new(r"C:\WINDOWS\Web\Screen\img100.jpg"));
        assert_eq!(u("file:///D:/My%20pictures/50%25%20sea.png"), Path::new(r"D:\My pictures\50% sea.png"));
    }
}
