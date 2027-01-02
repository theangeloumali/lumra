//! A banner at the top right for each notification that has just arrived, as on a Mac, in place of Windows' own (hush.rs).
//! Off, this costs nothing. On, a thread sleeps until Windows writes something down, and there are only windows while there
//! are banners. What a notification says stays in memory, and only as long as its banner is there.
use crate::{
    badge,
    app::app,
    card::{self, Kit, M, W},
    center::{ease, way},
    full,
    gfx::*,
    glass::Glass,
    hush,
    icons::{self, Icons, LOADED},
    lock,
    notes::{self, News, Note},
    pace::Pace,
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    path::PathBuf,
    rc::Rc,
    sync::Arc,
    time::{Duration, Instant, SystemTime},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::*, ID2D1RenderTarget},
        Storage::FileSystem::*,
        System::Threading::*,
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Matrix3x2;

const STEP: u32 = WM_APP + 2; // the next screen refresh, see pace.rs
const END: usize = 1; // timer: the time of a banner is over
const THERE: usize = 2; // timer: is the mouse still on it?

const STAYS: f32 = 5.0; // seconds
const AFTER: f32 = 2.0; // at least, once the mouse has left
const MOST: usize = 3; // banners at once
const GAP: f32 = 8.0;
const IN: f32 = 0.34;
const OUT: f32 = 0.22;
const FAR: f32 = 70.0; // dragged this far to the right, it goes

/// One banner: the last notification of an app, and how many came with it.
struct Item {
    key: usize,
    note: Note,
    ids: Vec<u32>,
    lines: u32,
    left: f32,  // seconds
    slide: f32, // 0 = beyond the edge of the screen, 1 = in place
    y: f32,
    drag: f32,
    out: bool,
}

impl Item {
    /// Edges that show below it.
    fn stack(&self) -> usize {
        (self.ids.len() - 1).min(2)
    }
    fn tall(&self) -> f32 {
        card::tall(self.lines) + 6.0 * self.stack() as f32
    }
    fn x(&self) -> f32 {
        (1.0 - ease(self.slide)) * W + self.drag
    }
}

/// The banners from the top down, without their windows. All before scaling.
#[derive(Default)]
struct Queue {
    items: Vec<Item>,
    keys: usize,
    over: Option<usize>, // the mouse is on this one, so all of them stay
    held: Option<usize>, // and drags it
}

impl Queue {
    /// A new one takes the place at the top. An app has one banner, which shows its last notification.
    fn add(&mut self, note: Note, lines: u32) {
        if let Some(i) = self.items.iter_mut().find(|i| !i.out && i.note.app == note.app) {
            i.ids.push(note.id);
            (i.note, i.lines, i.left) = (note, lines, STAYS);
            return;
        }
        self.keys += 1;
        self.items.insert(0, Item { key: self.keys, ids: vec![note.id], note, lines, left: STAYS, slide: 0.0, y: 0.0, drag: 0.0, out: false });
        self.items.iter_mut().filter(|i| !i.out).skip(MOST).for_each(|i| i.out = true);
        self.items.retain(|i| !i.out || i.slide > 0.0); // one that nobody has seen yet need not slide out
    }

    /// What is not on Windows' list any more was cleared somewhere else.
    fn keep(&mut self, ids: &HashSet<u32>) {
        for i in &mut self.items {
            i.out |= !ids.contains(&i.note.id);
            i.ids.retain(|n| ids.contains(n) || *n == i.note.id);
        }
    }

    fn at(&mut self, key: usize) -> Option<&mut Item> {
        self.items.iter_mut().find(|i| i.key == key && !i.out)
    }

    fn send(&mut self, key: usize) {
        if let Some(i) = self.at(key) {
            i.out = true;
        }
        self.leave();
    }

    fn leave(&mut self) {
        (self.over, self.held) = (None, None);
        self.items.iter_mut().for_each(|i| i.left = i.left.max(AFTER));
    }

    /// `t` seconds go by. Movement goes on where it was when a picture came late, so it never jumps.
    fn pass(&mut self, t: f32) {
        let step = t.min(0.034);
        let near = |from: f32, to: f32| if (to - from).abs() < 0.3 { to } else { to + (from - to) * (-14.0 * step).exp() };
        let (rest, held) = (self.over.is_some() || self.held.is_some(), self.held);
        let mut y = 0.0;
        for i in &mut self.items {
            if i.out {
                i.slide = (i.slide - step / OUT).max(0.0);
                continue;
            }
            if i.slide >= 1.0 && !rest {
                i.left -= t;
                i.out = i.left <= 0.0;
            }
            i.slide = (i.slide + step / IN).min(1.0);
            i.y = near(i.y, y);
            y += i.tall() + GAP;
            if held != Some(i.key) {
                i.drag = near(i.drag, 0.0);
            }
        }
        self.items.retain(|i| !i.out || i.slide > 0.0);
        // Nobody tells that the mouse has left when the banner under it goes.
        let gone = |k: Option<usize>| k.is_some_and(|k| !self.items.iter().any(|i| i.key == k && !i.out));
        if gone(self.over) || gone(self.held) {
            self.leave();
        }
    }

    fn moving(&self) -> bool {
        let mut y = 0.0;
        self.items.iter().any(|i| {
            let there = i.y == y;
            y += i.tall() + GAP;
            i.out || i.slide < 1.0 || !there || i.drag != 0.0 && self.held != Some(i.key)
        })
    }

    /// Seconds until the next one has to go.
    fn wait(&self) -> Option<f32> {
        if self.over.is_some() || self.held.is_some() { None } else { self.items.iter().map(|i| i.left.max(0.0)).reduce(f32::min) }
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Card,
    Cross,
}

/// The place of the card in its window.
fn place(i: &Item) -> D2D_RECT_F {
    rect(M, M, W - M, M + card::tall(i.lines))
}

fn hit(i: &Item, x: f32, y: f32) -> Option<Hit> {
    let on = |r: D2D_RECT_F| x >= r.left && x < r.right && y >= r.top && y < r.bottom;
    if on(card::cross_at(&place(i))) { Some(Hit::Cross) } else { on(place(i)).then_some(Hit::Card) }
}

/// Text and edges of a banner. The window begins at `at`, in pixels.
fn face(rt: &ID2D1RenderTarget, kit: &Kit, s: f32, at: (f32, f32), i: &Item, hover: Option<Hit>) -> Result<()> {
    let r = place(i);
    unsafe { rt.SetTransform(&Matrix3x2::translation((at.0 + r.left * s).round(), (at.1 + r.top * s).round())) };
    kit.sheet(&r, i.stack())?;
    if hover == Some(Hit::Card) {
        kit.hot(&r);
    }
    kit.note(&r, &i.note, i.lines, if hover.is_some() { i.ids.len() - 1 } else { 0 })?;
    unsafe { rt.SetTransform(&Matrix3x2::identity()) };
    Ok(())
}

/// What lies on top of it.
fn over(g: &Gfx, to: &Canvas, s: f32, light: bool, at: (f32, f32), i: &Item, hover: Option<Hit>, icon: impl FnOnce(&Canvas, f32, f32, f32)) -> Result<()> {
    let r = place(i);
    let (x, y) = card::icon_at(&r);
    icon(to, at.0 + x * s, at.1 + y * s, card::ICON * s);
    match hover {
        Some(h) => card::cross(g, to, (at.0 + r.left * s, at.1 + r.top * s), s, light, h == Hit::Cross),
        None => Ok(()),
    }
}

struct Press {
    x: i32, // on the screen
    since: Instant,
    on: Option<Hit>,
    drag: Option<f32>,
}

/// The window of one banner.
struct Pane {
    key: usize,
    hwnd: HWND,
    glass: Glass,
    icons: Icons,
    asked: Cell<bool>, // Windows has answered about the icon
    surf: RefCell<Option<Surface>>,
    at: Cell<(i32, i32)>,
    hover: Cell<Option<Hit>>,
    press: RefCell<Option<Press>>,
    wheel: Cell<i32>,
}

/// Where the first card begins: a little below the menu bar.
fn top() -> f32 {
    let a = app();
    a.bar.get().map_or(4.0 * a.scale, |b| b.bottom() as f32) + 4.0 * a.scale
}

impl Pane {
    fn new(key: usize) -> Result<Rc<Self>> {
        let hwnd = create(w!("lumra banner"), false)?;
        let glass = Glass::new(&app().compose).and_then(|g| g.liquid(crate::glass::Kind::Text)).inspect_err(|_| destroy(hwnd))?;
        let p = Rc::new(Self { key, hwnd, glass, icons: Icons::new(hwnd), asked: Default::default(), surf: Default::default(), at: Default::default(), hover: Default::default(), press: Default::default(), wheel: Default::default() });
        attach(hwnd, p.clone());
        Ok(p)
    }

    fn draw(&self, i: &Item) -> Result<()> {
        let a = app();
        let (s, light) = (a.scale, a.light());
        let (w, h) = ((W * s).ceil() as i32, ((i.tall() + 2.0 * M) * s).ceil() as i32);
        if self.surf.borrow().as_ref().is_none_or(|f| f.h != h) {
            *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, w, h)?);
        }
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        self.icons.want(&i.note.app, (card::ICON * s) as i32);
        a.tint(&self.glass)?;
        self.at.set(self.spot(i));
        let (x, y) = self.at.get();
        self.glass.place(x, y, w, h, 0.0)?;
        self.glass.panes(&card::panes(&place(i), i.stack(), a.corner(), s), false)?;
        let hover = self.hover.get();
        surf.draw(|rt| face(rt, &Kit::new(rt, &a.gfx, s, light, a.corner())?, s, (0.0, 0.0), i, hover))?;
        over(&a.gfx, &surf.canvas(), s, light, (0.0, 0.0), i, hover, |to, x, y, n| {
            let there = self.icons.ready(to, &i.note.app, x, y, n);
            if !there && !self.asked.get() {
                self.icons.paint(to, "", x, y, n); // an empty tile until it is there
            } else if !there && let Ok(p) = a.gfx.sprite(n as i32, n as i32, |rt| icons::bell(rt, &a.gfx, n, light)) {
                to.put(&p, x, y, n, n);
            }
        })?;
        surf.present(x, y, 255)
    }

    fn spot(&self, i: &Item) -> (i32, i32) {
        let (a, s) = (app(), app().scale);
        let dock = (1.0 - ease(i.slide)) * (a.sw - a.right()) as f32; // it comes from behind a dock at the right, and stays beside it
        (a.right() - (W * s).ceil() as i32 + (i.x() * s + dock).round() as i32, (top() + (i.y - M) * s).round() as i32)
    }

    fn go(&self, i: &Item) {
        let (x, y) = self.spot(i);
        if self.at.replace((x, y)) != (x, y) {
            if let Some(f) = self.surf.borrow().as_ref() {
                let _ = f.present(x, y, 255);
            }
            let _ = self.glass.go(x, y);
        }
    }

    /// In front of everything, but behind a panel of ours that is open. Such a panel has the keyboard, and its glass is the
    /// next window below it.
    fn show(&self) {
        self.glass.show(true);
        let both = [self.hwnd, self.glass.hwnd];
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
            stack(&both);
            let front = GetForegroundWindow();
            if GetWindowThreadProcessId(front, None) == GetCurrentThreadId() && let Ok(glass) = GetWindow(front, GW_HWNDNEXT) {
                stack_at(glass, &both);
            }
        }
    }
}

impl Win for Pane {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let host = HOST.with_borrow(|h| h.clone())?;
        let s = app().scale;
        let on = |l: LPARAM| host.queue.borrow().items.iter().find(|i| i.key == self.key).and_then(|i| hit(i, lo(l) as f32 / s, hi(l) as f32 / s));
        let drag = |x: i32| (self.at.get().0 + lo(l) - x) as f32 / s;
        match m {
            LOADED => {
                self.icons.loaded(l);
                self.asked.set(true);
                host.redraw(self.key);
            }
            WM_MOUSEACTIVATE => return Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_MOUSEMOVE if w.0 & 1 != 0 && self.press.borrow().is_some() => {
                let d = self.press.borrow_mut().as_mut().and_then(|p| {
                    let d = drag(p.x);
                    if p.drag.is_some() || d.abs() > 5.0 {
                        p.drag = Some(if d < 0.0 { (d * 0.2).max(-12.0) } else { d }); // it only gives way to the right
                    }
                    p.drag
                });
                if let Some(d) = d {
                    host.drag(self.key, d);
                }
            }
            WM_MOUSEMOVE => {
                let p = on(l);
                if self.hover.replace(p) != p {
                    host.over(self.key, p.is_some());
                    host.redraw(self.key);
                    unsafe {
                        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
                    }
                }
            }
            WM_MOUSELEAVE => self.left(&host),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                *self.press.borrow_mut() = Some(Press { x: self.at.get().0 + lo(l), since: Instant::now(), on: on(l), drag: None });
                unsafe { SetCapture(h) };
            }
            WM_LBUTTONUP => {
                let Some(p) = self.press.take() else { return None };
                let _ = unsafe { ReleaseCapture() };
                match p.drag {
                    Some(d) => host.let_go(self.key, d > FAR || d > 20.0 && d / p.since.elapsed().as_secs_f32().max(0.01) > 500.0),
                    None if p.on.is_some() && on(l) == p.on => host.click(self.key, p.on == Some(Hit::Cross)),
                    None => {}
                }
            }
            WM_CAPTURECHANGED => {
                if self.press.take().is_some_and(|p| p.drag.is_some()) {
                    host.let_go(self.key, false);
                }
            }
            WM_MOUSEHWHEEL => {
                // Two fingers on the touchpad. Which way counts as right depends on a setting of the touchpad, so both do.
                self.wheel.set(self.wheel.get() + (w.0 >> 16) as i16 as i32);
                if self.wheel.get().abs() >= 120 {
                    host.let_go(self.key, true);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

impl Pane {
    fn left(&self, host: &Host) {
        if self.hover.take().is_some() {
            host.over(self.key, false);
            host.redraw(self.key);
        }
    }
}

/// All banners that are there. It has a window that is never shown, for its timers.
struct Host {
    hwnd: HWND,
    pace: Pace,
    queue: RefCell<Queue>,
    panes: RefCell<Vec<Rc<Pane>>>,
    last: Cell<Instant>,
}

thread_local! {
    static HOST: RefCell<Option<Rc<Host>>> = const { RefCell::new(None) };
    static WATCH: RefCell<Option<Watch>> = const { RefCell::new(None) };
}

impl Host {
    fn get() -> Result<Rc<Self>> {
        if let Some(h) = HOST.with_borrow(|h| h.clone()) {
            return Ok(h);
        }
        let hwnd = create(w!("lumra banners"), false)?;
        let h = Rc::new(Self { hwnd, pace: Pace::new(hwnd, STEP), queue: Default::default(), panes: Default::default(), last: Cell::new(Instant::now()) });
        attach(hwnd, h.clone());
        HOST.set(Some(h.clone()));
        Ok(h)
    }

    fn add(&self, new: Vec<Note>) -> Result<()> {
        let a = app();
        let small = card::small(&a.gfx, 1.0)?;
        self.pass();
        for n in new {
            let lines = card::lines(&a.gfx, &small, &n);
            self.queue.borrow_mut().add(n, lines);
        }
        let keys: Vec<usize> = self.queue.borrow().items.iter().map(|i| i.key).collect();
        for k in keys {
            let there = self.pane(k).is_some();
            if !there {
                let p = Pane::new(k)?;
                self.panes.borrow_mut().push(p);
            }
            self.redraw(k);
            if let Some(p) = self.pane(k).filter(|_| !there) {
                p.show();
            }
        }
        self.arrange();
        Ok(())
    }

    fn pane(&self, key: usize) -> Option<Rc<Pane>> {
        self.panes.borrow().iter().find(|p| p.key == key).cloned()
    }

    fn redraw(&self, key: usize) {
        if let (Some(p), Some(i)) = (self.pane(key), self.queue.borrow().items.iter().find(|i| i.key == key)) {
            let _ = p.draw(i);
        }
    }

    fn pass(&self) {
        let t = self.last.replace(Instant::now()).elapsed().as_secs_f32();
        self.queue.borrow_mut().pass(t);
    }

    /// Moves every window to where its banner is now. After the last banner everything goes.
    fn arrange(&self) {
        let gone: Vec<Rc<Pane>> = {
            let q = self.queue.borrow();
            let mut panes = self.panes.borrow_mut();
            for i in &q.items {
                if let Some(p) = panes.iter().find(|p| p.key == i.key) {
                    p.go(i);
                }
            }
            let (stay, gone) = panes.drain(..).partition(|p| q.items.iter().any(|i| i.key == p.key));
            *panes = stay;
            gone
        };
        gone.iter().for_each(|p| destroy(p.hwnd));
        if self.panes.borrow().is_empty() {
            return clear();
        }
        let q = self.queue.borrow();
        self.pace.set(q.moving());
        match q.wait().filter(|_| !q.moving()) {
            Some(t) => _ = unsafe { SetTimer(Some(self.hwnd), END, (t * 1000.0) as u32 + 1, None) },
            None => _ = unsafe { KillTimer(Some(self.hwnd), END) },
        }
    }

    fn over(&self, key: usize, on: bool) {
        self.pass();
        if on {
            self.queue.borrow_mut().over = Some(key);
            unsafe { SetTimer(Some(self.hwnd), THERE, 1000, None) };
        } else {
            let mut q = self.queue.borrow_mut();
            if q.over == Some(key) {
                q.leave(); // otherwise it is on another one already
                let _ = unsafe { KillTimer(Some(self.hwnd), THERE) };
            }
        }
        self.arrange();
    }

    fn drag(&self, key: usize, d: f32) {
        self.pass();
        let mut q = self.queue.borrow_mut();
        if let Some(i) = q.at(key) {
            i.drag = d;
            q.held = Some(key);
        }
        drop(q);
        self.arrange();
    }

    fn let_go(&self, key: usize, away: bool) {
        self.pass();
        if away {
            self.queue.borrow_mut().send(key);
        } else {
            self.queue.borrow_mut().held = None;
        }
        self.arrange();
    }

    /// The cross clears what the banner stands for. A click anywhere else opens the app, as in Notification Center.
    fn click(&self, key: usize, cross: bool) {
        let Some((app, id, ids)) = self.queue.borrow_mut().at(key).map(|i| (i.note.app.clone(), i.note.id, i.ids.clone())) else { return };
        let go = if cross { None } else { way(&app) };
        if cross {
            look(ids);
        } else if go.is_some() {
            look(vec![id]);
        }
        self.let_go(key, true);
        if let Some(go) = go {
            go();
        }
    }
}

impl Win for Host {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, _: LPARAM) -> Option<LRESULT> {
        match m {
            STEP => {
                self.pace.done(); // first, so that no way out of here can forget it
                self.pass();
                self.arrange();
            }
            WM_TIMER if w.0 == END => {
                self.pass();
                self.arrange();
            }
            WM_TIMER if w.0 == THERE => {
                // Windows does not always tell when the mouse has left a window that moved.
                let mut p = POINT::default();
                let there = unsafe { GetCursorPos(&mut p).map(|_| WindowFromPoint(p)) }.unwrap_or_default();
                let lost: Vec<_> = self.panes.borrow().iter().filter(|p| p.hwnd != there).cloned().collect();
                lost.iter().for_each(|p| p.left(self));
                if self.panes.borrow().iter().all(|p| p.hover.get().is_none()) {
                    let _ = unsafe { KillTimer(Some(h), THERE) };
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

/// All banners go at once, and everything they needed.
pub fn clear() {
    if let Some(h) = HOST.take() {
        h.pace.set(false);
        h.panes.take().iter().for_each(|p| destroy(p.hwnd));
        destroy(h.hwnd);
    }
}

/// Windows changed its colours.
pub fn relook() {
    if let Some(h) = HOST.with_borrow(|h| h.clone()) {
        let all = h.panes.borrow().clone();
        for p in all {
            p.icons.renew();
            h.redraw(p.key);
        }
    }
}

/// Tells the main window when something changes in the folder where Windows keeps its list. Sleeps until then.
struct Eye(Arc<Bell>);
struct Bell(isize);

impl Drop for Bell {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(HANDLE(self.0 as *mut _)) };
    }
}
impl Drop for Eye {
    fn drop(&mut self) {
        let _ = unsafe { SetEvent(HANDLE(self.0.0 as *mut _)) };
    }
}

impl Eye {
    fn new(folder: PathBuf, main: HWND) -> Option<Self> {
        let stop = Arc::new(Bell(unsafe { CreateEventW(None, true, false, None) }.ok()?.0 as isize));
        let (end, main) = (stop.clone(), main.0 as isize);
        let run = move || unsafe {
            let Ok(seen) = FindFirstChangeNotificationW(&HSTRING::from(folder.as_path()), false, FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE) else { return };
            while WaitForMultipleObjects(&[HANDLE(end.0 as *mut _), seen], false, INFINITE).0 == WAIT_OBJECT_0.0 + 1 {
                let _ = PostMessageW(Some(HWND(main as *mut _)), crate::NOTES, WPARAM(2), LPARAM(0));
                std::thread::sleep(Duration::from_millis(100)); // it writes several times for one notification
                if FindNextChangeNotification(seen).is_err() {
                    break;
                }
            }
            let _ = FindCloseChangeNotification(seen);
        };
        std::thread::Builder::new().stack_size(64 * 1024).spawn(run).ok()?;
        Some(Self(stop))
    }
}

/// What is known of Windows' list. There is one while banners or the badges on the dock are switched on.
struct Watch {
    banners: bool,
    known: Option<HashSet<u32>>, // not yet, or the numbers of all notifications that are there
    calm: Calm,
    asking: bool,
    again: bool,           // something changed while it was asking
    remove: Vec<u32>,      // and these have to go
    looks: u32,
    ticks: u32,
    _eye: Option<Eye>,
}

type Stamp = [Option<SystemTime>; 3];

/// When it is worth asking Windows for its list. Asking makes Windows write to its files itself, so only what changes after an
/// answer counts, or every look would bring the next one.
#[derive(Default)]
struct Calm {
    stamp: Stamp,     // how the files were once Windows had written the traces of our last look
    more: bool,       // one more look after a change: something may have come during the first one, and look like our traces
    vain: u32,        // how many changes in a row were nothing for us
    last: Option<Instant>,
}

impl Calm {
    /// `ago` is how long the last look is ago.
    fn due(&self, now: &Stamp, ago: Duration) -> bool {
        let wait = Duration::from_secs(1 << self.vain.min(3)); // in case other programs make Windows write all the time
        (self.more || *now != self.stamp) && (self.vain == 0 || ago >= wait)
    }

    fn worth(&self) -> bool {
        self.due(&notes::stamp(), self.last.map_or(Duration::MAX, |l| l.elapsed()))
    }

    /// A look begins, because of a change or for another reason.
    fn begin(&mut self, now: &Stamp) {
        let change = *now != self.stamp;
        if !change && !self.more {
            self.vain = 0; // nobody made Windows write for a while
        }
        (self.more, self.last) = (change, Some(Instant::now()));
    }

    /// It brought something, or not.
    fn end(&mut self, found: bool) {
        self.vain = if found { 0 } else { self.vain + self.more as u32 };
    }
}

/// Switches banners and badges on or off, as the settings say.
pub fn apply() {
    let (on, badges) = (app().cfg().b("notifications.banners", false), badge::apply());
    if !on && !badges {
        return stop();
    }
    let was = WATCH.with_borrow(|w| w.as_ref().map(|w| w.banners));
    if was == Some(on) {
        return;
    }
    hush::want(on);
    if !on {
        clear();
    }
    if was.is_some() {
        WATCH.with_borrow_mut(|w| w.iter_mut().for_each(|w| w.banners = on));
        return look(vec![]);
    }
    WATCH.set(Some(Watch { banners: on, known: None, calm: Default::default(), asking: false, again: false, remove: vec![], looks: 0, ticks: 0, _eye: Eye::new(notes::place(), app().main) }));
    look(vec![]);
}

/// Windows shows its own banners again.
pub fn stop() {
    WATCH.take();
    clear();
    hush::want(false);
}

/// Asks Windows for its list, after removing these from it. The answer comes to `heard`. One question at a time, or an old
/// answer could come last.
fn look(remove: Vec<u32>) {
    WATCH.with_borrow_mut(|w| {
        let Some(w) = w else { return };
        w.remove.extend(remove);
        if w.asking {
            w.again = true;
            return;
        }
        (w.asking, w.again) = (true, false);
        w.calm.begin(&notes::stamp());
        w.looks += 1;
        notes::news(app().main, w.known.clone(), std::mem::take(&mut w.remove), w.banners); // badges alone are no reason to ask the user
    })
}

/// Something changed in the folder, perhaps only because of us. If it is too early for a look, `tick` comes back to it.
pub fn nudge() {
    if WATCH.with_borrow(|w| w.as_ref().is_some_and(|w| !w.asking && w.calm.worth())) {
        look(vec![]);
    }
}

/// Windows has written all it writes because of our look, and this is how its files are now.
pub fn settled(stamp: Stamp) {
    let again = WATCH.with_borrow_mut(|w| {
        let Some(w) = w else { return false };
        (w.asking, w.calm.stamp) = (false, stamp);
        w.again
    });
    if again {
        look(vec![]);
    }
}

/// Every two seconds. Only looks at the times of the files, and once a minute at the list itself, in case Windows keeps it
/// somewhere else one day.
pub fn tick() {
    let due = WATCH.with_borrow_mut(|w| {
        let Some(w) = w else { return false };
        w.ticks += 1;
        !w.asking && (w.ticks % 30 == 0 || w.calm.worth() || w.calm.stamp == [None; 3])
    });
    if due {
        look(vec![]);
    }
    hush::keep(false);
    if HOST.with_borrow(|h| h.is_some()) && !welcome() {
        clear();
    }
}

/// No banners over a full screen or in a recording, for nobody, and while the whole list is open.
fn welcome() -> bool {
    !full::busy() && !lock::locked() && !app().center.get().is_some_and(|c| c.open.get())
}

/// Windows answered, or refused to.
pub fn heard(news: Option<News>) {
    let there = WATCH.with_borrow_mut(|w| {
        let Some(w) = w else { return false };
        let ids = news.as_ref().map(|n| n.ids.clone());
        w.calm.end(w.known != ids);
        w.known = ids;
        true
    });
    if !there {
        return; // switched off meanwhile
    }
    let Some(news) = news else { return badge::heard(vec![]) };
    badge::heard(news.waiting);
    if let Some(h) = HOST.with_borrow(|h| h.clone()) {
        h.pass();
        h.queue.borrow_mut().keep(&news.ids);
        h.arrange();
    }
    if !news.new.is_empty() && welcome() && Host::get().and_then(|h| h.add(news.new)).is_err() {
        clear();
    }
}

/// Numbers and places for the tests. Never what a notification says or whose it is.
pub fn describe() -> String {
    let mut t = WATCH.with_borrow(|w| match w {
        Some(w) => format!("on={} known={} looks={}", w.banners, w.known.as_ref().map_or("?".into(), |k| k.len().to_string()), w.looks),
        None => "on=false known=? looks=0".into(),
    });
    t += &format!(" quiet={} welcome={}", hush::on(), welcome());
    let Some(h) = HOST.with_borrow(|h| h.clone()) else { return t + " banners=0 moving=false over=false\n" };
    let q = h.queue.borrow();
    t += &format!(" banners={} moving={} over={}\n", q.items.len(), q.moving(), q.over.is_some());
    let s = app().scale;
    for (n, i) in q.items.iter().enumerate() {
        let Some(p) = h.pane(i.key) else { continue };
        let (x, y) = p.at.get();
        let mut line = |name: &str, r: D2D_RECT_F, more: String| {
            let v = |a: f32| (a * s) as i32;
            t += &format!("{name} {n} {} {} {} {}{more}\n", x + v(r.left), y + v(r.top), x + v(r.right), y + v(r.bottom));
        };
        line("Card", place(i), format!(" of={} slide={:.2} out={} icon={}", i.ids.len(), i.slide, i.out, p.asked.get()));
        line("Cross", card::cross_at(&place(i)), String::new());
    }
    t
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_does_not_bring_the_next_look() {
        let at = |n: u64| [Some(SystemTime::UNIX_EPOCH + Duration::from_secs(n)), None, None];
        let (soon, late) = (Duration::ZERO, Duration::from_secs(60));
        let mut c = Calm { stamp: at(1), ..Default::default() };
        assert!(!c.due(&at(1), late), "nothing changed");
        assert!(c.due(&at(2), soon), "something did");
        c.begin(&at(2));
        c.end(true);
        c.stamp = at(3); // our traces
        assert!(c.due(&at(3), soon), "once more, something may have come meanwhile");
        c.begin(&at(3));
        c.end(false);
        c.stamp = at(4);
        assert!(!c.due(&at(4), late), "and then it is quiet");
        assert!(c.due(&at(5), soon), "until the next change, which does not have to wait");
    }

    #[test]
    fn others_that_write_all_the_time_cost_little() {
        let at = |n: u64| [Some(SystemTime::UNIX_EPOCH + Duration::from_secs(n)), None, None];
        let mut c = Calm::default();
        for n in 1..9 {
            c.begin(&at(n * 2));
            c.end(false);
            c.stamp = at(n * 2 + 1);
        }
        assert!(!c.due(&at(99), Duration::from_secs(7)) && c.due(&at(99), Duration::from_secs(8)));
        c.more = false;
        c.begin(&c.stamp.clone());
        assert_eq!(c.vain, 0, "they stopped");
    }

    fn note(id: u32, app: &str) -> Note {
        Note { id, app: app.into(), name: app.into(), title: format!("Title {id}"), body: "Text".into(), time: notes::now() }
    }
    /// Time goes by in pictures of a 60 Hz screen.
    fn run(q: &mut Queue, seconds: f32) {
        (0..(seconds * 60.0) as i32).for_each(|_| q.pass(1.0 / 60.0));
    }
    fn there(q: &Queue) -> Vec<u32> {
        q.items.iter().filter(|i| !i.out).map(|i| i.note.id).collect()
    }

    #[test]
    fn one_comes_stays_and_goes() {
        let mut q = Queue::default();
        q.add(note(1, "a"), 1);
        assert!(q.moving() && q.items[0].x() == W, "it begins beyond the edge of the screen");
        q.pass(3.0); // the first picture took its time
        assert!(q.items[0].slide < 0.15, "and still slides from there");
        run(&mut q, 0.5);
        assert!(!q.moving() && q.items[0].x() == 0.0);
        assert!((4.7..5.0).contains(&q.wait().unwrap()), "its time only runs once it is there: {:?}", q.wait());
        q.pass(q.wait().unwrap() + 0.001); // nothing ran in the meantime
        assert!(q.moving() && q.items[0].out && q.items[0].slide > 0.8);
        run(&mut q, 0.5);
        assert!(q.items.is_empty() && !q.moving() && q.wait().is_none());
    }

    #[test]
    fn the_mouse_holds_them() {
        let mut q = Queue::default();
        q.add(note(1, "a"), 1);
        q.add(note(2, "b"), 1);
        run(&mut q, 4.0);
        q.over = Some(2);
        assert_eq!(q.wait(), None, "no timer needed");
        q.pass(600.0);
        assert_eq!(there(&q), [2, 1], "also the other one, or it would move away under the mouse");
        q.keep(&[1].into());
        q.pass(0.01);
        assert_eq!((there(&q), q.over, q.wait()), (vec![1], None, Some(AFTER)), "the one under the mouse was cleared somewhere else");
        q.pass(AFTER + 0.01);
        assert!(there(&q).is_empty());
    }

    #[test]
    fn the_newest_is_on_top_and_there_are_never_too_many() {
        let mut q = Queue::default();
        q.add(note(1, "a"), 1);
        run(&mut q, 1.0);
        q.add(note(2, "b"), 2);
        assert_eq!((q.items[1].y, q.moving()), (0.0, true));
        run(&mut q, 1.0);
        assert_eq!((q.items[0].y, q.items[1].y), (0.0, card::tall(2) + GAP), "the older one made room");
        (3..=9).for_each(|i| q.add(note(i, &i.to_string()), 1));
        assert_eq!(there(&q), [9, 8, 7]);
        assert_eq!(q.items.len(), 5, "those that were seen slide away, the others never come");
        run(&mut q, 1.0);
        assert_eq!((q.items.len(), q.moving()), (3, false));
    }

    #[test]
    fn an_app_has_one_banner() {
        let mut q = Queue::default();
        q.add(note(1, "a"), 1);
        q.add(note(2, "b"), 1);
        run(&mut q, 3.0);
        (3..=6).for_each(|i| q.add(note(i, "a"), 2));
        assert_eq!(there(&q), [2, 6], "it stays where it is");
        assert_eq!((q.items[1].ids.len(), q.items[1].stack(), q.items[1].left, q.items[1].slide), (5, 2, STAYS, 1.0));
        q.keep(&[2, 3, 6].into());
        assert_eq!((there(&q), q.items[1].ids.clone()), (vec![2, 6], vec![3, 6]));
        q.keep(&[3].into());
        assert!(there(&q).is_empty(), "both were cleared somewhere else");
        q.add(note(7, "a"), 1);
        assert_eq!(there(&q), [7], "a new one, while the old one leaves");
    }

    #[test]
    fn it_can_be_pushed_away() {
        let mut q = Queue::default();
        q.add(note(1, "a"), 1);
        run(&mut q, 1.0);
        let k = q.items[0].key;
        (q.over, q.held) = (Some(k), Some(k));
        q.at(k).unwrap().drag = 40.0;
        run(&mut q, 9.0);
        assert_eq!((q.items[0].x(), q.moving()), (40.0, false), "it waits in the hand");
        q.held = None;
        assert!(q.moving());
        run(&mut q, 1.0);
        assert_eq!((q.items[0].x(), q.moving()), (0.0, false), "and goes back");
        q.at(k).unwrap().drag = 90.0;
        q.send(k);
        assert!(q.at(k).is_none() && q.items[0].x() >= 90.0, "it goes on from where it is");
        run(&mut q, 1.0);
        assert!(q.items.is_empty() && q.over.is_none());
    }

    #[test]
    fn the_cross_lies_over_the_corner() {
        let mut q = Queue::default();
        q.add(note(1, "a"), 2);
        let i = &q.items[0];
        assert_eq!([hit(i, M + 2.0, M + 2.0), hit(i, M - 3.0, M - 3.0)], [Some(Hit::Cross); 2]);
        assert_eq!([hit(i, 200.0, M + 1.0), hit(i, W - M - 1.0, M + 71.0)], [Some(Hit::Card); 2]);
        assert_eq!([hit(i, 1.0, 40.0), hit(i, 200.0, M - 1.0), hit(i, 200.0, M + 72.0)], [None; 3]);
    }

    /// The windows of a banner are never shown here, only made and removed.
    #[test]
    fn nothing_is_left_of_a_window() {
        struct One(#[allow(dead_code)] Glass, #[allow(dead_code)] Pace);
        impl Win for One {
            fn msg(&self, _: HWND, _: u32, _: WPARAM, _: LPARAM) -> Option<LRESULT> {
                None
            }
        }
        let c = crate::glass::Compose::new().unwrap();
        for _ in 0..3 {
            let h = create(w!("lumra test"), false).unwrap();
            let glass = Glass::new(&c).unwrap();
            let (g, o) = (glass.hwnd, Rc::new(One(glass, Pace::new(h, STEP))));
            let weak = Rc::downgrade(&o);
            attach(h, o);
            let alive = |h| unsafe { IsWindow(Some(h)) }.as_bool();
            assert!(alive(h) && alive(g));
            destroy(h);
            assert!(!alive(h) && !alive(g) && weak.upgrade().is_none());
        }
    }

    /// With LUMRA_BANNERS set, a picture of the banners is written there (PPM), light and dark: three, one with others
    /// below it and one with a long text; without a picture, with the mouse on it, and on the cross; one alone.
    #[test]
    fn every_state_can_be_drawn() {
        let g = Gfx::new().unwrap();
        g.use_font("Inter");
        let small = card::small(&g, 1.0).unwrap();
        let of = |all: &[(&str, &str, &str, i64, usize)]| {
            let mut q = Queue::default();
            for (app, title, body, ago, n) in all.iter().rev() {
                for k in 0..*n {
                    let n = Note { id: k as u32, app: app.to_string(), name: app.to_string(), title: title.to_string(), body: body.to_string(), time: notes::now() - ago };
                    let lines = card::lines(&g, &small, &n);
                    q.add(n, lines);
                }
            }
            run(&mut q, 1.0);
            q
        };
        let states = [
            (of(&[("Mail", "Weekend plans", "Mika: Are we still on for Saturday? I can bring the board games.", 0, 1), ("Chat", "Jo", "Count me in", 65, 3), ("Paint", "A longer title that does not fit into the space it has here", "This text is long enough to need a third line, so it has to be cut off with dots after the second one, whatever it goes on to say here.", 0, 1)]), [None; 3]),
            (of(&[("", "No picture", "This part of Windows has no icon.", 0, 1), ("Mail", "Weekend plans", "Mika: Are we still on for Saturday? I can bring the board games.", 0, 4), ("Chat", "", "A single line without a title", 0, 1)]), [None, Some(Hit::Card), Some(Hit::Cross)]),
            (of(&[("Chat", "Jo", "", 0, 1)]), [None; 3]),
        ];
        let s = 1.25;
        let (w, h) = ((W * s) as i32 + 30, (292.0 * s) as i32);
        let surf = Surface::new(&g, HWND::default(), w * 3, h * 2).unwrap();
        let each = |f: &mut dyn FnMut(bool, (f32, f32), &Item, Option<Hit>)| {
            for (row, light) in [true, false].into_iter().enumerate() {
                for (col, (q, hover)) in states.iter().enumerate() {
                    for (i, hover) in q.items.iter().zip(hover) {
                        f(light, ((col as i32 * w + 15) as f32, ((row as i32 * h) as f32 + (i.y + 8.0) * s).round()), i, *hover);
                    }
                }
            }
        };
        let sky = |rt: &ID2D1RenderTarget, light: bool| {
            let y = if light { 0.0 } else { h as f32 };
            let stop = |p, c: [f32; 3]| D2D1_GRADIENT_STOP { position: p, color: rgba(c[0], c[1], c[2], 1.0) };
            let c = if light { [stop(0.0, [0.45, 0.62, 0.85]), stop(1.0, [0.93, 0.76, 0.62])] } else { [stop(0.0, [0.07, 0.09, 0.22]), stop(1.0, [0.38, 0.20, 0.32])] };
            gradient(rt, &c, (0.0, y), (0.0, y + h as f32))
        };
        surf.draw(|rt| unsafe {
            for (y, light) in [(0.0, true), (h as f32, false)] {
                rt.FillRectangle(&rect(0.0, y, 3.0 * w as f32, y + h as f32), &sky(rt, light)?);
            }
            let mut all = Ok(());
            each(&mut |light, at, i, hover| {
                let one = || {
                    // stands in for the glass, which only Windows can draw: what lies behind it, and the tint
                    let sky = sky(rt, light)?;
                    let tint = brush(rt, if light { rgba(0.965, 0.965, 0.98, 0.62) } else { rgba(0.118, 0.118, 0.133, 0.62) })?;
                    for (r, k) in card::panes(&place(i), i.stack(), 20.0 * s, s) {
                        let r = card::round(rect(at.0 + r.left, at.1 + r.top, at.0 + r.right, at.1 + r.bottom), k);
                        rt.FillRoundedRectangle(&r, &sky);
                        rt.FillRoundedRectangle(&r, &tint);
                    }
                    face(rt, &Kit::new(rt, &g, s, light, 20.0 * s)?, s, at, i, hover)
                };
                if let Err(e) = one() {
                    all = Err(e);
                }
            });
            all
        })
        .unwrap();
        let to = surf.canvas();
        each(&mut |light, at, i, hover| {
            over(&g, &to, s, light, at, i, hover, |to, x, y, n| {
                let p = g.sprite(n as i32, n as i32, |rt| {
                    if i.note.app.is_empty() {
                        return icons::bell(rt, &g, n, light);
                    }
                    let c = if i.note.app == "Mail" { rgba(0.10, 0.52, 0.98, 1.0) } else { rgba(0.20, 0.78, 0.35, 1.0) };
                    Ok(unsafe { rt.FillRoundedRectangle(&card::round(rect(0.0, 0.0, n, n), n * 0.25), &brush(rt, c)?) })
                });
                let p = p.unwrap();
                to.put(&p, x, y, n, n);
            })
            .unwrap();
        });
        assert!(surf.pixels().iter().any(|p| *p != 0));
        if let Some(p) = std::env::var_os("LUMRA_BANNERS") {
            let mut out = format!("P6 {} {} 255\n", surf.w, surf.h).into_bytes();
            out.extend(surf.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(p, out).unwrap();
        }
    }
}
