//! Every open window at once. Windows+Tab moves them all to places where none hides another,
//! still live, and a click on one brings it to the front. The row at the top has Windows' virtual desktops.
//!
//! Windows' compositor draws the windows: it shows a thumbnail of each in a window of ours, first at the window's own place
//! and then at the new one. So nothing really moves, no picture is copied, and it costs nothing while closed.
//!
//! Windows has no documented call for its virtual desktops. It notes them in the registry, which is only read here, and
//! its own shortcuts (Ctrl+Windows+arrows, Ctrl+Windows+D) change them.
use crate::{
    app::app,
    apps::{self, Entry},
    genie::frame,
    gfx::*,
    icons::{self, Icons},
    lock,
    pace::Pace,
    search::shorten,
    signs::{Sign, sign},
    switcher,
    win::*,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Dwm::*,
        },
        System::Registry::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

const STEP: u32 = WM_APP + 2; // the next screen refresh, see pace.rs
const LEFT: u32 = WM_APP + 3; // another window came to the front
const MS: f32 = 280.0;
const QUICK: f32 = 160.0; // before another desktop slides in, which takes its own time

#[derive(Clone, Copy, PartialEq, Debug)]
enum Hit {
    Window(usize),
    Space(usize),
    More, // one more desktop
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Now {
    Closed,
    Opening,
    Open,
    Closing,
}

/// One window with its thumbnail, `from` its own place `to` the one in the overview.
struct Pane {
    h: HWND,
    entry: Option<Entry>,
    title: String,
    thumb: Thumb,
    from: D2D_RECT_F,
    to: D2D_RECT_F,
}

/// Windows shows another window in ours as long as this lives. A later one lies in front of the earlier ones.
struct Thumb(isize);

impl Thumb {
    fn new(on: HWND, of: HWND) -> Result<Self> {
        unsafe { DwmRegisterThumbnail(on, of) }.map(Self)
    }

    fn put(&self, r: &D2D_RECT_F) {
        let n = |v: f32| v.round() as i32;
        let p = DWM_THUMBNAIL_PROPERTIES {
            dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
            rcDestination: RECT { left: n(r.left), top: n(r.top), right: n(r.right), bottom: n(r.bottom) },
            opacity: 255,
            fVisible: true.into(),
            ..Default::default()
        };
        let _ = unsafe { DwmUpdateThumbnailProperties(self.0, &p) };
    }
}

impl Drop for Thumb {
    fn drop(&mut self) {
        let _ = unsafe { DwmUnregisterThumbnail(self.0) };
    }
}

fn mix(a: &D2D_RECT_F, b: &D2D_RECT_F, k: f32) -> D2D_RECT_F {
    let m = |a: f32, b: f32| a + (b - a) * k;
    rect(m(a.left, b.left), m(a.top, b.top), m(a.right, b.right), m(a.bottom, b.bottom))
}
fn size(r: &D2D_RECT_F) -> (f32, f32) {
    (r.right - r.left, r.bottom - r.top)
}
fn middle(r: &D2D_RECT_F) -> (f32, f32) {
    ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
}
fn inside(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// Places for all windows in rows, none over another and all made smaller by the same amount, so a large window still looks
/// large. What was higher up on the screen comes into a higher row, and what was further left stays further left.
fn spread(from: &[D2D_RECT_F], area: D2D_RECT_F, gap: f32) -> Vec<D2D_RECT_F> {
    let (aw, ah) = size(&area);
    let wide = |i: usize| size(&from[i]).0.max(1.0);
    let tall = |i: usize| size(&from[i]).1.max(1.0);
    let mut order: Vec<usize> = (0..from.len()).collect();
    order.sort_by(|a, b| middle(&from[*a]).1.total_cmp(&middle(&from[*b]).1));
    let all: f32 = order.iter().map(|i| wide(*i)).sum();
    let row_height = |r: &Vec<usize>| r.iter().map(|i| tall(*i)).fold(0.0, f32::max);
    let (mut scale, mut best) = (0.0, vec![]);
    for n in 1..=from.len().min(10) {
        let (mut rows, mut sum) = (vec![vec![]; n], 0.0);
        for &i in &order {
            rows[(((sum + wide(i) / 2.0) / all * n as f32) as usize).min(n - 1)].push(i);
            sum += wide(i);
        }
        rows.retain(|r| !r.is_empty());
        let mut s = ((ah - gap * (rows.len() - 1) as f32) / rows.iter().map(row_height).sum::<f32>()).min(1.0);
        for r in &rows {
            s = s.min((aw - gap * (r.len() - 1) as f32) / r.iter().map(|i| wide(*i)).sum::<f32>());
        }
        if s > scale * 1.02 {
            (scale, best) = (s, rows); // more rows only when that makes a difference one can see
        }
    }
    let mut to = vec![D2D_RECT_F::default(); from.len()];
    let used: f32 = best.iter().map(row_height).sum::<f32>() * scale + gap * best.len().saturating_sub(1) as f32;
    let mut y = area.top + (ah - used) / 2.0;
    for r in &mut best {
        r.sort_by(|a, b| middle(&from[*a]).0.total_cmp(&middle(&from[*b]).0));
        let (high, across) = (row_height(r) * scale, r.iter().map(|i| wide(*i)).sum::<f32>() * scale + gap * (r.len() - 1) as f32);
        let mut x = area.left + (aw - across) / 2.0;
        for &i in r.iter() {
            let (w, h) = (wide(i) * scale, tall(i) * scale);
            to[i] = rect(x, y + (high - h) / 2.0, x + w, y + (high + h) / 2.0);
            x += w + gap;
        }
        y += high + gap;
    }
    to
}

/// The window next to this one in a direction. Straight ahead counts more than near.
fn beside(all: &[D2D_RECT_F], at: usize, dx: f32, dy: f32) -> usize {
    let c = middle(&all[at]);
    let far = |r: &D2D_RECT_F| {
        let (x, y) = (middle(r).0 - c.0, middle(r).1 - c.1);
        let (ahead, aside) = (x * dx + y * dy, (x * dy).abs() + (y * dx).abs());
        (ahead > 1.0 && aside < 4.0 * ahead).then_some(ahead + 2.0 * aside)
    };
    let all = all.iter().enumerate().filter_map(|(i, r)| Some((i, far(r)?)));
    all.min_by(|a, b| a.1.total_cmp(&b.1)).map_or(at, |b| b.0)
}

/// Windows' virtual desktops: their names, and which one is shown.
#[derive(Default, Debug, PartialEq)]
struct Spaces {
    names: Vec<String>,
    now: usize,
}

const SPACES: &str = "Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\VirtualDesktops";

impl Spaces {
    fn read() -> Self {
        let name = |id: &str| lock::read(HKEY_CURRENT_USER, &format!("{SPACES}\\Desktops\\{id}"), "Name");
        Self::of(&bytes("VirtualDesktopIDs"), &bytes("CurrentVirtualDesktop"), name)
    }

    /// One id is 16 bytes. Desktops without a name of their own are numbered, as in Windows.
    fn of(ids: &[u8], now: &[u8], name: impl Fn(&str) -> Option<String>) -> Self {
        let all: Vec<&[u8]> = ids.chunks_exact(16).collect();
        let named = |(i, id): (usize, &&[u8])| name(&guid(id)).filter(|n| !n.trim().is_empty()).unwrap_or_else(|| format!("Desktop {}", i + 1));
        let mut names: Vec<String> = all.iter().enumerate().map(named).collect();
        if names.is_empty() {
            names.push("Desktop 1".into()); // nothing is noted before there is a second one
        }
        Self { now: all.iter().position(|i| *i == now).unwrap_or(0), names }
    }
}

fn guid(b: &[u8]) -> String {
    let n = |i: usize| b[i] as u32;
    let tail: Vec<String> = b[8..16].iter().map(|b| format!("{b:02X}")).collect();
    format!("{{{:08X}-{:04X}-{:04X}-{}-{}}}", n(0) | n(1) << 8 | n(2) << 16 | n(3) << 24, n(4) | n(5) << 8, n(6) | n(7) << 8, tail[..2].concat(), tail[2..].concat())
}

fn bytes(name: &str) -> Vec<u8> {
    let (mut b, mut n) = (vec![0u8; 16 * 64], 16 * 64);
    let r = unsafe { RegGetValueW(HKEY_CURRENT_USER, PCWSTR(wide(SPACES).as_ptr()), PCWSTR(wide(name).as_ptr()), RRF_RT_REG_BINARY, None, Some(b.as_mut_ptr().cast()), Some(&mut n)) };
    b.truncate(if r.is_ok() { n as usize } else { 0 });
    b
}

/// Presses Ctrl and the Windows key with these keys, one after the other.
fn press(keys: &[VIRTUAL_KEY]) {
    let k = |k: VIRTUAL_KEY, up: bool| {
        let arrow = if matches!(k, VK_LEFT | VK_RIGHT | VK_LWIN) { KEYEVENTF_EXTENDEDKEY } else { Default::default() };
        INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwFlags: if up { KEYEVENTF_KEYUP | arrow } else { arrow }, ..Default::default() } } }
    };
    let mut all = vec![k(VK_CONTROL, false), k(VK_LWIN, false)];
    keys.iter().for_each(|x| all.extend([k(*x, false), k(*x, true)]));
    all.extend([k(VK_LWIN, true), k(VK_CONTROL, true)]);
    unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
}

struct Overview {
    hwnd: HWND,  // the frame around a window, its name and the row at the top. It has the mouse and the keys
    stage: HWND, // right behind it: here Windows shows the thumbnails
    pace: Pace,
    surf: RefCell<Option<Surface>>,
    icons: Icons,
    panes: RefCell<Vec<Pane>>,
    ground: RefCell<Option<Thumb>>, // the desktop
    spaces: RefCell<Spaces>,
    row: RefCell<Vec<(Hit, D2D_RECT_F)>>, // where the desktops are
    now: Cell<Now>,
    k: Cell<f32>, // 0 with every window at its own place, 1 with all of them spread out
    start: Cell<(Instant, f32, f32)>, // when it began to move, from which `k`, and for how long
    sel: Cell<Option<Hit>>,
    drawn: Cell<Option<Hit>>, // what the picture on the screen shows
    mouse: Cell<(i32, i32)>,
    before: Cell<HWND>, // was in front
    goal: Cell<Option<Hit>>, // a desktop to go to once it is closed
    count: Cell<(u32, f32, f32, Option<Instant>)>, // pictures of the last way, its time, and the longest wait
}

thread_local!(static ME: OnceCell<Rc<Overview>> = const { OnceCell::new() });

/// Windows+Tab: opens it, or closes it again.
pub fn toggle() {
    if crate::screens::pass(28, 0) {
        return;
    }
    let me = ME.with(|m| {
        if m.get().is_none() {
            let _ = m.set(Overview::new().ok()?);
        }
        m.get().cloned()
    });
    let Some(o) = me else { return };
    match o.now.get() {
        Now::Closed => {
            if o.open().is_err() {
                o.end();
            }
        }
        Now::Closing => o.back(),
        _ => o.cancel(),
    }
}

/// For tests.
pub fn describe() -> String {
    ME.with(|m| m.get().map_or("now=Closed\n".into(), |o| o.describe()))
}

impl Overview {
    fn new() -> Result<Rc<Self>> {
        let (hwnd, stage) = (create(w!("lumra overview"), true)?, create_bare(w!("lumra windows"))?);
        for h in [hwnd, stage] {
            // Tells Windows that this is no full-screen app, for which everything of ours would have to make way.
            unsafe { SetPropW(h, w!("NonRudeHWND"), Some(HANDLE(1 as *mut _)))? };
        }
        let o = Rc::new(Self {
            hwnd,
            stage,
            pace: Pace::new(hwnd, STEP),
            surf: Default::default(),
            icons: Icons::new(hwnd),
            panes: Default::default(),
            ground: Default::default(),
            spaces: Default::default(),
            row: Default::default(),
            now: Cell::new(Now::Closed),
            k: Default::default(),
            start: Cell::new((Instant::now(), 0.0, MS)),
            sel: Default::default(),
            drawn: Default::default(),
            mouse: Default::default(),
            before: Default::default(),
            goal: Default::default(),
            count: Default::default(),
        });
        attach(hwnd, o.clone());
        Ok(o)
    }

    fn open(&self) -> Result<()> {
        let a = app();
        a.menu().close();
        if let Some(s) = a.search.get() {
            s.close();
        }
        let front = unsafe { GetForegroundWindow() };
        a.note_active(front);
        self.before.set(front);
        let (ground, all) = (unsafe { FindWindowW(w!("Progman"), None)? }, rect(0.0, 0.0, a.sw as f32, a.sh as f32));
        let ground = Thumb::new(self.stage, ground)?;
        ground.put(&all);
        *self.ground.borrow_mut() = Some(ground);
        // Minimised windows are in the dock and stay there, as on a Mac.
        let edges = |r: RECT| rect(r.left as f32, r.top as f32, r.right as f32, r.bottom as f32);
        let wins: Vec<(HWND, D2D_RECT_F)> = apps::windows().into_iter().filter_map(|h| Some((h, edges(frame(h)?)))).collect();
        let to = spread(&wins.iter().map(|w| w.1).collect::<Vec<_>>(), self.area(), 44.0 * a.scale);
        let pane = |((h, from), to): (&(HWND, D2D_RECT_F), D2D_RECT_F)| {
            let thumb = Thumb::new(self.stage, *h).ok()?;
            Some(Pane { h: *h, entry: a.entry(*h), title: title(*h), thumb, from: *from, to })
        };
        // The one at the very back first.
        *self.panes.borrow_mut() = wins.iter().zip(to).rev().filter_map(pane).collect();
        *self.spaces.borrow_mut() = Spaces::read();
        for p in self.panes.borrow().iter().filter_map(|p| p.entry.as_ref()) {
            self.icons.want(&p.id, (22.0 * a.scale) as i32);
        }
        self.k.set(0.0);
        (self.sel.set(None), self.drawn.set(None), self.goal.set(None));
        self.place();
        *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, a.sw, a.sh)?);
        self.now.set(Now::Opening);
        self.render(true)?;
        let mut p = POINT::default();
        unsafe {
            let _ = GetCursorPos(&mut p); // a resting mouse selects nothing
            self.mouse.set((p.x, p.y));
            SetWindowPos(self.stage, None, 0, 0, a.sw, a.sh, SWP_NOACTIVATE | SWP_NOZORDER)?;
            self.sink();
            for h in [self.stage, self.hwnd] {
                let _ = ShowWindow(h, SW_SHOWNOACTIVATE);
            }
        }
        self.back();
        Ok(())
    }

    /// Opens, also from halfway to closed.
    fn back(&self) {
        self.goal.set(None);
        self.now.set(Now::Opening);
        switcher::nudge();
        let _ = unsafe { SetForegroundWindow(self.hwnd) }; // that lifts it above the bar and the dock
        self.sink();
        self.go(Now::Opening, MS);
    }

    /// Below the menu bar and the dock, which stay usable, and above everything else.
    fn sink(&self) {
        let a = app();
        let mut all: Vec<HWND> = a.bar.get().iter().map(|b| b.hwnd).collect();
        all.extend(a.dock.get().iter().flat_map(|d| d.layers()));
        all.extend([self.hwnd, self.stage]);
        stack(&all);
    }

    /// The part of the screen for the windows: without the menu bar, the dock and the row of desktops.
    fn area(&self) -> D2D_RECT_F {
        let (a, mut r) = (app(), RECT::default());
        if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as *mut _), Default::default()) }.is_err() {
            r = RECT { left: 0, top: 0, right: a.sw, bottom: a.sh };
        }
        let m = 48.0 * a.scale;
        rect(r.left as f32 + m, r.top as f32 + m + 16.0 * a.scale, r.right as f32 - m, r.bottom as f32 - m)
    }

    fn go(&self, now: Now, ms: f32) {
        let mut on = ANIMATIONINFO { cbSize: size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 1 };
        let _ = unsafe { SystemParametersInfoW(SPI_GETANIMATION, on.cbSize, Some(&mut on as *mut _ as *mut _), Default::default()) };
        self.now.set(now);
        self.count.set(Default::default());
        self.start.set((Instant::now(), self.k.get(), if on.iMinAnimate != 0 { ms } else { 0.0 }));
        self.pace.set(true);
    }

    fn step(&self) {
        let (at, from, ms) = self.start.get();
        let gone = at.elapsed().as_secs_f32() * 1000.0;
        let p = if ms > 0.0 { (gone / ms).min(1.0) } else { 1.0 };
        let goal = if self.now.get() == Now::Opening { 1.0 } else { 0.0 };
        self.k.set(from + (goal - from) * (1.0 - (1.0 - p).powi(3)));
        self.place();
        let _ = self.render(false);
        let (n, _, worst, last) = self.count.get();
        let wait = last.map_or(0.0, |l| l.elapsed().as_secs_f32() * 1000.0);
        self.count.set((n + 1, gone, worst.max(wait), Some(Instant::now())));
        if p >= 1.0 {
            self.pace.set(false);
            if self.now.get() == Now::Opening {
                self.now.set(Now::Open);
                let _ = self.render(true);
            } else {
                self.end();
            }
        }
    }

    fn place(&self) {
        for p in self.panes.borrow().iter() {
            p.thumb.put(&mix(&p.from, &p.to, self.k.get()));
        }
    }

    /// Back to normal, with this window in front.
    fn leave(&self, h: HWND) {
        self.lift(h);
        self.now.set(Now::Closing); // so that the change of the front window means nothing any more
        if apps::is_app_window(h) {
            switcher::bring(h);
        } else {
            let _ = unsafe { SetForegroundWindow(h) };
        }
        self.sink();
        self.go(Now::Closing, if self.goal.get().is_some() { QUICK } else { MS });
    }

    fn cancel(&self) {
        self.leave(self.before.get());
    }

    /// Puts the thumbnail of this window in front of the others.
    fn lift(&self, h: HWND) {
        let mut all = self.panes.borrow_mut();
        if let Some(i) = all.iter().position(|p| p.h == h)
            && i + 1 < all.len()
            && let Ok(t) = Thumb::new(self.stage, h)
        {
            let mut p = all.remove(i);
            t.put(&mix(&p.from, &p.to, self.k.get()));
            p.thumb = t;
            all.push(p);
            self.sel.set(None);
        }
    }

    fn end(&self) {
        self.pace.set(false);
        self.now.set(Now::Closed);
        unsafe {
            for h in [self.hwnd, self.stage] {
                let _ = ShowWindow(h, SW_HIDE);
            }
        }
        // Give everything back while closed.
        self.panes.borrow_mut().clear();
        *self.ground.borrow_mut() = None;
        *self.surf.borrow_mut() = None;
        self.icons.clear();
        let now = self.spaces.borrow().now;
        match self.goal.take() {
            Some(Hit::More) => press(&[VK_D]),
            Some(Hit::Space(i)) if i > now => press(&vec![VK_RIGHT; i - now]),
            Some(Hit::Space(i)) => press(&vec![VK_LEFT; now - i]),
            _ => {}
        }
    }

    fn run(&self, hit: Option<Hit>) {
        if !matches!(self.now.get(), Now::Opening | Now::Open) {
            return;
        }
        let h = match hit {
            Some(Hit::Window(i)) => self.panes.borrow().get(i).map(|p| p.h),
            Some(Hit::Space(i)) if i == self.spaces.borrow().now => None,
            h => {
                self.goal.set(h);
                None
            }
        };
        self.leave(h.unwrap_or(self.before.get()));
    }

    fn hit(&self, x: i32, y: i32) -> Option<Hit> {
        let (x, y) = (x as f32, y as f32);
        let row = self.row.borrow().iter().find(|r| inside(&r.1, x, y)).map(|r| r.0);
        row.or_else(|| self.panes.borrow().iter().rposition(|p| inside(&p.to, x, y)).map(Hit::Window))
    }

    fn select(&self, h: Option<Hit>) {
        if self.sel.replace(h) != h && self.now.get() == Now::Open {
            let _ = self.render(false);
        }
    }

    fn key(&self, k: VIRTUAL_KEY) {
        let to: Vec<D2D_RECT_F> = self.panes.borrow().iter().map(|p| p.to).collect();
        let at = if let Some(Hit::Window(i)) = self.sel.get() { Some(i) } else { None };
        let (dx, dy) = match k {
            VK_ESCAPE => return self.cancel(),
            VK_RETURN | VK_SPACE => return self.run(self.sel.get()),
            VK_LEFT => (-1.0, 0.0),
            VK_RIGHT => (1.0, 0.0),
            VK_UP => (0.0, -1.0),
            VK_DOWN => (0.0, 1.0),
            VK_TAB => (0.0, 0.0),
            _ => return,
        };
        let n = to.len();
        if n > 0 {
            // The first press takes the window that was in front, the last in the list.
            self.select(Some(Hit::Window(match at {
                None => n - 1,
                Some(i) if k == VK_TAB => (i + n - 1) % n,
                Some(i) => beside(&to, i, dx, dy),
            })));
        }
    }

    /// Draws everything, and shows only what can have changed unless `all` is wanted.
    fn render(&self, all: bool) -> Result<()> {
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        let (a, panes) = (app(), self.panes.borrow());
        let (s, w, h) = (a.scale, surf.w as f32, surf.h as f32);
        let sel = self.sel.get().filter(|_| self.now.get() == Now::Open);
        let mut row = vec![];
        let mut logo = None;
        // Where the frame and the name of a window can be.
        let around = |i: usize| panes.get(i).map(|p| rect((p.to.left - 8.0 * s).min(middle(&p.to).0 - 230.0 * s), p.to.top - 8.0 * s, (p.to.right + 8.0 * s).max(middle(&p.to).0 + 230.0 * s), p.to.bottom + 48.0 * s));
        surf.draw(|rt| unsafe {
            // Windows only sends the mouse to pixels that are not fully clear.
            rt.FillRectangle(&rect(0.0, 0.0, w, h), &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?);
            row = self.spaces_row(rt, sel)?;
            if let Some((i, p)) = sel.and_then(|s| if let Hit::Window(i) = s { Some((i, panes.get(i)?)) } else { None }) {
                let _ = i;
                let r = rect(p.to.left - 3.0 * s, p.to.top - 3.0 * s, p.to.right + 3.0 * s, p.to.bottom + 3.0 * s);
                rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: r, radiusX: 9.0 * s, radiusY: 9.0 * s }, &brush(rt, crate::hue::now(false).accent)?, 4.0 * s, None);
                let f = a.gfx.font(13.0 * s, 600)?;
                let name = shorten(&a.gfx, &f, &p.title, 380.0 * s)?;
                let (tw, ic) = (text_width(&a.gfx, &f, &name)?.ceil(), 22.0 * s);
                let (pw, ph) = (tw + ic + 26.0 * s, 32.0 * s);
                let l = (middle(&p.to).0 - pw / 2.0).clamp(4.0, (w - pw - 4.0).max(4.0)).round();
                let t = (p.to.bottom + 9.0 * s).round();
                let pill = D2D1_ROUNDED_RECT { rect: rect(l, t, l + pw, t + ph), radiusX: ph / 2.0, radiusY: ph / 2.0 };
                rt.FillRoundedRectangle(&pill, &brush(rt, rgba(0.09, 0.09, 0.10, 0.88))?);
                rt.DrawRoundedRectangle(&pill, &brush(rt, rgba(1.0, 1.0, 1.0, 0.22))?, 1.0, None);
                text(rt, &f, &name, rect(l + ic + 14.0 * s, t, l + pw - 6.0 * s, t + ph), &brush(rt, rgba(1.0, 1.0, 1.0, 0.95))?, Align::Left);
                logo = p.entry.as_ref().map(|e| (e.id.clone(), l + 7.0 * s, t + (ph - ic) / 2.0, ic));
            }
            Ok(())
        })?;
        if let Some((id, x, y, n)) = logo {
            self.icons.paint(&surf.canvas(), &id, x, y, n);
        }
        *self.row.borrow_mut() = row;
        let old = self.drawn.replace(sel);
        if all {
            return surf.present(0, 0, 255);
        }
        let mut parts = vec![rect(0.0, 0.0, w, self.area().top)];
        for i in [old, sel].into_iter().flatten() {
            if let Hit::Window(i) = i {
                parts.extend(around(i));
            }
        }
        for p in parts {
            let part = RECT { left: p.left.max(0.0) as i32, top: p.top.max(0.0) as i32, right: p.right.min(w).ceil() as i32, bottom: p.bottom.min(h).ceil() as i32 };
            surf.patch(part)?;
        }
        Ok(())
    }

    /// The desktops, in the middle below the menu bar. It comes down while the windows move.
    fn spaces_row(&self, rt: &ID2D1RenderTarget, sel: Option<Hit>) -> Result<Vec<(Hit, D2D_RECT_F)>> {
        let (a, all, k) = (app(), self.spaces.borrow(), self.k.get());
        let s = a.scale;
        let f = a.gfx.font(13.0 * s, 600)?;
        let names: Vec<String> = all.names.iter().map(|n| shorten(&a.gfx, &f, n, 160.0 * s)).collect::<Result<_>>()?;
        let wide: Vec<f32> = names.iter().map(|n| Ok((text_width(&a.gfx, &f, n)? + 28.0 * s).ceil())).collect::<Result<_>>()?;
        let (high, pad) = ((34.0 * s).round(), (4.0 * s).round());
        let w = wide.iter().sum::<f32>() + high + 2.0 * pad;
        let l = ((a.sw as f32 - w) / 2.0).round();
        let t = (self.area().top - 50.0 * s - (1.0 - k) * 16.0 * s).round();
        let white = |o: f32| brush(rt, rgba(1.0, 1.0, 1.0, o * k));
        let pill = |r: D2D_RECT_F| D2D1_ROUNDED_RECT { rect: r, radiusX: size(&r).1 / 2.0, radiusY: size(&r).1 / 2.0 };
        let mut row = vec![];
        unsafe {
            let whole = pill(rect(l, t, l + w, t + high));
            rt.FillRoundedRectangle(&whole, &brush(rt, rgba(0.09, 0.09, 0.10, 0.62 * k))?);
            rt.DrawRoundedRectangle(&whole, &white(0.20)?, 1.0, None);
            let mut x = l + pad;
            for (i, (n, w)) in names.iter().zip(&wide).enumerate() {
                let r = rect(x, t + pad, x + w, t + high - pad);
                let hot = sel == Some(Hit::Space(i));
                if i == all.now || hot {
                    rt.FillRoundedRectangle(&pill(r), &white(if i == all.now { 0.24 } else { 0.12 })?);
                }
                text(rt, &f, n, r, &white(if i == all.now || hot { 1.0 } else { 0.72 })?, Align::Center);
                row.push((Hit::Space(i), rect(r.left, t, r.right, t + high)));
                x += w;
            }
            let r = rect(x, t + pad, x + high, t + high - pad);
            if sel == Some(Hit::More) {
                rt.FillRoundedRectangle(&pill(r), &white(0.12)?);
            }
            sign(rt, Sign::Plus, r, 13.0 * s, &white(0.85)?)?;
            row.push((Hit::More, rect(r.left, t, l + w, t + high)));
        }
        Ok(row)
    }

    fn describe(&self) -> String {
        let (n, ms, worst, _) = self.count.get();
        let mut t = format!("now={:?} selected={:?} pictures={n} ms={ms:.0} longest={worst:.1}\n", self.now.get(), self.sel.get());
        let place = |r: &D2D_RECT_F| format!("{:.0} {:.0} {:.0} {:.0}", r.left, r.top, r.right, r.bottom);
        for (h, r) in self.row.borrow().iter() {
            t += &format!("{h:?} | {}\n", place(r));
        }
        for (i, p) in self.panes.borrow().iter().enumerate() {
            t += &format!("Window({i}) | {} | {} | {} | {}\n", place(&p.to), p.h.0 as isize, p.entry.as_ref().map_or("", |e| &e.name), place(&p.from));
        }
        t
    }
}

fn title(h: HWND) -> String {
    let mut b = [0u16; 200];
    let n = unsafe { GetWindowTextW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}

impl Win for Overview {
    fn msg(&self, _: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let live = matches!(self.now.get(), Now::Opening | Now::Open);
        match m {
            STEP => {
                if self.pace.on() {
                    self.step();
                }
                self.pace.done();
            }
            WM_ACTIVATE if w.0 & 0xffff == 0 && live => {
                let _ = unsafe { PostMessageW(Some(self.hwnd), LEFT, WPARAM(0), LPARAM(0)) };
            }
            // The dock, the bar or a shortcut brought something else to the front.
            LEFT if live => {
                let h = unsafe { GetForegroundWindow() };
                if h != self.hwnd {
                    self.lift(h);
                    self.go(Now::Closing, MS);
                }
            }
            WM_KEYDOWN if live => self.key(VIRTUAL_KEY(w.0 as u16)),
            WM_MOUSEMOVE => {
                let p = (lo(l), hi(l));
                if self.mouse.replace(p) != p && live {
                    self.select(self.hit(p.0, p.1));
                }
            }
            WM_LBUTTONUP => self.run(self.hit(lo(l), hi(l))),
            icons::LOADED => {
                self.icons.loaded(l);
                if self.now.get() == Now::Open {
                    let _ = self.render(false);
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const AREA: D2D_RECT_F = D2D_RECT_F { left: 60.0, top: 115.0, right: 1860.0, bottom: 1100.0 };

    fn apart(all: &[D2D_RECT_F], gap: f32) -> bool {
        let clear = |a: &D2D_RECT_F, b: &D2D_RECT_F| a.right + gap <= b.left + 0.1 || b.right + gap <= a.left + 0.1 || a.bottom + gap <= b.top + 0.1 || b.bottom + gap <= a.top + 0.1;
        all.iter().enumerate().all(|(i, a)| all[..i].iter().all(|b| clear(a, b)))
    }

    #[test]
    fn windows_never_overlap_and_keep_their_shape() {
        // The same made-up windows every time: from tiny to the whole screen.
        let mut seed = 7u32;
        let mut next = |n: u32| {
            seed = seed.wrapping_mul(1103515245).wrapping_add(12345);
            (seed >> 16) % n
        };
        for n in 0..=40 {
            let from: Vec<D2D_RECT_F> = (0..n)
                .map(|_| {
                    let (l, t) = (next(1500) as f32 - 100.0, next(900) as f32);
                    rect(l, t, l + 120.0 + next(1800) as f32, t + 40.0 + next(1160) as f32)
                })
                .collect();
            let to = spread(&from, AREA, 55.0);
            assert_eq!(to.len(), n);
            assert!(apart(&to, 55.0), "{n} windows");
            let mut scale = None;
            for (a, b) in from.iter().zip(&to) {
                assert!(b.left >= AREA.left - 0.1 && b.right <= AREA.right + 0.1 && b.top >= AREA.top - 0.1 && b.bottom <= AREA.bottom + 0.1, "{n} windows: {b:?}");
                let (x, y) = (size(b).0 / size(a).0, size(b).1 / size(a).1);
                let s = *scale.get_or_insert(x);
                assert!((x - y).abs() < 0.01 && (x - s).abs() < 0.01 && x <= 1.001 && x > 0.05, "{n} windows: {x} {y}");
            }
        }
    }

    #[test]
    fn two_halves_of_the_screen_stay_side_by_side() {
        let to = spread(&[rect(960.0, 35.0, 1920.0, 1200.0), rect(0.0, 35.0, 960.0, 1200.0)], AREA, 55.0);
        assert!(to[1].right < to[0].left && to[0].top == to[1].top);
        // One below the other as well, when they are wide.
        let to = spread(&[rect(0.0, 620.0, 1920.0, 1200.0), rect(0.0, 35.0, 1920.0, 600.0)], AREA, 55.0);
        assert!(to[1].bottom < to[0].top);
    }

    #[test]
    fn a_small_window_is_not_made_larger() {
        let to = spread(&[rect(100.0, 100.0, 500.0, 400.0)], AREA, 55.0);
        assert_eq!(size(&to[0]), (400.0, 300.0));
        assert_eq!(middle(&to[0]), middle(&AREA));
    }

    #[test]
    fn arrows_go_to_the_window_one_would_expect() {
        let all = [rect(0.0, 0.0, 10.0, 10.0), rect(20.0, 0.0, 30.0, 10.0), rect(0.0, 20.0, 10.0, 30.0), rect(20.0, 20.0, 30.0, 30.0)];
        assert_eq!([beside(&all, 0, 1.0, 0.0), beside(&all, 0, 0.0, 1.0), beside(&all, 3, -1.0, 0.0), beside(&all, 3, 0.0, -1.0)], [1, 2, 2, 1]);
        assert_eq!([beside(&all, 0, -1.0, 0.0), beside(&all, 1, 0.0, -1.0)], [0, 1]); // nothing there
    }

    #[test]
    fn desktops_are_read_as_windows_notes_them() {
        let id = |n: u8| [n; 16];
        let ids = [id(1), id(2), id(3)].concat();
        let name = |g: &str| (g == guid(&id(3))).then(|| "Games".to_string());
        assert_eq!(Spaces::of(&ids, &id(2), name), Spaces { names: vec!["Desktop 1".into(), "Desktop 2".into(), "Games".into()], now: 1 });
        assert_eq!(Spaces::of(&[], &[], |_| None), Spaces { names: vec!["Desktop 1".into()], now: 0 });
        assert_eq!(Spaces::of(&ids[..20], &[], |_| None).names.len(), 1);
        let b = [0x7A, 0x9D, 0xFA, 0x9D, 0x31, 0x8B, 0x09, 0x48, 0x93, 0x8F, 0xBB, 0xD1, 0x69, 0xB9, 0x19, 0xB9];
        assert_eq!(guid(&b), "{9DFA9D7A-8B31-4809-938F-BBD169B919B9}");
    }
}
