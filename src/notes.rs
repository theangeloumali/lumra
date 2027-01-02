//! Reads Windows' list of notifications, and removes the ones the user clears. Nothing is stored or sent anywhere.
//! Windows may take a moment to answer, so every call runs on a thread of its own and answers with a message.
use crate::{badge, cfg, hush};
use std::{collections::HashSet, fs, path::PathBuf, time::{Duration, SystemTime}};
use windows::{
    UI::Notifications::{Management::*, *},
    Win32::{
        Foundation::*,
        System::{
            Com::{COINIT_MULTITHREADED, CoInitializeEx, CoUninitialize},
            SystemInformation::GetSystemTimeAsFileTime,
        },
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::*,
};

#[derive(Clone, PartialEq, Default)]
pub struct Note {
    pub id: u32,
    pub app: String,  // what Windows calls the app
    pub name: String, // what people call it
    pub title: String,
    pub body: String,
    pub time: i64, // in seconds, see now()
}

/// `None` when Windows does not let programs read notifications.
pub type Answer = (usize, Option<Vec<Note>>);

/// Seconds since the year 1601, the way Windows counts.
pub fn now() -> i64 {
    let t = unsafe { GetSystemTimeAsFileTime() };
    (((t.dwHighDateTime as i64) << 32) | t.dwLowDateTime as i64) / 10_000_000
}

fn one(n: &UserNotification) -> Result<Note> {
    let v = n.Notification()?.Visual()?;
    let b = v.GetBinding(&KnownNotificationBindings::ToastGeneric()?).or_else(|_| v.Bindings()?.GetAt(0))?;
    let t: Vec<String> = b.GetTextElements()?.into_iter().filter_map(|t| t.Text().ok()).map(|t| t.to_string_lossy().trim().to_string()).filter(|t| !t.is_empty()).collect();
    let app = n.AppInfo();
    Ok(Note {
        id: n.Id()?,
        app: app.as_ref().ok().and_then(|a| a.AppUserModelId().ok()).unwrap_or_default().to_string_lossy(),
        name: app.ok().and_then(|a| a.DisplayInfo().ok()?.DisplayName().ok()).unwrap_or_default().to_string_lossy(),
        title: t.first().cloned().unwrap_or_default(),
        body: t.get(1..).unwrap_or_default().join("\n"),
        time: n.CreationTime()?.UniversalTime / 10_000_000,
    })
}

/// `ask` lets Windows ask the user for permission, if it never did.
fn read(remove: &[u32], ask: bool) -> Result<Vec<Note>> {
    if let Some(v) = samples(remove) {
        return Ok(v);
    }
    let l = UserNotificationListener::Current()?;
    let mut s = l.GetAccessStatus()?;
    if ask && s == UserNotificationListenerAccessStatus::Unspecified {
        s = l.RequestAccessAsync()?.join()?; // Windows asks the user
    }
    if s != UserNotificationListenerAccessStatus::Allowed {
        return Err(E_ACCESSDENIED.into());
    }
    for id in remove {
        let _ = l.RemoveNotification(*id);
    }
    let all = l.GetNotificationsAsync(NotificationKinds::Toast)?.join()?;
    Ok(all.into_iter().filter_map(|n| one(&n).ok()).filter(|n| !remove.contains(&n.id)).collect())
}

fn sample_file() -> PathBuf {
    cfg::dir().join("sample-notes.txt")
}

/// Made-up notifications for tests and pictures, from a file in the settings folder. So the real ones are left alone.
fn samples(remove: &[u32]) -> Option<Vec<Note>> {
    let file = sample_file();
    let all = fs::read_to_string(&file).ok()?;
    let keep: Vec<&str> = all.lines().filter(|l| !remove.iter().any(|r| l.split('|').next() == Some(&r.to_string()))).collect();
    if !remove.is_empty() {
        let _ = fs::write(&file, keep.join("\n"));
    }
    let note = |l: &&str| {
        let f: Vec<&str> = l.split('|').collect();
        let [id, app, name, ago, title, body] = f[..] else { return None };
        Some(Note { id: id.parse().ok()?, app: app.into(), name: name.into(), title: title.into(), body: body.into(), time: now() - 60 * ago.parse::<i64>().ok()? })
    };
    Some(keep.iter().filter_map(note).collect())
}

/// Removes these notifications, then sends all others to `main`. `ask` comes back with the answer.
pub fn ask(main: HWND, ask: usize, remove: Vec<u32>) {
    let main = main.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let p = Box::into_raw(Box::new((ask, read(&remove, true).ok()) as Answer));
        if PostMessageW(Some(HWND(main as *mut _)), crate::NOTES, WPARAM(0), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
        CoUninitialize();
    });
}

/// The folder with Windows' list, and when the files with it changed last. They are never opened: a new time only means that
/// it is worth asking. Windows has an event for this, but refuses it to programs that were not installed as a package.
pub fn place() -> PathBuf {
    if sample_file().exists() { cfg::dir() } else { PathBuf::from(std::env::var_os("LOCALAPPDATA").unwrap_or_default()).join("Microsoft\\Windows\\Notifications") }
}
pub fn stamp() -> [Option<SystemTime>; 3] {
    let p = place();
    ["wpndatabase.db", "wpndatabase.db-wal", "sample-notes.txt"].map(|f| fs::metadata(p.join(f)).and_then(|m| m.modified()).ok())
}

/// Windows writes to its files when it is asked for the list, until a few milliseconds after its answer. This waits until they
/// stay the same three times in a row, but not for long: others may make it write too.
fn settle<T: PartialEq>(look: impl Fn() -> T, wait: impl Fn()) -> T {
    let (mut last, mut same) = (look(), 0);
    for _ in 0..20 {
        wait();
        let now = look();
        same = if now == last { same + 1 } else { 0 };
        last = now;
        if same == 3 {
            break;
        }
    }
    last
}

/// What is on the list now, whose it is and when it came, and the notifications on it that get a banner of ours.
pub struct News {
    pub ids: HashSet<u32>,
    pub waiting: badge::Waiting,
    pub new: Vec<Note>,
}

/// Windows is not told to keep quiet ("Do not disturb").
fn calm() -> bool {
    // older versions of Windows cannot tell
    sample_file().exists() || ToastNotificationManager::GetDefault().and_then(|m| m.NotificationMode()).map_or(true, |m| m == ToastNotificationMode::Unrestricted)
}

/// Those that came since `known`, oldest first. One that is older than two minutes is no news, for example right after signing
/// in, when Windows fills its list.
fn fresh(all: Vec<Note>, known: &HashSet<u32>, now: i64) -> Vec<Note> {
    let mut v: Vec<Note> = all.into_iter().filter(|n| !known.contains(&n.id) && now - n.time < 120).collect();
    v.sort_by_key(|n| (n.time, n.id));
    v
}

/// Removes these notifications, then sends `main` what is new. What was there before never leaves the thread. The first time,
/// without `known`, nothing is new. For `ask` see `read`.
pub fn news(main: HWND, known: Option<HashSet<u32>>, remove: Vec<u32>, ask: bool) {
    let main = main.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
        let news = read(&remove, ask).ok().map(|all| {
            hush::begin();
            let ids = all.iter().map(|n| n.id).collect();
            let waiting = all.iter().map(|n| (n.app.clone(), n.time)).collect();
            let mut new = known.map_or(vec![], |k| fresh(all, &k, now()));
            new.retain(|n| hush::whose(&n.app) == hush::Whose::Ours);
            if !new.is_empty() && !calm() {
                new.clear();
            }
            News { ids, waiting, new }
        });
        if news.is_none() {
            hush::sorry();
        }
        let p = Box::into_raw(Box::new(news));
        if PostMessageW(Some(HWND(main as *mut _)), crate::NOTES, WPARAM(1), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
        let p = Box::into_raw(Box::new(settle(stamp, || std::thread::sleep(Duration::from_millis(30)))));
        if PostMessageW(Some(HWND(main as *mut _)), crate::NOTES, WPARAM(3), LPARAM(p as isize)).is_err() {
            drop(Box::from_raw(p));
        }
        CoUninitialize();
    });
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    #[test]
    fn our_own_traces_are_waited_for() {
        let n = std::cell::Cell::new(0);
        let wait = || n.set(n.get() + 1);
        assert_eq!((settle(|| n.get().min(4), wait), n.get()), (4, 7), "three times the same");
        n.set(0);
        assert_eq!((settle(|| n.get(), wait), n.get()), (20, 20), "somebody else writes all the time");
    }

    #[test]
    fn only_what_just_came_is_news() {
        let n = |id, time| Note { id, time, ..Default::default() };
        let v = fresh(vec![n(1, 990), n(5, 1000), n(4, 999), n(3, 700), n(2, 1000)], &[1].into(), 1001);
        assert_eq!(v.iter().map(|n| n.id).collect::<Vec<_>>(), [4, 2, 5]);
    }

    /// Windows' list is a file that stays open while it is written. The time of such a file has to be seen too.
    #[test]
    fn a_file_that_stays_open_shows_a_new_time() {
        let p = std::env::temp_dir().join(format!("lumra-open-{}.txt", std::process::id()));
        let time = || fs::metadata(&p).unwrap().modified().unwrap();
        let mut f = fs::File::create(&p).unwrap();
        f.write_all(b"1").unwrap();
        let a = time();
        std::thread::sleep(std::time::Duration::from_millis(30));
        f.write_all(b"2").unwrap();
        assert!(time() > a);
        drop(f);
        fs::remove_file(&p).unwrap();
    }
}
