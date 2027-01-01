//! Our own full-screen page over Windows' sign-in screen, on a thread of its own. It looks like the lock screen of Lumra
//! (the drawing is the same file), with a field for the PIN or the password where a Mac has it. Other accounts stand beside
//! the one in the middle. A click on one, or Left and Right, brings it there.
use crate::{HERE, dates, gfx::*, log, page::*, sys, user::User};
use std::{
    cell::RefCell,
    sync::{
        Mutex,
        atomic::{AtomicBool, AtomicIsize, AtomicU32, AtomicUsize, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::*,
        System::{Com::*, SystemInformation::GetLocalTime, Threading::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Vector2;

/// What is typed. Wiped as soon as Windows has it. It has its full size from the start, so it never moves in memory and
/// leaves nothing behind.
static TYPED: Mutex<Vec<u16>> = Mutex::new(Vec::new());
const MOST: usize = 127;
static WORDS: Mutex<String> = Mutex::new(String::new());
static WINDOW: AtomicIsize = AtomicIsize::new(0);
static STARTED: AtomicBool = AtomicBool::new(false);
static WRONG: AtomicU32 = AtomicU32::new(0);
/// Enter was pressed and Windows has not asked for it yet.
pub static SEND: AtomicBool = AtomicBool::new(false);
/// Windows has it, and has not said no.
pub static SENT: AtomicBool = AtomicBool::new(false);
/// Whose PIN or password it is. Windows hands it only to the way to sign in of this account.
pub static WHO: AtomicUsize = AtomicUsize::new(0);
/// Until this sign-in screen ends, only Windows' own is there.
pub static AWAY: AtomicBool = AtomicBool::new(false);
/// Tells Windows to ask our provider again.
static ASK: Mutex<Option<Box<dyn Fn() + Send>>> = Mutex::new(None);

/// What a page that came early still has to know: Windows' window, and who has a PIN. Without the second there is no way to
/// sign in for us.
type Found = (isize, Option<Vec<bool>>);
static FOUND: Mutex<Option<Found>> = Mutex::new(None);

const RESULT: u32 = WM_APP + 1; // 0 is right, 1 is wrong, 2 is anything else
const KNOWN: u32 = WM_APP + 2; // there is something in FOUND
const FRONT: usize = 1; // looks after the front and the clock
const LIVED: usize = 2;
const MOVE: usize = 3; // the shake and the wheel
const PRESS: usize = 4; // Windows' OK button
const BACK: usize = 5;
const WATCH: usize = 6; // no answer
const LEAVE: usize = 7;
const SHAKE: f32 = 0.45; // seconds
/// Marks the keys that we send. When Windows is slow they arrive at our own page.
const OURS: usize = 0x6d61_6373;
/// Windows only answers for another account when something is wrong. Else it goes to that one, which takes its time.
const PATIENCE: Duration = Duration::from_secs(40);

/// Goes up whenever our page does something, which is every half second at least.
static BEATS: AtomicU32 = AtomicU32::new(0);
/// So many looks, half a second apart, without any sign of life are a frozen page.
const FROZEN: u32 = 16;

/// Watches the page from another thread. It counts its own looks and not the time, which jumps when the PC slept.
fn watch() {
    std::thread::spawn(|| {
        let (mut last, mut still) = (BEATS.load(SeqCst), 0);
        while STARTED.load(SeqCst) {
            std::thread::sleep(Duration::from_millis(500));
            let now = BEATS.load(SeqCst);
            still = if now == last { still + 1 } else { 0 };
            last = now;
            if still >= FROZEN && STARTED.load(SeqCst) {
                crate::frozen();
            }
        }
    });
}

pub fn wipe(v: &mut Vec<u16>) {
    v.iter_mut().for_each(|c| unsafe { std::ptr::write_volatile(c, 0) });
    v.clear();
}

pub fn take() -> Vec<u16> {
    let mut t = TYPED.lock().unwrap();
    let mut v = Vec::with_capacity(t.len() + 1); // one more for the zero at the end
    v.extend_from_slice(&t);
    wipe(&mut t);
    v
}

pub fn on_enter(f: Box<dyn Fn() + Send>) {
    *ASK.lock().unwrap() = Some(f);
}

fn ask() {
    if let Some(f) = &*ASK.lock().unwrap() {
        f();
    }
}

fn post(m: u32, w: usize) {
    let h = WINDOW.load(SeqCst);
    if h != 0 {
        let _ = unsafe { PostMessageW(Some(HWND(h as *mut _)), m, WPARAM(w), LPARAM(0)) };
    }
}

/// What stands on the page after an answer. After a yes nothing does: the page stays for seconds while Windows gets the
/// desktop ready.
fn said(status: NTSTATUS, words: &str) -> &str {
    if status.is_ok() { "" } else { words.lines().next().unwrap_or_default() }
}

/// What Windows says about the PIN or the password, with its words for it.
pub fn result(status: NTSTATUS, words: &str) {
    *WORDS.lock().unwrap() = said(status, words).into();
    if status.is_ok() {
        crate::not_stuck();
        ended_in_order();
    } else {
        SENT.store(false, SeqCst);
    }
    let known = matches!(status.0 as u32, 0xc000006d | 0xc000006a); // wrong name or password, wrong password
    // After three wrong ones Windows' own screen goes on. It may want more than a field, such as a new PIN.
    let again = known && WRONG.fetch_add(!status.is_ok() as u32, SeqCst) < 2;
    post(RESULT, if status.is_ok() { 0 } else if again { 1 } else { 2 });
}

/// This sign-in screen ends. After something that Windows did not refuse, somebody is in.
pub fn gone_well() {
    if SENT.load(SeqCst) {
        crate::not_stuck();
    }
    ended_in_order();
}

fn ended_in_order() {
    if !AWAY.load(SeqCst) {
        crate::lived();
    }
}

pub fn hide() {
    post(WM_CLOSE, 0);
}

/// Tells the page what it did not wait for.
pub fn found(owner: HWND, pins: Option<Vec<bool>>) {
    *FOUND.lock().unwrap() = Some((owner.0 as isize, pins));
    post(KNOWN, 0);
}

/// `user` is only asked when there is no page yet, because Windows asks for each account.
pub fn show(owner: HWND, user: impl FnOnce() -> User) {
    if AWAY.load(SeqCst) || STARTED.swap(true, SeqCst) {
        return;
    }
    let user = user();
    if user.first && !crate::comes_first() {
        STARTED.store(false, SeqCst);
        AWAY.store(true, SeqCst);
        return;
    }
    let owner = owner.0 as isize;
    FOUND.lock().unwrap().take();
    watch();
    std::thread::spawn(move || {
        let r = std::panic::catch_unwind(move || run(HWND(owner as *mut _), user));
        let well = matches!(r, Ok(Ok(())));
        log(format!("page ended: {:?}", r.map(|r| r.map_err(|e| e.code())).map_err(|_| "a mistake of ours")));
        WINDOW.store(0, SeqCst);
        PAGE.take();
        wipe(&mut TYPED.lock().unwrap());
        STARTED.store(false, SeqCst);
        if !well {
            AWAY.store(true, SeqCst); // Windows' own goes on
            ask();
        }
    });
}

thread_local! {
    static PAGE: RefCell<Option<Ours>> = const { RefCell::new(None) };
}

struct Ours {
    g: Gfx,
    v: View,
    user: User,
    who: usize, // in the middle
    owner: HWND,
    drawn: String,
    dots: usize,
    since: Instant, // the last key
    busy: Option<Instant>,
    shake: Option<Instant>,
    pressed: bool,  // Windows' OK button, after no answer
    resting: bool,  // Windows' window has the keyboard for a moment
    ours: bool,     // the Enter key that is down is the one that we sent
    tries: u32,     // at Windows' OK button
    done: bool,
    known: bool, // Windows' PIN part is ready
    eager: bool, // Enter was pressed before that
}

/// Places in the field, in points from its middle.
const FIELD: (f32, f32) = (196.0, 30.0);
/// The part of the page that changes while typing: left and right of the middle, and up from the bottom.
const PART: (f32, f32, f32) = (190.0, 92.0, 8.0);
const FIELD_Y: f32 = 62.0; // its middle, up from the bottom
/// The others: how far apart, half the size of their pictures, and how far up those and the names are.
const STEP: f32 = 100.0;
const SMALL: f32 = 19.0;
const SMALL_Y: f32 = 147.0;
const NAME_Y: f32 = 115.0;
const WAY_OUT: &str = "Windows\u{2019} own sign-in (Esc)";

#[derive(PartialEq, Debug)]
enum Hit {
    Go,
    Out,
    Person(usize),
}

impl Ours {
    fn new(g: Gfx, h: HWND, user: User, owner: HWND) -> Result<Self> {
        let who = user.start;
        let v = view(&g, h, &user, who)?;
        let known = user.known;
        Ok(Self { g, v, user, who, owner, drawn: String::new(), dots: 0, since: Instant::now(), busy: None, shake: None, pressed: false, resting: false, ours: false, tries: 0, done: false, known, eager: false })
    }

    fn pin(&self) -> bool {
        self.user.people[self.who].pin
    }

    /// Whether there is something to send. An account may have no password at all, and Windows does not tell.
    fn ready(&self) -> bool {
        self.dots > 0 || self.known && !self.pin()
    }

    /// Brings somebody to the middle. What was typed is not for them.
    fn turn(&mut self, h: HWND, to: usize) -> Result<()> {
        if self.busy.is_some() || self.done || to == self.who || to >= self.user.people.len() {
            return Ok(());
        }
        wipe(&mut TYPED.lock().unwrap());
        WORDS.lock().unwrap().clear();
        (self.who, self.dots, self.shake) = (to, 0, None);
        self.fresh(h)
    }

    /// Everything from the start, for another person or another screen.
    fn fresh(&mut self, h: HWND) -> Result<()> {
        self.v = view(&self.g, h, &self.user, self.who)?;
        self.drawn.clear();
        self.all()
    }

    fn spot(&self) -> (i32, i32, i32, i32) {
        let (s, w, h) = (self.v.s, self.v.page.w, self.v.page.h);
        let half = ((PART.0 * s) as i32).min(w / 2);
        (w / 2 - half, h - (PART.1 * s) as i32, w / 2 + half, h - (PART.2 * s) as i32)
    }

    /// The clock and everything else, when something of it has changed.
    fn all(&mut self) -> Result<()> {
        let date = dates::name(&unsafe { GetLocalTime() }, "ddd MMM d");
        let time = sys::time(&self.user.clock);
        let (bat, net) = (sys::battery(), sys::net());
        let key = format!("{date}|{time}|{bat:?}|{net:?}");
        if self.drawn != key {
            self.v.draw(&self.g, &date, &time, bat, net)?;
            self.drawn = key;
            self.field()?;
        }
        Ok(())
    }

    fn field(&self) -> Result<()> {
        let (s, (l, t, r, b)) = (self.v.s, self.spot());
        let (w, h) = ((r - l) as f32, (b - t) as f32);
        let p = &self.v.page;
        let base: Vec<u32> = (t..b).flat_map(|y| p.px[(y * p.w + l) as usize..(y * p.w + r) as usize].iter().copied()).collect();
        let slide = self.shake.map_or(0.0, |at| {
            let k = (at.elapsed().as_secs_f32() / SHAKE).min(1.0);
            (k * std::f32::consts::TAU * 3.0).sin() * (1.0 - k) * 11.0 * s
        });
        let (cx, cy) = (w / 2.0 + slide, h - (FIELD_Y - PART.2) * s);
        let pic = self.g.sprite(w as i32, h as i32, |rt| unsafe {
            let white = |a: f32| brush(rt, rgba(1.0, 1.0, 1.0, a));
            let (fw, fh) = (FIELD.0 * s, FIELD.1 * s);
            let pill = |grow: f32| D2D1_ROUNDED_RECT {
                rect: rect(cx - fw / 2.0 - grow, cy - fh / 2.0 - grow, cx + fw / 2.0 + grow, cy + fh / 2.0 + grow),
                radiusX: fh / 2.0 + grow,
                radiusY: fh / 2.0 + grow,
            };
            // Glass: a soft shade around it, light inside, and a rim that is bright at the top.
            for i in 1..=4 {
                rt.DrawRoundedRectangle(&pill(i as f32 * s), &brush(rt, rgba(0.0, 0.0, 0.0, 0.05 - 0.01 * i as f32))?, 1.5 * s, None);
            }
            rt.FillRoundedRectangle(&pill(0.0), &brush(rt, rgba(0.0, 0.0, 0.0, 0.10))?);
            rt.FillRoundedRectangle(&pill(0.0), &white(0.20)?);
            let rim = whites(rt, &[(0.0, 0.55), (0.5, 0.16), (1.0, 0.30)], (cx, cy - fh / 2.0), (cx, cy + fh / 2.0))?;
            rt.DrawRoundedRectangle(&pill(-0.5 * s), &rim, s, None);
            let (left, right) = (cx - fw / 2.0 + 14.0 * s, cx + fw / 2.0 - fh / 2.0);
            let ink = white(0.96)?;
            if self.dots == 0 && self.known {
                text(rt, &self.g.font(13.0 * s, 450)?, if self.pin() { "Enter PIN" } else { "Enter Password" }, rect(left + 5.0 * s, cy - fh / 2.0, right, cy + fh / 2.0), &white(0.72)?, Align::Left);
            }
            // The last dots stay in sight when there are too many.
            let (step, end) = (10.5 * s, right - 16.0 * s);
            let over = (left + self.dots as f32 * step - end).max(0.0);
            rt.PushAxisAlignedClip(&rect(left - 2.0 * s, cy - fh, end + 3.0 * s, cy + fh), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            for i in 0..self.dots {
                let x = left + (i as f32 + 0.5) * step - over;
                rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x, Y: cy }, radiusX: 3.6 * s, radiusY: 3.6 * s }, &ink);
            }
            let on = self.since.elapsed().as_millis() / 500 % 2 == 0;
            if self.busy.is_none() && on && !self.done {
                let x = left + self.dots as f32 * step - over + s;
                rt.FillRectangle(&rect(x, cy - 8.0 * s, x + 1.5 * s, cy + 8.0 * s), &ink);
            }
            rt.PopAxisAlignedClip();
            if let Some(at) = self.busy {
                // The turning wheel: eight lines, one after the other bright.
                let first = (at.elapsed().as_millis() / 90) as i32;
                for i in 0..8 {
                    let a = i as f32 * std::f32::consts::TAU / 8.0;
                    let d = |r: f32| Vector2 { X: right + a.sin() * r * s, Y: cy - a.cos() * r * s };
                    let bright = 1.0 - (first - i).rem_euclid(8) as f32 / 9.0;
                    rt.DrawLine(d(3.6), d(7.4), &white(bright)?, 1.9 * s, None);
                }
            } else if self.ready() {
                rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: right, Y: cy }, radiusX: 10.0 * s, radiusY: 10.0 * s }, &white(0.9)?);
                let dark = brush(rt, rgba(0.16, 0.18, 0.24, 1.0))?;
                let at = |x: f32, y: f32| Vector2 { X: right + x * s, Y: cy + y * s };
                for (a, b) in [((-4.4, 0.0), (4.2, 0.0)), ((0.6, -3.8), (4.4, 0.0)), ((0.6, 3.8), (4.4, 0.0))] {
                    rt.DrawLine(at(a.0, a.1), at(b.0, b.1), &dark, 1.7 * s, None);
                }
            }
            let words = WORDS.lock().unwrap().clone();
            let words = if !words.is_empty() { words } else if self.known && !self.pin() && GetKeyState(VK_CAPITAL.0 as i32) & 1 != 0 { "Caps Lock is on".into() } else { String::new() };
            let line = |up: f32, size: f32, words: &str, weight: i32, a: f32| -> Result<()> {
                let y = h - (up - PART.2) * s;
                let f = self.g.font(size * s, weight)?;
                let at = |d: f32| rect(0.0, y - 9.0 * s + d, w, y + 9.0 * s + d);
                text(rt, &f, words, at(s), &brush(rt, rgba(0.0, 0.0, 0.0, a * 0.35))?, Align::Center);
                text(rt, &f, words, at(0.0), &white(a)?, Align::Center);
                Ok(())
            };
            line(36.0, 12.0, &words, 550, 0.95)?;
            line(18.0, 11.0, WAY_OUT, 450, 0.55)
        })?;
        let (ox, oy) = (self.v.main.0 + l, self.v.main.1 + t);
        let c = self.v.surf.canvas();
        c.paste(&base, r - l, ox, oy);
        c.put(&pic, ox as f32, oy as f32, w, h);
        self.v.surf.patch(RECT { left: ox, top: oy, right: ox + r - l, bottom: oy + b - t })
    }

    /// What is at this place.
    fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let s = self.v.s;
        let (x, up) = ((x - self.v.main.0) as f32 - self.v.page.w as f32 / 2.0, (self.v.page.h - (y - self.v.main.1)) as f32);
        if up < 27.0 * s && x.abs() < 90.0 * s {
            Some(Hit::Out)
        } else if (up - FIELD_Y * s).abs() < 15.0 * s && (x - (FIELD.0 - FIELD.1) / 2.0 * s).abs() < 15.0 * s && self.ready() {
            Some(Hit::Go)
        } else if up > (NAME_Y - 9.0) * s && up < (SMALL_Y + SMALL) * s {
            (0..self.user.people.len()).find(|i| *i != self.who && (x - beside(*i, self.who) * s).abs() < SMALL * 1.6 * s).map(Hit::Person)
        } else {
            None
        }
    }
}

/// How far right of the middle this account stands, in points, when `who` is in the middle. The order never changes.
fn beside(i: usize, who: usize) -> f32 {
    (i as f32 - who as f32) * STEP
}

/// A name that fits, with dots at its end when it is too long.
fn short(name: &str, fits: impl Fn(&str) -> bool) -> String {
    let all: Vec<char> = name.chars().collect();
    (0..=all.len()).rev().map(|n| if n == all.len() { name.to_string() } else { all[..n].iter().collect::<String>().trim_end().to_string() + "\u{2026}" }).find(|s| fits(s)).unwrap_or_default()
}

fn view(g: &Gfx, h: HWND, u: &User, who: usize) -> Result<View> {
    let mut v = View::new(g, h, &u.people[who].me, u.wall.as_deref().ok_or(0xff20242c), "")?;
    let (s, w, bottom) = (v.s, v.page.w as f32, v.page.h as f32);
    let f = g.font(12.0 * s, 550)?;
    for (i, p) in u.people.iter().enumerate() {
        let x = w / 2.0 + beside(i, who) * s;
        if i == who || x < STEP / 2.0 * s || x > w - STEP / 2.0 * s {
            continue;
        }
        v.page.face(g, &p.me, x, bottom - SMALL_Y * s, SMALL * s, 0.8)?;
        let name = short(&p.me.name, |n| text_width(g, &f, n).is_ok_and(|w| w <= (STEP - 8.0) * s));
        v.page.white(&Mask::text(g, &name, 12.0 * s, 550, 9.0 * s)?, x, bottom - NAME_Y * s, 0.92, 4.0 * s, 0.6);
    }
    Ok(v)
}

/// Puts our window in front, with the keyboard. Windows' own window lives on another thread, which has it now. While that
/// one waits for its PIN part we must not join it, or we would wait too.
unsafe fn to_front(h: HWND, join: bool) {
    unsafe {
        let front = GetWindowThreadProcessId(GetForegroundWindow(), None);
        let me = GetCurrentThreadId();
        let joined = join && front != 0 && front != me && AttachThreadInput(me, front, true).as_bool();
        let _ = SetForegroundWindow(h);
        let _ = SetFocus(Some(h));
        if joined {
            let _ = AttachThreadInput(me, front, false);
        }
    }
}

fn run(owner: HWND, user: User) -> Result<()> {
    unsafe {
        let start = Instant::now();
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        SetThreadDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        *TYPED.lock().unwrap() = Vec::with_capacity(MOST + 1);
        WORDS.lock().unwrap().clear();
        let hi = HINSTANCE(HERE.load(SeqCst) as *mut _);
        let class = w!("lumra-signin");
        RegisterClassW(&WNDCLASSW { lpfnWndProc: Some(proc), hInstance: hi, lpszClassName: class, hCursor: LoadCursorW(None, IDC_ARROW)?, ..Default::default() });
        // It belongs to Windows' window, so it always lies above it.
        let win = CreateWindowExW(WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW, class, w!("lumra-signin"), WS_POPUP, 0, 0, 0, 0, (!owner.is_invalid()).then_some(owner), None, Some(hi), None)?;
        WINDOW.store(win.0 as isize, SeqCst);
        post(KNOWN, 0); // it may have come before there was a window
        let _ = FONT.set(crate::home().join(crate::names::FONT));
        let g = Gfx::new()?;
        g.use_font("Inter");
        let known = user.known;
        let mut o = Ours::new(g, win, user, owner)?;
        o.all()?;
        PAGE.replace(Some(o));
        let _ = SetWindowPos(win, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
        to_front(win, known);
        let (_, _, w, h) = whole();
        log(format!("page {w} x {h} at {} dpi after {} ms, {} ms after the start, owner {}, in front {}", GetDpiForSystem(), start.elapsed().as_millis(), crate::age(), !owner.is_invalid(), GetForegroundWindow() == win));
        SetTimer(Some(win), FRONT, 500, None);
        SetTimer(Some(win), LIVED, 2000, None);
        let mut m = MSG::default();
        while GetMessageW(&mut m, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&m);
            DispatchMessageW(&m);
        }
        Ok(())
    }
}

const CHOSEN: [&str; 2] = ["Esc", "a click"];

/// Gives the screen back to Windows' own sign-in, until this sign-in screen ends.
fn step_aside(h: HWND, why: &str) {
    log(format!("Windows' own sign-in goes on: {why}"));
    wipe(&mut TYPED.lock().unwrap());
    SEND.store(false, SeqCst);
    AWAY.store(true, SeqCst);
    crate::answered();
    crate::not_stuck();
    ask();
    let _ = unsafe { DestroyWindow(h) };
    if CHOSEN.contains(&why) {
        crate::lived();
    }
}

fn submit(h: HWND, o: &mut Ours) {
    if !o.ready() || o.busy.is_some() || o.done {
        return;
    }
    o.busy = Some(Instant::now());
    if !o.known {
        o.eager = true;
        let _ = o.field();
        unsafe {
            SetTimer(Some(h), MOVE, 45, None);
            SetTimer(Some(h), WATCH, 3000, None);
        }
        return;
    }
    o.pressed = false;
    o.tries = 0;
    WORDS.lock().unwrap().clear();
    let _ = o.field();
    crate::sending();
    WHO.store(o.who, SeqCst);
    SEND.store(true, SeqCst);
    unsafe {
        SetTimer(Some(h), MOVE, 45, None);
        SetTimer(Some(h), WATCH, 3000, None);
    }
    ask();
}

/// Windows' PIN part is ready, so the page that came before it can go on.
fn learn(h: HWND, o: &mut Ours) -> Option<&'static str> {
    let (owner, pins) = FOUND.lock().unwrap().take()?;
    let Some(pins) = pins else { return Some("there is no way to sign in for our page") };
    if o.known {
        return None;
    }
    o.known = true;
    o.user.people.iter_mut().zip(pins).for_each(|(p, pin)| p.pin = pin);
    if owner != 0 {
        // From now on it belongs to Windows' window, so it always lies above it.
        o.owner = HWND(owner as *mut _);
        unsafe {
            SetWindowLongPtrW(h, GWLP_HWNDPARENT, owner);
            let _ = SetWindowPos(h, Some(HWND_TOP), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE);
            to_front(h, true);
        }
    }
    log(format!("the page knows the rest {} ms after the start, in front {}", crate::age(), unsafe { GetForegroundWindow() } == h));
    let _ = o.field();
    if std::mem::take(&mut o.eager) {
        log("enter was there already");
        o.busy = None;
        submit(h, o);
    }
    None
}

/// Windows waits for its OK button behind our page before it takes anything new. This presses it.
unsafe fn press_ok(h: HWND, o: &mut Ours) {
    unsafe {
        o.resting = true;
        o.tries += 1;
        if !(o.tries == 1 && crate::mode() == "own key") {
            to_front(o.owner, true); // for the test the first key comes to us
        }
        let key = |f| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VK_RETURN, dwFlags: f, dwExtraInfo: OURS, ..Default::default() } } };
        let n = SendInput(&[key(KEYBD_EVENT_FLAGS(0)), key(KEYEVENTF_KEYUP)], size_of::<INPUT>() as i32);
        log(format!("pressed Windows' OK: {n}, it was in front {}", GetForegroundWindow() == o.owner));
        SetTimer(Some(h), BACK, 200, None);
    }
}

fn timer(h: HWND, id: usize, o: &mut Ours) -> Option<&'static str> {
    unsafe {
        match id {
            FRONT => {
                let _ = o.all();
                let _ = o.field(); // the blinking line
                // Windows sometimes puts its own window in front again after ours came.
                if !o.resting && GetForegroundWindow() != h {
                    to_front(h, o.known);
                }
            }
            LIVED => {
                let _ = KillTimer(Some(h), LIVED);
                crate::lived();
                if crate::mode() == "freeze" {
                    log("freezing on purpose");
                    loop {
                        std::thread::sleep(Duration::from_secs(1));
                    }
                }
            }
            MOVE => {
                if o.shake.is_some_and(|at| at.elapsed() > Duration::from_secs_f32(SHAKE)) {
                    o.shake = None;
                }
                if o.shake.is_none() && o.busy.is_none() {
                    let _ = KillTimer(Some(h), MOVE);
                }
                let _ = o.field();
            }
            PRESS => {
                let _ = KillTimer(Some(h), PRESS);
                press_ok(h, o);
            }
            BACK => {
                let _ = KillTimer(Some(h), BACK);
                o.resting = false;
                to_front(h, true);
            }
            WATCH => {
                if o.busy.is_none() || o.pressed {
                    let _ = KillTimer(Some(h), WATCH);
                }
                // The first one to sign in takes longer too.
                let slow = o.who != o.user.start || o.user.first;
                if slow && o.busy.is_some_and(|at| at.elapsed() < PATIENCE) {
                    return None;
                }
                if o.busy.is_some() {
                    if o.pressed || slow {
                        return Some("no answer");
                    }
                    o.pressed = true;
                    press_ok(h, o);
                }
            }
            LEAVE => return Some("signed in, but this screen is still here"),
            _ => {}
        }
        None
    }
}

fn answer(h: HWND, what: usize, o: &mut Ours) -> Option<&'static str> {
    unsafe {
        let _ = KillTimer(Some(h), WATCH);
        match what {
            // The page stays until Windows takes the whole sign-in screen away, so nothing flashes up in between.
            0 => {
                o.done = true;
                SetTimer(Some(h), LEAVE, if o.user.first { 25000 } else { 6000 }, None); // Windows gets the desktop ready
            }
            1 => {
                (o.busy, o.dots, o.shake) = (None, 0, Some(Instant::now()));
                SetTimer(Some(h), MOVE, 15, None);
                o.tries = 0;
                SetTimer(Some(h), PRESS, 300, None);
            }
            _ => return Some("it has something to say"),
        }
        None
    }
}

fn key(h: HWND, c: u16, o: &mut Ours) {
    // Our own Enter was for Windows' OK button and must never send anything. Once more, then.
    if c == 13 && std::mem::take(&mut o.ours) {
        log(format!("the key for Windows' OK came to us, try {}", o.tries));
        if o.tries < 5 && !o.done {
            unsafe { SetTimer(Some(h), PRESS, 300, None) };
        }
        return;
    }
    if o.busy.is_some() || o.done {
        return;
    }
    let mut t = TYPED.lock().unwrap();
    match c {
        8 => {
            if let Some(last) = t.last_mut() {
                unsafe { std::ptr::write_volatile(last, 0) };
            }
            t.pop();
        }
        127 => wipe(&mut t), // Ctrl+Backspace
        c if c >= 32 && t.len() < MOST => t.push(c),
        _ => {}
    }
    o.dots = t.len();
    drop(t);
    if c == 13 {
        return submit(h, o);
    }
    o.since = Instant::now();
    WORDS.lock().unwrap().clear();
    let _ = o.field();
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // A mistake of ours must not take the whole sign-in screen down.
    std::panic::catch_unwind(|| unsafe { handle(h, m, w, l) }).unwrap_or_else(|_| {
        step_aside(h, "a mistake of ours");
        LRESULT(0)
    })
}

unsafe fn handle(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    BEATS.fetch_add(1, SeqCst);
    // Not borrowed while our window goes, because that sends messages here again.
    let with = |f: &mut dyn FnMut(&mut Ours) -> Option<&'static str>| {
        let why = PAGE.with(|p| p.try_borrow_mut().ok().and_then(|mut p| p.as_mut().and_then(f)));
        if let Some(why) = why {
            step_aside(h, why);
        }
        LRESULT(0)
    };
    let (x, y) = ((l.0 & 0xffff) as i16 as i32, (l.0 >> 16 & 0xffff) as i16 as i32);
    unsafe {
        match m {
            WM_CHAR if w.0 == 27 => with(&mut |_| Some("Esc")),
            WM_CHAR => with(&mut |o| {
                key(h, w.0 as u16, o);
                None
            }),
            WM_KEYDOWN if w.0 as u16 == VK_RETURN.0 => with(&mut |o| {
                o.ours = GetMessageExtraInfo().0 as usize == OURS;
                None
            }),
            WM_KEYDOWN if matches!(VIRTUAL_KEY(w.0 as u16), VK_LEFT | VK_RIGHT) => with(&mut |o| {
                let to = if w.0 as u16 == VK_LEFT.0 { o.who.checked_sub(1) } else { Some(o.who + 1) };
                to.and_then(|to| o.turn(h, to).err()).map(|_| "it cannot draw that account")
            }),
            WM_LBUTTONDOWN => with(&mut |o| match o.hit(x, y)? {
                Hit::Go => {
                    submit(h, o);
                    None
                }
                Hit::Out => Some("a click"),
                Hit::Person(i) => o.turn(h, i).err().map(|_| "it cannot draw that account"),
            }),
            WM_TIMER => with(&mut |o| timer(h, w.0, o)),
            WM_DISPLAYCHANGE => with(&mut |o| {
                o.fresh(h).err().map(|_| "it cannot draw on this screen")
            }),
            RESULT => with(&mut |o| answer(h, w.0, o)),
            KNOWN => with(&mut |o| learn(h, o)),
            WM_CLOSE => {
                let _ = DestroyWindow(h);
                LRESULT(0)
            }
            WM_DESTROY => {
                PostQuitMessage(0);
                LRESULT(0)
            }
            _ => DefWindowProcW(h, m, w, l),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn typed_text_is_wiped() {
        let mut v: Vec<u16> = "secret".encode_utf16().collect();
        let (p, n) = (v.as_ptr(), v.len());
        wipe(&mut v);
        assert!(v.is_empty() && v.capacity() >= n);
        assert!((0..n).all(|i| unsafe { std::ptr::read_volatile(p.add(i)) } == 0)); // still ours, the memory is not given back
    }

    #[test]
    fn nothing_is_said_after_a_yes() {
        assert_eq!(said(STATUS_SUCCESS, "Try again"), "");
        assert_eq!(said(NTSTATUS(0xc000006d_u32 as i32), "The PIN is incorrect. Try again.\nmore"), "The PIN is incorrect. Try again.");
    }

    #[test]
    fn only_crashes_keep_the_page_away() {
        use crate::names::*;
        let clean = || [STARTS, SENDS, ALONE].iter().for_each(|f| drop(std::fs::remove_file(crate::home().join(f))));
        let after = |end: &dyn Fn()| {
            clean();
            for _ in 0..ENOUGH {
                AWAY.store(false, SeqCst);
                SENT.store(false, SeqCst);
                assert!(crate::may_try());
                end();
            }
            crate::may_try()
        };
        let may_come = [
            after(&|| step_aside(HWND::default(), "Esc")),
            after(&|| result(STATUS_SUCCESS, "")),
            after(&gone_well),
            after(&|| ()),
            after(&|| {
                step_aside(HWND::default(), "a mistake of ours");
                gone_well();
            }),
            after(&|| {
                step_aside(HWND::default(), "a mistake of ours");
                result(STATUS_SUCCESS, "");
            }),
            after(&|| step_aside(HWND::default(), "there is no way to sign in for our page")),
        ];
        use windows::Win32::UI::Shell::{CPUS_UNLOCK_WORKSTATION, ICredentialProvider};
        let mode = crate::home().join(MODE);
        let asked = |how: &str, away: bool| {
            clean();
            std::fs::write(&mode, how).unwrap();
            AWAY.store(away, SeqCst);
            let asked = std::thread::spawn(|| {
                let provider: ICredentialProvider = crate::provider::Provider::default().into();
                unsafe { provider.SetUsageScenario(CPUS_UNLOCK_WORKSTATION, 0) }.is_err()
            });
            (asked.join().unwrap(), crate::home().join(STARTS).exists())
        };
        let after_esc = asked("on", true);
        let without_the_pin_part = asked("pin", false);
        std::fs::remove_file(&mode).unwrap();
        clean();
        AWAY.store(false, SeqCst);
        assert_eq!((may_come, after_esc, without_the_pin_part), ([true, true, true, false, false, false, false], (true, false), (true, false)));
    }

    #[test]
    fn long_names_end_in_dots() {
        let fits = |n: usize| move |s: &str| s.chars().count() <= n;
        assert_eq!(short("Public", fits(6)), "Public");
        assert_eq!(short("Somebody Else", fits(10)), "Somebody\u{2026}"); // no space before the dots
        assert_eq!(short("\u{e9}\u{1f600}abc", fits(3)), "\u{e9}\u{1f600}\u{2026}");
        assert_eq!(short("abc", fits(0)), "");
    }

    #[test]
    fn the_order_of_the_accounts_stays() {
        assert_eq!([0, 1, 2].map(|i| beside(i, 0)), [0.0, STEP, 2.0 * STEP]);
        assert_eq!([0, 1, 2].map(|i| beside(i, 1)), [-STEP, 0.0, STEP]);
    }

    /// Whoever runs this, and the names in OTHERS=Public,Guest.
    fn somebody() -> User {
        let one = |sid: String, shown: &str, pin| crate::user::Account { sid, name: String::new(), shown: shown.into(), pin };
        let mut all = vec![one(std::env::var("SID").unwrap(), &std::env::var("SHOWN").unwrap_or("Test User".into()), true)];
        all.extend(std::env::var("OTHERS").iter().flat_map(|o| o.split(',')).map(|n| one("nobody".into(), n, false)));
        User::read(&all, 0, false)
    }

    /// How long the page takes on this PC, without showing it: SID=S-1-5-... cargo test --release speed -- --ignored --nocapture
    #[test]
    #[ignore]
    fn speed() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let _ = FONT.set("../assets/Inter.ttf".into());
            for _ in 0..3 {
                let start = Instant::now();
                let user = somebody();
                let read = start.elapsed();
                let h = CreateWindowExW(WS_EX_LAYERED, w!("Static"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap();
                let g = Gfx::new().unwrap();
                g.use_font("Inter");
                let mut o = Ours::new(g, h, user, HWND::default()).unwrap();
                o.all().unwrap();
                let whole = start.elapsed();
                let key = Instant::now();
                for n in 0..100 {
                    o.dots = n % 8;
                    o.field().unwrap();
                }
                println!("read {read:.0?}, page complete after {whole:.0?}, one key {:.2?}", key.elapsed() / 100);
                let _ = DestroyWindow(h);
            }
        }
    }

    /// Draws the page for whoever runs this, at the size of the screen, without showing it:
    /// SID=S-1-5-... cargo test picture -- --ignored
    #[test]
    #[ignore]
    fn picture() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
            let _ = FONT.set("../assets/Inter.ttf".into());
            let h = CreateWindowExW(WS_EX_LAYERED, w!("Static"), None, WS_POPUP, 0, 0, 0, 0, None, None, None, None).unwrap();
            let g = Gfx::new().unwrap();
            g.use_font("Inter");
            let mut o = Ours::new(g, h, somebody(), HWND::default()).unwrap();
            for (name, dots, busy, words) in [("empty", 0, false, ""), ("typed", 6, false, ""), ("many", 40, false, ""), ("busy", 6, true, ""), ("wrong", 0, false, "The PIN is incorrect. Try again."), ("other", 0, false, "")] {
                if name == "other" {
                    o.busy = None;
                    o.turn(h, 1).unwrap();
                }
                (o.dots, o.busy) = (dots, busy.then(Instant::now));
                *WORDS.lock().unwrap() = words.into();
                o.drawn.clear();
                o.all().unwrap();
                let (_, _, w, _) = whole();
                let px = o.v.surf.pixels();
                let mut f = format!("P7\nWIDTH {w}\nHEIGHT {}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n", px.len() as i32 / w).into_bytes();
                f.extend(px.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8, (p >> 24) as u8]));
                std::fs::write(format!("target/page-{name}.pam"), f).unwrap();
            }
        }
    }
}
