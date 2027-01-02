//! The programs that are running, for Activity Monitor. One call to Windows gives them all, without opening any of them.
//! Programs with the same file name are one line, because a browser can have twenty.
use crate::{apps, win::wide};
use std::{
    collections::{HashMap, HashSet},
    time::Instant,
};
use windows::{
    Wdk::System::SystemInformation::{NtQuerySystemInformation, SYSTEM_INFORMATION_CLASS},
    Win32::{
        Foundation::*,
        Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW},
        System::{
            ProcessStatus::{K32GetPerformanceInfo, PERFORMANCE_INFORMATION},
            RemoteDesktop::ProcessIdToSessionId,
            Threading::*,
        },
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

/// How Windows describes one process. The list is a chain of these, each with its threads behind it.
#[repr(C)]
struct Raw {
    next: u32,
    threads: u32,
    private: i64, // memory that only this process uses, as Task Manager shows it
    _faults: [u32; 2],
    _cycles: u64,
    born: i64,
    user: i64,
    kernel: i64,
    name: UNICODE_STRING,
    _priority: i32,
    pid: usize,
}

#[derive(Clone, Debug, Default)]
pub struct Proc {
    pub pid: u32,
    pub born: i64,
    pub name: String,
    pub memory: u64,
    pub time: u64, // of the processor, in units of 100 ns
    pub threads: u32,
}

pub fn read() -> Vec<Proc> {
    let mut b = vec![0u64; 100_000];
    loop {
        let mut need = 0;
        let r = unsafe { NtQuerySystemInformation(SYSTEM_INFORMATION_CLASS(5), b.as_mut_ptr() as *mut _, (b.len() * 8) as u32, &mut need) };
        if r == STATUS_INFO_LENGTH_MISMATCH && b.len() < 4_000_000 {
            b = vec![0; b.len().max(need as usize / 8) + 20_000];
            continue;
        }
        if r.is_err() {
            return vec![];
        }
        break;
    }
    let (mut v, mut at) = (vec![], 0);
    let end = b.len() * 8;
    while at + size_of::<Raw>() <= end {
        let p = unsafe { &*((b.as_ptr() as *const u8).add(at) as *const Raw) };
        if p.pid != 0 && !p.name.Buffer.is_null() {
            let name = unsafe { String::from_utf16_lossy(std::slice::from_raw_parts(p.name.Buffer.0, p.name.Length as usize / 2)) };
            v.push(Proc { pid: p.pid as u32, born: p.born, name, memory: p.private.max(0) as u64, time: (p.user + p.kernel).max(0) as u64, threads: p.threads });
        }
        if p.next == 0 {
            break;
        }
        at += p.next as usize;
    }
    v
}

/// All processes of one program.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct Group {
    pub key: String, // the file name in lower case
    pub file: String,
    pub pids: Vec<u32>,
    pub memory: u64,
    pub cpu: f32, // percent of the whole processor
    pub time: u64,
    pub threads: u32,
}

/// How busy the whole processor was, in percent.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Load {
    pub system: f32,
    pub user: f32,
}

/// Compares two looks, to know how busy each program was in between.
#[derive(Default)]
pub struct Sampler {
    pub load: Load,
    whole: [u64; 5],
    last: HashMap<(u32, i64), u64>,
    at: Option<Instant>,
}

impl Sampler {
    pub fn look(&mut self) -> Vec<Group> {
        let now = read();
        let passed = self.at.replace(Instant::now()).map_or(0.0, |t| t.elapsed().as_secs_f64());
        let cores = unsafe { GetActiveProcessorCount(u16::MAX) }.max(1);
        let g = group(&now, &self.last, passed * cores as f64);
        self.load = self.whole();
        self.last = now.iter().map(|p| ((p.pid, p.born), p.time)).collect();
        g
    }
}

impl Sampler {
    fn whole(&mut self) -> Load {
        let f = |t: FILETIME| ((t.dwHighDateTime as u64) << 32) | t.dwLowDateTime as u64;
        let (mut i, mut k, mut u) = Default::default();
        if unsafe { GetSystemTimes(Some(&mut i), Some(&mut k), Some(&mut u)) }.is_err() {
            return Default::default();
        }
        let (still, every) = crate::sys::cycles().unwrap_or_default();
        let (now, was) = ([f(i), f(k), f(u), still, every], self.whole);
        self.whole = now;
        let [idle, kernel, user, still, every] = [0, 1, 2, 3, 4].map(|n| now[n].saturating_sub(was[n]) as f32);
        if was[0] == 0 {
            return Default::default();
        }
        // How much it is comes from the cycles, as in the menu bar. The times are too rough for that, but tell whose it is. The
        // kernel's time already includes the idle time.
        let (system, all) = ((kernel - idle).max(0.0), 100.0 * (1.0 - still / every.max(1.0)).clamp(0.0, 1.0));
        let part = if system + user > 0.0 { system / (system + user) } else { 0.5 };
        Load { system: all * part, user: all * (1.0 - part) }
    }
}

/// `room` is the processor time that there was since the last look, in seconds.
fn group(now: &[Proc], last: &HashMap<(u32, i64), u64>, room: f64) -> Vec<Group> {
    let mut v: Vec<Group> = vec![];
    let mut at = HashMap::new();
    for p in now {
        let key = p.name.to_lowercase();
        let i = *at.entry(key.clone()).or_insert_with(|| {
            v.push(Group { key, file: p.name.clone(), ..Default::default() });
            v.len() - 1
        });
        let g = &mut v[i];
        g.pids.push(p.pid);
        g.memory += p.memory;
        g.time += p.time;
        g.threads += p.threads;
        if let (Some(was), true) = (last.get(&(p.pid, p.born)), room > 0.0) {
            g.cpu += (p.time.saturating_sub(*was) as f64 / 1e7 / room * 100.0) as f32;
        }
    }
    v
}

/// What a program calls itself, and where it is.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct About {
    pub name: String,
    pub path: String, // empty when Windows does not tell
}

pub struct Open(pub HANDLE);
impl Open {
    pub fn new(pid: u32, rights: PROCESS_ACCESS_RIGHTS) -> Result<Self> {
        unsafe { OpenProcess(rights | PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.map(Self)
    }
    fn path(&self) -> Option<String> {
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        unsafe { QueryFullProcessImageNameW(self.0, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n) }.ok()?;
        Some(String::from_utf16_lossy(&b[..n as usize]))
    }
    /// Windows stops with a blue screen when one of these ends.
    fn critical(&self) -> bool {
        let mut c = BOOL(0);
        unsafe { IsProcessCritical(self.0, &mut c) }.is_err() || c.as_bool()
    }
}
impl Drop for Open {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

/// Slow the first time (it reads the file), so call it from a thread of its own.
pub fn about(file: &str, pids: &[u32]) -> About {
    let path = pids.iter().find_map(|p| Open::new(*p, Default::default()).ok()?.path()).unwrap_or_default();
    let stem = file.strip_suffix(".exe").or(file.strip_suffix(".EXE")).unwrap_or(file);
    let name = match file.to_lowercase().as_str() {
        "svchost.exe" => "Windows Services".into(), // its own name is longer and says less
        _ => description(&path).filter(|d| !d.is_empty()).unwrap_or_else(|| stem.into()),
    };
    About { name, path }
}

/// The description in the file of a program, such as "Firefox".
pub fn description(path: &str) -> Option<String> {
    if path.is_empty() {
        return None;
    }
    unsafe {
        let w = wide(path);
        let n = GetFileVersionInfoSizeW(PCWSTR(w.as_ptr()), None);
        if n == 0 {
            return None;
        }
        let mut b = vec![0u8; n as usize];
        GetFileVersionInfoW(PCWSTR(w.as_ptr()), None, n, b.as_mut_ptr() as *mut _).ok()?;
        let get = |what: &str| {
            let (mut p, mut n) = (std::ptr::null_mut(), 0);
            (VerQueryValueW(b.as_ptr() as *const _, PCWSTR(wide(what).as_ptr()), &mut p, &mut n).as_bool() && !p.is_null() && n > 0).then_some((p, n))
        };
        // The languages that the file has, then the usual one.
        let mut langs = vec![];
        if let Some((p, n)) = get("\\VarFileInfo\\Translation") {
            langs.extend(std::slice::from_raw_parts(p as *const [u16; 2], n as usize / 4).iter().map(|l| format!("{:04x}{:04x}", l[0], l[1])));
        }
        langs.push("040904b0".into());
        langs.iter().find_map(|l| {
            let (p, n) = get(&format!("\\StringFileInfo\\{l}\\FileDescription"))?;
            let t = String::from_utf16_lossy(std::slice::from_raw_parts(p as *const u16, n as usize));
            let t = t.split('\0').next().unwrap_or_default().trim().to_string();
            (!t.is_empty()).then_some(t)
        })
    }
}

/// Windows itself, and this desktop.
pub const ALWAYS: [&str; 13] = ["explorer.exe", "svchost.exe", "csrss.exe", "wininit.exe", "winlogon.exe", "services.exe", "lsass.exe", "smss.exe", "dwm.exe", "fontdrvhost.exe", "logonui.exe", "sihost.exe", "lumra.exe"];

/// Whether Windows cannot do without it, or it is this desktop itself. These cannot be stopped here.
pub fn needed(g: &Group) -> bool {
    !g.key.ends_with(".exe") || ALWAYS.contains(&g.key.as_str()) || g.pids.iter().any(|p| Open::new(*p, Default::default()).is_ok_and(|o| o.critical()))
}

/// The windows of a program that can be asked to close.
pub fn windows(g: &Group) -> Vec<HWND> {
    let pids: HashSet<u32> = g.pids.iter().copied().collect();
    apps::windows().into_iter().filter(|h| { let mut p = 0; unsafe { GetWindowThreadProcessId(*h, Some(&mut p)) }; pids.contains(&p) }).collect()
}

/// Asks a program to close, as its own close button does. It can still ask to save something.
pub fn quit(g: &Group) {
    for h in windows(g) {
        let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

/// Ends every process of a program at once. Returns how many ended and how many Windows did not let us end.
pub fn force(g: &Group) -> (u32, u32) {
    let (mut ended, mut kept) = (0, 0);
    // The list on the screen can be two seconds old, so only what runs right now under this name.
    for p in read().iter().filter(|p| p.name.to_lowercase() == g.key) {
        let done = Open::new(p.pid, PROCESS_TERMINATE).is_ok_and(|o| {
            let same = o.path().is_some_and(|f| f.to_lowercase().rsplit('\\').next() == Some(&g.key));
            same && !o.critical() && unsafe { TerminateProcess(o.0, 1) }.is_ok()
        });
        if done { ended += 1 } else { kept += 1 }
    }
    (ended, kept)
}

pub fn session(pid: u32) -> Option<u32> {
    let mut s = 0;
    unsafe { ProcessIdToSessionId(pid, &mut s) }.ok().map(|_| s)
}

/// The path of the program a window belongs to, in small letters.
pub fn path_of(h: HWND) -> Option<String> {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    Some(Open::new(pid, Default::default()).ok()?.path()?.to_lowercase())
}

/// The paths of the running programs that have one of these file names. Both are in small letters. Only those of the person who
/// sits here count, when several are signed in.
pub fn paths(files: &HashSet<&str>) -> Vec<String> {
    let me = session(std::process::id());
    let mine = read().into_iter().filter(|p| files.contains(p.name.to_lowercase().as_str()) && session(p.pid) == me);
    let mut v: Vec<String> = mine.filter_map(|p| Some(Open::new(p.pid, Default::default()).ok()?.path()?.to_lowercase())).collect();
    v.sort();
    v.dedup();
    v
}

/// Whether a program is the one that is meant: its path, or "folder\\*\\file.exe" for one in any folder inside that one.
pub fn fits(want: &str, path: &str) -> bool {
    match want.split_once('*') {
        Some((dir, file)) => path.len() >= want.len() && path.starts_with(dir) && path.ends_with(file),
        None => want == path,
    }
}

/// Ends the programs with these paths: they are asked in the way Windows asks when one signs out, and those that are still there
/// after two seconds are ended. It waits for them, so call it from a thread of its own.
pub fn end(paths: &HashSet<String>) {
    let me = session(std::process::id());
    let mut all: Vec<(u32, Open)> = vec![];
    for p in read() {
        if !paths.iter().any(|f| f.ends_with(&format!("\\{}", p.name.to_lowercase()))) || session(p.pid) != me {
            continue;
        }
        let Ok(o) = Open::new(p.pid, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE) else { continue };
        if o.path().is_some_and(|f| paths.iter().any(|p| fits(p, &f.to_lowercase()))) && !o.critical() {
            all.push((p.pid, o));
        }
    }
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
        true.into()
    }
    let mut wins: Vec<HWND> = vec![];
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut wins as *mut _ as isize)) };
    wins.retain(|h| {
        let mut p = 0;
        unsafe { GetWindowThreadProcessId(*h, Some(&mut p)) };
        all.iter().any(|a| a.0 == p)
    });
    const CLOSE: LPARAM = LPARAM(1); // ENDSESSION_CLOSEAPP: only this program ends, not the whole session
    let until = Instant::now() + std::time::Duration::from_secs(2);
    for h in wins {
        let mut yes = 0;
        if Instant::now() < until && unsafe { SendMessageTimeoutW(h, WM_QUERYENDSESSION, WPARAM(0), CLOSE, SMTO_ABORTIFHUNG, 400, Some(&mut yes)) }.0 != 0 && yes != 0 {
            unsafe { SendMessageTimeoutW(h, WM_ENDSESSION, WPARAM(1), CLOSE, SMTO_ABORTIFHUNG, 400, None) };
        }
    }
    for (_, o) in &all {
        let left = until.saturating_duration_since(Instant::now()).as_millis() as u32;
        if unsafe { WaitForSingleObject(o.0, left) } != WAIT_OBJECT_0 {
            let _ = unsafe { TerminateProcess(o.0, 1) };
        }
    }
}

/// The memory of the whole PC, in bytes.
#[derive(Clone, Copy, Default, Debug, PartialEq)]
pub struct Ram {
    pub all: u64,
    pub free: u64,
    pub cached: u64,
    pub promised: u64, // what programs have asked for, in memory and on the disk together
    pub processes: u32,
    pub threads: u32,
}

pub fn memory() -> Ram {
    let mut p = PERFORMANCE_INFORMATION { cb: size_of::<PERFORMANCE_INFORMATION>() as u32, ..Default::default() };
    if !unsafe { K32GetPerformanceInfo(&mut p, p.cb) }.as_bool() {
        return Default::default();
    }
    let b = |pages: usize| (pages * p.PageSize) as u64;
    Ram { all: b(p.PhysicalTotal), free: b(p.PhysicalAvailable), cached: b(p.SystemCache), promised: b(p.CommitTotal), processes: p.ProcessCount, threads: p.ThreadCount }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn windows_layout_is_as_expected() {
        assert_eq!((std::mem::offset_of!(Raw, private), std::mem::offset_of!(Raw, born), std::mem::offset_of!(Raw, name), std::mem::offset_of!(Raw, pid)), (8, 32, 56, 80));
        let v = read();
        let me = v.iter().find(|p| p.pid == std::process::id()).expect("this test is in the list");
        assert!(me.name.ends_with(".exe") && me.threads > 0 && me.memory > 100_000 && me.memory < 1 << 32, "{me:?}");
        assert!(v.iter().any(|p| p.pid == 4 && p.name == "System"));
        let m = memory();
        assert!(m.all > m.free && m.processes as usize > 20 && (m.processes as i64 - v.len() as i64).abs() < 20);
    }

    #[test]
    fn the_same_program_is_one_line() {
        let p = |pid, born, name: &str, memory, time| Proc { pid, born, name: name.into(), memory, time, threads: 2 };
        let now = [p(1, 1, "a.exe", 10, 30_000_000), p(2, 5, "A.EXE", 5, 10_000_000), p(3, 1, "b.exe", 1, 0), p(9, 9, "a.exe", 1, 99_000_000)];
        // 9 is a new process with the number of an old one: its time does not count yet.
        let last = HashMap::from([((1, 1), 10_000_000), ((2, 5), 10_000_000), ((9, 1), 0)]);
        let g = group(&now, &last, 20.0);
        assert_eq!(g.len(), 2);
        assert_eq!((g[0].pids.as_slice(), g[0].memory, g[0].threads), (&[1, 2, 9][..], 16, 6));
        assert!((g[0].cpu - 10.0).abs() < 0.001, "two seconds of twenty are 10%: {}", g[0].cpu);
        assert!(group(&now, &HashMap::new(), 0.0).iter().all(|g| g.cpu == 0.0));
    }

    #[test]
    fn windows_itself_cannot_be_stopped() {
        let v = Sampler::default().look();
        for k in ["system", "csrss.exe", "svchost.exe", "winlogon.exe"] {
            assert!(needed(v.iter().find(|g| g.key == k).unwrap()), "{k}");
        }
    }

    /// Only ends a program that this test has started itself.
    #[test]
    fn force_quit_ends_all_of_one_program() {
        let dir = std::env::temp_dir().join(format!("lumra-force-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let exe = dir.join(format!("lumra-dummy-{}.exe", std::process::id()));
        std::fs::copy(std::env::var("SystemRoot").unwrap() + "\\System32\\ping.exe", &exe).unwrap();
        let mut two: Vec<_> = (0..2).map(|_| std::process::Command::new(&exe).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap()).collect();
        let key = exe.file_name().unwrap().to_string_lossy().to_lowercase();
        let g = Sampler::default().look().into_iter().find(|g| g.key == key).unwrap();
        assert_eq!(g.pids.len(), 2);
        let a = about(&g.file, &g.pids);
        assert!(a.path.to_lowercase().ends_with(&key) && !a.name.is_empty(), "{a:?}");
        assert!(!needed(&g) && windows(&g).is_empty());
        assert_eq!(force(&g), (2, 0));
        assert!(two.iter_mut().all(|c| c.wait().unwrap().code() == Some(1)));
        // The way of the dock, by the whole path.
        let path = exe.to_string_lossy().to_lowercase();
        let mut one = std::process::Command::new(&exe).args(["-n", "60", "127.0.0.1"]).stdout(std::process::Stdio::null()).spawn().unwrap();
        let t = Instant::now();
        while paths(&HashSet::from([key.as_str()])).is_empty() && t.elapsed().as_secs() < 3 {}
        assert_eq!(paths(&HashSet::from([key.as_str()])), [path.clone()]);
        end(&HashSet::from([format!("c:\\elsewhere\\{key}")]));
        assert!(one.try_wait().unwrap().is_none(), "another program with the same name is left alone");
        end(&HashSet::from([path]));
        assert!(one.wait().unwrap().code().is_some() && paths(&HashSet::from([key.as_str()])).is_empty());
        std::fs::remove_dir_all(dir).unwrap();
    }
}
