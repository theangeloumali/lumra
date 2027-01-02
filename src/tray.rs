//! The icons that other programs put into the notification area of the Windows taskbar, for our menu bar.
//!
//! A program that wants an icon looks for the first window of class `Shell_TrayWnd` and sends it a message. While this part
//! is on, a window of ours with that class, never shown, lies in front of Explorer's. It reads what comes, passes all of it
//! on to Explorer and gives back what Explorer answers. So Explorer always knows every icon, too. When our window goes
//! away, also after a crash, because Windows removes the windows of a program that ended, programs find Explorer's again,
//! and nothing is missing there. Nothing is written anywhere and nothing has to be put back.
//!
//! The messages are not documented. Their form was measured on Windows 11 (build 26300) with real calls on a desktop of
//! our own that is never shown, see the tests. Other sources, only read, nothing copied: Microsoft's pages about
//! Shell_NotifyIcon, Geoff Chappell's pages about shell32, and the projects ManagedShell and ReactOS.
use crate::{apps::Pixels, icons, win::*};
use std::{
    cell::{Cell, RefCell},
    collections::hash_map::RandomState,
    hash::{BuildHasher, Hasher},
    rc::Rc,
    sync::{
        Arc, Mutex, MutexGuard, OnceLock,
        atomic::{AtomicBool, AtomicIsize, AtomicU32, Ordering::Relaxed},
        mpsc::{Receiver, Sender, channel},
    },
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        Security::{GetTokenInformation, TOKEN_ELEVATION, TOKEN_QUERY, TokenElevation},
        System::{DataExchange::COPYDATASTRUCT, SystemInformation::GetWindowsDirectoryW, Threading::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

const CLASS: PCWSTR = w!("Shell_TrayWnd");
const MARK: PCWSTR = w!("lumra"); // on our window, so that the rest of Lumra never takes it for the taskbar
const LOOK: u32 = WM_APP + 1; // to our thread: look again which windows there are
const STOP: u32 = WM_APP + 2;

const SIGN: u32 = 0x3475_3423; // begins every message about an icon
const MOST: usize = 64; // icons
const EACH: usize = 16; // icons of one program
const WAIT: u32 = 5000; // for an answer of Explorer, in milliseconds. One that hangs is not waited for
const DEEP: u32 = 8; // messages within messages

// ---- What a program sends ----

/// What to do with an icon, read from a message. It has the same form for 32 and 64 bit programs: a mark, the kind of
/// request, and Windows' NOTIFYICONDATAW with numbers of 32 bits, also for handles. After it comes the path of the program.
#[derive(Clone, Default, PartialEq, Debug)]
struct Note {
    what: u32,
    window: u32,
    id: u32,
    flags: u32,
    callback: u32,
    icon: u32,
    tip: String,
    state: u32,
    mask: u32,
    version: u32,
    guid: Option<u128>,
    path: String,
}

fn words(b: &[u8]) -> String {
    let t: Vec<u16> = b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).take_while(|c| *c != 0).collect();
    String::from_utf16_lossy(&t).chars().map(|c| if c.is_control() && c != '\n' { ' ' } else { c }).collect::<String>().trim().into()
}

impl Note {
    /// Any program can send anything, so nothing is taken for granted.
    fn read(b: &[u8]) -> Option<Self> {
        let number = |b: &[u8], i: usize| b.get(i..i + 4).map(|v| u32::from_le_bytes([v[0], v[1], v[2], v[3]]));
        let size = number(b, 8)? as usize;
        if number(b, 0)? != SIGN || size < 152 {
            return None; // 152 is the oldest and shortest form
        }
        let d = b.get(8..)?.get(..size)?;
        let n = |i| number(d, i).unwrap_or(0); // what an old form does not have
        let flags = n(12);
        let guid = d.get(936..952).filter(|_| flags & NIF_GUID.0 != 0).map(|g| {
            let half = |i: usize| u16::from_le_bytes([g[i], g[i + 1]]);
            GUID::from_values(n(936), half(4), half(6), [g[8], g[9], g[10], g[11], g[12], g[13], g[14], g[15]]).to_u128()
        });
        Some(Self {
            what: number(b, 4)?,
            window: n(4),
            id: n(8),
            flags,
            callback: n(16),
            icon: n(20),
            tip: words(&d[24..size.min(280)]),
            state: n(280),
            mask: n(284),
            version: n(800),
            guid,
            path: if size == 956 { words(&b[8 + size..]) } else { String::new() },
        })
    }
    fn has(&self, f: NOTIFY_ICON_DATA_FLAGS) -> bool {
        self.flags & f.0 != 0
    }
}

// ---- The list ----

#[derive(Clone)]
pub struct Icon {
    pub n: u32, // our own number for it
    pub name: String, // file name of its program, in small letters
    pub tip: String,
    pub picture: Option<Arc<Pixels>>,
    pub plain: bool, // only black or only white, so it takes the colour of our text
    pub version: u32,
    shows_tip: bool, // our tooltip also with version 4
    window: u32,
    pid: u32,
    id: u32,
    guid: Option<u128>,
    callback: u32,
    hidden: bool,
    sure: bool, // Explorer knows it, too
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Change {
    Nothing,
    Text,
    Look,
}

#[derive(Default)]
struct List {
    icons: Vec<Icon>,
    count: u32,
    rev: u32, // another number after every change that can be seen
}

/// Network, sound and battery of Windows itself. Our bar has its own.
fn windows_own(guid: Option<u128>) -> bool {
    const REST: u128 = 0x23e3_4229_82c1_e41c_b67d_5b9c;
    guid.is_some_and(|g| g & (u128::MAX >> 32) == REST && matches!((g >> 96) as u32, 0x7820_ae73..=0x7820_ae75))
}

impl Icon {
    pub fn window(&self) -> HWND {
        handle(self.window)
    }
    /// Its program draws something of its own when the mouse rests on it.
    pub fn own_popup(&self) -> bool {
        self.version >= 4 && !self.shows_tip
    }
    pub fn owns(&self, h: HWND) -> bool {
        process(h) == self.pid
    }
}

/// An icon for pictures of the bar.
#[cfg(test)]
pub fn sample(n: u32, name: &str, tip: &str, p: Pixels) -> Icon {
    let plain = plain(&p);
    Icon { n, name: name.into(), tip: tip.into(), picture: Some(Arc::new(p)), plain, version: 0, shows_tip: false, window: 0, pid: 0, id: 0, guid: None, callback: 0, hidden: false, sure: true }
}

/// Windows and icons have numbers of 32 bits, which are extended with their sign.
fn handle(n: u32) -> HWND {
    HWND(n as i32 as isize as *mut _)
}

impl List {
    fn find(&self, n: &Note) -> Option<usize> {
        if n.guid.is_some() {
            return self.icons.iter().position(|i| i.guid == n.guid);
        }
        let same = |i: &Icon| i.window == n.window && i.id == n.id;
        // Some programs try once more without the GUID when Explorer refused the first time.
        let refused = |i: &Icon| same(i) && (n.what != NIM_ADD.0 || !i.sure);
        self.icons.iter().position(|i| same(i) && i.guid.is_none()).or_else(|| self.icons.iter().position(refused))
    }

    /// Follows a message. `answer` is what Explorer said, if it did, `owner` the process and the program behind the window.
    fn follow(&mut self, n: &Note, answer: Option<bool>, owner: Option<(u32, String)>, picture: Option<Pixels>) -> Change {
        let at = self.find(n);
        let what = match (NOTIFY_ICON_MESSAGE(n.what), at) {
            (NIM_DELETE, Some(i)) => {
                self.icons.remove(i);
                Change::Look
            }
            (NIM_SETVERSION, Some(i)) if answer != Some(false) && matches!(n.version, 0 | 3 | 4) => {
                self.icons[i].version = n.version;
                self.icons[i].sure |= answer.is_some();
                Change::Nothing
            }
            // Explorer did not want it, and now does not know it either: it belongs to another path, for example.
            (NIM_MODIFY, Some(i)) if answer == Some(false) && !self.icons[i].sure => {
                self.icons.remove(i);
                Change::Look
            }
            (NIM_MODIFY, None) if answer != Some(true) => Change::Nothing,
            (NIM_MODIFY, Some(_)) if answer == Some(false) => Change::Nothing,
            // One that is changed but not in the list was added while our window was not in front.
            (NIM_ADD | NIM_MODIFY, _) => self.put(at, n, answer, owner, picture),
            _ => Change::Nothing,
        };
        self.rev = self.rev.wrapping_add((what == Change::Look) as u32);
        what
    }

    fn put(&mut self, at: Option<usize>, n: &Note, answer: Option<bool>, owner: Option<(u32, String)>, picture: Option<Pixels>) -> Change {
        let Some((pid, name)) = owner else { return Change::Nothing };
        let i = match at {
            Some(i) => i,
            None if self.icons.len() >= MOST || self.icons.iter().filter(|i| i.pid == pid).count() >= EACH => return Change::Nothing,
            None => {
                self.count = self.count.wrapping_add(1);
                self.icons.push(Icon {
                    n: self.count,
                    name,
                    tip: String::new(),
                    picture: None,
                    plain: false,
                    version: 0,
                    shows_tip: false,
                    window: n.window,
                    pid,
                    id: n.id,
                    guid: n.guid,
                    callback: 0,
                    hidden: false,
                    sure: false,
                });
                self.icons.len() - 1
            }
        };
        let o = &mut self.icons[i];
        let was = o.clone();
        if n.what == NIM_ADD.0 {
            o.version = 0; // a program has to say it again for every new icon
            o.guid = n.guid;
        }
        (o.window, o.pid, o.id) = (n.window, pid, n.id); // with a GUID all three may be new ones
        o.sure |= answer == Some(true);
        if n.has(NIF_MESSAGE) {
            o.callback = n.callback;
        }
        if n.has(NIF_TIP) {
            o.tip = n.tip.clone();
            o.shows_tip = n.has(NIF_SHOWTIP);
        }
        if n.has(NIF_STATE) && n.mask & NIS_HIDDEN.0 != 0 {
            o.hidden = n.state & NIS_HIDDEN.0 != 0;
        }
        if n.has(NIF_ICON) {
            if n.icon == 0 {
                o.picture = None;
            } else if let Some(p) = picture.filter(|p| o.picture.as_ref().is_none_or(|was| was.data != p.data)) {
                o.plain = plain(&p);
                o.picture = Some(Arc::new(p));
            }
        }
        let same = o.hidden == was.hidden && match (&o.picture, &was.picture) {
            (Some(a), Some(b)) => Arc::ptr_eq(a, b),
            (None, None) => true,
            _ => false,
        };
        let text = o.tip != was.tip;
        self.icons.sort_by(|a, b| (&a.name, a.n).cmp(&(&b.name, b.n))); // the same places after every start
        if !same { Change::Look } else if text { Change::Text } else { Change::Nothing }
    }

    /// Programs can end without a word. Then the window is gone, or its number belongs to another program.
    fn sweep(&mut self, alive: impl Fn(&Icon) -> bool) -> bool {
        let n = self.icons.len();
        self.icons.retain(alive);
        let gone = self.icons.len() != n;
        self.rev = self.rev.wrapping_add(gone as u32);
        gone
    }

    fn clear(&mut self) {
        self.sweep(|_| false);
    }

    fn seen(&self) -> Vec<Icon> {
        self.icons.iter().filter(|i| !i.hidden && i.picture.is_some() && !windows_own(i.guid)).cloned().collect()
    }
}

// ---- Pictures ----

/// Copies the picture of an icon. It belongs to another program, which may remove it as soon as its message is answered.
fn picture(icon: u32, px: i32) -> Option<Pixels> {
    if icon == 0 {
        return None;
    }
    unsafe {
        let mut i = ICONINFO::default();
        GetIconInfo(HICON(handle(icon).0), &mut i).ok()?; // makes copies of both bitmaps, for us
        let p = pixels(i.hbmColor, i.hbmMask);
        let _ = DeleteObject(i.hbmColor.into());
        let _ = DeleteObject(i.hbmMask.into());
        p.map(|p| icons::shrink(p, px))
    }
}

fn pixels(colour: HBITMAP, mask: HBITMAP) -> Option<Pixels> {
    let read = |b: HBITMAP| unsafe {
        let mut o = BITMAP::default();
        let n = GetObjectW(b.into(), size_of::<BITMAP>() as i32, Some(&mut o as *mut _ as *mut _));
        let (w, h) = (o.bmWidth, o.bmHeight);
        if n == 0 || !(1..=512).contains(&w) || !(1..=512).contains(&h) {
            return None;
        }
        let head = BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: w, biHeight: -h, biPlanes: 1, biBitCount: 32, ..Default::default() };
        let (mut i, mut v) = (BITMAPINFO { bmiHeader: head, ..Default::default() }, vec![0u32; (w * h) as usize]);
        let dc = CreateCompatibleDC(None);
        let n = GetDIBits(dc, b, 0, h as u32, Some(v.as_mut_ptr() as *mut _), &mut i, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        (n == h).then_some((w as usize, h as usize, v))
    };
    let cover = read(mask);
    let (w, h, dots) = if colour.is_invalid() {
        // Two colours: the upper half says where it is clear, the lower one where it is white. Both turns the screen
        // around, which we show in black.
        let (w, h, v) = cover?;
        let (clear, white) = v.split_at(w * (h / 2));
        (w, h / 2, clear.iter().zip(white).map(|(c, d)| match (c & 1, d & 1) { (0, 0) | (1, 1) => 0xff00_0000, (0, _) => 0xffff_ffff, _ => 0 }).collect())
    } else {
        let (w, h, mut v) = read(colour)?;
        if v.iter().all(|p| p >> 24 == 0) {
            let clear = cover.filter(|c| (c.0, c.1) == (w, h)).map(|c| c.2);
            for (i, p) in v.iter_mut().enumerate() {
                *p = if clear.as_ref().is_some_and(|c| c[i] & 1 != 0) { 0 } else { *p | 0xff00_0000 };
            }
        }
        (w, h, v)
    };
    // In the middle of a square, with colours multiplied by their opacity.
    let n = w.max(h);
    let mut data = vec![0u8; n * n * 4];
    for (i, p) in dots.iter().enumerate() {
        let (x, y) = (i % w + (n - w) / 2, i / w + (n - h) / 2);
        let [b, g, r, a] = p.to_le_bytes();
        let by = |c: u8| ((c as u32 * a as u32 + 127) / 255) as u8;
        data[(y * n + x) * 4..][..4].copy_from_slice(&[by(b), by(g), by(r), a]);
    }
    Some(Pixels { size: n as u32, data })
}

/// Whether an icon is only black or only white, as programs draw them for a taskbar of one colour.
fn plain(p: &Pixels) -> bool {
    let (mut all, mut black, mut white) = (0, 0, 0);
    for c in p.data.chunks_exact(4).filter(|c| c[3] >= 64) {
        let is = |f: fn(u32) -> bool| c[..3].iter().all(|v| f(*v as u32 * 255 / c[3] as u32)) as usize;
        all += 1;
        black += is(|v| v <= 72);
        white += is(|v| v >= 200);
    }
    all > 0 && black.max(white) * 100 >= all * 96
}

// ---- Clicks ----

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Button {
    Left,
    Right,
    Middle,
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Act {
    Move,
    /// The mouse rests on the icon.
    Rest,
    /// It left again after that.
    Leave,
    Down(Button),
    /// The second time down of a double click.
    Again(Button),
    Up(Button),
}

/// What a program hears, in this order. Version 3 brought messages that say what was meant, version 4 those for resting.
fn events(version: u32, a: Act) -> Vec<u32> {
    let first = |b| match b {
        Button::Left => WM_LBUTTONDOWN,
        Button::Right => WM_RBUTTONDOWN,
        Button::Middle => WM_MBUTTONDOWN,
    };
    match a {
        Act::Move => vec![WM_MOUSEMOVE],
        Act::Rest if version >= 4 => vec![NIN_POPUPOPEN],
        Act::Leave if version >= 4 => vec![NIN_POPUPCLOSE],
        Act::Rest | Act::Leave => vec![],
        Act::Down(b) => vec![first(b)],
        Act::Again(b) => vec![first(b) + 2],
        Act::Up(Button::Left) if version >= 3 => vec![WM_LBUTTONUP, NIN_SELECT],
        Act::Up(Button::Right) if version >= 3 => vec![WM_RBUTTONUP, WM_CONTEXTMENU],
        Act::Up(b) => vec![first(b) + 1],
    }
}

/// The two numbers of the message: up to version 3 the icon and the event, since version 4 a place, and both in one.
fn pack(version: u32, id: u32, event: u32, at: (i32, i32)) -> (WPARAM, LPARAM) {
    if version >= 4 {
        (WPARAM((at.0 as u32 & 0xffff | (at.1 as u32 & 0xffff) << 16) as usize), LPARAM((event & 0xffff | id << 16) as i32 as isize))
    } else {
        (WPARAM(id as usize), LPARAM(event as isize))
    }
}

/// Tells the program of an icon what the mouse did. `at` is where something it opens should grow from.
pub fn click(i: &Icon, a: Act, at: (i32, i32)) {
    if i.callback == 0 || !alive(i) {
        return;
    }
    unsafe {
        if matches!(a, Act::Down(_) | Act::Again(_) | Act::Up(_)) {
            let _ = AllowSetForegroundWindow(i.pid); // or its menu would open behind other windows, and stay open
        }
        for e in events(i.version, a) {
            let (w, l) = pack(i.version, i.id, e, at);
            let _ = SendNotifyMessageW(i.window(), i.callback, w, l); // does not wait for it
        }
    }
}

// ---- The window ----

static LIST: Mutex<List> = Mutex::new(List { icons: vec![], count: 0, rev: 0 });
static THREAD: AtomicU32 = AtomicU32::new(0); // 0 while this part is off
static OURS: AtomicIsize = AtomicIsize::new(0); // our window, 0 while it stands aside
static TOLD: AtomicBool = AtomicBool::new(false); // the bar has been told and did not look yet

fn list() -> MutexGuard<'static, List> {
    LIST.lock().unwrap_or_else(|e| e.into_inner())
}

/// The icons to show, sorted.
pub fn icons() -> Vec<Icon> {
    TOLD.store(false, Relaxed);
    list().seen()
}
pub fn rev() -> u32 {
    list().rev
}
pub fn on() -> bool {
    THREAD.load(Relaxed) != 0
}
/// Programs find our window, not Explorer's.
pub fn in_front() -> bool {
    let h = OURS.load(Relaxed);
    h != 0 && first().is_some_and(|f| f.0 as isize == h)
}

fn first() -> Option<HWND> {
    unsafe { FindWindowW(CLASS, None) }.ok().filter(|h| !h.is_invalid())
}

/// Whether this is a window of this file, also in another process of Lumra.
pub fn is_ours(h: HWND) -> bool {
    !unsafe { GetPropW(h, MARK) }.is_invalid()
}

fn process(h: HWND) -> u32 {
    let mut pid = 0;
    unsafe { GetWindowThreadProcessId(h, Some(&mut pid)) };
    pid
}

fn alive(i: &Icon) -> bool {
    process(i.window()) == i.pid
}

/// The path of a program, in lower case.
pub fn exe(pid: u32) -> Option<String> {
    unsafe {
        let p = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid).ok()?);
        let (mut b, mut n) = ([0u16; 1024], 1024);
        QueryFullProcessImageNameW(*p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n).ok()?;
        Some(String::from_utf16_lossy(&b[..n as usize]).to_lowercase())
    }
}

/// The process behind an icon and the name of its program.
fn owner(n: &Note) -> Option<(u32, String)> {
    let pid = process(handle(n.window));
    let path = exe(pid).unwrap_or_else(|| n.path.to_lowercase());
    let name = path.rsplit('\\').next().filter(|n| !n.is_empty() && !n.contains(['/', '"', '\n'])).unwrap_or("unknown");
    (pid != 0).then(|| (pid, name.into()))
}

fn is_explorer(h: HWND) -> bool {
    let mut b = [0u16; 260];
    let n = unsafe { GetWindowsDirectoryW(Some(&mut b)) } as usize;
    let home = String::from_utf16_lossy(b.get(..n).unwrap_or_default()).to_lowercase();
    exe(process(h)).is_some_and(|e| e == format!("{home}\\explorer.exe"))
}

/// Whether a process has the rights of an administrator.
fn raised(pid: u32) -> bool {
    unsafe {
        let ask = || -> Result<bool> {
            let p = Owned::new(OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid)?);
            let mut t = HANDLE::default();
            OpenProcessToken(*p, TOKEN_QUERY, &mut t)?;
            let (t, mut e, mut n) = (Owned::new(t), TOKEN_ELEVATION::default(), 0);
            GetTokenInformation(*t, TokenElevation, Some(&mut e as *mut _ as *mut _), size_of::<TOKEN_ELEVATION>() as u32, &mut n)?;
            Ok(e.TokenIsElevated != 0)
        };
        ask().unwrap_or(false)
    }
}

/// Explorer's window. `None` also when another program has a window of this class: then two of them would fight for the
/// first place, or pass messages around in a circle.
fn find_real(is_real: fn(HWND) -> bool) -> Option<HWND> {
    let (mut real, mut last) = (None, None);
    while let Ok(h) = unsafe { FindWindowExW(None, last, CLASS, None) } {
        if h.is_invalid() {
            break;
        }
        last = Some(h);
        if is_ours(h) {
            continue;
        }
        if real.is_some() || !is_real(h) {
            return None;
        }
        real = Some(h);
    }
    real
}

/// A number that only we know. It marks our own questions about the dock and the bar, see `Lent`.
pub fn mark() -> isize {
    static N: OnceLock<isize> = OnceLock::new();
    if OURS.load(Relaxed) == 0 { 0 } else { *N.get_or_init(|| RandomState::new().build_hasher().finish() as isize | 1) }
}

/// Answers about docks and bars come back through shared memory. Windows' code gives it to the process that has the window
/// it found, so to us, and Explorer could not always open it. This gives it to Explorer, as if its window had been found.
enum Lent {
    /// Another program asked. Explorer gets the same memory, `1` closes it there.
    Same(HANDLE, HANDLE),
    /// We asked ourselves. Then it is plain memory of ours, which has to be copied there and back.
    Copy(HANDLE, HANDLE, u32),
}

const SHARED: usize = 40; // bytes: Windows' APPBARDATA

impl Lent {
    /// Changes the message so that Explorer can read it.
    fn new(b: &mut [u8], explorer: u32) -> Option<Self> {
        let me = std::process::id();
        let (h, pid) = (u64::from_le_bytes(b.get(48..56)?.try_into().ok()?), u32::from_le_bytes(b.get(56..60)?.try_into().ok()?));
        let own = mark() != 0 && b.get(32..40)? == mark().to_le_bytes();
        if own {
            b[32..40].fill(0);
        }
        if h == 0 || pid != me {
            return None;
        }
        let h = HANDLE(h as *mut _);
        unsafe {
            let (new, lent) = if own {
                let p = SHLockShared(h, me);
                if p.is_null() {
                    return None;
                }
                let new = SHAllocShared(Some(p), SHARED as u32, explorer);
                let _ = SHUnlockShared(p);
                if new.is_invalid() {
                    return None;
                }
                (new, Self::Copy(new, h, explorer))
            } else {
                let to = OpenProcess(PROCESS_DUP_HANDLE, false, explorer).ok()?;
                let mut new = HANDLE::default();
                if DuplicateHandle(GetCurrentProcess(), h, to, &mut new, 0, false, DUPLICATE_SAME_ACCESS).is_err() {
                    let _ = CloseHandle(to);
                    return None;
                }
                (new, Self::Same(to, new))
            };
            b[48..56].copy_from_slice(&(new.0 as u64).to_le_bytes());
            b[56..60].copy_from_slice(&explorer.to_le_bytes());
            Some(lent)
        }
    }

    fn back(self) {
        unsafe {
            match self {
                Self::Same(to, h) => {
                    let _ = DuplicateHandle(to, h, HANDLE::default(), std::ptr::null_mut(), 0, false, DUPLICATE_CLOSE_SOURCE);
                    let _ = CloseHandle(to);
                }
                Self::Copy(new, old, explorer) => {
                    let (from, to) = (SHLockShared(new, explorer), SHLockShared(old, std::process::id()));
                    if !from.is_null() && !to.is_null() {
                        std::ptr::copy_nonoverlapping(from as *const u8, to as *mut u8, SHARED);
                    }
                    for p in [from, to] {
                        if !p.is_null() {
                            let _ = SHUnlockShared(p);
                        }
                    }
                    let _ = SHFreeShared(new, explorer);
                }
            }
        }
    }
}

/// Our window. It lives on a thread of its own, so a slow Explorer never stops the desktop, and the desktop never a program.
struct Post {
    ours: Cell<HWND>,
    real: Cell<HWND>,
    explorer: RefCell<Option<Owned<HANDLE>>>, // its process, to notice at once when it ends
    created: u32, // Explorer says that its taskbar is new
    deep: Cell<u32>,
    is_real: fn(HWND) -> bool,
    tell: isize, // the window that shows the icons
    size: (i32, i32),
    px: i32,
}

/// Messages for the taskbar itself, and not those Windows sends to every window. A hidden window without the focus gets no
/// keys and no mouse from Windows.
fn travels(m: u32) -> bool {
    matches!(m, WM_CLOSE | WM_COMMAND | WM_SYSCOMMAND | WM_HOTKEY | WM_CONTEXTMENU | WM_KEYFIRST..=WM_KEYLAST | WM_MOUSEFIRST..=WM_MOUSELAST) || m >= WM_USER
}

impl Post {
    fn told(&self) {
        if !TOLD.swap(true, Relaxed) {
            let _ = unsafe { PostMessageW(Some(HWND(self.tell as *mut _)), crate::TRAY, WPARAM(0), LPARAM(0)) };
        }
    }

    /// Looks for Explorer's window and keeps ours in front of it, or takes ours away.
    fn look(self: &Rc<Self>) {
        let me = std::process::id();
        let real = find_real(self.is_real).filter(|r| raised(process(*r)) || !raised(me)); // or programs could not reach us
        let Some(real) = real else { return self.aside() };
        let mut new = self.real.replace(real) != real;
        if new {
            *self.explorer.borrow_mut() = unsafe { OpenProcess(PROCESS_SYNCHRONIZE, false, process(real)) }.ok().map(|h| unsafe { Owned::new(h) });
        }
        if self.ours.get().is_invalid() {
            let Ok(h) = create_hidden(CLASS, None, self.size.0, self.size.1) else { return };
            let _ = unsafe { SetPropW(h, MARK, Some(HANDLE(1 as *mut _))) };
            let _ = create_hidden(w!("TrayNotifyWnd"), Some(h), self.size.0, self.size.1); // some programs look where it is
            attach(h, self.clone());
            self.ours.set(h);
            OURS.store(h.0 as isize, Relaxed);
            new = true;
        }
        if new {
            list().icons.iter_mut().for_each(|i| i.sure = false);
        }
        let ours = self.ours.get();
        if first() != Some(ours) {
            let _ = unsafe { SetWindowPos(ours, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        }
        if new && first() == Some(ours) {
            self.announce();
        }
    }

    /// Programs find Explorer's window again, which knows all icons.
    fn aside(&self) {
        let h = self.ours.replace(HWND::default());
        self.real.set(HWND::default());
        *self.explorer.borrow_mut() = None;
        OURS.store(0, Relaxed);
        if !h.is_invalid() {
            let _ = unsafe { DestroyWindow(h) };
            list().clear();
            self.told();
        }
    }

    /// Asks all programs for their icons, with the message that Explorer sends when it starts, and when the scale of the
    /// screen changes. Not our own windows: they would think that Explorer started again.
    fn announce(&self) {
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            let (m, real) = unsafe { *(l.0 as *const (u32, HWND)) };
            if h != real && process(h) != std::process::id() {
                let _ = unsafe { SendNotifyMessageW(h, m, WPARAM(0), LPARAM(0)) };
            }
            true.into()
        }
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&(self.created, self.real.get()) as *const _ as isize)) };
    }

    /// Sends a message on and waits for the answer.
    fn pass(&self, m: u32, w: WPARAM, l: LPARAM) -> Option<isize> {
        let (real, deep) = (self.real.get(), self.deep.get());
        if deep >= DEEP {
            return None;
        }
        self.deep.set(deep + 1);
        let mut r = 0;
        let ok = unsafe { SendMessageTimeoutW(real, m, w, l, SMTO_ABORTIFHUNG, WAIT, Some(&mut r)) };
        self.deep.set(deep);
        if ok.0 == 0 && !unsafe { IsWindow(Some(real)) }.as_bool() {
            again(); // Explorer ended
        }
        (ok.0 != 0).then_some(r as isize)
    }

    /// The same in the way it came: posted, sent without waiting, or sent.
    fn relay(&self, m: u32, w: WPARAM, l: LPARAM) -> isize {
        let real = Some(self.real.get());
        unsafe {
            match InSendMessageEx(None) {
                0 => PostMessageW(real, m, w, l).is_ok() as isize,
                k if k & (ISMEX_NOTIFY | ISMEX_CALLBACK) != 0 => SendNotifyMessageW(self.real.get(), m, w, l).is_ok() as isize,
                _ => self.pass(m, w, l).unwrap_or(0),
            }
        }
    }

    /// Requests for the taskbar: 0 is about docks and bars, 1 about icons, 3 asks where an icon is.
    fn data(&self, w: WPARAM, l: LPARAM) -> isize {
        let Some(d) = (unsafe { (l.0 as *const COPYDATASTRUCT).as_ref() }) else { return 0 };
        let bytes = if d.lpData.is_null() { &[][..] } else { unsafe { std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize) } };
        if bytes.len() > 4096 {
            return self.pass(WM_COPYDATA, w, l).unwrap_or(0); // nothing we know is that long
        }
        let mut copy = bytes.to_vec();
        let note = (d.dwData == 1).then(|| Note::read(&copy)).flatten();
        let picture = note.as_ref().filter(|n| n.has(NIF_ICON) && matches!(NOTIFY_ICON_MESSAGE(n.what), NIM_ADD | NIM_MODIFY)).and_then(|n| picture(n.icon, self.px));
        let lent = (d.dwData == 0).then(|| Lent::new(&mut copy, process(self.real.get()))).flatten();
        let send = COPYDATASTRUCT { dwData: d.dwData, cbData: copy.len() as u32, lpData: copy.as_mut_ptr() as *mut _ };
        // Windows' code keeps the sender from hearing anything until it has its answer. When that is Explorer's taskbar
        // itself, it has to be let go first, or both would wait for each other.
        let thread = |h: HWND| unsafe { GetWindowThreadProcessId(h, None) };
        let from = thread(HWND(w.0 as *mut _));
        if from != 0 && from == thread(self.real.get()) {
            let _ = unsafe { ReplyMessage(LRESULT(1)) };
        }
        let answer = self.pass(WM_COPYDATA, w, LPARAM(&send as *const _ as isize));
        if let Some(l) = lent {
            l.back();
        }
        if let Some(n) = note {
            let who = owner(&n);
            let what = list().follow(&n, answer.map(|a| a != 0), who, picture);
            if what != Change::Nothing {
                self.told();
            }
        }
        answer.unwrap_or(0)
    }
}

impl Win for Post {
    fn msg(&self, _: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_COPYDATA => return Some(LRESULT(self.data(w, l))),
            // Some programs show and hide the taskbar. Ours has nothing to show.
            WM_WINDOWPOSCHANGING => unsafe { (*(l.0 as *mut WINDOWPOS)).flags &= !SWP_SHOWWINDOW },
            _ if m == self.created => again(),
            _ if travels(m) => return Some(LRESULT(self.relay(m, w, l))),
            // Sent by programs that changed how the taskbar looks. Windows brings the text along.
            WM_SETTINGCHANGE if l.0 != 0 && unsafe { PCWSTR(l.0 as *const u16).as_wide() == w!("TraySettings").as_wide() } => return Some(LRESULT(self.relay(m, w, l))),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

/// Lets our thread look again, once it has time.
fn again() {
    let _ = unsafe { PostThreadMessageW(THREAD.load(Relaxed), LOOK, WPARAM(0), LPARAM(0)) };
}

/// The thread of our window. Tells its number once it can get messages.
fn serve(ready: Sender<u32>, is_real: fn(HWND) -> bool, tell: isize, size: (i32, i32), px: i32) {
    let mut m = MSG::default();
    let _ = unsafe { PeekMessageW(&mut m, None, 0, 0, PM_NOREMOVE) };
    let _ = ready.send(unsafe { GetCurrentThreadId() });
    let post = Rc::new(Post {
        ours: Default::default(),
        real: Default::default(),
        explorer: Default::default(),
        created: unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) },
        deep: Default::default(),
        is_real,
        tell,
        size,
        px,
    });
    post.look();
    'on: loop {
        let ends: Vec<HANDLE> = post.explorer.borrow().iter().map(|h| **h).collect();
        let woke = unsafe { MsgWaitForMultipleObjectsEx((!ends.is_empty()).then_some(&ends), INFINITE, QS_ALLINPUT, MWMO_INPUTAVAILABLE) };
        if !ends.is_empty() && woke == WAIT_OBJECT_0 {
            // Gone before Explorer starts again: it has to find the desktop as it always does.
            post.aside();
        }
        while unsafe { PeekMessageW(&mut m, None, 0, 0, PM_REMOVE) }.as_bool() {
            match m.message {
                WM_QUIT => drop(unsafe { PostMessageW(Some(post.real.get()), WM_QUIT, m.wParam, m.lParam) }), // some programs end Explorer like this
                LOOK if m.hwnd.is_invalid() => post.look(),
                STOP if m.hwnd.is_invalid() => break 'on,
                _ => drop(unsafe { DispatchMessageW(&m) }),
            }
        }
    }
    post.aside();
}

/// Switches this part on or off. `size` is that of the menu bar, `px` that of an icon. Off means that our window is gone
/// when this returns, so what Lumra asks the taskbar next, as when it quits, reaches Explorer directly.
pub fn switch(on: bool, tell: HWND, size: (i32, i32), px: i32) {
    static ENDS: Mutex<Option<Receiver<u32>>> = Mutex::new(None);
    if on == self::on() {
        return;
    }
    if on {
        let (tell, (tx, rx)) = (tell.0 as isize, channel());
        if std::thread::Builder::new().name("tray".into()).stack_size(256 * 1024).spawn(move || serve(tx, is_explorer, tell, size, px)).is_ok() {
            THREAD.store(rx.recv().unwrap_or(0), Relaxed);
            *ENDS.lock().unwrap_or_else(|e| e.into_inner()) = Some(rx);
        }
    } else {
        let _ = unsafe { PostThreadMessageW(THREAD.swap(0, Relaxed), STOP, WPARAM(0), LPARAM(0)) };
        if let Some(rx) = ENDS.lock().unwrap_or_else(|e| e.into_inner()).take() {
            let _ = rx.recv_timeout(Duration::from_secs(1)); // the other end goes with the thread. It only takes longer when Explorer hangs
        }
    }
}

/// Every now and then: is our window still the first one, and are all programs still there?
pub fn check() {
    if on() {
        if !in_front() {
            again();
        }
        list().sweep(alive);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;
    use windows::Win32::System::StationsAndDesktops::*;

    /// A message as Windows' own code sends it: 1484 bytes on Windows 11, for 32 and 64 bit programs alike. Windows 10 did
    /// not add the path.
    struct Raw(Vec<u8>);

    impl Raw {
        fn new(what: NOTIFY_ICON_MESSAGE, window: u32, id: u32) -> Self {
            let mut r = Self(vec![0; 1484]);
            r.put(0, SIGN).put(4, what.0).put(8, 956).put(12, window).put(16, id);
            r
        }
        fn put(&mut self, i: usize, n: u32) -> &mut Self {
            self.0[i..i + 4].copy_from_slice(&n.to_le_bytes());
            self
        }
        fn text(&mut self, i: usize, t: &str) -> &mut Self {
            for (k, c) in t.encode_utf16().enumerate() {
                self.0[i + 2 * k..][..2].copy_from_slice(&c.to_le_bytes());
            }
            self
        }
        fn also(&mut self, f: NOTIFY_ICON_DATA_FLAGS) -> &mut Self {
            let now = u32::from_le_bytes(self.0[20..24].try_into().unwrap());
            self.put(20, now | f.0)
        }
        fn tip(&mut self, t: &str) -> &mut Self {
            self.also(NIF_TIP).text(32, t)
        }
        fn icon(&mut self, h: u32) -> &mut Self {
            self.also(NIF_ICON).put(28, h)
        }
        fn hidden(&mut self, on: bool) -> &mut Self {
            self.also(NIF_STATE).put(288, on as u32).put(292, 1)
        }
        fn guid(&mut self, first: u32) -> &mut Self {
            self.also(NIF_GUID).put(944, first).put(948, 0x4229_23e3).put(952, 0x1ce4_c182).put(956, 0x9c5b_7db6)
        }
        fn note(&self) -> Note {
            Note::read(&self.0).unwrap()
        }
    }

    fn dot(c: [u8; 4]) -> Option<Pixels> {
        Some(Pixels { size: 2, data: c.repeat(4) })
    }
    const RED: [u8; 4] = [0, 0, 255, 255];

    /// Adds an icon with a picture for the program `name`, and Explorer agrees.
    fn add(l: &mut List, window: u32, id: u32, name: &str) -> Change {
        l.follow(&Raw::new(NIM_ADD, window, id).icon(9).tip(name).note(), Some(true), Some((window, name.into())), dot(RED))
    }
    fn names(l: &List) -> Vec<String> {
        l.seen().into_iter().map(|i| i.name).collect()
    }

    #[test]
    fn reads_what_32_and_64_bit_programs_send() {
        let mut r = Raw::new(NIM_ADD, 0x0040_044a, 0x55);
        r.also(NIF_MESSAGE).put(24, 0x8123).icon(0xffff_8003).tip("Chat\r\n2 new").hidden(true).put(808, 4).guid(0x7820_ae74).text(964, "{D65231B0-B2F1-4857-A4CE-A8E7C6EA7D27}\\Chat\\chat.exe");
        let n = r.note();
        assert_eq!((n.what, n.window, n.id, n.flags, n.callback, n.icon), (0, 0x0040_044a, 0x55, 0x2f, 0x8123, 0xffff_8003));
        assert_eq!((n.tip.as_str(), n.state, n.mask, n.version), ("Chat \n2 new", 1, 1, 4));
        assert_eq!(n.guid, Some(0x7820_ae74_23e3_4229_82c1_e41c_b67d_5b9c));
        assert!(n.path.ends_with("\\chat.exe"));
        assert_eq!(handle(n.icon).0 as isize, -0x7ffd); // a handle of a 64 bit program is extended with its sign
        // Windows 10 sends the same without the path
        let old = Note::read(&r.0[..964]).unwrap();
        assert_eq!(old, Note { path: String::new(), ..n });
        // the shortest form ends after 64 characters of the tooltip
        let mut r = Raw::new(NIM_MODIFY, 7, 8);
        r.tip(&"x".repeat(127)).put(8, 152).put(808, 4);
        let n = Note::read(&r.0[..160]).unwrap();
        assert_eq!((n.tip.len(), n.version, n.guid), (64, 0, None));
    }

    #[test]
    fn broken_messages_do_no_harm() {
        let mut r = Raw::new(NIM_ADD, 7, 8);
        r.tip(&"y".repeat(128)).icon(5).guid(1).text(964, &"z".repeat(260));
        assert_eq!((r.note().tip.len(), r.note().path.len()), (128, 260)); // no end of the text anywhere
        for n in 0..r.0.len() {
            assert_eq!(Note::read(&r.0[..n]).is_some(), n >= 964, "{n}"); // shorter than it says it is
        }
        for size in [0, 1, 151, 1477, 5000, 0x7fff_ffff, 0xffff_fff8, u32::MAX] {
            assert!(Note::read(&r.put(8, size).0).is_none(), "{size}");
        }
        for size in 152..=1476 {
            assert!(Note::read(&r.put(8, size).0).is_some());
        }
        assert!(Note::read(&r.put(8, 956).put(0, 0x1234_5678).0).is_none());
        let wild: Vec<u8> = (0..1484u32).map(|i| (i.wrapping_mul(2654435761) >> 13) as u8).collect();
        assert!(Note::read(&wild).is_none());
        let mut r = Raw(wild); // the right frame around nonsense
        let n = r.put(0, SIGN).put(8, 956).note();
        let mut l = List::default();
        for what in 0..9 {
            for a in [None, Some(false), Some(true)] {
                l.follow(&Note { what, ..n.clone() }, a, None, None);
                l.follow(&Note { what, ..n.clone() }, a, Some((1, "a".into())), None);
            }
        }
        assert!(l.seen().is_empty());
        assert!(Lent::new(&mut [0; 20], 1).is_none() && Lent::new(&mut [0; 64], 1).is_none());
    }

    #[test]
    fn icons_come_change_and_go() {
        let mut l = List::default();
        assert_eq!(add(&mut l, 1, 1, "chat.exe"), Change::Look);
        let rev = l.rev;
        let m = |r: &mut Raw| r.note();
        // only the text, then the same picture again, then another one
        assert_eq!(l.follow(&m(Raw::new(NIM_MODIFY, 1, 1).tip("2 new")), Some(true), Some((1, "chat.exe".into())), None), Change::Text);
        assert_eq!(l.follow(&m(Raw::new(NIM_MODIFY, 1, 1).icon(9)), Some(true), Some((1, "chat.exe".into())), dot(RED)), Change::Nothing);
        assert_eq!((l.rev, l.seen()[0].tip.as_str()), (rev, "2 new"));
        assert_eq!(l.follow(&m(Raw::new(NIM_MODIFY, 1, 1).icon(9)), Some(true), Some((1, "chat.exe".into())), dot([255; 4])), Change::Look);
        assert!(l.seen()[0].plain && l.rev != rev);
        // a picture that cannot be read leaves the old one
        assert_eq!(l.follow(&m(Raw::new(NIM_MODIFY, 1, 1).icon(9)), Some(true), Some((1, "chat.exe".into())), None), Change::Nothing);
        // hidden, and back
        assert_eq!(l.follow(&m(Raw::new(NIM_MODIFY, 1, 1).hidden(true)), Some(true), Some((1, "chat.exe".into())), None), Change::Look);
        assert!(l.seen().is_empty() && l.icons.len() == 1);
        assert_eq!(l.follow(&m(Raw::new(NIM_MODIFY, 1, 1).also(NIF_STATE)), Some(true), Some((1, "chat.exe".into())), None), Change::Nothing); // the mask says: not this
        assert_eq!(l.follow(&m(Raw::new(NIM_MODIFY, 1, 1).hidden(false)), Some(true), Some((1, "chat.exe".into())), None), Change::Look);
        // versions
        for (v, a, want) in [(4, Some(true), 4), (0, Some(true), 0), (3, Some(true), 3), (9, Some(true), 3), (4, Some(false), 3), (4, None, 4)] {
            l.follow(&m(Raw::new(NIM_SETVERSION, 1, 1).put(808, v)), a, None, None);
            assert_eq!(l.icons[0].version, want);
        }
        // the focus goes back: nothing for us
        assert_eq!(l.follow(&m(&mut Raw::new(NIM_SETFOCUS, 1, 1)), Some(true), None, None), Change::Nothing);
        // the wrong one, then the right one
        assert_eq!(l.follow(&m(&mut Raw::new(NIM_DELETE, 1, 2)), Some(false), None, None), Change::Nothing);
        assert_eq!(l.follow(&m(&mut Raw::new(NIM_DELETE, 1, 1)), Some(true), None, None), Change::Look);
        assert!(l.icons.is_empty());
    }

    #[test]
    fn what_explorer_says_counts() {
        let mut l = List::default();
        let who = || Some((1, "vpn.exe".into()));
        // missed when it was added: it comes in with the next change, and is seen once there is a picture
        l.follow(&Raw::new(NIM_MODIFY, 1, 1).tip("on").note(), Some(true), who(), None);
        assert!(l.icons.len() == 1 && l.seen().is_empty());
        l.follow(&Raw::new(NIM_MODIFY, 1, 1).icon(9).note(), Some(true), who(), dot(RED));
        assert_eq!(names(&l), ["vpn.exe"]);
        // Explorer does not know that one either
        l.follow(&Raw::new(NIM_MODIFY, 1, 7).icon(9).note(), Some(false), who(), dot(RED));
        l.follow(&Raw::new(NIM_MODIFY, 1, 7).icon(9).note(), None, who(), dot(RED));
        assert_eq!(l.icons.len(), 1);
        // "No" to an icon that Explorer has already, as after our own call for all icons: it is there
        l.clear();
        assert!(!l.follow(&Raw::new(NIM_ADD, 1, 1).icon(9).note(), Some(false), who(), dot(RED)).eq(&Change::Nothing));
        l.follow(&Raw::new(NIM_MODIFY, 1, 1).tip("a").note(), Some(true), who(), None);
        l.follow(&Raw::new(NIM_MODIFY, 1, 1).tip("b").note(), Some(false), who(), None); // known, but this one change was refused
        assert_eq!((l.icons.len(), l.icons[0].tip.as_str()), (1, "a"));
        // but when Explorer goes on to refuse it, it never took it
        l.follow(&Raw::new(NIM_ADD, 1, 2).icon(9).note(), Some(false), who(), dot(RED));
        l.follow(&Raw::new(NIM_MODIFY, 1, 2).icon(9).note(), Some(false), who(), dot(RED));
        assert_eq!(l.icons.len(), 1);
        // a window that is no longer there
        l.follow(&Raw::new(NIM_ADD, 5, 1).icon(9).note(), Some(true), None, dot(RED));
        assert_eq!(l.icons.len(), 1);
    }

    #[test]
    fn icons_are_known_by_guid_or_by_window_and_number() {
        let mut l = List::default();
        let who = |p| Some((p, "a.exe".into()));
        l.follow(&Raw::new(NIM_ADD, 1, 0).guid(5).icon(9).note(), Some(true), who(1), dot(RED));
        l.follow(&Raw::new(NIM_ADD, 1, 0).icon(9).note(), Some(true), who(1), dot(RED));
        assert_eq!(l.icons.len(), 2); // the same window and number, once with a GUID
        l.follow(&Raw::new(NIM_ADD, 2, 7).guid(5).icon(9).tip("new").note(), Some(true), who(2), dot(RED)); // started again
        assert_eq!(l.icons.len(), 2);
        let i = l.icons.iter().find(|i| i.guid.is_some()).unwrap();
        assert_eq!((i.window, i.id, i.pid, i.tip.as_str()), (2, 7, 2, "new"));
        l.follow(&Raw::new(NIM_DELETE, 1, 0).note(), Some(true), None, None);
        assert!(l.icons.len() == 1 && l.icons[0].guid.is_some());
        l.follow(&Raw::new(NIM_DELETE, 9, 9).guid(5).note(), Some(true), None, None);
        assert!(l.icons.is_empty());
        // refused with a GUID, so the program tries without
        l.follow(&Raw::new(NIM_ADD, 1, 3).guid(5).icon(9).note(), Some(false), who(1), dot(RED));
        l.follow(&Raw::new(NIM_ADD, 1, 3).icon(9).note(), Some(true), who(1), dot(RED));
        assert!(l.icons.len() == 1 && l.icons[0].guid.is_none() && l.icons[0].sure);
        l.clear();
        // Windows' network, sound and battery are in our bar already, its other icons are not
        for (first, shown) in [(0x7820_ae72, 1), (0x7820_ae73, 1), (0x7820_ae74, 1), (0x7820_ae75, 1), (0x7820_ae76, 2)] {
            l.follow(&Raw::new(NIM_ADD, 1, first).guid(first).icon(9).note(), Some(true), who(1), dot(RED));
            assert_eq!(l.seen().len(), shown);
        }
    }

    #[test]
    fn sorted_limited_and_swept() {
        let mut l = List::default();
        for (w, n) in [(3, "steam.exe"), (1, "chat.exe"), (2, "vpn.exe"), (1, "chat.exe")] {
            let id = l.count;
            add(&mut l, w, id, n);
        }
        assert_eq!(names(&l), ["chat.exe", "chat.exe", "steam.exe", "vpn.exe"]);
        assert!(l.seen()[0].n < l.seen()[1].n);
        let rev = l.rev;
        assert!(!l.sweep(|_| true) && l.rev == rev);
        assert!(l.sweep(|i| i.pid != 3) && l.rev != rev);
        assert_eq!(names(&l), ["chat.exe", "chat.exe", "vpn.exe"]);
        l.clear();
        for id in 0..100 {
            add(&mut l, 1, id, "mad.exe");
        }
        assert_eq!(l.icons.len(), EACH);
        for w in 2..200 {
            add(&mut l, w, 1, "a.exe");
        }
        assert_eq!(l.icons.len(), MOST);
        assert_eq!(l.follow(&Raw::new(NIM_MODIFY, 1, 3).tip("x").note(), Some(true), Some((1, "mad.exe".into())), None), Change::Text); // still followed
    }

    #[test]
    fn clicks_in_the_way_each_version_wants() {
        use {Act::*, Button::*};
        let all = |v| [Move, Rest, Down(Left), Up(Left), Again(Left), Up(Left), Down(Right), Up(Right), Again(Right), Down(Middle), Up(Middle), Again(Middle), Leave].map(|a| events(v, a));
        let plain = |x: Vec<u32>| x;
        let old = [plain(vec![0x200]), vec![], vec![0x201], vec![0x202], vec![0x203], vec![0x202], vec![0x204], vec![0x205], vec![0x206], vec![0x207], vec![0x208], vec![0x209], vec![]];
        assert_eq!(all(0), old);
        let mut three = old;
        three[3] = vec![0x202, 0x400]; // chosen
        three[5] = vec![0x202, 0x400];
        three[7] = vec![0x205, 0x7b]; // its menu, please
        assert_eq!(all(3), three);
        let mut four = three;
        four[1] = vec![0x406];
        four[12] = vec![0x407];
        assert_eq!(all(4), four);
        for v in [0, 3] {
            assert_eq!(pack(v, 0x1122_3344, 0x205, (1500, 35)), (WPARAM(0x1122_3344), LPARAM(0x205)));
        }
        assert_eq!(pack(4, 0x55, 0x7b, (1500, 35)), (WPARAM(35 << 16 | 1500), LPARAM(0x0055_007b)));
        assert_eq!(pack(4, 0x8001, 0x400, (-3, 0)), (WPARAM(0xfffd), LPARAM(0x8001_0400u32 as i32 as isize))); // a screen to the left
    }

    /// An icon as programs make them: 32 bits with opacity, 32 bits with a mask, or black and white.
    fn make(n: i32, colour: Option<&[u32]>, mask: &[u8]) -> HICON {
        unsafe {
            let c = colour.map(|c| CreateBitmap(n, n, 1, 32, Some(c.as_ptr() as *const _))).unwrap_or_default();
            let m = CreateBitmap(n, if colour.is_some() { n } else { 2 * n }, 1, 1, Some(mask.as_ptr() as *const _));
            let i = CreateIconIndirect(&ICONINFO { fIcon: true.into(), hbmColor: c, hbmMask: m, ..Default::default() }).unwrap();
            let _ = DeleteObject(c.into());
            let _ = DeleteObject(m.into());
            i
        }
    }

    #[test]
    fn copies_pictures_of_every_kind() {
        let read = |h: HICON, px| {
            let p = picture(h.0 as isize as u32, px).unwrap();
            unsafe { DestroyIcon(h).unwrap() };
            p
        };
        let at = |p: &Pixels, x: usize, y: usize| -> [u8; 4] { p.data[(y * p.size as usize + x) * 4..][..4].try_into().unwrap() };
        let half: Vec<u32> = (0..256).map(|i| if i % 16 < 8 { 0x80ff_0000 } else { 0 }).collect();
        let p = read(make(16, Some(&half), &[0; 32]), 20);
        assert_eq!((p.size, at(&p, 0, 0), at(&p, 12, 0)), (16, [0, 0, 128, 128], [0; 4])); // multiplied by its opacity
        assert!(!plain(&p));
        // no opacity in the picture: the mask says where it is clear
        let left: Vec<u8> = [0xff, 0x00].repeat(16);
        let p = read(make(16, Some(&[0x00ff_ffff; 256]), &left), 20);
        assert_eq!((at(&p, 0, 3), at(&p, 12, 3)), ([0; 4], [255; 4]));
        assert!(plain(&p));
        // black and white: clear, white, black, and turned around
        let m: Vec<u8> = [[0xf0, 0x0f].repeat(16), [0x0f, 0x0f].repeat(16)].concat();
        let p = read(make(16, None, &m), 20);
        assert_eq!([0, 4, 8, 12].map(|x| at(&p, x, 0)), [[0; 4], [255; 4], [0, 0, 0, 255], [0, 0, 0, 255]]);
        assert!(!plain(&p));
        // large ones are made smaller at once
        assert_eq!(read(make(256, Some(&[0xff10_1010; 65536]), &[0; 8192]), 20).size, 32);
        assert!(plain(&read(make(32, Some(&[0xff10_1010; 1024]), &[0; 128]), 20)));
        for h in [0, 1, 0x1234, u32::MAX] {
            assert!(picture(h, 20).is_none(), "{h}"); // not an icon at all
        }
    }

    // ---- The window, on a desktop of its own ----
    //
    // Each desktop has its own windows. On a new one, which is never shown, Windows' own code finds the window of the test
    // and not that of Explorer. Copies of this program play Explorer and another program there.

    fn log() -> PathBuf {
        std::env::var_os("TRAY_LOG").map(PathBuf::from).unwrap_or_else(|| std::env::temp_dir().join(format!("lumra-tray-{}.txt", std::process::id())))
    }
    fn say(t: String) {
        use std::io::Write;
        let mut f = std::fs::OpenOptions::new().create(true).append(true).open(log()).unwrap();
        writeln!(f, "{t}").unwrap();
    }
    /// What was said since the last time.
    fn heard() -> Vec<String> {
        let t = std::fs::read_to_string(log()).unwrap_or_default();
        let _ = std::fs::remove_file(log());
        t.lines().map(Into::into).collect()
    }
    fn hex(b: &[u8]) -> String {
        b.iter().map(|b| format!("{b:02x}")).collect()
    }

    /// Explorer's taskbar: writes down what comes, and answers as Explorer does.
    unsafe extern "system" fn explorer(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
        thread_local!(static KNOWN: RefCell<Vec<(u32, u32)>> = const { RefCell::new(vec![]) });
        unsafe {
            match m {
                WM_COPYDATA => {
                    let d = &*(l.0 as *const COPYDATASTRUCT);
                    let b = std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize);
                    say(format!("data {} {:x} {}", d.dwData, w.0, hex(b)));
                    if d.dwData == 0 && b.len() == 64 {
                        let (h, pid) = (u64::from_le_bytes(b[48..56].try_into().unwrap()), u32::from_le_bytes(b[56..60].try_into().unwrap()));
                        if h != 0 {
                            let p = SHLockShared(HANDLE(h as *mut _), pid) as *mut i32;
                            if p.is_null() {
                                return LRESULT(0);
                            }
                            *p.add(4) += 700; // left
                            let _ = SHUnlockShared(p as *const _);
                        }
                        return LRESULT(1);
                    }
                    let Some(n) = Note::read(b).filter(|_| d.dwData == 1) else { return LRESULT(0x0023_0011) };
                    let k = (n.window, n.id);
                    return LRESULT(KNOWN.with_borrow_mut(|v| {
                        let had = v.contains(&k);
                        match NOTIFY_ICON_MESSAGE(n.what) {
                            NIM_ADD if !had => v.push(k),
                            NIM_ADD => return 0,
                            NIM_DELETE => v.retain(|o| *o != k),
                            _ => {}
                        }
                        (n.what == 0 || had) as isize
                    }));
                }
                WM_CLOSE | WM_COMMAND | WM_SYSCOMMAND => say(format!("message {m:x} {:x} {:x} {}", w.0, l.0, InSendMessageEx(None))),
                _ if m >= WM_USER => say(format!("message {m:x} {:x} {:x} {}", w.0, l.0, InSendMessageEx(None))),
                _ => return DefWindowProcW(h, m, w, l),
            }
            LRESULT(42)
        }
    }

    fn quiet_window() -> HWND {
        unsafe { CreateWindowExW(Default::default(), w!("Static"), None, WS_POPUP, 0, 0, 1, 1, None, None, None, None).unwrap() }
    }
    fn notify(what: NOTIFY_ICON_MESSAGE, n: &NOTIFYICONDATAW) -> bool {
        unsafe { Shell_NotifyIconW(what, n) }.as_bool()
    }
    fn data(h: HWND) -> NOTIFYICONDATAW {
        let mut n = NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: h, uID: 0x55, uFlags: NIF_MESSAGE | NIF_ICON | NIF_TIP, uCallbackMessage: WM_APP + 9, ..Default::default() };
        n.hIcon = make(16, Some(&[0xff00_ff00; 256]), &[0; 32]);
        n.szTip[..2].copy_from_slice(&[0x48, 0x69]);
        n
    }
    fn ask(h: HWND, what: u32) -> (usize, i32) {
        let mut a = APPBARDATA { cbSize: size_of::<APPBARDATA>() as u32, hWnd: h, rc: RECT { left: 5, top: 6, right: 7, bottom: 8 }, lParam: LPARAM(mark()), ..Default::default() };
        (unsafe { SHAppBarMessage(what, &mut a) }, a.rc.left)
    }

    /// Does nothing unless the test below started it.
    #[test]
    fn another_program() {
        match std::env::var("TRAY_ROLE").as_deref() {
            Ok("explorer") => unsafe {
                RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(explorer), lpszClassName: CLASS, ..Default::default() });
                CreateWindowExW(WS_EX_TOPMOST | WS_EX_TOOLWINDOW, CLASS, None, WS_POPUP, 0, 0, 9, 9, None, None, None, None).unwrap();
                SetTimer(None, 0, 30_000, None);
                let mut m = MSG::default();
                while GetMessageW(&mut m, None, 0, 0).as_bool() && m.message != WM_TIMER {
                    DispatchMessageW(&m);
                }
            },
            Ok("program") => {
                // Has an icon since before our window came, hears the call for all icons, and is ended without a word.
                let (h, created) = (quiet_window(), unsafe { RegisterWindowMessageW(w!("TaskbarCreated")) });
                let mut n = data(h);
                say(format!("program first {}", notify(NIM_ADD, &n)));
                unsafe extern "system" fn heard(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
                    unsafe {
                        if m >= WM_APP && w.0 != 0x7777 {
                            PostMessageW(Some(h), m, WPARAM(0x7777), l).unwrap(); // out of the sent message
                            return LRESULT(0);
                        }
                        DefWindowProcW(h, m, w, l)
                    }
                }
                unsafe { SetWindowLongPtrW(h, GWLP_WNDPROC, heard as *const () as isize) };
                let mut m = MSG::default();
                while unsafe { GetMessageW(&mut m, None, 0, 0) }.as_bool() {
                    if m.message == created {
                        say(format!("program again {}", notify(NIM_ADD, &n)));
                        n.Anonymous.uVersion = 4;
                        say(format!("program version {}", notify(NIM_SETVERSION, &n)));
                        say(format!("program asks {:?}", ask(h, ABM_QUERYPOS)));
                        say(format!("program marked {}", is_ours(first().unwrap())));
                        let r = unsafe { Shell_NotifyIconGetRect(&NOTIFYICONIDENTIFIER { cbSize: size_of::<NOTIFYICONIDENTIFIER>() as u32, hWnd: h, uID: 0x55, ..Default::default() }) };
                        say(format!("program place {:?}", r.map(|r| (r.left, r.top))));
                        say("program done".into());
                    } else if m.message == WM_APP + 9 {
                        say(format!("program clicked {:x}", m.lParam.0));
                    }
                    unsafe { DispatchMessageW(&m) };
                }
            }
            _ => {}
        }
    }

    struct Child(HANDLE);
    impl Drop for Child {
        fn drop(&mut self) {
            unsafe {
                let _ = TerminateProcess(self.0, 0);
                WaitForSingleObject(self.0, 5000);
                let _ = CloseHandle(self.0);
            }
        }
    }
    fn child(desk: &str, role: &str) -> Child {
        let mut env: Vec<u16> = std::env::vars().chain([("TRAY_ROLE".into(), role.into()), ("TRAY_LOG".into(), log().display().to_string())]).flat_map(|(k, v)| wide(&format!("{k}={v}"))).collect();
        env.push(0);
        let mut line = wide(&format!("\"{}\" --exact tray::tests::another_program", std::env::current_exe().unwrap().display()));
        let mut desk = wide(desk);
        let (s, mut p) = (STARTUPINFOW { cb: size_of::<STARTUPINFOW>() as u32, lpDesktop: PWSTR(desk.as_mut_ptr()), ..Default::default() }, PROCESS_INFORMATION::default());
        unsafe {
            CreateProcessW(None, Some(PWSTR(line.as_mut_ptr())), None, None, false, CREATE_UNICODE_ENVIRONMENT | CREATE_NO_WINDOW, Some(env.as_ptr() as *const _), None, &s, &mut p).unwrap();
            let _ = CloseHandle(p.hThread);
        }
        Child(p.hProcess)
    }
    fn until(what: &str, f: impl Fn() -> bool) {
        for _ in 0..500 {
            if f() {
                return;
            }
            std::thread::sleep(Duration::from_millis(10));
        }
        panic!("waited in vain: {what}, {:?}", heard());
    }

    /// Only looks: at the window of the desktop, and at ourselves.
    #[test]
    fn explorer_is_known_by_its_program() {
        let shell = unsafe { GetShellWindow() };
        assert!(shell.is_invalid() || is_explorer(shell));
        let h = quiet_window();
        assert!(!is_explorer(h) && !is_ours(h) && !is_explorer(HWND::default()));
        let _ = unsafe { DestroyWindow(h) };
    }

    #[test]
    fn stands_between_programs_and_explorer() {
        std::thread::spawn(between).join().unwrap();
    }

    fn between() {
        let name = format!("lumra-test-{}", std::process::id());
        let desk = unsafe { CreateDesktopW(PCWSTR(wide(&name).as_ptr()), None, None, Default::default(), GENERIC_ALL.0, None) }.unwrap();
        unsafe { SetThreadDesktop(desk) }.unwrap();
        assert!(first().is_none()); // or this would reach the real one
        heard();
        let real_explorer = child(&name, "explorer");
        until("explorer", || first().is_some());
        let real = first().unwrap();
        let program = child(&name, "program");
        until("the first icon", || std::fs::read_to_string(log()).is_ok_and(|t| t.contains("program first true")));
        heard();

        // Our window comes in front, and the program is asked for its icon again.
        let (tx, rx) = channel();
        let at = desk.0 as isize;
        let ours = std::thread::spawn(move || {
            unsafe { SetThreadDesktop(HDESK(at as *mut _)) }.unwrap();
            serve(tx, |h| exe(process(h)) == exe(std::process::id()), 0, (900, 35), 20);
        });
        THREAD.store(rx.recv().unwrap(), Relaxed);
        until("the call for all icons", || std::fs::read_to_string(log()).is_ok_and(|t| t.contains("program done")));
        assert!(in_front() && is_ours(first().unwrap()) && !unsafe { IsWindowVisible(first().unwrap()) }.as_bool());
        let t = heard();
        let of = |k: &str| t.iter().filter(|l| l.starts_with(k)).cloned().collect::<Vec<_>>();
        // Explorer has that icon already and says no. That answer goes back as it is.
        assert_eq!(of("program"), ["program again false", "program version true", "program asks (1, 705)", "program marked true", "program place Ok((17, 35))", "program done"]);
        assert_eq!((of("data 1").len(), of("data 0").len(), of("data 3").len()), (2, 1, 2));
        let i = icons();
        assert_eq!((i.len(), i[0].version, i[0].tip.as_str(), i[0].id, i[0].sure), (1, 4, "Hi", 0x55, true));
        assert_eq!(i[0].picture.as_ref().map(|p| (p.size, p.data[..4].to_vec())), Some((16, vec![0, 255, 0, 255])));
        assert_eq!(Some(i[0].name.clone()), std::env::current_exe().unwrap().file_name().map(|n| n.to_string_lossy().to_lowercase()));

        // A click goes to it.
        click(&i[0], Act::Up(Button::Right), (100, 35));
        until("the click", || std::fs::read_to_string(log()).is_ok_and(|t| t.contains("55007b")));
        assert_eq!(heard(), ["program clicked 550205", "program clicked 55007b"]);

        // Our own questions: the shared memory is only a piece of our own then. What goes through is what came.
        let h = quiet_window();
        assert_eq!((ask(h, ABM_NEW).0, ask(h, ABM_QUERYPOS), ask(h, ABM_SETPOS)), (1, (1, 705), (1, 705)));
        assert!(heard().iter().all(|l| l.contains("data 0") && l[l.len() - 128 + 64..][..16] == *"0000000000000000")); // without our mark
        let raw = Raw::new(NIM_DELETE, 1, 2);
        for (kind, bytes) in [(1, &raw.0[..]), (3, &raw.0[..40]), (77, &[1, 2, 3][..]), (1, &[][..]), (0, &[9; 30][..])] {
            let d = COPYDATASTRUCT { dwData: kind, cbData: bytes.len() as u32, lpData: bytes.as_ptr() as *mut _ };
            unsafe { SendMessageW(first().unwrap(), WM_COPYDATA, Some(WPARAM(h.0 as usize)), Some(LPARAM(&d as *const _ as isize))) };
            assert_eq!(heard(), [format!("data {kind} {:x} {}", h.0 as usize, hex(bytes))]);
        }
        let big = vec![7u8; 100_000];
        let d = COPYDATASTRUCT { dwData: 1, cbData: big.len() as u32, lpData: big.as_ptr() as *mut _ };
        unsafe { SendMessageW(first().unwrap(), WM_COPYDATA, None, Some(LPARAM(&d as *const _ as isize))) };
        assert_eq!(heard()[0].len(), "data 1 0 ".len() + 200_000);

        // Other messages for the taskbar, in the way they came: sent, sent without waiting, posted.
        let to = first().unwrap();
        unsafe {
            assert_eq!(SendMessageW(to, WM_COMMAND, Some(WPARAM(419)), Some(LPARAM(0))).0, 42);
            assert_eq!(SendMessageW(to, WM_USER + 83, Some(WPARAM(1)), Some(LPARAM(-2))).0, 42);
            SendNotifyMessageW(to, WM_CLOSE, WPARAM(0), LPARAM(0)).unwrap();
            PostMessageW(Some(to), WM_USER + 372, WPARAM(3), LPARAM(4)).unwrap();
        }
        until("messages", || std::fs::read_to_string(log()).is_ok_and(|t| t.lines().count() == 4));
        assert_eq!(heard(), ["message 111 1a3 0 1", "message 453 1 fffffffffffffffe 1", "message 10 0 0 2", "message 574 3 4 0"]);
        assert!(in_front(), "a window that anybody can close");

        // Nobody can show it, and it comes back when Explorer's window goes in front.
        let _ = unsafe { ShowWindow(to, SW_SHOWNA) };
        assert!(!unsafe { IsWindowVisible(to) }.as_bool());
        let _ = unsafe { SetWindowPos(real, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        assert!(!in_front());
        check();
        until("in front again", in_front);
        assert!(heard().is_empty() && icons().len() == 1); // that is no reason to ask everybody again

        // The program is ended without a word.
        drop(program);
        check();
        assert!(icons().is_empty());

        // Explorer ends, for example because somebody sent it the message for that. Ours goes, too, and comes back with it.
        unsafe { PostMessageW(Some(to), WM_QUIT, WPARAM(0), LPARAM(0)) }.unwrap();
        until("no window left", || first().is_none());
        drop(real_explorer);
        assert!(on() && !in_front() && mark() == 0);
        assert!(!notify(NIM_ADD, &data(h)));
        heard();
        let real_explorer = child(&name, "explorer");
        until("a new explorer", || first().is_some());
        check();
        until("in front of it", in_front);
        assert!(notify(NIM_ADD, &data(h)) && icons().len() == 1);

        // Another program with such a window: we stand aside.
        let other = child(&name, "explorer");
        until("three of them", || unsafe { let mut n = 0; let mut last = None; while let Ok(h) = FindWindowExW(None, last, CLASS, None) { if h.is_invalid() { break } n += 1; last = Some(h); } n } == 3);
        check();
        until("aside", || !in_front() && OURS.load(Relaxed) == 0 && icons().is_empty());
        assert!(first().is_some());
        drop(other);
        check();
        until("back", in_front);

        // Switched off: the next one in line is Explorer, which knows everything.
        switch(false, HWND::default(), (0, 0), 0);
        ours.join().unwrap();
        assert!(!on() && first().is_some_and(|f| !is_ours(f)));
        heard();
        assert!(!notify(NIM_ADD, &data(h))); // it has that one
        assert_eq!(heard().len(), 1);
        drop(real_explorer);
        let _ = std::fs::remove_file(log());
        let _ = unsafe { DestroyWindow(h) };
        let _ = unsafe { CloseDesktop(desk) };
    }
}
