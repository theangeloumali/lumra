//! Alt+Tab as on a Mac: one large icon for every open app, on a strip of glass in the middle of the screen. Also the
//! keyboard hook for it, which the Windows key (for Apps) and Windows+Tab (for overview.rs) need as well.
//!
//! Windows keeps these keys for itself and refuses to register them as shortcuts (RegisterHotKey fails with 1409, already
//! registered). So a low-level keyboard hook takes the Tab key away while Alt or a Windows key is down. That hook does as
//! little as possible:
//! - It has a thread of its own that does nothing else, so our drawing can never slow down typing.
//! - When none of the three is wanted, and in front of a full-screen app unless `fullscreen = true`, there is no hook at
//!   all and Windows does everything itself again.
//!
//! Windows does not show keys to the hook while a program that runs as administrator is in front.
use crate::{
    app::app,
    apps::{self, Entry},
    gfx::*,
    glass::Glass,
    hook::{AGAIN, BREAK, Hook},
    icons::{self, Icons},
    search::shorten,
    win::*,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
    sync::atomic::{AtomicBool, AtomicU8, AtomicU32, Ordering::Relaxed},
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::*, Dwm::*},
        System::{LibraryLoader::GetModuleHandleW, SystemInformation::GetTickCount},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

/// Sent by the hook to the main window: what to do, and whether the key is just being held down.
pub const KEY: u32 = WM_APP + 17;

const SHOW: usize = 1;
const WATCH: usize = 2;
const RETRY: usize = 3;
const PATIENCE: u32 = 120; // a quick tap switches without showing the strip

/// The program below sees Alt go down and up but never our Tab. To Windows that is a lone tap on Alt, which opens the
/// menu bar. A key in between prevents that, and this one means nothing to anybody: Microsoft lists it as unassigned.
/// A Windows key opens the Start menu in the same way, when nothing came in between. AutoHotkey hides its shortcuts like this.
const MASK: VIRTUAL_KEY = VIRTUAL_KEY(0xE8);

static HEARD: AtomicU32 = AtomicU32::new(0); // when the hook was called last
static WANT: AtomicU8 = AtomicU8::new(0); // which keys are ours: TAB, START and VIEW
const TAB: u8 = 1; // Alt+Tab
const START: u8 = 2; // a Windows key on its own
const VIEW: u8 = 4; // Windows+Tab
const EXPLORE: u8 = 8;
static ON: AtomicBool = AtomicBool::new(false); // switching. Set by the hook, ended early by the main thread (a mouse click)

#[derive(Clone, Copy, PartialEq, Debug)]
enum Act {
    Next,
    Back,
    Right,
    Left,
    Go,
    Cancel,
    Quit,
    Hide,
    Start,
    View,
    Files,
}

const ACTS: [Act; 11] = [Act::Next, Act::Back, Act::Right, Act::Left, Act::Go, Act::Cancel, Act::Quit, Act::Hide, Act::Start, Act::View, Act::Files];
const OURS: [VIRTUAL_KEY; 7] = [VK_TAB, VK_ESCAPE, VK_LEFT, VK_RIGHT, VK_Q, VK_H, VK_E];

fn is_alt(k: VIRTUAL_KEY) -> bool {
    matches!(k, VK_MENU | VK_LMENU | VK_RMENU)
}
fn is_win(k: VIRTUAL_KEY) -> bool {
    matches!(k, VK_LWIN | VK_RWIN)
}

/// Which other keys are down, besides the one being handled.
#[derive(Clone, Copy, Default)]
struct Mods {
    alt: bool,
    shift: bool,
    ctrl: bool,
    win: bool,
    start: bool, // Windows' own Start menu is open. Only looked up for a Windows key
}

/// What to do with one key.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Answer {
    swallow: bool,
    mask: bool, // send MASK first
    act: Option<Act>,
    again: bool, // held down, not pressed again
}

/// All the hook remembers from one key to the next.
///
/// `alt` says that Alt went down before our eyes. When it did not, because a program running as administrator was in front
/// or the hook is new, Windows may already show its own switcher. Then we stay out of it until the next time.
#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Keys {
    alt: bool,
    on: bool,  // switching: Tab was pressed and Alt is still down
    hid: bool, // a Tab was hidden from the program below since Alt went down
    held: u8,  // our keys that are down and were hidden: their release has to be hidden too
    win: bool,    // a Windows key went down before our eyes and is still down
    used: bool,   // another key came since, so it was not pressed on its own
    viewed: bool, // that was our Tab, which Windows has not seen
}

impl Keys {
    fn busy(&self) -> bool {
        self.on || self.hid || self.held != 0
    }

    /// Alt is up: nothing of it is left.
    fn no_alt(&mut self) {
        (self.alt, self.on, self.hid) = Default::default();
    }
    fn no_win(&mut self) {
        (self.win, self.used, self.viewed) = Default::default();
    }

    /// `was` says that Windows already counts this key as down, `want` which of the shortcuts are ours.
    fn handle(&mut self, k: VIRTUAL_KEY, down: bool, was: bool, m: Mods, want: u8) -> Answer {
        let mut r = Answer::default();
        if is_win(k) {
            if down && !was {
                // Windows closes its Start menu with this key, so it stays Windows' then. Or ours would open beside it.
                (self.used, self.win) = (self.win || m.win || m.alt || m.ctrl || m.shift || m.start, true);
            } else if !down && !m.win {
                let alone = self.win && !self.used && want & START != 0;
                r.act = alone.then_some(Act::Start);
                r.mask = alone || self.viewed;
                self.no_win();
            }
            return r;
        }
        if !m.win {
            self.no_win(); // also when its release was missed, as after Windows+L
        } else if down && k != MASK {
            self.used = true;
        }
        if is_alt(k) {
            if down {
                self.alt |= !was;
            } else {
                r.mask = self.hid;
                if !m.alt {
                    r.act = self.on.then_some(Act::Go);
                    self.no_alt();
                }
            }
            return r;
        }
        if !m.alt {
            self.no_alt(); // also when the release of Alt was missed
        }
        let Some(bit) = OURS.iter().position(|o| *o == k).map(|i| 1 << i) else { return r };
        let ours = self.held & bit != 0;
        if !down {
            self.held &= !bit;
            r.swallow = ours;
            return r;
        }
        if was && !ours {
            return r; // the program below knows it is down, so it must also see the rest
        }
        r.again = ours;
        r.act = match k {
            VK_TAB if self.alt && want & TAB != 0 && (self.on || !m.ctrl && !m.win) => Some(if m.shift { Act::Back } else { Act::Next }),
            VK_TAB if self.win && want & VIEW != 0 && !m.alt && !m.ctrl && !ours => Some(Act::View),
            VK_E if self.win && want & EXPLORE != 0 && !m.alt && !m.ctrl && !m.shift && !ours => Some(Act::Files),
            VK_LEFT if self.on => Some(Act::Left),
            VK_RIGHT if self.on => Some(Act::Right),
            VK_ESCAPE if self.on && !ours => Some(Act::Cancel),
            VK_Q if self.on && !ours => Some(Act::Quit),
            VK_H if self.on && !ours => Some(Act::Hide),
            _ => None,
        };
        // A second Escape is hidden as well, because Alt+Escape means something else to Windows.
        r.swallow = r.act.is_some() || ours || (k == VK_ESCAPE && self.hid);
        if r.swallow {
            self.held |= bit;
        }
        match r.act {
            Some(Act::Next | Act::Back) => {
                (self.on, self.hid) = (true, true);
                r.mask = m.shift && !ours; // Alt+Shift on its own changes the keyboard language
            }
            Some(Act::Cancel) => self.on = false,
            Some(Act::View | Act::Files) => self.viewed = true,
            _ => {}
        }
        r
    }
}

fn down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetAsyncKeyState(k.0 as i32) < 0 }
}

impl Mods {
    fn now(k: VIRTUAL_KEY) -> Self {
        let alt = if !is_alt(k) { VK_MENU } else if k == VK_RMENU { VK_LMENU } else { VK_RMENU };
        Self { alt: down(alt), shift: down(VK_SHIFT), ctrl: down(VK_CONTROL), win: [VK_LWIN, VK_RWIN].iter().any(|w| *w != k && down(*w)), start: false }
    }
}

/// Windows' own Start menu has the keyboard. It opens in full-screen games, where there is no hook, and with Ctrl+Escape.
/// A closed one can still be the window in front, but is cloaked.
fn start_is_open() -> bool {
    unsafe {
        let h = GetForegroundWindow();
        let (mut pid, mut cloaked) = (0, 0u32);
        GetWindowThreadProcessId(h, Some(&mut pid));
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        cloaked == 0 && IsWindowVisible(h).as_bool() && crate::tray::exe(pid).is_some_and(|p| is_start(&p))
    }
}

/// The Start menu and the search in it are two programs.
fn is_start(path: &str) -> bool {
    matches!(path.rsplit('\\').next(), Some("startmenuexperiencehost.exe" | "searchhost.exe"))
}

thread_local!(static KEYS: Cell<Keys> = Cell::default()); // used by the hook thread only

unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            HEARD.store(GetTickCount(), Relaxed);
            let e = &*(l.0 as *const KBDLLHOOKSTRUCT);
            let (k, mut s) = (VIRTUAL_KEY(e.vkCode as u16), KEYS.get());
            if s.win && matches!(k, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN) && !e.flags.contains(LLKHF_UP) {
                let _ = PostMessageW(Some(app().main), crate::tiles::ARRANGED, WPARAM(0), LPARAM(0));
            }
            if is_alt(k) || is_win(k) || k == VK_TAB || s.win || (s.busy() && OURS.contains(&k)) {
                s.on &= ON.load(Relaxed);
                let (press, was, want) = (!e.flags.contains(LLKHF_UP), down(k), WANT.load(Relaxed));
                let start = is_win(k) && press && !was && want & START != 0 && start_is_open();
                let r = s.handle(k, press, was, Mods { start, ..Mods::now(k) }, want);
                ON.store(s.on, Relaxed);
                KEYS.set(s); // before `mask`, which calls this hook again
                if r.mask {
                    mask();
                }
                if let Some(a) = r.act {
                    let _ = PostMessageW(Some(app().main), KEY, WPARAM(a as usize), LPARAM(r.again as isize));
                }
                if r.swallow {
                    return LRESULT(1);
                }
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

/// Arrives before the key that is being handled, because Windows waits for the hook to return.
fn mask() {
    let key = |f| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: MASK, dwFlags: f, ..Default::default() } } };
    unsafe { SendInput(&[key(Default::default()), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32) };
}

fn set() -> Result<HHOOK> {
    unsafe { SetWindowsHookExW(WH_KEYBOARD_LL, Some(hook), Some(GetModuleHandleW(None)?.into()), 0) }
}

/// Everything the main thread keeps for switching.
#[derive(Default)]
struct Desk {
    hook: RefCell<Option<Hook>>,
    covered: Cell<bool>,           // a full-screen app is in front
    recent: RefCell<Vec<HWND>>,    // windows in the order they were last used
    seen: Cell<(u32, POINT)>,      // the last input and the mouse, see `check`
    strip: OnceCell<Rc<Switcher>>, // made at the first Alt+Tab
}

thread_local!(static DESK: Desk = Desk::default());

/// Sets or removes the hook, as the settings say.
pub fn apply() {
    DESK.with(|d| {
        let c = app().cfg();
        let free = !d.covered.get() || c.b("switcher.fullscreen", false);
        let bit = |on: bool, b: u8| if on && free { b } else { 0 };
        let start = c.b("search.enabled", true) && matches!(c.s("search.windows_key", "apps").as_str(), "apps" | "search");
        let all = bit(c.b("switcher.enabled", true), TAB) | bit(start, START) | bit(c.b("overview.enabled", true), VIEW) | bit(c.s("files.folders", "explorer") == "files", EXPLORE);
        WANT.store(all, Relaxed);
        if all & TAB == 0 {
            end(d);
        }
        let want = all != 0;
        if want != d.hook.borrow().is_some() {
            ON.store(false, Relaxed);
            HEARD.store(unsafe { GetTickCount() }, Relaxed);
            let new = if want { Hook::start(set) } else { None };
            drop(d.hook.replace(new));
        }
    })
}

pub fn covered(on: bool) {
    DESK.with(|d| d.covered.set(on));
    apply();
}

pub fn stop() {
    DESK.with(|d| drop(d.hook.take()));
}

fn end(d: &Desk) {
    ON.store(false, Relaxed);
    if let Some(s) = d.strip.get() {
        s.close();
    }
}

/// Windows removes a hook that once took too long, and tells nobody. So when there was input since the last look, the mouse
/// did not move and the hook heard nothing, it is set again. A wrong guess (a mouse click) costs next to nothing.
pub fn check() {
    DESK.with(|d| unsafe {
        if let Some(h) = d.hook.borrow().as_ref() {
            let (mut i, mut p) = (LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 }, POINT::default());
            let _ = GetLastInputInfo(&mut i);
            let _ = GetCursorPos(&mut p);
            let (last, was) = d.seen.replace((i.dwTime, p));
            if i.dwTime != last && p == was && i.dwTime.wrapping_sub(HEARD.load(Relaxed)) as i32 > 200 {
                h.tell(AGAIN);
            }
        }
    })
}

/// For tools/test-switch.ps1, to see that `check` works.
pub fn lose() {
    DESK.with(|d| d.hook.borrow().iter().for_each(|h| h.tell(BREAK)));
}

/// This window has just come to the front.
pub fn used(h: HWND) {
    DESK.with(|d| {
        let mut r = d.recent.borrow_mut();
        if r.first() != Some(&h) {
            r.retain(|x| *x != h && unsafe { IsWindow(Some(*x)) }.as_bool());
            r.insert(0, h);
        }
        if let Some(s) = d.strip.get().filter(|s| s.new.get() == h) {
            s.old.set(h); // it worked, so there is nothing to try again. See RETRY
        }
    })
}

/// A key from the hook.
pub fn key(w: WPARAM, l: LPARAM) {
    let Some(act) = ACTS.get(w.0) else { return };
    match act {
        Act::Start => return crate::windows_key(),
        Act::View => return crate::overview::toggle(),
        Act::Files => {
            nudge();
            return crate::own::FILES.open(0);
        }
        _ => {}
    }
    let Some(s) = DESK.with(|d| {
        if d.strip.get().is_none() {
            let _ = d.strip.set(Switcher::new().ok()?);
        }
        d.strip.get().cloned()
    }) else { return };
    let again = l.0 != 0;
    match act {
        Act::Next | Act::Back if !s.open.get() => {
            if !again {
                s.begin(*act == Act::Next);
            }
        }
        _ if !s.open.get() => {}
        Act::Next | Act::Right => s.step(1, again),
        Act::Back | Act::Left => s.step(-1, again),
        Act::Go => {
            // The hook tells us before Windows has handed out the release of Alt. A window that comes to the front too soon
            // gets that release, takes it for a tap on Alt and may open its menu bar.
            for _ in 0..50 {
                if !down(VK_MENU) {
                    break;
                }
                std::thread::sleep(Duration::from_millis(1));
            }
            s.go(s.sel.get());
        }
        Act::Cancel => s.cancel(),
        Act::Quit => s.each(apps::close),
        Act::Hide => s.each(|h| apps::show(h, SW_MINIMIZE)),
        Act::Start | Act::View | Act::Files => {}
    }
}

/// An open app and its windows, last used first.
struct Group {
    entry: Entry,
    wins: Vec<HWND>,
}

/// Windows from front to back is nearly the order of use, but minimising sends a window to the very end, and windows that
/// stay on top are always first. So what was seen coming to the front counts more.
fn order(mut front_to_back: Vec<HWND>, recent: &[HWND]) -> Vec<HWND> {
    front_to_back.sort_by_key(|h| recent.iter().position(|r| r == h).unwrap_or(usize::MAX));
    front_to_back
}

fn group(wins: impl Iterator<Item = (Entry, HWND)>) -> Vec<Group> {
    let mut v: Vec<Group> = vec![];
    for (entry, h) in wins {
        match v.iter_mut().find(|g| g.entry.id.eq_ignore_ascii_case(&entry.id)) {
            Some(g) => g.wins.push(h),
            None => v.push(Group { entry, wins: vec![h] }),
        }
    }
    v
}

fn list() -> Vec<Group> {
    let cat = app().catalog.borrow().clone();
    let wins = DESK.with(|d| order(apps::windows(), &d.recent.borrow()));
    group(wins.into_iter().filter_map(|h| Some((cat.of_window(h)?, h))))
}

/// The app selected by the first press: the one used before. On the empty desktop that is the first in the list.
fn first(n: usize, forward: bool, desktop: bool) -> usize {
    if !forward { n - 1 } else if desktop { 0 } else { 1 % n }
}

/// The app one step further. It wraps around, but a key that is held down stops at the end.
fn next(at: usize, n: usize, d: i32, again: bool) -> usize {
    let to = at as i32 + d;
    if again && !(0..n as i32).contains(&to) { at } else { to.rem_euclid(n as i32) as usize }
}

/// The strip for `n` apps on a screen `sw` pixels wide, in whole pixels.
#[derive(Clone, Copy, Default)]
struct Size {
    icon: f32,
    cell: f32, // the icon with the highlight around it
    pad: f32,
    left: f32, // of the first cell
    w: f32,
    h: f32,
}

impl Size {
    fn of(n: usize, sw: f32, s: f32) -> Self {
        let pad = (18.0 * s).round();
        let cell = (100.0 * s).min((sw * 0.94 - 2.0 * pad) / n as f32).floor();
        let icon = (cell * 0.8).round();
        let w = (n as f32 * cell + 2.0 * pad).max((200.0 * s).round());
        Self { icon, cell, pad, left: ((w - n as f32 * cell) / 2.0).floor(), w, h: pad + cell + (34.0 * s).round() }
    }

    fn at(&self, x: i32, y: i32, n: usize) -> Option<usize> {
        let (x, y) = ((x as f32 - self.left) / self.cell, (y as f32 - self.pad) / self.cell);
        (x >= 0.0 && x < n as f32 && (0.0..1.0).contains(&y)).then_some(x as usize)
    }
}

struct Switcher {
    hwnd: HWND,
    glass: OnceCell<Glass>, // made when it is first shown
    surf: RefCell<Option<Surface>>,
    icons: Icons,
    apps: RefCell<Vec<Group>>,
    size: Cell<Size>,
    pos: Cell<(i32, i32)>,
    sel: Cell<usize>,
    open: Cell<bool>,        // from the first Tab until Alt is released
    mouse: Cell<(i32, i32)>, // where it was last seen on the screen
    lost: Cell<bool>,        // Alt is up and nobody said so
    left: Cell<Option<HWND>>, // the game we took the screen from, to go back to
    old: Cell<HWND>,         // in front before the switch
    new: Cell<HWND>,         // and the one we wanted there
}

impl Switcher {
    fn new() -> Result<Rc<Self>> {
        let hwnd = create(w!("lumra switcher"), false)?;
        let s = Rc::new(Self {
            hwnd,
            glass: Default::default(),
            surf: Default::default(),
            icons: Icons::new(hwnd),
            apps: Default::default(),
            size: Default::default(),
            pos: Default::default(),
            sel: Default::default(),
            open: Default::default(),
            mouse: Default::default(),
            lost: Default::default(),
            left: Default::default(),
            old: Default::default(),
            new: Default::default(),
        });
        attach(hwnd, s.clone());
        Ok(s)
    }

    fn begin(&self, forward: bool) {
        let front = unsafe { GetForegroundWindow() };
        app().note_active(front);
        let v = list();
        if v.is_empty() {
            return;
        }
        self.sel.set(first(v.len(), forward, is_desktop(front)));
        *self.apps.borrow_mut() = v;
        self.lost.set(false);
        self.open.set(true);
        unsafe {
            let _ = KillTimer(Some(self.hwnd), RETRY);
            SetTimer(Some(self.hwnd), SHOW, PATIENCE, None);
        }
    }

    fn step(&self, d: i32, again: bool) {
        self.select(next(self.sel.get(), self.apps.borrow().len(), d, again));
    }

    fn select(&self, i: usize) {
        if self.sel.replace(i) != i {
            let _ = self.render();
        }
    }

    /// Switches to app number `i`.
    fn go(&self, i: usize) {
        let h = self.apps.borrow().get(i).and_then(|a| a.wins.iter().copied().find(|h| apps::is_app_window(*h)));
        self.close();
        if let Some(h) = h {
            unsafe {
                let front = GetForegroundWindow();
                if GetAncestor(front, GA_ROOTOWNER) != h || IsIconic(h).as_bool() {
                    if down(VK_MENU) {
                        mask(); // chosen with the mouse: the window we leave must not remember a lone Alt either
                    }
                    self.bring(front, h);
                }
            }
        }
    }

    fn bring(&self, front: HWND, h: HWND) {
        (self.old.set(front), self.new.set(h));
        bring(h);
        unsafe { SetTimer(Some(self.hwnd), RETRY, 120, None) };
    }

    fn cancel(&self) {
        let left = self.left.take();
        self.close();
        if let Some(game) = left {
            self.bring(unsafe { GetForegroundWindow() }, game);
        }
    }

    /// A game in true full screen owns the display, and nothing can be shown above it until another window is in front.
    /// Windows' own Alt+Tab goes in front as well.
    fn uncover(&self) {
        if crate::full::owned() {
            unsafe {
                self.left.set(Some(GetForegroundWindow()));
                nudge();
                let _ = SetForegroundWindow(self.hwnd);
            }
        }
    }

    /// Does something to every window of the selected app, but only while one can see which app that is.
    fn each(&self, f: impl Fn(HWND)) {
        if self.surf.borrow().is_some()
            && let Some(a) = self.apps.borrow().get(self.sel.get())
        {
            a.wins.iter().for_each(|h| f(*h));
        }
    }

    fn close(&self) {
        if self.open.replace(false) {
            self.left.set(None);
            unsafe {
                let _ = KillTimer(Some(self.hwnd), SHOW);
                let _ = KillTimer(Some(self.hwnd), WATCH);
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            if let Some(g) = self.glass.get() {
                g.show(false);
            }
            // Give everything back while closed.
            *self.surf.borrow_mut() = None;
            *self.apps.borrow_mut() = vec![];
            self.icons.clear();
        }
    }

    fn show(&self) -> Result<()> {
        let a = app();
        if self.glass.get().is_none() {
            let _ = self.glass.set(Glass::new(&a.compose).and_then(|g| g.liquid(crate::glass::Kind::Text))?);
        }
        let Some(g) = self.glass.get() else { return Ok(()) };
        a.tint(g)?;
        self.fit()?;
        let mut p = POINT::default();
        g.show(true);
        unsafe {
            let _ = GetCursorPos(&mut p); // the strip may appear below a resting mouse, which selects nothing
            self.mouse.set((p.x, p.y));
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            stack(&[self.hwnd, g.hwnd]);
        }
        self.uncover();
        Ok(())
    }

    /// Makes the strip as wide as the number of apps needs.
    fn fit(&self) -> Result<()> {
        let a = app();
        let z = Size::of(self.apps.borrow().len(), a.sw as f32, a.scale);
        let (w, h) = (z.w as i32, z.h as i32);
        self.size.set(z);
        self.pos.set(((a.sw - w) / 2, (a.sh - h) / 2));
        for g in self.apps.borrow().iter() {
            self.icons.want(&g.entry.id, z.icon as i32);
        }
        *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, w, h)?);
        if let Some(g) = self.glass.get() {
            g.place(self.pos.get().0, self.pos.get().1, w, h, self.radius())?;
        }
        self.render()
    }

    fn radius(&self) -> f32 {
        (app().corner() * 1.5).min(self.size.get().h / 2.0)
    }

    fn render(&self) -> Result<()> {
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        self.draw(surf)?;
        surf.present(self.pos.get().0, self.pos.get().1, 255)
    }

    fn draw(&self, surf: &Surface) -> Result<()> {
        let (a, z, all, sel) = (app(), self.size.get(), self.apps.borrow(), self.sel.get());
        let (s, r) = (a.scale, self.radius());
        let edge = (z.cell - z.icon) / 2.0;
        surf.draw(|rt| unsafe {
            panel_edge(rt, z.w, z.h, r, a.light())?;
            // Windows only sends the mouse to pixels that are not fully clear.
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, z.w, z.h), radiusX: r, radiusY: r }, &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?);
            let Some(g) = all.get(sel) else { return Ok(()) };
            let (x, q) = (z.left + sel as f32 * z.cell, z.icon * 0.225 + edge);
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(x, z.pad, x + z.cell, z.pad + z.cell), radiusX: q, radiusY: q }, &brush(rt, a.ink(0.16))?);
            // The name stands below its icon, but never outside the strip.
            let f = a.gfx.font(13.5 * s, 500)?;
            let name = shorten(&a.gfx, &f, &g.entry.name, z.w - 2.0 * z.pad)?;
            let w = (text_width(&a.gfx, &f, &name)? + 2.0).ceil();
            let l = (x + (z.cell - w) / 2.0).clamp(z.pad - 1.0, (z.w - z.pad + 1.0 - w).max(z.pad - 1.0)).round();
            text(rt, &f, &name, rect(l, z.pad + z.cell, l + w, z.h - 4.0 * s), &brush(rt, a.ink(1.0))?, Align::Center);
            Ok(())
        })?;
        let to = surf.canvas();
        for (i, g) in all.iter().enumerate() {
            let (id, x, y) = (&g.entry.id, z.left + i as f32 * z.cell + edge, z.pad + edge);
            // The dock's smaller picture stands in until the large one has been read.
            if !self.icons.ready(&to, id, x, y, z.icon) && !a.dock.get().is_some_and(|d| d.icons.ready(&to, id, x, y, z.icon)) {
                self.icons.paint(&to, id, x, y, z.icon);
            }
        }
        Ok(())
    }

    /// Ten times a second while the strip is open.
    fn watch(&self) {
        // The release of Alt goes missing when Windows asks for the password, for example. Look twice, it may be on its way.
        let up = !down(VK_MENU);
        if self.lost.replace(up) && up {
            ON.store(false, Relaxed);
            return self.close();
        }
        let mut v = self.apps.borrow_mut();
        let (n, mut i, mut before) = (v.len(), 0, 0);
        v.retain_mut(|a| {
            a.wins.retain(|h| apps::is_app_window(*h));
            before += (a.wins.is_empty() && i < self.sel.get()) as usize;
            i += 1;
            !a.wins.is_empty()
        });
        let left = v.len();
        drop(v);
        if left == 0 {
            self.close();
        } else if left < n {
            self.sel.set((self.sel.get() - before).min(left - 1));
            let _ = self.fit();
        }
    }

    fn at(&self, l: LPARAM) -> Option<usize> {
        self.size.get().at(lo(l), hi(l), self.apps.borrow().len())
    }

    fn describe(&self) -> String {
        let (z, p) = (self.size.get(), self.pos.get());
        let shown = self.surf.borrow().is_some();
        let at = |i: usize| (p.0 + (z.left + (i as f32 + 0.5) * z.cell) as i32, p.1 + (z.pad + z.cell / 2.0) as i32);
        format!("open={} shown={shown} selected={} icon={}\n", self.open.get(), self.sel.get(), z.icon) + &rows(&self.apps.borrow(), at)
    }
}

/// Windows lets only the program with the last input choose the front window. Our hook sees keys but does not count as
/// having got them, so an empty mouse input of our own comes first. PowerToys does the same to switch from its hook.
pub fn nudge() {
    unsafe { SendInput(&[INPUT { r#type: INPUT_MOUSE, ..Default::default() }], size_of::<INPUT>() as i32) };
}

pub fn bring(h: HWND) {
    nudge();
    unsafe {
        apps::activate_now(h);
        let p = GetLastActivePopup(h); // an open question of that program, which blocks its window
        if p != h && IsWindowVisible(p).as_bool() && IsWindowEnabled(p).as_bool() {
            let _ = SetForegroundWindow(p);
        }
    }
    app().note_active(h); // right away, in case the next Alt+Tab is faster than Windows' own notice
}

pub fn is_desktop(h: HWND) -> bool {
    let mut b = [0u16; 16];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    matches!(String::from_utf16_lossy(&b[..n]).as_str(), "Progman" | "WorkerW")
}

fn rows(v: &[Group], at: impl Fn(usize) -> (i32, i32)) -> String {
    let row = |(i, g): (usize, &Group)| {
        let wins: Vec<String> = g.wins.iter().map(|h| (h.0 as isize).to_string()).collect();
        format!("{} | {} | windows={} | at={},{}\n", g.entry.name, g.entry.id, wins.join(","), at(i).0, at(i).1)
    };
    v.iter().enumerate().map(row).collect()
}

/// For tools/test-switch.ps1. While closed it lists the apps as the next Alt+Tab would show them.
pub fn describe() -> String {
    DESK.with(|d| {
        let hook = if d.hook.borrow().is_some() { "on" } else { "off" };
        let ago = unsafe { GetTickCount() }.wrapping_sub(HEARD.load(Relaxed)); // since the hook was last called
        let s = d.strip.get().filter(|s| s.open.get());
        format!("hook={hook} heard={ago} ") + &s.map_or_else(|| "open=false shown=false selected=-1 icon=0\n".to_string() + &rows(&list(), |_| (0, 0)), |s| s.describe())
    })
}

impl Win for Switcher {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_TIMER if w.0 == SHOW => {
                unsafe {
                    let _ = KillTimer(Some(h), SHOW);
                    SetTimer(Some(h), WATCH, 100, None);
                }
                if down(VK_MENU) {
                    let _ = self.show();
                }
            }
            WM_TIMER if w.0 == WATCH => self.watch(),
            WM_TIMER if w.0 == RETRY => unsafe {
                let _ = KillTimer(Some(h), RETRY);
                // Nothing changed: Windows said no, perhaps because the window was still minimised. Ask once more.
                if self.old.get() != self.new.get() && GetForegroundWindow() == self.old.get() {
                    bring(self.new.get());
                }
            },
            WM_MOUSEMOVE => {
                let p = (self.pos.get().0 + lo(l), self.pos.get().1 + hi(l));
                if self.mouse.replace(p) != p
                    && let Some(i) = self.at(l)
                {
                    self.select(i);
                }
            }
            WM_LBUTTONUP => {
                if let Some(i) = self.at(l) {
                    ON.store(false, Relaxed);
                    self.go(i);
                }
            }
            icons::LOADED => {
                self.icons.loaded(l);
                let _ = self.render();
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use Act::*;

    /// Plays Windows' part: it only counts keys as down that were not hidden from it, and keeps what the program below gets.
    struct Pc {
        want: u8,
        keys: Keys,
        down: Vec<VIRTUAL_KEY>,
        below: Vec<(VIRTUAL_KEY, bool)>,
        acts: Vec<(Act, bool)>,
        start: bool,
    }

    impl Default for Pc {
        fn default() -> Self {
            Self { want: TAB | START | VIEW, keys: Default::default(), down: vec![], below: vec![], acts: vec![], start: false }
        }
    }

    impl Pc {
        fn key(&mut self, k: VIRTUAL_KEY, press: bool) -> &mut Self {
            let is = |a: &[VIRTUAL_KEY]| self.down.iter().any(|d| *d != k && a.contains(d));
            let m = Mods { alt: is(&[VK_LMENU, VK_RMENU]), shift: is(&[VK_LSHIFT, VK_RSHIFT]), ctrl: is(&[VK_LCONTROL]), win: is(&[VK_LWIN, VK_RWIN]), start: self.start };
            let r = self.keys.handle(k, press, self.down.contains(&k), m, self.want);
            if r.mask {
                self.below.extend([(MASK, true), (MASK, false)]);
            }
            self.acts.extend(r.act.map(|a| (a, r.again)));
            if !r.swallow {
                self.down.retain(|d| *d != k);
                if press {
                    self.down.push(k);
                }
                self.below.push((k, press));
            }
            self
        }
        fn press(&mut self, k: VIRTUAL_KEY) -> &mut Self {
            self.key(k, true)
        }
        fn release(&mut self, k: VIRTUAL_KEY) -> &mut Self {
            self.key(k, false)
        }
        fn tap(&mut self, k: VIRTUAL_KEY) -> &mut Self {
            self.press(k).release(k)
        }
        /// What was asked for since the last look, without the repeats of held keys.
        fn acts(&mut self) -> Vec<Act> {
            std::mem::take(&mut self.acts).into_iter().filter(|a| !a.1).map(|a| a.0).collect()
        }
        fn below(&mut self) -> Vec<(VIRTUAL_KEY, bool)> {
            std::mem::take(&mut self.below)
        }
        /// Nothing may stay down anywhere, and the program below never sees one of our keys.
        fn rest(&mut self) {
            assert_eq!((self.keys, self.down.len()), (Keys::default(), 0));
            assert!(!self.below().iter().any(|(k, _)| OURS.contains(k)));
        }
    }

    const ALT: VIRTUAL_KEY = VK_LMENU;
    const HIDDEN_TAB: [(VIRTUAL_KEY, bool); 4] = [(ALT, true), (MASK, true), (MASK, false), (ALT, false)];

    #[test]
    fn a_tap_switches_and_hides_the_tab() {
        let mut p = Pc::default();
        p.press(ALT).tap(VK_TAB).release(ALT);
        assert_eq!(p.acts(), [Next, Go]);
        assert_eq!(p.below(), HIDDEN_TAB); // Alt with something in between, so no menu bar opens
        p.rest();
    }

    #[test]
    fn alt_released_before_tab() {
        let mut p = Pc::default();
        p.press(ALT).press(VK_TAB).release(ALT);
        assert_eq!(p.acts(), [Next, Go]);
        p.press(VK_TAB).release(VK_TAB); // still held for a moment: neither its repeat nor its release gets through
        assert!(p.acts().is_empty());
        assert_eq!(p.below(), HIDDEN_TAB);
        p.rest();
        p.tap(VK_TAB);
        assert_eq!(p.below(), [(VK_TAB, true), (VK_TAB, false)]); // an ordinary Tab again
    }

    #[test]
    fn holding_alt_and_moving_around() {
        let mut p = Pc::default();
        p.press(ALT).tap(VK_TAB).tap(VK_TAB).tap(VK_RIGHT).tap(VK_LEFT);
        p.press(VK_LSHIFT).tap(VK_TAB).tap(VK_TAB).release(VK_LSHIFT).tap(VK_TAB).tap(VK_H).tap(VK_Q).release(ALT);
        assert_eq!(p.acts(), [Next, Next, Right, Left, Back, Back, Next, Hide, Quit, Go]);
        // Shift comes with a key in between too, or Windows would change the keyboard language.
        assert_eq!(p.below()[1..5], [(VK_LSHIFT, true), (MASK, true), (MASK, false), (MASK, true)]);
        p.rest();
    }

    #[test]
    fn a_held_key_repeats() {
        let mut p = Pc::default();
        p.press(ALT).press(VK_TAB).press(VK_TAB).press(VK_TAB);
        assert_eq!(p.acts, [(Next, false), (Next, true), (Next, true)]);
        p.release(VK_TAB).press(VK_Q).press(VK_Q).press(VK_Q); // closing must not go on to the next app
        assert_eq!(p.acts.iter().filter(|a| a.0 == Quit).count(), 1);
        p.release(VK_Q).release(ALT).rest();
    }

    #[test]
    fn escape_cancels() {
        let mut p = Pc::default();
        p.press(ALT).tap(VK_TAB).press(VK_ESCAPE).press(VK_ESCAPE).release(VK_ESCAPE);
        assert_eq!(p.acts(), [Next, Cancel]);
        p.tap(VK_ESCAPE).tap(VK_LEFT); // Escape stays hidden, the arrow belongs to the program below again
        assert!(p.acts().is_empty());
        assert_eq!(p.below(), [(ALT, true), (VK_LEFT, true), (VK_LEFT, false)]);
        p.tap(VK_TAB); // and Tab starts over
        assert_eq!(p.acts(), [Next]);
        p.tap(VK_ESCAPE).release(ALT);
        assert_eq!(p.acts(), [Cancel]);
        assert_eq!(p.below(), [(MASK, true), (MASK, false), (ALT, false)]);
        p.rest();
    }

    #[test]
    fn other_keys_pass_untouched() {
        let mut p = Pc::default();
        let all = [VK_TAB, VK_ESCAPE, VK_LEFT, VK_RIGHT, VK_Q, VK_H, VK_A, VK_F4, VK_SPACE];
        for k in all {
            p.tap(k);
        } // without Alt everything passes
        assert_eq!(p.below().len(), 2 * all.len());
        p.press(ALT);
        for k in &all[1..] {
            p.tap(*k);
        } // Alt without Tab as well
        p.release(ALT);
        assert_eq!(p.below().len(), 2 * all.len());
        p.press(ALT).tap(VK_TAB).tap(VK_A).tap(VK_F4).tap(VK_UP).release(ALT); // and strangers while switching
        assert_eq!(p.acts(), [Next, Go]);
        let below = p.below();
        assert_eq!(below[..3], [(ALT, true), (VK_A, true), (VK_A, false)]);
        assert_eq!(below.len(), 4 + 6);
        for k in [VK_LCONTROL, VK_LWIN] {
            p.press(k).press(ALT).tap(VK_TAB).release(ALT).release(k); // Ctrl+Alt+Tab and Win+Alt+Tab stay with Windows
            assert!(p.acts().is_empty() && p.below().contains(&(VK_TAB, true)));
        }
        p.want = TAB;
        p.press(VK_LWIN).tap(VK_TAB).release(VK_LWIN).tap(VK_LWIN);
        assert!(p.acts().is_empty() && p.below().contains(&(VK_TAB, true)), "not wanted, so Windows gets it");
        p.rest();
    }

    #[test]
    fn windows_and_e_open_files_when_wanted() {
        let mut p = Pc::default();
        p.press(WIN).tap(VK_E).release(WIN);
        assert!(p.acts().is_empty() && p.below().contains(&(VK_E, true)), "not wanted, so Windows gets it");
        p.want |= EXPLORE;
        p.press(WIN).press(VK_E).press(VK_E).release(VK_E).release(WIN);
        assert_eq!((p.acts(), p.below()), (vec![Files], QUIET_WIN.to_vec()));
        p.rest();
        p.press(WIN).press(VK_E).release(WIN).release(VK_E).tap(WIN);
        assert_eq!(p.acts(), [Files, Start]);
        p.below();
        p.tap(VK_E);
        assert_eq!(p.below(), [(VK_E, true), (VK_E, false)]);
        for k in [VK_LCONTROL, VK_LSHIFT, VK_LMENU] {
            p.press(k).press(WIN).tap(VK_E).release(WIN).release(k);
            assert!(p.acts().is_empty() && p.below().contains(&(VK_E, true)));
        }
    }

    const WIN: VIRTUAL_KEY = VK_LWIN;
    const QUIET_WIN: [(VIRTUAL_KEY, bool); 4] = [(WIN, true), (MASK, true), (MASK, false), (WIN, false)];

    #[test]
    fn the_windows_key_on_its_own() {
        let mut p = Pc::default();
        p.tap(WIN);
        assert_eq!((p.acts(), p.below()), (vec![Start], QUIET_WIN.to_vec())); // something in between, so no Start menu
        p.press(WIN).press(WIN).press(WIN).release(WIN); // held down
        assert_eq!(p.acts(), [Start]);
        p.below();
        p.press(WIN).tap(VK_RWIN).release(WIN); // both of them mean nothing
        assert!(p.acts().is_empty());
        p.rest();
    }

    #[test]
    fn windows_shortcuts_stay_with_windows() {
        let mut p = Pc::default();
        for k in [VK_L, VK_E, VK_D, VK_V, VK_LEFT, VK_ESCAPE, VK_SPACE, VK_LSHIFT, VK_LCONTROL, ALT] {
            p.press(WIN).tap(k).release(WIN);
            assert!(p.acts().is_empty(), "{k:?}");
            assert_eq!(p.below(), [(WIN, true), (k, true), (k, false), (WIN, false)], "{k:?}");
            p.press(WIN).press(k).release(WIN).release(k); // let go in the other order
            assert!(p.acts().is_empty(), "{k:?}");
            assert_eq!(p.below(), [(WIN, true), (k, true), (WIN, false), (k, false)], "{k:?}");
        }
        for k in [VK_LCONTROL, VK_LSHIFT, ALT] {
            p.press(k).tap(WIN).release(k);
            assert!(p.acts().is_empty(), "{k:?} was down first");
        }
        p.rest();
        p.tap(WIN);
        assert_eq!(p.acts(), [Start]);
    }

    #[test]
    fn windows_and_tab_show_all_windows() {
        let mut p = Pc::default();
        p.press(WIN).press(VK_TAB).press(VK_TAB).press(VK_TAB).release(VK_TAB).release(WIN);
        assert_eq!((p.acts(), p.below()), (vec![View], QUIET_WIN.to_vec())); // a held Tab counts once, and no Start menu
        p.rest();
        p.press(WIN).tap(VK_TAB).tap(VK_TAB).release(WIN); // on and off again
        assert_eq!(p.acts(), [View, View]);
        p.press(WIN).press(VK_TAB).release(WIN).release(VK_TAB); // let go in the other order
        assert_eq!(p.acts(), [View]);
        p.rest();
        p.press(ALT).tap(VK_TAB).release(ALT).press(WIN).tap(VK_TAB).release(WIN).tap(WIN);
        assert_eq!(p.acts(), [Next, Go, View, Start]);
        p.below();
        p.press(VK_LCONTROL).press(WIN).tap(VK_TAB).release(WIN).release(VK_LCONTROL);
        assert!(p.acts().is_empty() && p.below().contains(&(VK_TAB, true)));
    }

    #[test]
    fn locking_with_the_windows_key_leaves_nothing_behind() {
        let mut p = Pc::default();
        p.press(WIN).press(VK_L); // the releases go to the sign-in screen
        p.down.clear();
        p.below();
        p.tap(VK_TAB).tap(VK_A);
        assert_eq!((p.acts(), p.below().len()), (vec![], 4));
        p.tap(WIN);
        assert_eq!(p.acts(), [Start]);
        p.rest();
        // A Windows key we did not see going down belongs to Windows, with everything that follows.
        let mut p = Pc { down: vec![WIN], ..Default::default() };
        p.tap(VK_TAB).release(WIN);
        assert_eq!((p.acts(), p.below().len()), (vec![], 3));
    }

    #[test]
    fn a_second_alt_key() {
        let mut p = Pc::default();
        p.press(ALT).tap(VK_TAB).tap(VK_RMENU);
        assert_eq!(p.acts(), [Next]); // one Alt is still down
        assert_eq!(p.below(), [(ALT, true), (VK_RMENU, true), (MASK, true), (MASK, false), (VK_RMENU, false)]);
        p.press(VK_RMENU).release(ALT).tap(VK_TAB).release(VK_RMENU);
        assert_eq!(p.acts(), [Next, Go]);
        p.rest();
    }

    #[test]
    fn a_key_that_was_already_down_keeps_its_release() {
        let mut p = Pc::default();
        p.press(VK_LEFT).press(ALT).tap(VK_TAB).press(VK_LEFT).release(VK_LEFT).release(ALT);
        assert_eq!(p.acts(), [Next, Go]);
        assert_eq!(p.below().iter().filter(|k| **k == (VK_LEFT, false)).count(), 1);
        assert!(p.down.is_empty());
    }

    #[test]
    fn missed_and_early_keys() {
        // The release of Alt was not seen (password screen): the next Tab is an ordinary one.
        let mut p = Pc::default();
        p.press(ALT).tap(VK_TAB);
        p.down.clear();
        p.below();
        p.tap(VK_TAB);
        assert_eq!((p.acts(), p.below().len()), (vec![Next], 2));
        // The hook did not see Alt go down: Windows may be switching already, so wait for the next Alt.
        let mut p = Pc { down: vec![ALT], ..Default::default() };
        p.press(ALT).tap(VK_TAB).tap(VK_LEFT).release(ALT);
        assert_eq!((p.acts(), p.below().len()), (vec![], 6));
        p.press(ALT).tap(VK_TAB).release(ALT);
        assert_eq!(p.acts(), [Next, Go]);
        p.rest();
    }

    #[test]
    fn windows_closes_its_own_start_menu() {
        let mut p = Pc { start: true, ..Default::default() };
        p.press(VK_LWIN);
        p.start = false; // it may go before the key is up
        p.release(VK_LWIN);
        assert_eq!(p.acts(), []);
        assert_eq!(p.below(), [(VK_LWIN, true), (VK_LWIN, false)], "nothing in between, or Windows would keep it open");
        p.rest();
        p.tap(VK_LWIN);
        assert_eq!(p.acts(), [Start], "the next one is ours again");
        p.start = true;
        p.press(VK_LWIN).tap(VK_TAB).release(VK_LWIN);
        assert_eq!(p.acts(), [View], "Windows+Tab stays ours");
        p.below();
        p.rest();
    }

    #[test]
    fn only_start_and_its_search_are_start() {
        assert!(is_start(r"c:\windows\systemapps\x\startmenuexperiencehost.exe") && is_start(r"c:\windows\systemapps\y\searchhost.exe"));
        assert!(!is_start(r"c:\windows\explorer.exe") && !is_start(r"c:\startmenuexperiencehost.exe\game.exe") && !is_start(""));
    }

    #[test]
    fn a_click_ends_it_early() {
        let mut p = Pc::default();
        p.press(ALT).tap(VK_TAB);
        p.keys.on = false; // what the main thread does through `ON`
        p.release(ALT);
        assert_eq!(p.acts(), [Next]);
        assert_eq!(p.below(), HIDDEN_TAB);
        p.rest();
    }

    #[test]
    fn numbers_match_the_acts() {
        ACTS.iter().enumerate().for_each(|(i, a)| assert_eq!(*a as usize, i));
    }

    fn win(n: isize) -> HWND {
        HWND(n as *mut _)
    }

    #[test]
    fn last_used_comes_first() {
        let z: Vec<HWND> = [9, 1, 2, 3, 4].map(win).into(); // 9 always stays on top, 4 is minimised
        assert_eq!(order(z.clone(), &[]), z);
        assert_eq!(order(z, &[1, 4, 7, 9].map(win)), [1, 4, 9, 2, 3].map(win)); // 7 has closed
    }

    #[test]
    fn one_icon_per_app() {
        let e = |id: &str| Entry { name: id.into(), id: id.into(), target: String::new() };
        let g = group([("Code", 1), ("Edge", 2), ("code", 3), ("Mail", 4), ("Edge", 5)].into_iter().map(|(i, h)| (e(i), win(h))));
        let got: Vec<(&str, usize)> = g.iter().map(|g| (g.entry.name.as_str(), g.wins.len())).collect();
        assert_eq!(got, [("Code", 2), ("Edge", 2), ("Mail", 1)]);
        assert_eq!(g[0].wins, [1, 3].map(win));
        assert!(group(std::iter::empty()).is_empty());
    }

    #[test]
    fn selection_wraps_around() {
        assert_eq!([first(5, true, false), first(5, false, false), first(5, true, true)], [1, 4, 0]);
        assert_eq!([first(1, true, false), first(1, false, false), next(0, 1, 1, false), next(0, 1, -1, false)], [0; 4]);
        assert_eq!([next(4, 5, 1, false), next(0, 5, -1, false), next(2, 5, 1, true)], [0, 4, 3]);
        assert_eq!([next(4, 5, 1, true), next(0, 5, -1, true)], [4, 0]); // a held key stops at the end
    }

    #[test]
    fn the_strip_always_fits() {
        for (sw, s) in [(1536.0, 1.0), (1920.0, 1.25), (1366.0, 1.0), (3840.0, 2.0)] {
            let mut last = f32::MAX;
            for n in 1..=60 {
                let z = Size::of(n, sw, s);
                assert!(z.w <= sw * 0.94 && z.left >= z.pad && z.left + n as f32 * z.cell <= z.w - z.pad, "{n} apps on {sw}");
                assert!(z.icon >= 16.0 && z.icon < z.cell && z.icon <= last && [z.icon, z.cell, z.left, z.w, z.h].iter().all(|v| v.fract() == 0.0));
                last = z.icon;
                let mid = |i: usize| (z.left + (i as f32 + 0.5) * z.cell) as i32;
                assert!((0..n).all(|i| z.at(mid(i), (z.pad + z.cell / 2.0) as i32, n) == Some(i)));
                assert_eq!((z.at(z.left as i32 - 1, 60, n), z.at(mid(n), 60, n), z.at(mid(0), z.h as i32 - 5, n)), (None, None, None));
            }
        }
        assert_eq!([1, 14].map(|n| Size::of(n, 1536.0, 1.0).icon), [80.0, 80.0]); // full size for as long as it fits
    }
}
