use crate::{
    app::app,
    cfg::{self, Cfg},
    full, gfx, taskbar,
    win::wide,
};
use std::{
    cell::{Cell, RefCell},
    io::Read,
    process::{Child, Command, Stdio},
    sync::{OnceLock, atomic::Ordering},
    time::{Duration, Instant, SystemTime},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        System::DataExchange::COPYDATASTRUCT,
        UI::{HiDpi::*, WindowsAndMessaging::*},
    },
    core::*,
};

pub const WORD: &str = "screen";
const PRETEND: &str = "LUMRA_SCREENS";
const TRIES: u32 = 3;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub struct Screen {
    pub x: i32,
    pub y: i32,
    pub w: i32,
    pub h: i32,
    pub dpi: u32,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
struct Share {
    n: usize,
    screen: Screen,
    bar: bool,
    dock: bool,
}

static SPOT: OnceLock<(usize, Screen)> = OnceLock::new();

thread_local! {
    static COPIES: RefCell<Vec<(Share, Child)>> = const { RefCell::new(vec![]) };
    static SEEN: RefCell<Option<Vec<Share>>> = const { RefCell::new(None) };
    static DONE: RefCell<Option<Vec<Share>>> = const { RefCell::new(None) };
    static ENDED: Cell<u32> = const { Cell::new(0) };
    static LISTS: Cell<Option<[Option<SystemTime>; 2]>> = const { Cell::new(None) };
}

impl Screen {
    fn rect(&self) -> RECT {
        RECT { left: self.x, top: self.y, right: self.x + self.w, bottom: self.y + self.h }
    }

    fn read(words: &[String]) -> Option<Self> {
        let n: Vec<i32> = words.iter().map_while(|w| w.trim().parse().ok()).collect();
        let [x, y, w, h, dpi] = n[..] else { return None };
        (w > 0 && h > 0 && dpi > 0).then_some(Self { x, y, w, h, dpi: dpi as u32 })
    }

    fn words(&self) -> [String; 5] {
        [self.x, self.y, self.w, self.h, self.dpi as i32].map(|n| n.to_string())
    }
}

pub fn pretended() -> bool {
    std::env::var_os(PRETEND).is_some()
}

fn in_order(mut v: Vec<Screen>) -> Vec<Screen> {
    v.sort_by_key(|s| ((s.x, s.y) != (0, 0), s.x, s.y));
    v
}

pub fn list() -> Vec<Screen> {
    if let Ok(t) = std::env::var(PRETEND) {
        return t.split(';').filter_map(|s| Screen::read(&s.split(',').map(String::from).collect::<Vec<_>>())).collect();
    }
    unsafe extern "system" fn one(m: HMONITOR, _: HDC, r: *mut RECT, v: LPARAM) -> BOOL {
        unsafe {
            let (r, mut dpi, mut same) = (*r, 96, 96);
            let _ = GetDpiForMonitor(m, MDT_EFFECTIVE_DPI, &mut dpi, &mut same);
            (*(v.0 as *mut Vec<Screen>)).push(Screen { x: r.left, y: r.top, w: r.right - r.left, h: r.bottom - r.top, dpi });
        }
        true.into()
    }
    let mut v: Vec<Screen> = vec![];
    let _ = unsafe { EnumDisplayMonitors(None, None, Some(one), LPARAM(&mut v as *mut _ as isize)) };
    in_order(v)
}

pub fn main_size() -> (i32, i32) {
    if pretended() && let Some(s) = list().first() {
        return (s.w, s.h);
    }
    unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) }
}

pub fn settle_on(words: &[String]) -> Option<usize> {
    let (n, rest) = words.split_first()?;
    let (n, s) = (n.parse().ok().filter(|n| *n > 1)?, Screen::read(rest)?);
    gfx::ORIGIN[0].store(s.x, Ordering::Relaxed);
    gfx::ORIGIN[1].store(s.y, Ordering::Relaxed);
    SPOT.set((n, s)).ok().map(|_| n)
}

pub fn number() -> usize {
    SPOT.get().map_or(1, |s| s.0)
}

pub fn first() -> bool {
    number() == 1
}

pub fn here() -> RECT {
    let main = || {
        let (w, h) = main_size();
        RECT { left: 0, top: 0, right: w, bottom: h }
    };
    SPOT.get().map_or_else(main, |s| s.1.rect())
}

pub fn on_screen((x, y): (i32, i32)) -> (i32, i32) {
    (x + gfx::ORIGIN[0].load(Ordering::Relaxed), y + gfx::ORIGIN[1].load(Ordering::Relaxed))
}

pub fn scale() -> f32 {
    SPOT.get().map_or_else(|| unsafe { GetDpiForSystem() }, |s| s.1.dpi) as f32 / 96.0
}

pub fn mouse() -> Option<POINT> {
    let (mut p, o) = (POINT::default(), here());
    unsafe { GetCursorPos(&mut p) }.ok()?;
    Some(POINT { x: p.x - o.left, y: p.y - o.top })
}

pub fn title(n: usize) -> Vec<u16> {
    wide(&if n == 1 { "lumra main".to_string() } else { format!("lumra screen {n}") })
}

pub fn window(n: usize) -> Option<HWND> {
    unsafe { FindWindowW(w!("LumraWindow"), PCWSTR(title(n).as_ptr())) }.ok().filter(|h| !h.is_invalid())
}

pub fn others() -> Vec<HWND> {
    COPIES.with_borrow(|c| c.iter().filter_map(|(s, _)| window(s.n)).collect())
}

pub fn pass(command: usize, l: isize) -> bool {
    if first() {
        return false;
    }
    if let Some(h) = window(1) {
        unsafe {
            let mut pid = 0;
            GetWindowThreadProcessId(h, Some(&mut pid));
            let _ = AllowSetForegroundWindow(pid);
            let _ = PostMessageW(Some(h), crate::COMMAND, WPARAM(command), LPARAM(l));
        }
    }
    true
}

fn wanted_on(choice: &str, n: usize, count: usize) -> bool {
    match choice {
        "all" => true,
        one => one.parse().ok().filter(|k| (1..=count).contains(k)).unwrap_or(1) == n,
    }
}

fn shares(c: &Cfg, n: usize, count: usize) -> (bool, bool) {
    let on = |part: &str| c.b(&format!("{part}.enabled"), true) && wanted_on(&c.s(&format!("screens.{part}"), "all"), n, count);
    (on("bar"), on("dock"))
}

pub fn parts(c: &Cfg) -> (bool, bool) {
    shares(c, number(), list().len().max(number()))
}

fn plan(c: &Cfg, all: &[Screen]) -> Vec<Share> {
    let share = |(i, s): (usize, &Screen)| {
        let (bar, dock) = shares(c, i + 1, all.len());
        Share { n: i + 1, screen: *s, bar, dock }
    };
    all.iter().enumerate().skip(1).map(share).filter(|s| s.bar || s.dock).collect()
}

pub fn fitted(mut c: Cfg) -> Cfg {
    if !first() {
        fit(&mut c);
    }
    c
}

fn fit(c: &mut Cfg) {
    let size = c.s("screens.dock_size", "same");
    if size.parse::<f32>().is_ok() {
        c.put("dock.size", &size);
    }
    c.put("island.enabled", "false");
    c.put("bar.tray", "false");
}

fn home(r: &RECT, all: &[Screen]) -> usize {
    let shared = |s: &Screen| {
        let o = s.rect();
        let (w, h) = (r.right.min(o.right) - r.left.max(o.left), r.bottom.min(o.bottom) - r.top.max(o.top));
        if w > 0 && h > 0 { w as i64 * h as i64 } else { 0 }
    };
    let best = all.iter().enumerate().map(|(i, s)| (shared(s), i)).max_by_key(|(area, i)| (*area, std::cmp::Reverse(*i)));
    best.filter(|(area, _)| *area > 0).map_or(1, |(_, i)| i + 1)
}

fn place(h: HWND) -> RECT {
    let (mut r, mut p) = (RECT::default(), WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() });
    unsafe {
        if IsIconic(h).as_bool() && GetWindowPlacement(h, &mut p).is_ok() {
            return p.rcNormalPosition;
        }
        let _ = GetWindowRect(h, &mut r);
    }
    r
}

pub fn is_here(h: HWND) -> bool {
    let all = list();
    all.len() < 2 || home(&place(h), &all) == number()
}

pub fn lists_changed() -> bool {
    let now = ["pins.txt", "folders.txt"].map(|f| std::fs::metadata(cfg::dir().join(f)).and_then(|m| m.modified()).ok());
    LISTS.replace(Some(now)).is_some_and(|was| was != now)
}

pub fn by_screen() -> bool {
    app().cfg().s("screens.windows", "all") == "own" && list().len() > 1
}

pub fn shown_here() -> impl Fn(HWND) -> bool {
    let (c, all) = (app().cfg(), if by_screen() { list() } else { vec![] });
    move |h| {
        all.is_empty() || {
            let n = home(&place(h), &all);
            n == number() || !shares(&c, n, all.len()).1
        }
    }
}

pub fn follow(at_once: bool) {
    if !first() || full::on() {
        return;
    }
    let (c, all) = (app().cfg(), list());
    let want = plan(&c, &all);
    let steady = SEEN.with_borrow_mut(|s| s.replace(want.clone())).as_ref() == Some(&want);
    if all.is_empty() || !(at_once || steady) {
        return;
    }
    if !crate::parts_fit_now() {
        return crate::restart();
    }
    if DONE.with_borrow_mut(|d| d.replace(want.clone())).as_ref() != Some(&want) {
        ENDED.set(0);
        if app().dock.get().is_none() {
            if want.iter().any(|s| s.dock) && c.b("dock.hide_windows_taskbar", true) { taskbar::hide() } else { taskbar::restore() }
        }
    }
    COPIES.with_borrow_mut(|copies| {
        copies.retain_mut(|(share, child)| {
            if !want.contains(share) {
                drop(child.stdin.take());
                return false;
            }
            let runs = matches!(child.try_wait(), Ok(None));
            if !runs {
                ENDED.set(ENDED.get() + 1);
            }
            runs
        });
        for s in want {
            if ENDED.get() < TRIES && !copies.iter().any(|(o, _)| *o == s) {
                copies.extend(start(&s).map(|child| (s, child)));
            }
        }
    });
}

fn start(s: &Share) -> std::io::Result<Child> {
    let mut c = Command::new(std::env::current_exe()?);
    c.arg(WORD).arg(s.n.to_string()).args(s.screen.words()).stdin(Stdio::piped()).stdout(Stdio::null()).spawn()
}

pub fn end_with_the_main_copy(main: HWND) {
    let main = main.0 as isize;
    std::thread::spawn(move || {
        let _ = std::io::stdin().read_to_end(&mut vec![]);
        let _ = unsafe { PostMessageW(Some(HWND(main as *mut _)), crate::COMMAND, WPARAM(0), LPARAM(0)) };
    });
}

pub fn stop() {
    let mut copies = COPIES.take();
    for (_, child) in &mut copies {
        drop(child.stdin.take());
    }
    let since = Instant::now();
    while since.elapsed() < Duration::from_secs(2) && copies.iter_mut().any(|(_, c)| matches!(c.try_wait(), Ok(None))) {
        std::thread::sleep(Duration::from_millis(20));
    }
}

pub fn describe() -> String {
    let all = list();
    let mut t = format!("screens={}\nnumber={}\n", all.len(), number());
    for (i, s) in all.iter().enumerate() {
        let (bar, dock) = shares(&app().cfg(), i + 1, all.len());
        t += &format!("screen {}={} {} {} {} dpi={} bar={bar} dock={dock}\n", i + 1, s.x, s.y, s.w, s.h, s.dpi);
    }
    COPIES.with_borrow(|c| c.iter().for_each(|(s, child)| t += &format!("copy {}={}\n", s.n, child.id())));
    t
}

pub fn send_text(to: HWND, text: &str) {
    let d = COPYDATASTRUCT { dwData: 0, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
    let _ = unsafe { SendMessageTimeoutW(to, WM_COPYDATA, WPARAM(0), LPARAM(&d as *const _ as isize), SMTO_ABORTIFHUNG, 300, None) };
}

pub unsafe fn sent_text(l: LPARAM) -> String {
    let d = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
    if d.cbData == 0 || d.lpData.is_null() {
        return String::new();
    }
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize) }).into()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(x: i32, y: i32) -> Screen {
        Screen { x, y, w: 1920, h: 1080, dpi: 96 }
    }

    #[test]
    fn the_main_screen_is_the_first_and_the_others_go_from_left_to_right() {
        let v = in_order(vec![at(1920, 0), at(-1920, 0), at(0, 0), at(0, 1080)]);
        assert_eq!(v.iter().map(|s| (s.x, s.y)).collect::<Vec<_>>(), [(0, 0), (-1920, 0), (0, 1080), (1920, 0)]);
    }

    #[test]
    fn a_screen_reads_what_it_wrote() {
        let s = Screen { x: -1920, y: 200, w: 1920, h: 1200, dpi: 144 };
        assert_eq!(Screen::read(&s.words()), Some(s));
        assert_eq!(Screen::read(&["1".into(), "2".into()]), None);
        assert_eq!(Screen::read(&["0", "0", "0", "100", "96"].map(String::from)), None);
    }

    #[test]
    fn a_part_is_on_every_screen_or_on_the_chosen_one() {
        let on = |choice: &str, count: usize| (1..=count).filter(|n| wanted_on(choice, *n, count)).collect::<Vec<_>>();
        assert_eq!((on("all", 3), on("main", 3), on("2", 3), on("3", 3)), (vec![1, 2, 3], vec![1], vec![2], vec![3]));
        assert_eq!((on("3", 2), on("2", 1), on("0", 2), on("nonsense", 2)), (vec![1], vec![1], vec![1], vec![1]), "a screen that is gone must not take the bar with it");
    }

    #[test]
    fn only_screens_with_something_on_them_get_a_copy() {
        let all = [at(0, 0), at(1920, 0), at(3840, 0)];
        let of = |t: &str| plan(&Cfg::parse(t), &all).iter().map(|s| (s.n, s.bar, s.dock)).collect::<Vec<_>>();
        assert_eq!(of(""), [(2, true, true), (3, true, true)]);
        assert_eq!(of("[screens]\nbar = \"all\"\ndock = \"main\""), [(2, true, false), (3, true, false)]);
        assert_eq!(of("[screens]\nbar = \"main\"\ndock = \"3\""), [(3, false, true)]);
        assert_eq!(of("[screens]\nbar = \"main\"\ndock = \"main\""), []);
        assert_eq!(of("[dock]\nenabled = false\n[bar]\nenabled = false"), []);
        assert!(plan(&Cfg::parse(""), &all[..1]).is_empty());
    }

    #[test]
    fn a_window_belongs_to_the_screen_with_most_of_it() {
        let all = [at(0, 0), at(1920, 0), at(-1920, 0)];
        let r = |left: i32, right: i32| RECT { left, top: 100, right, bottom: 500 };
        assert_eq!((home(&r(100, 900), &all), home(&r(1800, 2600), &all), home(&r(1500, 2000), &all), home(&r(-900, -100), &all)), (1, 2, 1, 3));
        assert_eq!(home(&r(9000, 9900), &all), 1, "one that is nowhere is shown on the main screen");
    }

    #[test]
    fn another_screen_can_have_a_dock_of_its_own_size() {
        let size = |t: &str| {
            let mut c = Cfg::parse(t);
            fit(&mut c);
            (c.n("dock.size", 40.0, 24.0, 96.0), c.b("island.enabled", true))
        };
        assert_eq!(size("[dock]\nsize = 50"), (50.0, false));
        assert_eq!(size("[dock]\nsize = 50\n[screens]\ndock_size = \"32\""), (32.0, false));
        assert_eq!(size("[dock]\nsize = 50\n[screens]\ndock_size = \"same\""), (50.0, false));
    }
}
