//! The dock: pinned and running apps on a sheet of glass.
use crate::{
    app::{App, app},
    appbar,
    apps::{self, Entry},
    badge,
    behind::Behind,
    cfg, deeds,
    edge::Edge,
    explorer::{self, Drops, Goal, How},
    gfx::*,
    glass::Glass,
    icons::{self, APPS, BIN, Icons},
    menu::{At, Item},
    pace::Pace,
    pinned, places, screens,
    side::{Floor, SIDES, Side, whole},
    stack::{self, Stack},
    sys, taskbar, tasks, trace,
    win::*,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    f32::consts::PI,
    fs,
    ops::Range,
    path::PathBuf,
    rc::Rc,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::D2D_RECT_F, *},
        System::SystemServices::MK_LBUTTON,
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Vector2;

const STEP: u32 = WM_APP + 2; // the next screen refresh, see pace.rs
const LINGER: usize = 1;
const LOOK: usize = 2;
const GATHER: usize = 3;
const ESCAPE: i32 = 1; // the Escape key, ours only while an icon is dragged

#[derive(Clone)]
struct Tile {
    entry: Entry,
    pinned: bool,
    wins: Vec<HWND>,
}

pub struct Dock {
    pub hwnd: HWND,
    pub glass: Glass,
    edge: Rc<Edge>,
    pace: Pace,
    surf: RefCell<Option<Surface>>,
    tiles: RefCell<Vec<Tile>>,
    pub icons: Icons,
    art: RefCell<Option<Art>>,
    drawn: RefCell<Option<Drawn>>,
    floor: Cell<Floor>,       // the screen, seen from where the dock stands
    room: Cell<(f32, f32)>,   // the part of that edge it can have
    aim: Cell<f32>,           // where the mouse really is, along that edge
    mouse: Cell<Option<f32>>, // follows it smoothly, also kept while the icons shrink back
    inside: Cell<bool>,
    real: Cell<bool>,    // moved by a person, not by a test
    waking: Cell<bool>,  // the mouse rests at the edge of the screen
    reserved: Cell<Option<Option<(u32, i32)>>>, // the edge and strip that windows leave free, once that is known
    linger: Cell<bool>,  // stays a moment after the mouse left
    coming: RefCell<(Vec<HWND>, u32)>, // windows of an app on their way to the front, and how often to look after them
    held: Cell<bool>,    // its own menu is open
    grow: Cell<f32>,     // 0 = resting, 1 = fully magnified
    shown: Cell<f32>,    // 1 = on screen, 0 = slid away
    visible: Cell<bool>, // the windows are on
    boxes: RefCell<Vec<(f32, f32)>>,
    bounce: RefCell<HashMap<String, Launch>>, // apps that are starting
    calls: RefCell<Calls>,
    hopping: Cell<bool>,                      // nothing moves but those
    bin: Cell<bool>, // the bin is drawn with something in it
    last: Cell<Instant>,
    covered: Cell<bool>, // a full-screen app is in front
    row: RefCell<Vec<Spot>>, // where the icons rest, then the dividers and ends, see `rest`
    drag: RefCell<Option<Drag>>,
    high: Cell<f32>,                // how far up from the edge the mouse really is
    spent: Cell<bool>,              // the button is still down after a cancelled drag, so its release is no click
    ghost: HWND,                    // shows the lifted icon, because the window of the dock is not high enough
    lift: RefCell<Option<Surface>>, // its pixels, only there during a drag
    behind: Behind,
    pub stack: OnceCell<Rc<Stack>>, // made when a folder is first opened
}

/// An icon the mouse button went down on. All places are along the edge and up from it.
struct Drag {
    id: String,
    phase: Phase,
    down: (f32, f32),    // where the button went down
    hold: (f32, f32),    // from the mouse to the middle of the icon
    off: f32,            // the same along the edge, for a dock without magnification
    at: (f32, f32, f32), // middle and size of the lifted icon
    far: bool,           // high above the dock
    to: Land,
}

#[derive(Clone, Copy, PartialEq)]
enum Phase {
    Down,      // not moved far enough yet, so it can still be a click
    Held,      // follows the mouse
    Back(f32), // let go: the rest of the way to its place, from 1 to 0
}

/// Where a dragged icon lands when it is let go.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Land {
    Pin(usize), // among the pinned ones, 0 is right after Apps
    Home,       // back to where it was
    Gone,       // no longer pinned
}

/// A place that glides: it starts and stops softly, however many frames the screen shows per second.
#[derive(Clone, Copy, Default)]
struct Spot {
    x: f32,
    v: f32, // pixels per millisecond
}

impl Spot {
    /// Moves on for `ms`, like a spring that is damped just enough not to swing. Returns whether it has arrived.
    fn glide(&mut self, to: f32, ms: f32) -> bool {
        let k = 1.0 / 45.0;
        let (d, fade) = (self.x - to, (-k * ms).exp());
        let push = self.v + d * k;
        *self = Self { x: to + (d + push * ms) * fade, v: (self.v - push * k * ms) * fade };
        let there = (self.x - to).abs() < 0.1 && self.v.abs() < 0.005;
        if there {
            *self = Self { x: to, v: 0.0 };
        }
        there
    }
}

/// Follows the mouse softly. It reports less often than the screen refreshes, and this hides that.
fn follow(v: f32, to: f32, ms: f32) -> f32 {
    let left = (to - v) * (-ms / 14.0).exp();
    if left.abs() < 0.1 { to } else { to - left }
}

/// Everything besides the icons, drawn once.
struct Art {
    plate: Sprite,
    dot: Sprite,
    front: Sprite, // dot of the active app
    behind: Sprite, // dot of one that runs without a window
    asks: Sprite,
    radius: f32,
    scale: f32,
    light: bool,
    labels: HashMap<String, Sprite>,
    badges: HashMap<(String, bool), Sprite>, // for an icon at rest, and one as large as it gets
}

/// How wide the plate of a name is.
fn label_width(g: &Gfx, name: &str, s: f32) -> Result<f32> {
    Ok((text_width(g, &g.font(13.0 * s, 500)?, name)? + 22.0 * s).ceil())
}
const LABEL: f32 = 25.0; // its height
const BADGE: f32 = 0.42; // how high a badge is, as a part of its icon
const LONGEST: f32 = 300.0; // beside an icon, where a longer name ends in dots

impl Art {
    /// For a dock whose glass is this long now.
    fn new(g: &Gfx, z: &Size, long: f32, upright: bool, corner: f32, scale: f32, light: bool) -> Result<Self> {
        let radius = (z.icon * 0.225 + z.pad).max(corner).min(z.plate() / 2.0);
        let dot = |q: f32, c| {
            let n = (q * 2.0).ceil() + 2.0;
            g.sprite(n as i32, n as i32, |rt| unsafe {
                rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: n / 2.0, Y: n / 2.0 }, radiusX: q, radiusY: q }, &brush(rt, c)?);
                Ok(())
            })
        };
        let (w, h) = if upright { (z.plate(), long.ceil()) } else { (long.ceil(), z.plate()) };
        Ok(Self { plate: g.sprite(w as i32, h as i32, |rt| panel_edge(rt, w, h, radius, light))?, dot: dot(1.9 * scale, App::ink_on(light, 0.75))?, front: dot(2.4 * scale, App::ink_on(light, 0.75))?, behind: dot(1.9 * scale, App::ink_on(light, 0.32))?, asks: dot(2.8 * scale, rgba(1.0, 0.58, 0.0, 1.0))?, radius, scale, light, labels: HashMap::new(), badges: HashMap::new() })
    }

    /// A name on a small plate. Drawn when it is first needed, then kept.
    fn label(&mut self, g: &Gfx, name: &str, most: f32) -> Result<&Sprite> {
        if !self.labels.contains_key(name) {
            self.labels.insert(name.into(), self.draw_label(g, name, most)?);
        }
        Ok(&self.labels[name])
    }

    fn draw_label(&self, g: &Gfx, name: &str, most: f32) -> Result<Sprite> {
        let s = self.scale;
        let f = g.font_cut(13.0 * s, 500)?;
        let (w, h) = (label_width(g, name, s)?.min(most), (LABEL * s).round());
        g.sprite(w as i32, h as i32, |rt| unsafe {
            let (bg, fg) = if self.light { (rgba(0.96, 0.96, 0.98, 0.94), rgba(0.0, 0.0, 0.0, 0.88)) } else { (rgba(0.16, 0.16, 0.18, 0.94), rgba(1.0, 1.0, 1.0, 0.94)) };
            let rr = D2D1_ROUNDED_RECT { rect: rect(0.5, 0.5, w - 0.5, h - 0.5), radiusX: 8.0 * s, radiusY: 8.0 * s };
            rt.FillRoundedRectangle(&rr, &brush(rt, bg)?);
            rt.DrawRoundedRectangle(&rr, &brush(rt, App::ink_on(self.light, 0.18))?, 1.0, None);
            text(rt, &f, name, rect(8.0 * s, 0.0, w - 8.0 * s, h), &brush(rt, fg)?, Align::Center);
            Ok(())
        })
    }

    /// Draws the badge with this text, unless it is there already. `icon` is the size of the icon it is for.
    fn want_badge(&mut self, g: &Gfx, t: &str, large: bool, icon: f32) -> Result<()> {
        let key = (t.to_string(), large);
        if !self.badges.contains_key(&key) {
            let (h, f) = ((icon * BADGE).round(), g.font(icon * BADGE * 0.68, 600)?);
            let w = (text_width(g, &f, t)? + h * 0.55).ceil().max(h);
            let s = g.sprite(w as i32, h as i32, |rt| unsafe {
                let rr = D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, w, h), radiusX: h / 2.0, radiusY: h / 2.0 };
                rt.FillRoundedRectangle(&rr, &brush(rt, rgba(0.93, 0.20, 0.18, 1.0))?);
                text(rt, &f, t, rect(0.0, 0.0, w, h), &brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?, Align::Center);
                Ok(())
            })?;
            self.badges.insert(key, s);
        }
        Ok(())
    }

    /// Puts a badge on the upper right corner of an icon. `out` is how far it may stand out of it.
    fn put_badge(&self, to: &Canvas, t: &str, (x, y, s): (f32, f32, f32), rest: f32, out: f32) {
        let Some(b) = self.badges.get(&(t.to_string(), s > rest + 0.5)) else { return };
        let h = if s > rest + 0.5 { s * BADGE } else { b.height() };
        let (w, out) = (b.width() * h / b.height(), out.min(s * 0.1));
        let (l, t) = (x + s + out - w, y - out);
        // At rest whole pixels keep the number sharp.
        if s > rest + 0.5 { to.put(b, l, t, w, h) } else { to.put(b, l.round(), t.round(), w, h) }
    }

    /// Puts finished pictures in their places. No shape or text is drawn here, which keeps a frame short.
    /// `ends` are the dividers and ends of `spread`, and `icon` paints one icon with its left and top edge and its size.
    fn draw(&self, to: &Canvas, v: &View, [first, second, l, r]: [f32; 4], all: impl Iterator<Item = Shown>, icon: impl Fn(usize, f32, f32, f32)) {
        let (z, upright) = (v.z, v.floor.side.upright());
        to.clear();
        // Windows only sends the mouse to pixels that are not fully clear, so the whole area gets a hint of grey.
        // The gap below is part of it: the very edge of the screen works too.
        let e = whole(v.area((l, r), (-v.base, z.plate())));
        to.set(e.left, e.top, e.right, e.bottom, pixel(rgba(0.5, 0.5, 0.5, 0.012)));
        // The plate keeps its corners and only stretches in between.
        let (thick, have) = if upright { (self.plate.width(), self.plate.height()) } else { (self.plate.height(), self.plate.width()) };
        let (long, cap) = (r - l, self.radius + 2.0);
        let along = |d: f32| if d < cap { d } else if d > long - cap { have - (long - d) } else { cap + (d - cap) * (have - 2.0 * cap) / (long - 2.0 * cap) };
        let p = v.area((l, r), (z.plate() - thick, z.plate()));
        if upright { to.stretch(&self.plate, p.left, p.top, thick, long, |d| d, along) } else { to.stretch(&self.plate, p.left, p.top, long, thick, along, |d| d) }
        for s in all {
            let q = v.icon(s.at, s.hop);
            icon(s.i, q.left, q.top, s.at.1);
            if let Some(dot) = s.dot {
                let d = match dot { Dot::Front => &self.front, Dot::Open => &self.dot, Dot::Behind => &self.behind, Dot::Asks => &self.asks };
                let q = v.dot(s.at, d.width());
                to.put(d, q.left, q.top, d.width(), d.height());
            }
        }
        for x in [Some(second), Some(first).filter(|x| second - x > 0.5)].into_iter().flatten() {
            for (q, part) in v.divider(x) {
                to.fill(q.left, q.top, q.right, q.bottom, pixel(App::ink_on(self.light, 0.22 * part)));
            }
        }
    }
}

/// Folders can be dragged into the dock, to stay there.
struct Landing(Rc<Dock>);

impl Drops for Landing {
    fn over(&self, files: &[PathBuf], x: i32, y: i32) -> Option<Goal> {
        let d = &self.0;
        let o = screens::here();
        let (x, up) = d.floor.get().back((x - o.left) as f32, (y - o.top) as f32);
        if up > d.reach() || !files.iter().all(|f| f.is_dir()) {
            return None;
        }
        d.real.set(false); // Windows does not send the mouse here while something is dragged
        d.moved(x);
        Some(Goal::Sidebar)
    }
    fn left(&self) {
        self.0.left_alone();
    }
    fn dropped(&self, files: Vec<PathBuf>, _: Goal, _: How, _: Option<(i32, i32, bool)>) {
        files.iter().for_each(|f| stack::add(f));
        self.0.left_alone();
    }
}

/// Something is dragged to the edge of the screen, so a hidden dock comes out for it.
struct Wake(Rc<Dock>);

impl Drops for Wake {
    fn over(&self, _: &[PathBuf], _: i32, _: i32) -> Option<Goal> {
        self.0.edge(true);
        Some(Goal::Sidebar)
    }
    fn left(&self) {
        self.0.edge(false);
    }
    fn dropped(&self, _: Vec<PathBuf>, _: Goal, _: How, _: Option<(i32, i32, bool)>) {}
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Dot {
    Front, // a little larger
    Open,
    Behind, // grey: it runs, but has no window
    Asks,
}

/// What there is to see of icon `i`: where it starts and how large it is, how high it hops, and its dot.
#[derive(Clone, Copy, PartialEq)]
struct Shown {
    i: usize,
    at: (f32, f32),
    hop: f32,
    dot: Option<Dot>,
    badge: usize,
}

struct Drawn {
    corner: (i32, i32),
    base: f32,
    ends: [f32; 4],
    icons: Vec<Shown>,
    name: Option<(usize, D2D_RECT_F)>,
}

impl Drawn {
    fn changed(&self, old: &Self, v: &View, beyond: f32) -> Option<Range<i32>> {
        if (self.corner, self.base, self.icons.len()) != (old.corner, old.base, old.icons.len()) || self.ends[2..] != old.ends[2..] {
            return None;
        }
        let icon = |s: &Shown| (s.at.0 - v.from - beyond, s.at.0 + s.at.1 - v.from + beyond);
        let divider = |x: f32| (x - v.from - 2.0, x - v.from + 2.0);
        let name = |(_, r): (usize, D2D_RECT_F)| if v.floor.side.upright() { (r.top, r.bottom) } else { (r.left, r.right) };
        let icons = self.icons.iter().zip(&old.icons).filter(|(a, b)| a != b).flat_map(|(a, b)| [icon(a), icon(b)]);
        let dividers = self.ends[..2].iter().zip(&old.ends[..2]).filter(|(a, b)| a != b).flat_map(|(a, b)| [divider(*a), divider(*b)]);
        let names = [self.name, old.name].into_iter().flatten().filter(|_| self.name != old.name).map(name);
        let all = icons.chain(dividers).chain(names).reduce(|a, b| (a.0.min(b.0), a.1.max(b.1)));
        Some(all.map_or(0..0, |(l, r)| l.floor() as i32 - 2..r.ceil() as i32 + 2))
    }
}

/// Where everything lies in one picture of the dock. The places given to it are those along the edge of the screen.
struct View<'a> {
    floor: Floor, // the picture, which lies at that edge
    from: f32,    // where it begins there
    base: f32,    // how far the glass is up from the edge. Below 0 while it slides away
    z: &'a Size,
}

impl View<'_> {
    /// `up` counts from the outer side of the glass.
    fn area(&self, along: (f32, f32), up: (f32, f32)) -> D2D_RECT_F {
        self.floor.area((along.0 - self.from, along.1 - self.from), (self.base + up.0, self.base + up.1))
    }
    fn icon(&self, (x, s): (f32, f32), hop: f32) -> D2D_RECT_F {
        self.area((x, x + s), (self.z.pad + hop, self.z.pad + hop + s))
    }
    fn dot(&self, (x, s): (f32, f32), n: f32) -> D2D_RECT_F {
        let (l, u) = (x + (s - n) / 2.0, self.z.pad * 0.4 - n / 2.0);
        self.area((l, l + n), (u, u + n))
    }
    /// A line of one pixel, which is shared by two while it moves. Each with its part of the colour.
    fn divider(&self, x: f32) -> [(RECT, f32); 2] {
        let (x, up) = (x - self.from - 0.5, (self.base + self.z.pad * 1.6, self.base + self.z.plate() - self.z.pad * 1.6));
        [(x.floor(), 1.0 - x.fract()), (x.floor() + 1.0, x.fract())].map(|(c, part)| (whole(self.floor.area((c, c + 1.0), up)), part))
    }
    /// The corner of a name of this size: above the middle of its icon, or beside it.
    fn label(&self, (x, s): (f32, f32), (w, h): (f32, f32), scale: f32) -> (f32, f32) {
        let (long, deep) = if self.floor.side.upright() { (h, w) } else { (w, h) };
        let l = (x + s / 2.0 - self.from - long / 2.0).clamp(4.0, (self.floor.long() - long - 4.0).max(4.0));
        let u = self.base + self.z.pad + s + 9.0 * scale;
        let r = self.floor.area((l, l + long), (u, u + deep));
        (r.left.round(), r.top.round())
    }
}

/// Starts and ends slowly.
fn ease(t: f32) -> f32 {
    t * t * (3.0 - 2.0 * t)
}

struct Size {
    icon: f32,
    pad: f32,
    space: f32,
    mag: f32,
    gap: f32,
    label: f32,
}

impl Size {
    /// Sizes for a dock with this many icons. They shrink when there are too many to fit into this `room`.
    fn of(n: usize, c: &cfg::Cfg, s: f32, room: f32, upright: bool) -> Self {
        let (icons, mag) = (n as f32 * 1.25 + 1.4, c.n("dock.magnify", 1.5, 1.0, 2.2));
        let mut fits = room * 0.96 / icons;
        if upright {
            fits = fits.min((room - 1.0) / (icons + REACH * (mag - 1.0))); // it may not grow over the menu bar. `pad` may round up
        }
        let icon = (c.n("dock.size", 40.0, 24.0, 96.0) * s).min(fits);
        Self { icon, pad: (icon * 0.31).round(), space: icon * 0.25, mag, gap: c.n("dock.gap", 6.0, 0.0, 40.0) * s, label: 34.0 * s }
    }
    fn plate(&self) -> f32 {
        self.icon + 2.0 * self.pad
    }
    /// How far up from the edge there can be something to see, with a name above the icons.
    fn height(&self) -> f32 {
        self.icon * self.mag + 2.0 * self.pad + self.label + self.gap
    }
    /// Size of an icon while it is dragged.
    fn lifted(&self) -> f32 {
        self.icon * self.mag.max(1.15)
    }
    /// The middle of an icon of this size in the dock, up from the edge.
    fn middle(&self, size: f32) -> f32 {
        self.gap + self.pad + size / 2.0
    }
}

const REACH: f32 = 2.9; // so many icons from the mouse the magnification ends

/// The dock at rest: the middle of every icon, then both dividers and both ends of the glass.
/// The first divider comes after `p` icons, the second before the last `q`: the folders and the bin. Without anything in
/// between they are one.
fn rest(n: usize, p: usize, q: usize, z: &Size, room: (f32, f32)) -> Vec<f32> {
    let (step, split) = (z.icon + z.space, z.space * 2.0); // `split` is the room for a divider
    let two = p + q < n;
    let total = n as f32 * step - z.space + if two { 2.0 * split } else { split };
    let left = room.0 + (room.1 - room.0 - total) / 2.0;
    let mid = |i: usize| left + i as f32 * step + z.icon / 2.0 + split * ((i >= p) as i32 + (two && i + q >= n) as i32) as f32;
    let cut = |i: usize| mid(i) - (z.icon + z.space + split) / 2.0;
    (0..n).map(mid).chain([cut(p), cut(n.saturating_sub(q)), left - z.pad, left + total + z.pad]).collect()
}

/// The places of `rest` for the current mouse position, given as the position and how far the icons have grown (0 to 1).
/// Returns (left, size) for every icon, then the dividers and ends.
///
/// The dock works like a magnifying glass: every spot moves away from the mouse by an amount that depends only on its
/// own distance to it. So nothing can jump, whatever lies in between, and the spot under the mouse stays put.
fn spread(at: &[f32], z: &Size, mouse: Option<(f32, f32)>) -> (Vec<(f32, f32)>, [f32; 4]) {
    let (m, grow) = mouse.map_or((0.0, 0.0), |(m, g)| (m, (z.mag - 1.0) * g));
    let reach = z.icon * REACH;
    let near = |x: f32| ((x - m) / reach).clamp(-1.0, 1.0);
    let size = |x: f32| z.icon * (1.0 + grow * (near(x) * PI / 2.0).cos().powi(2));
    // The growth added up from the mouse to this spot (the integral of the line above).
    let moved = |x: f32| x + grow * reach * (near(x) / 2.0 + (near(x) * PI).sin() / (2.0 * PI));
    let n = at.len() - 4;
    (at[..n].iter().map(|&x| (moved(x) - size(x) / 2.0, size(x))).collect(), std::array::from_fn(|i| moved(at[n + i])))
}

/// The icon at this place along the edge. Icons share the gap between them, the space around a divider belongs to none.
/// `p` icons come before the first divider and `q` after the second.
fn hit(m: f32, b: &[(f32, f32)], p: usize, q: usize, space: f32) -> Option<usize> {
    let cuts = [p, b.len().saturating_sub(q)];
    let sp = space / 2.0;
    (0..b.len()).find(|&i| {
        let l = if i == 0 || cuts.contains(&i) { b[i].0 - sp } else { (b[i - 1].0 + b[i - 1].1 + b[i].0) / 2.0 };
        let end = b[i].0 + b[i].1;
        let r = if i + 1 == b.len() || cuts.contains(&(i + 1)) { end + sp } else { (end + b[i + 1].0) / 2.0 };
        m >= l && m < r
    })
}

/// How far the glass is up from the edge. A dock that is not `shown` lies beyond it, far enough to take the shadow along.
fn base(z: &Size, shown: f32, s: f32) -> f32 {
    z.gap - (1.0 - ease(shown)) * (z.plate() + z.gap + 48.0 * s)
}

/// Whether this spot, along the edge and up from it, is on a dock between these ends once it is all the way out.
fn lands_on((x, up): (f32, f32), (l, r): (f32, f32), z: &Size) -> bool {
    x >= l && x < r && up <= z.gap + z.plate()
}

fn strip(side: Side, along: Range<i32>, s: &Surface) -> RECT {
    if side.upright() {
        RECT { left: 0, top: along.start.clamp(0, s.h), right: s.w, bottom: along.end.clamp(0, s.h) }
    } else {
        RECT { left: along.start.clamp(0, s.w), top: 0, right: along.end.clamp(0, s.w), bottom: s.h }
    }
}

/// How large the picture of the dock has to be when its glass is this `long` and `high` is the largest `Size::height`.
/// Beside the icons it is as wide as the widest `name`.
fn picture(side: Side, z: &Size, long: f32, high: f32, name: f32, room: (f32, f32), s: f32) -> (i32, i32) {
    let (more, deep) = if side.upright() { (20.0, high + name - LABEL * s) } else { (110.0, high) };
    let long = ((long + 2.0 * (z.icon * (z.mag - 1.0) * 2.0 + more * s)).ceil() as i32 + 1 & !1).min((room.1 - room.0) as i32);
    let deep = deep.ceil() as i32;
    if side.upright() { (deep, long) } else { (long, deep) }
}

/// Where a menu goes that belongs to this place along the edge, and keeps so far away from it.
fn beside(f: Floor, along: f32, up: f32) -> At {
    let (x, up) = (along as i32, up as i32);
    match f.side {
        Side::Bottom => At::Above(x, f.h as i32 - up),
        Side::Left => At::RightOf(up, x),
        Side::Right => At::LeftOf(f.w as i32 - up, x),
    }
}

/// An icon whose middle is held this far up from the edge is out of the dock. It takes less to stay there.
fn far(up: f32, was: bool, z: &Size) -> bool {
    up - z.gap - z.plate() > z.icon * if was { 1.2 } else { 1.5 }
}

/// Where a picture of this size begins along the edge of the screen, and its corner. It is in the middle of the `room`.
fn corner(f: Floor, room: (f32, f32), w: i32, h: i32) -> (i32, (i32, i32)) {
    let (long, deep) = if f.side.upright() { (h, w) } else { (w, h) };
    let l = (room.0 as i32 + room.1 as i32 - long) / 2;
    let r = f.area((l as f32, (l + long) as f32), (0.0, deep as f32));
    (l, (r.left as i32, r.top as i32))
}

/// Where icon `i` lands when its middle is held at `x`, for a dock at rest. `p` icons come before the first divider.
fn land(x: f32, far: bool, i: usize, was: Land, home: &[f32], p: usize, z: &Size) -> Land {
    let pinned = i < p;
    // Once a place is chosen it takes a bit more to leave it, so a trembling hand moves nothing.
    let sticky = if was == Land::Home { 0.0 } else { z.space };
    if far || !pinned && x > home[home.len() - 4] + sticky {
        return if far && pinned { Land::Gone } else { Land::Home };
    }
    let last = p - 1 - pinned as usize;
    let k = (x - home[0]) / (z.icon + z.space) - 1.0;
    match was {
        Land::Pin(o) if (k - o as f32).abs() < 0.6 => Land::Pin(o.min(last)),
        _ => Land::Pin((k.round().max(0.0) as usize).min(last)),
    }
}

/// The new order of `n` icons when icon `i` lands, as their old numbers, and how many now come before the first divider.
/// A removed icon is left out, or becomes the last of the open apps when its app is `open`. Apps and the last `q` never move.
fn order(n: usize, p: usize, q: usize, i: usize, to: Land, open: bool) -> (Vec<usize>, usize) {
    let mut v: Vec<usize> = (0..n).collect();
    if to == Land::Home || i == 0 || i + q >= n {
        return (v, p);
    }
    v.remove(i);
    let mut p = p - (i < p) as usize;
    if let Land::Pin(k) = to {
        v.insert((k + 1).min(p), i);
        p += 1;
    } else if open {
        v.insert(n - q - 1, i);
    }
    (v, p)
}

/// The places of `rest` while icon `i` is in the air: a gap is open where it would land. A removed one stays at `now`.
#[allow(clippy::too_many_arguments)]
fn parted(n: usize, p: usize, q: usize, i: usize, to: Land, now: f32, z: &Size, room: (f32, f32)) -> Vec<f32> {
    let (new, p) = order(n, p, q, i, to, false);
    let r = rest(new.len(), p, q, z, room);
    let mut v = vec![now; n];
    new.iter().zip(&r).for_each(|(&o, x)| v[o] = *x);
    v.extend(&r[new.len()..]);
    v
}

impl Dock {
    pub fn new(c: &crate::glass::Compose) -> Result<Rc<Self>> {
        let hwnd = create(w!("lumra dock"), false)?;
        let ghost = create(w!("lumra lifted icon"), false)?;
        unsafe { SetWindowLongPtrW(ghost, GWL_EXSTYLE, GetWindowLongPtrW(ghost, GWL_EXSTYLE) | WS_EX_TRANSPARENT.0 as isize) }; // the mouse goes through it
        let d = Rc::new(Self {
            hwnd,
            glass: Glass::new(c).and_then(|g| g.liquid(crate::glass::Kind::Icons))?,
            edge: Edge::new()?,
            pace: Pace::new(hwnd, STEP),
            surf: Default::default(),
            tiles: Default::default(),
            icons: Icons::new(hwnd),
            art: Default::default(),
            drawn: Default::default(),
            floor: Default::default(),
            room: Default::default(),
            aim: Default::default(),
            mouse: Default::default(),
            inside: Default::default(),
            real: Default::default(),
            waking: Default::default(),
            reserved: Default::default(),
            linger: Default::default(),
            coming: Default::default(),
            held: Default::default(),
            grow: Default::default(),
            shown: Cell::new(1.0),
            visible: Default::default(),
            boxes: Default::default(),
            bounce: Default::default(),
            calls: Default::default(),
            hopping: Default::default(),
            bin: sys::bin_full().into(),
            last: Cell::new(Instant::now()),
            covered: Default::default(),
            high: Default::default(),
            row: Default::default(),
            drag: Default::default(),
            spent: Default::default(),
            ghost,
            lift: Default::default(),
            behind: Default::default(),
            stack: Default::default(),
        });
        attach(hwnd, d.clone());
        let _ = explorer::accept(hwnd, Rc::new(Landing(d.clone())));
        let _ = explorer::accept(d.edge.hwnd, Rc::new(Wake(d.clone())));
        Ok(d)
    }

    fn size(&self) -> Size {
        self.sized(self.tiles.borrow().len())
    }

    fn sized(&self, n: usize) -> Size {
        let (a, room) = (app(), self.room.get());
        Size::of(n, &a.cfg(), a.scale, room.1 - room.0, self.side().upright())
    }

    pub fn side(&self) -> Side {
        self.floor.get().side
    }

    /// How much of the right end of the screen belongs to the dock.
    pub fn keeps_right(&self) -> i32 {
        if self.side() == Side::Right && !self.autohide() { self.strip() } else { 0 }
    }

    /// How deep the strip is that windows leave free.
    fn strip(&self) -> i32 {
        let z = self.sized(0);
        (z.plate() + z.gap).round() as i32
    }

    /// Shows the glass as clear as the slider says.
    pub fn retint(&self) {
        let _ = app().tint_dock(&self.glass);
    }

    fn autohide(&self) -> bool {
        app().cfg().b("dock.autohide", false)
    }

    pub fn layout(&self) -> Result<()> {
        let a = app();
        self.stop();
        self.stand();
        let side = self.side();
        if a.trying.get() || !screens::first() {
            // The rest waits until the slider lets go: it moves every full window and reads all icons again.
        } else if a.cfg().b("dock.hide_windows_taskbar", true) {
            taskbar::hide();
        } else {
            taskbar::restore();
        }
        if a.trying.get() {
        } else {
            let edge = match side {
                Side::Bottom => ABE_BOTTOM,
                Side::Left => ABE_LEFT,
                Side::Right => ABE_RIGHT,
            };
            let bar = (!self.autohide()).then(|| (edge, self.strip()));
            let change = || match bar {
                Some((edge, strip)) => Some(appbar::reserve(self.hwnd, edge, strip)),
                None => {
                    appbar::release(self.hwnd);
                    None
                }
            };
            // Not at the start: the icons lie where the taskbar left them room. And not at the sides, where whole columns
            // of them would lie under the dock: Windows moves all of them over then.
            let low = |b: Option<(u32, i32)>| b.is_none_or(|b| b.0 == ABE_BOTTOM);
            if self.reserved.replace(Some(bar)).is_some_and(|was| was != bar && low(was) && low(bar)) && screens::first() { places::keep(change) } else { change(); }
        }
        if !a.trying.get() {
            self.icons.renew();
        }
        *self.art.borrow_mut() = None;
        *self.surf.borrow_mut() = None; // made again by reload, in the right size
        let deep = self.deep() as i32;
        match side {
            Side::Bottom => self.glass.place(0, a.sh - deep, a.sw, deep, a.corner())?,
            Side::Left => self.glass.place(0, 0, deep, a.sh, a.corner())?,
            Side::Right => self.glass.place(a.sw - deep, 0, deep, a.sh, a.corner())?,
        }
        self.glass.cut(side == Side::Left, side == Side::Right)?;
        a.tint_dock(&self.glass)?;
        self.reload()?;
        self.cover(self.covered.get());
        self.stay(); // a dock that should hide now slides away in a moment
        self.animate();
        Ok(())
    }

    /// Finds out at which edge of the screen the dock stands now, and how much of it is free.
    fn stand(&self) {
        let a = app();
        let side = Side::of(&a.cfg().s("dock.side", "bottom"));
        let floor = Floor { side, w: a.sw as f32, h: a.sh as f32 };
        self.room.set(if side.upright() { (a.bar.get().map_or(0, |b| b.bottom()) as f32, floor.h) } else { (0.0, floor.w) });
        let was = self.floor.replace(floor);
        if was.w > 0.0 && was.side != side {
            // The mouse stays where the dock was, and the dock slides in at its new place.
            for c in [&self.inside, &self.real, &self.waking] {
                c.set(false);
            }
            self.mouse.set(None);
            self.grow.set(0.0);
            self.shown.set(0.0);
            self.appear();
            self.shown.set(0.001);
        }
    }

    /// The depth of the window that shows the glass.
    fn deep(&self) -> f32 {
        self.sized(0).height().ceil()
    }

    /// Called every two seconds: the bin may have been filled or emptied.
    pub fn look_at_bin(&self) {
        let full = sys::bin_full();
        if self.bin.replace(full) != full {
            let z = self.size();
            self.icons.redo(BIN, (z.icon * z.mag).ceil() as i32);
            let _ = self.render();
        }
    }

    pub fn cover(&self, on: bool) {
        self.covered.set(on);
        if on {
            self.stop();
        }
        let _ = self.edge.show(self.autohide() && !on, whole(self.floor.get().area(self.room.get(), (0.0, 1.0))));
        self.visible.set(false);
        self.appear();
    }

    /// Switches the windows on or off. A hidden dock costs nothing, not even its blur.
    fn appear(&self) {
        let on = can_be_seen(self.covered.get(), self.shown.get(), self.tiles.borrow().len());
        if on == self.visible.replace(on) && on {
            return;
        }
        self.glass.show(on);
        unsafe {
            let _ = ShowWindow(self.hwnd, if on { SW_SHOWNOACTIVATE } else { SW_HIDE });
        }
        self.raise();
    }

    /// Puts the dock on top again. Called whenever windows changed: Windows often goes on showing the old picture in the
    /// glass until the glass changes its place among the windows. Here it goes below the edge and back up.
    pub fn raise(&self) {
        if self.visible.get() {
            // A window on its way into an icon goes in front of the glass and behind the icon.
            match app().genie.get().and_then(|g| g.layers()) {
                Some([a, b]) => stack(&[self.hwnd, a, b, self.glass.hwnd, self.edge.hwnd]),
                None => stack(&[self.hwnd, self.glass.hwnd, self.edge.hwnd]),
            }
        }
    }

    /// Its windows from front to back, also while they are hidden.
    pub fn layers(&self) -> [HWND; 3] {
        [self.hwnd, self.glass.hwnd, self.edge.hwnd]
    }

    /// Keeps the dock for a moment after the mouse left, so a slip of the hand does not hide it.
    fn stay(&self) {
        if self.autohide() {
            self.linger.set(true);
            unsafe { SetTimer(Some(self.hwnd), LINGER, 350, None) };
        }
    }

    /// Something is still on its way to an icon, so a dock that hides has to wait.
    pub fn wait(&self) {
        self.stay();
    }

    /// The mouse rests at the edge of the screen, or left it.
    pub fn edge(&self, on: bool) {
        if self.waking.replace(on) != on {
            if !on {
                self.stay();
            }
            self.animate();
        }
    }

    pub fn menu_closed(&self) {
        // It may have closed because another one opened.
        let other = app().menu().open.get() || self.stack.get().is_some_and(|s| s.on());
        if !other && self.held.replace(false) {
            self.stay();
            self.animate();
        }
    }

    /// The mouse is at this place along the edge, over the dock.
    pub fn moved(&self, x: f32) {
        self.aim.set(x);
        if self.grow.get() == 0.0 {
            self.mouse.set(Some(x));
        }
        self.inside.set(true);
        self.animate();
    }

    /// Used by tools/test-smooth.ps1: a mouse position that does not come from the real mouse.
    pub fn scripted(&self, x: f32) {
        trace::note("sweep", Instant::now(), x);
        self.real.set(false);
        self.moved(x);
    }

    /// Slow work can wait while this is true, so the movement stays smooth.
    pub fn moving(&self) -> bool {
        self.pace.on() && !self.hopping.get()
    }

    pub fn called(&self, h: HWND) -> bool {
        let h = unsafe { GetAncestor(h, GA_ROOTOWNER) };
        app().cfg().b("dock.attention", true) && h != in_front() && self.calls.borrow_mut().add(h.0 as isize)
    }

    fn ring(&self, tiles: &[Tile]) {
        let ids = self.calls.borrow_mut().ring(in_front().0 as isize, tiles);
        self.bounce.borrow_mut().retain(|id, b| !b.calls || tiles.iter().any(|t| t.entry.id == *id && self.calls.borrow().wait_for(t)));
        for id in ids {
            if id == apps::QUESTION {
                self.stay();
            }
            let hops = if id == apps::QUESTION { 16.0 } else { 3.0 };
            self.bounce.borrow_mut().insert(id, Launch::call(hops));
            self.animate();
        }
    }

    /// An app was started, here or from the search window: its icon hops until its first window is there.
    pub fn launching(&self, id: &str) {
        let has = self.tiles.borrow().iter().any(|t| t.entry.id.eq_ignore_ascii_case(id) && !t.wins.is_empty());
        let real = app().catalog.borrow().by_id(id).map(|e| e.id.clone());
        if let (false, Some(id)) = (has || [APPS, BIN].contains(&id), real) {
            self.bounce.borrow_mut().entry(id).or_insert_with(Launch::new);
            let _ = self.reload();
            self.animate();
        }
    }

    /// Where a window goes when it is minimised, and comes from: its icon. A hidden dock comes out for that.
    pub fn place_of(&self, h: HWND) -> Option<RECT> {
        if self.covered.get() || !screens::is_here(h) {
            return None;
        }
        let i = self.tiles.borrow().iter().position(|t| t.wins.contains(&h))?;
        let (x, s) = *self.boxes.borrow().get(i)?;
        if self.autohide() {
            self.stay();
            self.animate();
        }
        let m = self.size().middle(s);
        let (r, o) = (whole(self.floor.get().area((x, x + s), (m - s / 2.0, m + s / 2.0))), screens::here());
        Some(RECT { left: r.left + o.left, top: r.top + o.top, right: r.right + o.left, bottom: r.bottom + o.top })
    }

    /// The real mouse is on the dock.
    fn came(&self, x: f32) {
        if !self.inside.get() {
            self.track();
        }
        self.real.set(true);
        self.moved(x);
    }

    /// Windows says nothing when a hidden dock slides under a mouse that stands still, and the dock would leave again.
    fn look_for_mouse(&self) {
        if !self.autohide() || !self.visible.get() || self.inside.get() {
            return;
        }
        let mut p = POINT::default();
        if unsafe { GetCursorPos(&mut p).is_ok() && WindowFromPoint(p) == self.hwnd } {
            let o = screens::here();
            let (x, up) = self.floor.get().back((p.x - o.left) as f32, (p.y - o.top) as f32);
            if up <= self.reach() {
                self.came(x);
            }
        }
    }

    /// The dock still slides out, and the mouse is where it will be.
    fn on_the_way(&self) -> bool {
        if !self.linger.get() || !self.visible.get() || self.shown.get() == 1.0 || self.row.borrow().is_empty() {
            return false; // or it has no icons yet, right after the start
        }
        let z = self.size();
        let [_, _, l, r] = self.place(&z).1;
        screens::mouse().is_some_and(|p| lands_on(self.floor.get().back(p.x as f32, p.y as f32), (l, r), &z))
    }

    pub fn left_alone(&self) {
        self.inside.set(false);
        self.real.set(false);
        self.stay();
        self.animate();
    }

    /// Rebuilds the list of apps: pinned ones first, then everything else that is open.
    pub fn reload(&self) -> Result<()> {
        let cat = app().catalog.borrow().clone();
        if cat.list.is_empty() {
            return Ok(()); // still reading the app list
        }
        let _t = trace::Span::new("reload");
        let known = |id: &str, name: &str| cat.by_id(id).cloned().unwrap_or_else(|| Entry { name: if id.contains(":\\") { apps::program_name(id) } else { name.into() }, id: id.into(), target: String::new() });
        let mut v = vec![Tile { entry: known(APPS, "Apps"), pinned: true, wins: vec![] }];
        self.follow_taskbar(&cat);
        let shown = || self.tiles.borrow().iter().filter(|t| t.pinned && t.entry.id != APPS && t.entry.id != BIN).map(|t| t.entry.id.clone()).collect();
        for id in pins().unwrap_or_else(|_| shown()) {
            let twice = v.iter().any(|t| t.entry.id.eq_ignore_ascii_case(&id));
            if !twice && (cat.by_id(&id).is_some() || id.contains(":\\")) {
                v.push(Tile { entry: known(&id, &id), pinned: true, wins: vec![] });
            }
        }
        // Keep running apps in the order they first appeared.
        let old: Vec<String> = self.tiles.borrow().iter().filter(|t| !t.pinned).map(|t| t.entry.id.clone()).collect();
        let mut extra: Vec<Tile> = vec![];
        let (here, mut elsewhere) = (screens::shown_here(), vec![]);
        for h in apps::windows() {
            let Some(e) = cat.of_window(h).filter(|e| e.id != apps::QUESTION || app().cfg().b("dock.questions", true)) else { continue };
            if !here(h) {
                elsewhere.push(e.id);
                continue;
            }
            match v.iter_mut().chain(extra.iter_mut()).find(|t| t.entry.id.eq_ignore_ascii_case(&e.id)) {
                Some(t) => t.wins.push(h),
                None => extra.push(Tile { entry: e, pinned: false, wins: vec![h] }),
            }
        }
        self.learn(&v, &mut extra);
        extra.retain(|t| !t.wins.is_empty() || !elsewhere.contains(&t.entry.id));
        self.ring(&[&v[..], &extra[..]].concat());
        for (id, b) in self.bounce.borrow_mut().iter_mut() {
            match v.iter().chain(&extra).find(|t| t.entry.id == *id) {
                Some(t) if t.wins.is_empty() => {}
                Some(_) => b.arrived(),
                None => extra.push(Tile { entry: known(id, id), pinned: false, wins: vec![] }),
            }
        }
        extra.sort_by_key(|t| old.iter().position(|o| *o == t.entry.id).unwrap_or(usize::MAX));
        v.extend(extra);
        v.extend(stack::folders().into_iter().map(|f| Tile { entry: Entry { name: f.name(), id: f.id(), target: String::new() }, pinned: false, wins: vec![] }));
        v.push(Tile { entry: known(BIN, "Recycle Bin"), pinned: true, wins: vec![] });
        let z = self.sized(v.len());
        let px = (z.icon * z.mag).ceil() as i32;
        for t in &v {
            self.icons.want(&t.entry.id, px);
        }
        self.take(v);
        self.fit()?;
        self.render()?;
        if !self.visible.get() {
            self.appear();
        }
        Ok(())
    }

    /// Finds the apps that run without a window. One that is not pinned stays in the dock then, as long as it was seen open.
    fn learn(&self, pinned: &[Tile], extra: &mut Vec<Tile>) {
        if !app().cfg().b("dock.background", true) {
            return;
        }
        self.behind.learn(pinned.iter().chain(extra.iter()).map(|t| (t.entry.id.as_str(), &t.wins[..])));
        let old = self.tiles.borrow();
        let is = |t: &Tile, o: &Tile| t.entry.id == o.entry.id;
        if old.iter().any(|o| !o.wins.is_empty() && !pinned.iter().chain(extra.iter()).any(|t| is(t, o) && !t.wins.is_empty())) {
            self.behind.watch();
            unsafe { SetTimer(Some(self.hwnd), LOOK, 900, None) };
        }
        let lost: Vec<Tile> = old.iter().filter(|o| self.behind.met(&o.entry.id) && !pinned.iter().chain(extra.iter()).any(|t| is(t, o))).map(|o| Tile { pinned: false, wins: vec![], ..o.clone() }).collect();
        let open = pinned.iter().chain(extra.iter()).filter(|t| !t.wins.is_empty()).map(|t| &t.entry);
        self.behind.look(pinned.iter().filter(|t| t.wins.is_empty()).chain(&lost).map(|t| &t.entry), open);
        extra.extend(lost.into_iter().filter(|t| self.behind.has(&t.entry.id)));
    }

    fn follow_taskbar(&self, cat: &apps::Catalog) {
        if self.holding() || !screens::first() {
            return;
        }
        if !follows_taskbar() {
            return pinned::forget();
        }
        if let Ok(p) = pins() {
            pinned::take_over(&p, cat, write_pins);
        }
    }

    pub fn look_at_taskbar(&self) {
        if screens::first() && !self.covered.get() && !self.holding() && follows_taskbar() && pinned::has_changed() {
            let _ = self.reload();
        }
    }

    /// Called every two seconds: an app without a window may have ended, or started.
    pub fn look_behind(&self) {
        if !self.covered.get() && self.drag.borrow().is_none() && self.behind.due() && app().cfg().b("dock.background", true) {
            let _ = self.reload();
        }
    }

    /// Shows this list of icons. During a drag they glide to their new places.
    fn take(&self, v: Vec<Tile>) {
        let gliding = self.lifted() || self.row.borrow().iter().any(|s| s.v != 0.0);
        let old = self.tiles.replace(v);
        if self.holding() && self.held_at().is_none() {
            self.cancel(); // the app closed or was unpinned
        }
        let goal = self.goal(&self.size());
        let row = self.row.take();
        let tiles = self.tiles.borrow();
        let was = |i: usize| match tiles.get(i) {
            Some(t) => old.iter().position(|o| o.entry.id == t.entry.id),
            None => Some(old.len() + i - tiles.len()),
        };
        let spot = |(i, x): (usize, &f32)| was(i).filter(|_| gliding).and_then(|w| row.get(w).copied()).unwrap_or(Spot { x: *x, v: 0.0 });
        *self.row.borrow_mut() = goal.iter().enumerate().map(spot).collect();
    }

    /// Keeps the drawing surface only as large as the dock can get, plus room for the names.
    fn fit(&self) -> Result<()> {
        let (a, z, room, side) = (app(), self.size(), self.room.get(), self.side());
        let ends = rest(self.tiles.borrow().len(), self.kept(), self.tail(), &z, room);
        let mut name = 0f32;
        for t in self.tiles.borrow().iter().filter(|_| side.upright()) {
            name = name.max(label_width(&a.gfx, &t.entry.name, a.scale)?.min(self.longest()));
        }
        let (w, h) = picture(side, &z, ends[ends.len() - 1] - ends[ends.len() - 2], self.sized(0).height(), name, room, a.scale);
        if self.surf.borrow().as_ref().is_none_or(|s| s.w != w || s.h != h) {
            *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, w, h)?);
            self.drawn.take();
        }
        Ok(())
    }

    /// The widest a name may be.
    fn longest(&self) -> f32 {
        if self.side().upright() { LONGEST * app().scale } else { f32::INFINITY }
    }

    /// How far up the mouse is over the dock. The names beside the icons do not count, they reach far into the screen.
    fn reach(&self) -> f32 {
        if self.side().upright() {
            let z = self.size();
            return z.height() - z.label;
        }
        self.surf.borrow().as_ref().map_or(0, |s| s.h) as f32
    }

    /// How many icons come before the first divider: Apps and the pinned ones.
    fn kept(&self) -> usize {
        let t = self.tiles.borrow();
        t.iter().position(|t| !t.pinned).unwrap_or(t.len().saturating_sub(1))
    }

    /// Where everything should rest now. A lifted icon leaves a gap where it would land.
    fn goal(&self, z: &Size) -> Vec<f32> {
        let (n, p, q, room) = (self.tiles.borrow().len(), self.kept(), self.tail(), self.room.get());
        let to = self.drag.borrow().as_ref().filter(|d| d.phase == Phase::Held).map(|d| d.to);
        let (Some(i), Some(to)) = (self.held_at(), to) else { return rest(n, p, q, z, room) };
        parted(n, p, q, i, to, self.row.borrow().get(i).map_or(0.0, |s| s.x), z, room)
    }

    /// Where everything is right now, see `spread`.
    fn place(&self, z: &Size) -> (Vec<(f32, f32)>, [f32; 4]) {
        let g = ease(self.grow.get());
        let row: Vec<f32> = self.row.borrow().iter().map(|s| s.x).collect();
        spread(&row, z, self.mouse.get().filter(|_| g > 0.0 && z.mag > 1.0).map(|m| (m, g)))
    }

    fn render(&self) -> Result<()> {
        self.drawn.take();
        self.frame()
    }

    fn frame(&self) -> Result<()> {
        let t = Instant::now();
        let r = self.paint();
        trace::note("frame", t, self.mouse.get().unwrap_or(-1.0));
        r.and(self.paint_ghost())
    }

    /// Draws the lifted icon in its own small window, or puts that window away.
    fn paint_ghost(&self) -> Result<()> {
        let (mut lift, mut art, drag) = (self.lift.borrow_mut(), self.art.borrow_mut(), self.drag.borrow());
        let (Some(d), Some(art)) = (drag.as_ref().filter(|_| self.lifted()), art.as_mut()) else {
            if lift.take().is_some() {
                let _ = unsafe { ShowWindow(self.ghost, SW_HIDE) };
            }
            return Ok(());
        };
        let (a, z) = (app(), self.size());
        let (label, space) = (art.label(&a.gfx, "Remove", f32::INFINITY)?, 9.0 * a.scale);
        let new = lift.is_none();
        if new {
            let (w, h) = (label.width().max(z.lifted()) + 4.0, label.height() + space + z.lifted() + 4.0);
            *lift = Some(Surface::new(&a.gfx, self.ghost, w.ceil() as i32, h.ceil() as i32)?);
        }
        let surf = lift.as_ref().expect("just made");
        let ((mut x, mut up, mut s), mut alpha) = (d.at, 1.0);
        if let Phase::Back(t) = d.phase {
            let mix = |to: f32, from: f32| to + (from - to) * ease(t);
            match self.held_at().and_then(|i| self.boxes.borrow().get(i).copied()) {
                Some(b) => (x, up, s) = (mix(b.0 + b.1 / 2.0, x), mix(z.middle(b.1), up), mix(b.1, s)),
                None => alpha = t, // it has no place any more
            }
        }
        let (x, y) = self.floor.get().xy(x, up);
        let (l, t) = ((x - surf.w as f32 / 2.0).floor(), (y + s / 2.0 + 2.0 - surf.h as f32).floor());
        let (to, top) = (surf.canvas(), y - s / 2.0 - t);
        to.clear();
        self.icons.paint(&to, &d.id, x - s / 2.0 - l, top, s);
        if d.to == Land::Gone {
            let (w, h) = (label.width(), label.height());
            to.put(label, ((surf.w as f32 - w) / 2.0).round(), (top - space - h).round(), w, h);
        }
        surf.present(l as i32, t as i32, (alpha * 255.0) as u8)?;
        if new {
            unsafe {
                let _ = ShowWindow(self.ghost, SW_SHOWNOACTIVATE);
                let _ = SetWindowPos(self.ghost, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            }
        }
        Ok(())
    }

    fn paint(&self) -> Result<()> {
        let t0 = Instant::now();
        let (a, z) = (app(), self.size());
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        let tiles = self.tiles.borrow();
        if tiles.is_empty() {
            return Ok(());
        }
        let (pos, ends) = self.place(&z);
        let [_, _, l, r] = ends;
        if self.shown.get() == 0.0 {
            *self.boxes.borrow_mut() = pos;
            return Ok(());
        }
        let floor = self.floor.get();
        let mut art = self.art.borrow_mut();
        if art.is_none() {
            *art = Some(Art::new(&a.gfx, &z, r - l, floor.side.upright(), a.corner(), a.scale, a.light())?);
        }
        let art = art.as_mut().expect("just made");
        let (from, (x, y)) = corner(floor, self.room.get(), surf.w, surf.h);
        let view = View { floor: Floor { side: floor.side, w: surf.w as f32, h: surf.h as f32 }, from: from as f32, base: base(&z, self.shown.get(), a.scale), z: &z };
        let t = Instant::now();
        // The window of the glass is as long as the edge of the screen.
        let under = if floor.side.upright() { Floor { w: self.deep(), ..floor } } else { Floor { h: self.deep(), ..floor } };
        let p = View { floor: under, from: 0.0, ..view }.area((l, r), (0.0, z.plate()));
        self.glass.shape(p.left, p.top, p.right - p.left, p.bottom - p.top, art.radius)?;
        trace::note("glass", t, 0.0);
        let lifted = self.held_at().filter(|_| self.lifted());
        let icons = tiles.iter().enumerate().filter(|(i, _)| Some(*i) != lifted).map(|(i, t)| Shown {
            i,
            at: pos[i],
            hop: self.bounce.borrow().get(&t.entry.id).map_or(0.0, |b| b.height() * z.icon * 0.44),
            dot: dot(t, a.active.get(), self.calls.borrow().wait_for(t), self.behind.has(&t.entry.id)),
            badge: badge::of(&t.entry.id),
        }).collect::<Vec<_>>();
        let badges: Vec<Option<String>> = tiles.iter().map(|t| Some(badge::of(&t.entry.id)).filter(|n| *n > 0).map(badge::text)).collect();
        for t in badges.iter().flatten() {
            art.want_badge(&a.gfx, t, false, z.icon)?;
            art.want_badge(&a.gfx, t, true, z.icon * z.mag)?;
        }
        let end = pos[pos.len() - 1].0;
        *self.boxes.borrow_mut() = pos;
        let name = match self.hit().filter(|_| self.inside.get() && !self.lifted()) {
            Some(i) => {
                let s = art.label(&a.gfx, &tiles[i].entry.name, self.longest())?;
                let (w, h) = (s.width(), s.height());
                let (l, t) = view.label(self.boxes.borrow()[i], (w, h), a.scale);
                Some((i, D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h }))
            }
            None => None,
        };
        let now = Drawn { corner: (x, y), base: view.base, ends, icons, name };
        let part = self.drawn.take().and_then(|old| now.changed(&old, &view, z.space)).map(|p| strip(floor.side, p, surf));
        if part.is_some_and(|p| p.right <= p.left || p.bottom <= p.top) {
            *self.drawn.borrow_mut() = Some(now);
            return Ok(());
        }
        let to = part.map_or_else(|| surf.canvas(), |p| surf.canvas().only(p));
        art.draw(&to, &view, ends, now.icons.iter().copied(), |i, x, y, s| {
            self.icons.paint(&to, &tiles[i].entry.id, x, y, s);
            if let Some(t) = &badges[i] {
                art.put_badge(&to, t, (x, y, s), z.icon, z.space * 0.5);
            }
        });
        trace::note("last icon", t0, end);
        if let Some((i, r)) = now.name {
            to.put(art.label(&a.gfx, &tiles[i].entry.name, self.longest())?, r.left, r.top, r.right - r.left, r.bottom - r.top);
        }
        let t = Instant::now();
        let r = part.map_or_else(|| surf.present(x, y, 255), |p| surf.patch(p));
        trace::note("present", t, 0.0);
        *self.drawn.borrow_mut() = r.is_ok().then_some(now);
        r
    }

    /// The number on an icon changed.
    pub fn badged(&self) {
        if !self.covered.get() {
            let _ = self.render();
        }
    }

    /// The icon at the mouse.
    fn hit(&self) -> Option<usize> {
        hit(self.aim.get(), &self.boxes.borrow(), self.kept(), self.tail(), self.size().space)
    }

    fn animate(&self) {
        if !self.pace.set(true) {
            self.last.set(Instant::now());
        }
    }

    /// One animation step. The ticks stop as soon as nothing moves, so an idle dock costs nothing.
    fn step(&self) {
        let now = Instant::now();
        let ms = ((now - self.last.replace(now)).as_secs_f32() * 1000.0).min(40.0);
        let toward = |v: f32, t: f32, time: f32| if v < t { (v + ms / time).min(t) } else { (v - ms / time).max(t) };
        let held = self.drag.borrow().as_ref().is_some_and(|d| d.phase == Phase::Held);
        if self.real.get() && (held || self.inside.get()) && let Some(p) = screens::mouse() {
            let (x, up) = self.floor.get().back(p.x as f32, p.y as f32);
            if held || up <= self.reach() {
                self.aim.set(x); // newer than the last mouse message
                self.high.set(up);
            }
        }
        if held {
            self.steer();
        }
        let inside = self.inside.get();
        let x = self.mouse.get().map(|m| follow(m, self.aim.get(), ms));
        self.mouse.set(x);
        let goal = self.goal(&self.size());
        let calm = self.row.borrow_mut().iter_mut().zip(&goal).fold(true, |calm, (s, to)| s.glide(*to, ms) && calm);
        let calm = self.carry(ms) && calm;
        let want = if inside { 1.0 } else { 0.0 };
        self.grow.set(toward(self.grow.get(), want, 150.0));
        let show = if !self.autohide() || inside || self.waking.get() || self.linger.get() || self.held.get() || self.drag.borrow().is_some() { 1.0 } else { 0.0 };
        self.shown.set(toward(self.shown.get(), show, 230.0));
        let starting = self.bounce.borrow().len();
        self.bounce.borrow_mut().retain(|_, b| !b.over());
        let ended = self.bounce.borrow().len() < starting;
        let rests = calm && x.is_none_or(|x| x == self.aim.get()) && self.grow.get() == want && self.shown.get() == show;
        self.hopping.set(rests);
        let still = rests && (self.bounce.borrow().is_empty() || self.shown.get() == 0.0); // a hidden dock hops for nobody
        if still {
            self.pace.set(false);
            if want == 0.0 {
                self.mouse.set(None);
            }
        }
        let _ = self.frame();
        self.appear();
        self.look_for_mouse();
        if ended {
            let _ = self.reload(); // an app that never showed a window leaves again
        }
    }

    /// The number of the dragged icon, as long as it is in the dock.
    fn held_at(&self) -> Option<usize> {
        let drag = self.drag.borrow();
        let id = &drag.as_ref()?.id;
        self.tiles.borrow().iter().position(|t| t.entry.id == *id)
    }

    /// The mouse button is down on an icon, which may already follow the mouse.
    fn holding(&self) -> bool {
        self.drag.borrow().as_ref().is_some_and(|d| matches!(d.phase, Phase::Down | Phase::Held))
    }

    /// An icon is in the air, so the dock itself does not show it.
    fn lifted(&self) -> bool {
        self.drag.borrow().as_ref().is_some_and(|d| d.phase != Phase::Down)
    }

    /// Apps, the folders and the bin keep their places.
    fn movable(&self, i: usize) -> bool {
        i > 0 && i + self.tail() < self.tiles.borrow().len()
    }

    /// How many icons come after the second divider: the folders and the bin.
    fn tail(&self) -> usize {
        1 + self.tiles.borrow().iter().filter(|t| stack::path(&t.entry.id).is_some()).count()
    }

    /// The button went down here. That becomes a click, or a drag when the mouse moves on.
    fn press(&self, x: f32, up: f32) {
        self.spent.set(false);
        self.drag.replace(None); // one that is still on its way is there now
        self.aim.set(x);
        self.high.set(up);
        let (n, z) = (self.tiles.borrow().len(), self.size());
        let Some(i) = self.hit().filter(|&i| i < n && !app().menu().open.get()) else { return };
        let near = screens::mouse().is_some_and(|c| {
            let c = self.floor.get().back(c.x as f32, c.y as f32);
            (c.0 - x).hypot(c.1 - up) < 24.0 * app().scale
        });
        self.real.set(near); // a test presses without the real mouse
        unsafe { SetCapture(self.hwnd) };
        let b = self.boxes.borrow()[i];
        *self.drag.borrow_mut() = Some(Drag {
            id: self.tiles.borrow()[i].entry.id.clone(),
            phase: Phase::Down,
            down: (x, up),
            hold: (b.0 + b.1 / 2.0 - x, z.middle(b.1) - up),
            off: rest(n, self.kept(), self.tail(), &z, self.room.get())[i] - x,
            at: Default::default(),
            far: false,
            to: Land::Home,
        });
    }

    /// The mouse moved with the button down on an icon.
    fn pull(&self, x: f32, up: f32) {
        self.high.set(up);
        let phase = self.drag.borrow().as_ref().map(|d| (d.phase, (x - d.down.0).hypot(up - d.down.1)));
        match phase {
            Some((Phase::Down, way)) if way <= 6.0 * app().scale || !self.held_at().is_some_and(|i| self.movable(i)) => return self.moved(x),
            Some((Phase::Down, _)) => self.lift_off(),
            _ => {}
        }
        self.aim.set(x);
        self.steer();
        self.animate();
    }

    /// The icon leaves the dock and follows the mouse from now on.
    fn lift_off(&self) {
        let Some((i, b)) = self.held_at().and_then(|i| Some((i, *self.boxes.borrow().get(i)?))) else { return };
        if let Some(d) = self.drag.borrow_mut().as_mut() {
            d.phase = Phase::Held;
            d.at = (b.0 + b.1 / 2.0, self.size().middle(b.1), b.1);
            d.to = if i < self.kept() { Land::Pin(i - 1) } else { Land::Home };
        }
        let _ = unsafe { RegisterHotKey(Some(self.hwnd), ESCAPE, MOD_NOREPEAT, VK_ESCAPE.0 as u32) };
        let _ = self.paint_ghost(); // before the dock leaves its place empty, so it never blinks
    }

    /// Works out where the held icon would land.
    fn steer(&self) {
        let (Some(i), n, p, z) = (self.held_at(), self.tiles.borrow().len(), self.kept(), self.size()) else { return };
        let x = self.aim.get();
        let far = match self.drag.borrow_mut().as_mut().filter(|d| d.phase == Phase::Held) {
            Some(d) => {
                d.far = far(self.high.get() + d.hold.1, d.far, &z);
                d.to = land(x + d.off, d.far, i, d.to, &rest(n, p, self.tail(), &z, self.room.get()), p, &z);
                d.far
            }
            None => return,
        };
        if far { self.inside.set(false) } else { self.moved(x) }
    }

    /// Moves the lifted icon on. Returns whether it rests.
    fn carry(&self, ms: f32) -> bool {
        let mut drag = self.drag.borrow_mut();
        let Some(d) = drag.as_mut() else { return true };
        match d.phase {
            Phase::Down => true,
            Phase::Held => {
                let to = (self.aim.get() + d.hold.0, self.high.get() + d.hold.1, self.size().lifted());
                d.at = (follow(d.at.0, to.0, ms), follow(d.at.1, to.1, ms), follow(d.at.2, to.2, ms));
                d.at == to
            }
            Phase::Back(t) => {
                d.phase = Phase::Back(t - ms / 220.0);
                if t <= ms / 220.0 {
                    *drag = None;
                }
                false
            }
        }
    }

    /// Lets go of the held icon where it is, and saves the new order.
    fn put_down(&self) {
        let (Some(i), n, p) = (self.held_at(), self.tiles.borrow().len(), self.kept()) else { return self.cancel() };
        let Some((id, to)) = self.drag.borrow().as_ref().map(|d| (d.id.clone(), d.to)) else { return };
        let Ok(saved) = pins() else { return self.cancel() };
        let old = self.tiles.borrow().clone();
        let (new, q) = order(n, p, self.tail(), i, to, !old[i].wins.is_empty());
        self.fly_home();
        if to != Land::Home && (i >= p || !new.iter().copied().eq(0..n)) {
            let v: Vec<Tile> = new.iter().enumerate().map(|(j, &o)| Tile { pinned: j < q || j + 1 == new.len(), ..old[o].clone() }).collect();
            if to == Land::Gone {
                pin(&id, false);
            } else {
                let next = v[..q].iter().skip_while(|t| t.entry.id != id).nth(1).map(|t| t.entry.id.as_str());
                save(&pin_before(saved, &id, next));
            }
            self.take(v);
            let _ = self.fit();
        }
        self.free();
    }

    /// Escape was pressed, or something else took the mouse: the icon goes back to where it was.
    fn cancel(&self) {
        self.spent.set(self.lifted());
        if self.lifted() { self.fly_home() } else { *self.drag.borrow_mut() = None }
        self.free();
    }

    /// From here the icon glides to its place in the dock.
    fn fly_home(&self) {
        if let Some(d) = self.drag.borrow_mut().as_mut() {
            (d.phase, d.to) = (Phase::Back(1.0), Land::Home);
        }
    }

    /// Gives the mouse and the Escape key back.
    fn free(&self) {
        unsafe {
            let _ = UnregisterHotKey(Some(self.hwnd), ESCAPE);
            if GetCapture() == self.hwnd {
                let _ = ReleaseCapture();
            }
            let mut p = POINT::default();
            if self.real.get() && GetCursorPos(&mut p).is_ok() && ![self.hwnd, self.ghost].contains(&WindowFromPoint(p)) {
                self.inside.set(false); // let go somewhere else
            }
        }
        self.track();
        self.stay();
        self.animate();
    }

    /// Ends a drag at once, because the dock is rebuilt or covered.
    fn stop(&self) {
        let drag = self.drag.replace(None);
        if let Some(d) = drag {
            self.spent.set(d.phase == Phase::Held);
            self.free();
            let _ = self.paint_ghost();
        }
        if !self.row.borrow().is_empty() {
            let goal = self.goal(&self.size());
            *self.row.borrow_mut() = goal.iter().map(|x| Spot { x: *x, v: 0.0 }).collect();
        }
    }

    /// Asks Windows to tell when the mouse leaves the dock. It tells at once when the mouse is somewhere else.
    fn track(&self) {
        unsafe {
            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: self.hwnd, dwHoverTime: 0 });
        }
    }

    /// The place a mouse message is about: along the edge of the screen and up from it.
    fn spot(&self, l: LPARAM) -> (f32, f32) {
        let f = self.floor.get();
        let (_, (x, y)) = self.surf.borrow().as_ref().map_or_else(Default::default, |s| corner(f, self.room.get(), s.w, s.h));
        f.back((lo(l) + x) as f32, (hi(l) + y) as f32)
    }

    pub fn click(&self, i: usize) {
        let (id, wins) = match self.tiles.borrow().get(i) {
            Some(t) => (t.entry.id.clone(), t.wins.clone()),
            None => return,
        };
        if let Some(p) = stack::path(&id) {
            return self.unfold(i, p);
        }
        if let ([w], Some(g)) = (&wins[..], app().genie.get()) {
            if g.turn(*w) {
                return; // it was still on its way
            }
        }
        let front = app().active.get();
        let calling = self.calls.borrow().among(&wins);
        match chosen(&wins, front, in_front()) {
            _ if id == APPS => crate::show_apps(),
            _ if id == BIN => apps::open("shell:RecycleBinFolder"),
            _ if calling.is_some() => calling.into_iter().for_each(apps::activate),
            Some(_) if wins.len() == 1 => if unsafe { IsIconic(front) }.as_bool() { apps::activate(front) } else { apps::minimise(front) },
            Some(_) => { let _ = self.context(i); } // it is in front already, so its windows are there to choose from
            None if !wins.is_empty() => {
                *self.coming.borrow_mut() = (apps::activate_all(&wins), 30);
                unsafe { SetTimer(Some(self.hwnd), GATHER, 15, None) };
            }
            None => {
                apps::open(&id);
            }
        }
    }

    /// Shows what is in a folder, above its icon.
    fn unfold(&self, i: usize, p: PathBuf) {
        let (a, z) = (app(), self.size());
        let Some(s) = self.stack.get().cloned().or_else(|| {
            let _ = self.stack.set(Stack::new(&a.compose).ok()?);
            self.stack.get().cloned()
        }) else { return };
        let (x, n) = self.boxes.borrow()[i];
        self.held.set(true); // a dock that hides waits until it is closed
        if s.show(beside(self.floor.get(), x + n / 2.0, z.gap + z.pad + n + 10.0 * a.scale), p).is_err() {
            self.menu_closed();
        }
    }

    /// The menu of the dock itself, for the empty space between icons.
    fn own_menu(&self) -> Result<()> {
        let (a, z) = (app(), self.size());
        self.held.set(true);
        let mut v = vec![Item::new(hiding_label(), toggle_hiding), Item::line(), Item::info("Position on Screen", "")];
        v.extend(SIDES.map(|(s, name)| Item::new(name, move || move_to(s)).check(Side::of(s) == self.side())));
        v.extend([Item::line(), Item::new("Add Folder...", stack::ask)]);
        a.menu().show(beside(self.floor.get(), self.aim.get(), z.gap + z.plate() + 8.0 * a.scale), with_settings(v))
    }

    pub fn context(&self, i: usize) -> Result<()> {
        let (a, z) = (app(), self.size());
        let tiles = self.tiles.borrow();
        let Some(t) = tiles.get(i) else { return Ok(()) };
        let id = t.entry.id.clone();
        let mut v = vec![];
        for &h in t.wins.iter().take(8) {
            let mut b = [0u16; 128];
            let n = unsafe { GetWindowTextW(h, &mut b) } as usize;
            let title: String = String::from_utf16_lossy(&b[..n]).chars().take(46).collect();
            v.push(Item::new(&title, move || apps::activate(h)).check(h == a.active.get()));
        }
        if !v.is_empty() {
            v.push(Item::line());
        }
        if id == apps::QUESTION {
            v.pop();
        } else if id == BIN {
            v.extend(bin_menu(sys::bin_full()));
        } else if id == APPS {
            v.push(Item::new("Applications Folder", || apps::open("shell:AppsFolder")));
            v.push(crate::bar::taskbar_item());
            v.push(Item::new(hiding_label(), toggle_hiding));
        } else if let Some(p) = stack::path(&id) {
            v.extend(stack::menu(p));
        } else {
            let named: Vec<String> = t.wins.iter().take(1).filter_map(|&h| apps::told_id(h)).chain([id.clone(), file_name(&t.entry.target)]).collect();
            if a.cfg().b("dock.app_actions", true) {
                v.extend(app_actions(tasks::of(named.iter().map(String::as_str))));
            }
            let usual = if t.wins.is_empty() { "Open" } else { "New Window" };
            if !offers(&v, usual) {
                let o = id.clone();
                v.push(Item::new(usual, move || apps::open(&o)));
            }
            let (p, on) = (id.clone(), t.pinned);
            v.push(Item::new("Keep in Dock", move || {
                pin(&p, !on);
                if let Some(d) = app().dock.get() {
                    let _ = d.reload();
                }
            }).check(on));
            if t.entry.target.contains(":\\") {
                let f = t.entry.target.clone();
                v.push(Item::new("Show in File Explorer", move || apps::run("explorer.exe", &format!("/select,\"{f}\""))));
            }
            if !t.wins.is_empty() {
                let w = t.wins.clone();
                v.push(Item::line());
                v.push(Item::new("Quit", move || {
                    for h in &w {
                        apps::close(*h);
                    }
                }));
            } else if self.behind.has(&id) {
                v.push(Item::line());
                v.push(Item::new("Stop Running in Background", move || {
                    if let Some(d) = app().dock.get() {
                        d.behind.stop(&id);
                        unsafe { SetTimer(Some(d.hwnd), LOOK, 900, None) };
                    }
                }));
            }
        }
        drop(tiles);
        let (x, s) = self.boxes.borrow()[i];
        self.held.set(true);
        a.menu().show(beside(self.floor.get(), x + s / 2.0, z.gap + z.pad + s + 10.0 * a.scale), with_settings(v))
    }

    /// Used by the tests: pretend the mouse is over icon `i`, or away when negative.
    pub fn pretend(&self, i: isize) {
        let b = self.boxes.borrow().get(i.max(0) as usize).copied();
        match b.filter(|_| i >= 0) {
            Some(b) => self.moved(b.0 + b.1 / 2.0),
            None => self.left_alone(),
        }
    }

    pub fn describe(&self) -> String {
        let (tiles, boxes, drag, lifted) = (self.tiles.borrow(), self.boxes.borrow(), self.drag.borrow(), self.held_at().filter(|_| self.lifted()));
        let (floor, z) = (self.floor.get(), self.size());
        let line = |(i, t): (usize, &Tile)| {
            let (x, y) = boxes.get(i).map_or((0.0, 0.0), |b| floor.xy(b.0 + b.1 / 2.0, z.middle(b.1)));
            let held = drag.as_ref().filter(|_| lifted == Some(i)).map_or(String::new(), |d| format!(" | lands at {:?}", d.to));
            let hop = self.bounce.borrow().get(&t.entry.id).map_or(String::new(), |b| format!(" | hops={:.2}", b.height()));
            let behind = if t.wins.is_empty() && self.behind.has(&t.entry.id) { " | background" } else { "" };
            let asks = if self.calls.borrow().wait_for(t) { " | asks" } else { "" };
            let badge = Some(badge::of(&t.entry.id)).filter(|n| *n > 0).map_or(String::new(), |n| format!(" | badge={n}"));
            format!("{} | {} | pinned={} | x={x:.0} y={y:.0}{held}{hop}{behind}{badge}{asks} | windows={}", t.entry.name, t.entry.id, t.pinned, t.wins.len())
        };
        tiles.iter().enumerate().map(line).collect::<Vec<_>>().join("\n")
    }
}

pub fn hiding_label() -> &'static str {
    if app().cfg().b("dock.autohide", false) { "Turn Dock Hiding Off" } else { "Turn Dock Hiding On" }
}

fn dot(t: &Tile, active: HWND, asks: bool, behind: bool) -> Option<Dot> {
    if asks {
        Some(Dot::Asks)
    } else if t.wins.contains(&active) {
        Some(Dot::Front)
    } else if !t.wins.is_empty() {
        Some(Dot::Open)
    } else {
        behind.then_some(Dot::Behind)
    }
}

fn chosen(wins: &[HWND], last: HWND, front: HWND) -> Option<HWND> {
    Some(last).filter(|h| wins.contains(h) && (wins.len() == 1 || *h == front))
}

fn can_be_seen(covered: bool, shown: f32, icons: usize) -> bool {
    !covered && shown > 0.0 && icons > 0
}

fn in_front() -> HWND {
    let h = unsafe { GetAncestor(GetForegroundWindow(), GA_ROOTOWNER) };
    if unsafe { IsIconic(h) }.as_bool() { HWND::default() } else { h }
}

#[derive(Default)]
struct Calls(HashMap<isize, bool>);

impl Calls {
    fn among(&self, wins: &[HWND]) -> Option<HWND> {
        wins.iter().copied().find(|h| self.0.contains_key(&(h.0 as isize)))
    }

    fn add(&mut self, window: isize) -> bool {
        if self.0.contains_key(&window) {
            return false;
        }
        self.0.insert(window, false);
        true
    }

    fn ring(&mut self, front: isize, tiles: &[Tile]) -> Vec<String> {
        let owner = |w: isize| tiles.iter().find(|t| t.wins.iter().any(|h| h.0 as isize == w));
        self.0.retain(|w, _| *w != front && owner(*w).is_some());
        self.0.iter_mut().filter_map(|(w, rang)| if std::mem::replace(rang, true) { None } else { owner(*w).map(|t| t.entry.id.clone()) }).collect()
    }

    fn wait_for(&self, t: &Tile) -> bool {
        t.wins.iter().any(|h| self.0.contains_key(&(h.0 as isize)))
    }
}

/// An app that is starting. Its icon hops, and comes to rest at the end of a hop.
struct Launch {
    from: Instant,
    end: Option<f32>, // seconds after `from`
    calls: bool,
}

impl Launch {
    const HOP: f32 = 0.62;
    /// Some programs never show a window.
    const LONGEST: f32 = 16.0 * Self::HOP;

    fn new() -> Self {
        Self { from: Instant::now(), end: None, calls: false }
    }
    fn call(hops: f32) -> Self {
        Self { end: Some(hops * Self::HOP), calls: true, ..Self::new() }
    }
    /// The first window is there.
    fn arrived(&mut self) {
        let t = self.from.elapsed().as_secs_f32();
        self.end.get_or_insert(Self::rest(t));
    }
    fn rest(t: f32) -> f32 {
        (t / Self::HOP).ceil().max(1.0) * Self::HOP
    }
    fn over(&self) -> bool {
        self.from.elapsed().as_secs_f32() >= self.end.unwrap_or(Self::LONGEST)
    }
    /// 0 on the ground, 1 at the top.
    fn height(&self) -> f32 {
        if self.over() { 0.0 } else { Self::arc(self.from.elapsed().as_secs_f32()) }
    }
    /// Up fast, slower towards the top, and down again, as a ball flies.
    fn arc(t: f32) -> f32 {
        let p = (t / Self::HOP).fract();
        4.0 * p * (1.0 - p)
    }
}

/// Switches hiding on or off in the user's settings file.
pub fn toggle_hiding() {
    let on = !app().cfg().b("dock.autohide", false);
    if cfg::set("dock", "autohide", if on { "true" } else { "false" }).is_ok() {
        crate::apply_settings();
    }
}

/// Lets the dock stand at another edge of the screen, by its name in the settings file.
fn move_to(side: &str) {
    if cfg::set("dock", "side", &format!("\"{side}\"")).is_ok() {
        crate::apply_settings();
    }
}

fn follows_taskbar() -> bool {
    app().cfg().s("dock.apps", "taskbar") == "taskbar"
}

fn bin_menu(full: bool) -> [Item; 2] {
    let empty = "Empty Recycle Bin...";
    [Item::new("Open", || apps::open("shell:RecycleBinFolder")), if full { Item::new(empty, deeds::empty_bin) } else { Item::info("Recycle Bin is empty", "") }]
}

fn offers(v: &[Item], name: &str) -> bool {
    v.iter().any(|i| i.label.eq_ignore_ascii_case(name))
}

fn app_actions(groups: Vec<tasks::Group>) -> Vec<Item> {
    let item = |t: tasks::Task| Item::new(&t.name.clone(), move || {
        let _ = t.start();
    });
    let heading = |h: &str| (!h.is_empty()).then(|| Item::info(h, ""));
    groups.into_iter().flat_map(|g| heading(&g.heading).into_iter().chain(g.tasks.into_iter().map(item)).chain([Item::line()])).collect()
}

fn with_settings(mut v: Vec<Item>) -> Vec<Item> {
    v.extend([
        Item::line(),
        Item::new("Dock Settings...", || crate::settings::open(crate::settings::DOCK)),
        Item::new("Desktop Settings...", || crate::settings::open(0)),
    ]);
    v
}

fn file_name(p: &str) -> String {
    std::path::Path::new(p).file_stem().map(|s| s.to_string_lossy().into()).unwrap_or_else(|| p.into())
}

fn pin_file() -> std::path::PathBuf {
    cfg::dir().join("pins.txt")
}

pub fn pins() -> std::io::Result<Vec<String>> {
    if let Some(t) = cfg::text_if_there(&pin_file())? {
        return Ok(t.lines().map(|l| l.trim().trim_start_matches('\u{feff}')).filter(|l| !l.is_empty() && !l.starts_with('#')).map(Into::into).collect());
    }
    // First start: copy what is pinned to the Windows taskbar.
    let cat = app().catalog.borrow().clone();
    let mut v = vec!["Microsoft.Windows.Explorer".to_string()];
    let d = std::path::PathBuf::from(std::env::var_os("APPDATA").unwrap_or_default()).join("Microsoft\\Internet Explorer\\Quick Launch\\User Pinned\\TaskBar");
    for f in fs::read_dir(d).into_iter().flatten().flatten() {
        let n = file_name(&f.path().to_string_lossy());
        if let Some(e) = cat.list.iter().find(|e| e.name.eq_ignore_ascii_case(&n)) {
            v.push(e.id.clone());
        }
    }
    for n in ["Microsoft Edge", "Terminal", "Settings"] {
        if let Some(e) = cat.list.iter().find(|e| e.name == n) {
            v.push(e.id.clone());
        }
    }
    let mut seen = std::collections::HashSet::new();
    v.retain(|i| seen.insert(i.to_lowercase()));
    save(&v);
    Ok(v)
}

fn write_pins(v: &[String]) -> std::io::Result<()> {
    fs::create_dir_all(cfg::dir())?;
    fs::write(pin_file(), format!("# Apps kept in the dock, one per line, in order.\n{}\n", v.join("\n")))
}

fn save(v: &[String]) {
    let _ = write_pins(v);
}

fn pin(id: &str, on: bool) {
    let Ok(mut v) = pins() else { return };
    v.retain(|p| !p.eq_ignore_ascii_case(id));
    if on {
        v.push(id.into());
    }
    save(&v);
}

/// The saved list with `id` in front of `next`, or at the end. Apps in it that the dock cannot show right now stay in it.
fn pin_before(mut v: Vec<String>, id: &str, next: Option<&str>) -> Vec<String> {
    v.retain(|p| !p.eq_ignore_ascii_case(id));
    let at = next.and_then(|n| v.iter().position(|p| p.eq_ignore_ascii_case(n))).unwrap_or(v.len());
    v.insert(at, id.into());
    v
}

impl Win for Dock {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEMOVE if self.holding() => {
                let (x, up) = self.spot(l);
                if w.0 & MK_LBUTTON.0 as usize != 0 {
                    self.pull(x, up);
                } else if self.real.get() {
                    self.cancel(); // the button came up without a word
                }
            }
            WM_MOUSEMOVE => {
                let (x, up) = self.spot(l);
                if up > self.reach() {
                    if self.inside.get() {
                        self.left_alone(); // on a name, which goes away now
                    }
                    return Some(LRESULT(0));
                }
                self.came(x);
            }
            WM_MOUSELEAVE if self.holding() => {}
            WM_MOUSELEAVE => self.left_alone(),
            // Or an open menu or folder would close already when the button goes down, and the click would open it again.
            WM_MOUSEACTIVATE => return Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (x, up) = self.spot(l);
                if up <= self.reach() {
                    self.press(x, up);
                }
            }
            WM_CAPTURECHANGED | WM_HOTKEY => {
                if self.holding() {
                    self.cancel();
                }
            }
            WM_RBUTTONUP if self.holding() => {}
            STEP => {
                self.step();
                self.pace.done();
            }
            WM_TIMER if w.0 == GATHER => {
                let (up, left) = self.coming.take();
                let done = left == 0 || apps::gather(&up);
                if !done {
                    *self.coming.borrow_mut() = (up, left - 1);
                } else {
                    unsafe {
                        let _ = KillTimer(Some(h), GATHER);
                    }
                }
            }
            WM_TIMER if w.0 == LOOK => {
                unsafe {
                    let _ = KillTimer(Some(h), LOOK);
                }
                self.look_behind();
            }
            // A slow PC may need longer than that to bring the dock to the mouse, which waits there already. The timer goes on then.
            WM_TIMER if w.0 == LINGER && self.on_the_way() => {}
            WM_TIMER if w.0 == LINGER => {
                unsafe {
                    let _ = KillTimer(Some(h), LINGER);
                }
                self.linger.set(false);
                self.animate();
            }
            WM_LBUTTONUP => {
                let (x, up) = self.spot(l);
                self.aim.set(x);
                let pressed = self.holding();
                if pressed {
                    self.pull(x, up);
                    if self.lifted() {
                        self.put_down();
                        return Some(LRESULT(0));
                    }
                }
                let over = self.hit().filter(|_| up <= self.reach());
                // Apps and the bin cannot be dragged, so letting them go somewhere else does nothing.
                let i = if pressed { self.held_at().filter(|&i| self.movable(i) || over == Some(i)) } else { over };
                if pressed {
                    *self.drag.borrow_mut() = None;
                    self.free();
                }
                if self.spent.replace(false) {
                    // the end of a cancelled drag
                } else if app().menu().open.get() {
                    app().menu().close();
                } else if let Some(i) = i {
                    // A second click on a folder closes it again.
                    let shown = self.stack.get().and_then(|s| s.close());
                    if shown.is_none() || shown != stack::path(&self.tiles.borrow()[i].entry.id) {
                        self.click(i);
                    }
                }
            }
            WM_RBUTTONUP => {
                self.aim.set(self.spot(l).0);
                self.stack.get().map(|s| s.close());
                let _ = match self.hit() {
                    Some(i) => self.context(i),
                    None => self.own_menu(),
                };
            }
            icons::LOADED => {
                self.icons.loaded(l);
                let _ = self.render();
            }
            appbar::NOTIFY => {}
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn an_empty_dock_is_not_shown_while_the_apps_are_still_read() {
        assert!(!can_be_seen(false, 1.0, 0), "only an empty bar would be there");
        assert!(can_be_seen(false, 1.0, 3));
        assert!(!can_be_seen(true, 1.0, 3), "behind a full screen app");
        assert!(!can_be_seen(false, 0.0, 3), "hidden at the edge");
    }

    #[test]
    fn a_click_opens_the_window_that_asks() {
        let w = [1, 2, 3].map(|n| HWND(n as *mut _));
        let mut calls = Calls::default();
        assert_eq!(calls.among(&w), None);
        calls.add(2);
        assert_eq!(calls.among(&w), Some(w[1]));
        assert_eq!(calls.among(&w[2..]), None, "another app asks");
    }

    #[test]
    fn the_bin_can_be_emptied_from_its_menu() {
        let names = |full| bin_menu(full).map(|i| (i.label, i.action.is_some()));
        assert_eq!(names(true), [("Open".into(), true), ("Empty Recycle Bin...".into(), true)]);
        assert_eq!(names(false), [("Open".into(), true), ("Recycle Bin is empty".into(), false)]);
    }

    #[test]
    fn an_action_of_the_app_is_not_there_twice() {
        let chrome = [Item::new("New window", || ()), Item::line(), Item::new("New Incognito window", || ())];
        assert!(offers(&chrome, "New Window") && !offers(&chrome, "Open") && !offers(&[], "New Window"));
    }

    fn tile(id: &str, wins: &[isize]) -> Tile {
        Tile { entry: Entry { name: id.into(), id: id.into(), target: String::new() }, pinned: false, wins: wins.iter().map(|&w| HWND(w as *mut _)).collect() }
    }

    #[test]
    fn an_app_that_blinks_hops_once_until_it_was_looked_at() {
        let tiles = [tile("chat", &[1, 2]), tile("mail", &[3])];
        let mut calls = Calls::default();
        assert!(calls.add(2));
        assert!(!calls.add(2), "it goes on blinking");
        assert_eq!(calls.ring(3, &tiles), ["chat"]);
        assert_eq!(calls.ring(3, &tiles), [""; 0], "it hops only once");
        assert!(calls.wait_for(&tiles[0]) && !calls.wait_for(&tiles[1]), "but the dot stays");
        assert_eq!(calls.ring(1, &tiles), [""; 0]);
        assert!(calls.wait_for(&tiles[0]), "another window of the app is not the one that asked");
        calls.ring(2, &tiles);
        assert!(!calls.wait_for(&tiles[0]), "now it was looked at");
        assert!(calls.add(2), "and may ask again");
    }

    #[test]
    fn the_dot_is_orange_as_long_as_an_app_asks() {
        let (t, last, other) = (tile("chat", &[1]), HWND(1 as *mut _), HWND(9 as *mut _));
        assert_eq!(dot(&t, last, true, false), Some(Dot::Asks), "minimised, but still the last one that was used");
        assert_eq!(dot(&t, other, true, false), Some(Dot::Asks));
        assert_eq!(dot(&t, last, false, false), Some(Dot::Front));
        assert_eq!(dot(&t, other, false, false), Some(Dot::Open));
        assert_eq!(dot(&tile("chat", &[]), other, false, true), Some(Dot::Behind));
        assert_eq!(dot(&tile("chat", &[]), other, false, false), None);
    }

    #[test]
    fn a_window_that_closed_asks_for_nothing() {
        let mut calls = Calls::default();
        calls.add(7);
        assert_eq!(calls.ring(0, &[tile("chat", &[1])]), [""; 0]);
        assert!(calls.add(7));
    }

    #[test]
    fn a_call_ends_by_itself_and_not_with_the_first_window() {
        let mut l = Launch::call(3.0);
        l.arrived();
        assert_eq!(l.end, Some(3.0 * Launch::HOP));
        assert!(l.calls && !Launch::new().calls);
    }

    #[test]
    fn every_menu_of_the_dock_leads_to_the_settings() {
        let v = with_settings(vec![Item::new("Open", || {})]);
        let names: Vec<&str> = v.iter().map(|i| i.label.as_str()).collect();
        assert_eq!(names, ["Open", "", "Dock Settings...", "Desktop Settings..."]);
    }

    #[test]
    fn a_dock_without_icons_yet_has_its_place() {
        let z = Size { icon: 40.0, pad: 12.0, space: 10.0, mag: 1.5, gap: 6.0, label: 34.0 };
        let at = rest(0, 0, 1, &z, (0.0, 1000.0));
        assert_eq!(at.len(), 4);
        assert!(at.iter().all(|x| (400.0..600.0).contains(x)), "{at:?}");
    }

    #[test]
    fn pins_outlive_a_file_that_cannot_be_read() {
        cfg::tests::with_folder("dock::tests::pins_outlive_a_file_that_cannot_be_read", || {
            fs::write(pin_file(), cfg::tests::utf16("# mine\nchat\nmail\n")).unwrap();
            pin("music", true);
            let all = || fs::read_to_string(pin_file()).unwrap().lines().skip(1).collect::<Vec<_>>().join(" ");
            assert_eq!(all(), "chat mail music");
            let held = cfg::tests::locked(&pin_file());
            pin("maps", true);
            drop(held);
            assert_eq!(all(), "chat mail music");
        });
    }

    const SIZE: Size = Size { icon: 50.0, pad: 16.0, space: 12.5, mag: 1.5, gap: 7.5, label: 42.5 };
    const SCREEN: (f32, f32) = (0.0, 1920.0);

    #[test]
    fn a_dock_on_its_way_knows_the_mouse_that_waits_for_it() {
        let (z, ends) = (SIZE, (600.0, 1300.0));
        let top = z.gap + z.plate();
        for (x, up, want) in [(960.0, 0.0, true), (960.0, top, true), (960.0, top + 1.0, false), (599.0, 20.0, false), (600.0, 20.0, true), (1300.0, 20.0, false)] {
            assert_eq!(lands_on((x, up), ends, &z), want, "{x} along, {up} up");
        }
        assert!(base(&z, 0.4, 1.25) + z.plate() < top, "it is not there yet at that point");
    }

    /// Moves the mouse over the whole dock in tiny steps. Every icon and both ends have to glide: never further
    /// than the mouse itself, and never back and forth, or the dock looks as if it shakes.
    #[test]
    fn icons_glide_without_shaking() {
        let z = SIZE;
        let mut worst = (0.0f32, 0.0, 0);
        let mut turns = 0;
        for (n, p) in [(14, 11), (12, 11), (3, 2)] {
            let row = rest(n, p, 1, &z, SCREEN);
            let at = |m: f32| {
                let (t, ends) = spread(&row, &z, Some((m, 1.0)));
                t.iter().map(|t| t.0 + t.1 / 2.0).chain(ends).collect::<Vec<_>>()
            };
            let (l, r) = (row[n + 2], row[n + 3]);
            let step = 0.25;
            let mut old = at(l - 20.0);
            for k in 1..((r - l + 40.0) / step) as usize {
                let m = l - 20.0 + k as f32 * step;
                let new = at(m);
                for (i, (a, b)) in old.iter().zip(&new).enumerate() {
                    if (b - a).abs() > worst.0 {
                        worst = ((b - a).abs(), m, i);
                    }
                    turns += (b - a > 0.02) as u32; // mouse to the right, icons to the left
                }
                old = new;
            }
        }
        // At rest the icons stand in line, and a grown icon stays centred under the mouse.
        let row = rest(14, 11, 1, &z, SCREEN);
        let (t, [_, _, l, r]) = spread(&row, &z, None);
        assert!((l + r - 1920.0).abs() < 0.01 && t.iter().all(|t| t.1 == 50.0) && (t[1].0 - t[0].0 - 62.5).abs() < 0.01 && (t[13].0 - t[12].0 - 87.5).abs() < 0.01);
        let (g, _) = spread(&row, &z, Some((t[13].0 + 25.0, 1.0)));
        assert!((g[13].1 - 75.0).abs() < 0.01 && (g[13].0 - t[13].0 + 12.5).abs() < 0.01);
        assert!(g.windows(2).all(|w| w[1].0 > w[0].0 + w[0].1 + 10.0), "icons may not touch");
        assert!(worst.0 <= 0.25 && turns == 0, "for a mouse step of 0.25 pixels, icon {} jumps {:.1} pixels at x={:.0}; {turns} moves in the wrong direction", worst.2, worst.0, worst.1);
    }

    const ALL: [Side; 3] = [Side::Bottom, Side::Left, Side::Right];

    /// The screen of this PC with a dock at this side, and what it has of that edge: the menu bar takes 35 pixels.
    fn stage(side: Side) -> (Floor, (f32, f32)) {
        (Floor { side, w: 1920.0, h: 1200.0 }, if side.upright() { (35.0, 1200.0) } else { (0.0, 1920.0) })
    }

    fn sizes(size: f32, mag: f32, gap: f32) -> cfg::Cfg {
        let mut c = cfg::Cfg::parse(cfg::DEFAULT);
        for (key, v) in [("dock.size", size), ("dock.magnify", mag), ("dock.gap", gap)] {
            c.put(key, &format!("{v}"));
        }
        c
    }

    /// These numbers and formulas are those of the dock before it could stand anywhere but at the bottom.
    #[test]
    fn the_bottom_is_as_it_was() {
        let (f, room) = stage(Side::Bottom);
        let s = 1.25;
        for (size, mag, gap, n, p, mouse, want, left, some) in [
            (40.0, 1.5, 6.0, 14, 9, None, (1320, 157), 300, [(0, 503.75, 50.0), (9, 1091.25, 50.0), (13, 1366.25, 50.0)]),
            (40.0, 1.5, 6.0, 14, 9, Some(960.0), (1320, 157), 300, [(5, 779.3642, 51.967724), (7, 931.9274, 74.885574), (13, 1402.5, 50.0)]),
            (44.0, 1.35, 9.0, 9, 6, Some(960.0), (1046, 162), 437, [(0, 602.0875, 55.0), (5, 979.297, 71.24411), (6, 1097.3483, 55.889587)]),
            (28.0, 2.2, 0.0, 23, 15, Some(700.5), (1498, 142), 211, [(4, 556.2436, 47.47833), (6, 714.5802, 71.7931), (22, 1502.15, 35.0)]),
            (96.0, 1.0, 40.0, 5, 3, None, (1190, 287), 365, [(0, 540.0, 120.0), (3, 1050.0, 120.0), (4, 1260.0, 120.0)]),
            (53.0, 1.7, 3.0, 40, 26, Some(960.0), (1920, 201), 0, [(0, 13.656683, 35.85992), (20, 937.19196, 60.846973), (39, 1870.4833, 35.85992)]),
        ] {
            let c = sizes(size, mag, gap);
            let of = |n| Size::of(n, &c, s, room.1 - room.0, false);
            let (z, row) = (of(n), rest(n, p, 1, &of(n), room));
            let (w, h) = picture(Side::Bottom, &z, row[n + 3] - row[n + 2], of(0).height(), 0.0, room, s);
            assert_eq!((w, h), want);
            assert_eq!(corner(f, room, w, h), (left, (left, 1200 - h)));
            let (boxes, _) = spread(&row, &z, mouse.map(|m| (m, 1.0)));
            for (i, x, large) in some {
                assert!((boxes[i].0 - x).abs() < 0.001 && (boxes[i].1 - large).abs() < 0.001, "{i}: {:?}", boxes[i]);
            }
            for shown in [1.0, 0.5, 0.2] {
                let slide = (1.0 - ease(shown)) * (z.plate() + z.gap + 48.0 * s);
                let bottom = h as f32 - z.gap + slide;
                let v = View { floor: Floor { side: Side::Bottom, w: w as f32, h: h as f32 }, from: left as f32, base: base(&z, shown, s), z: &z };
                let close = |a: D2D_RECT_F, b: D2D_RECT_F| assert!([a.left - b.left, a.top - b.top, a.right - b.right, a.bottom - b.bottom].iter().all(|d| d.abs() < 0.001), "{a:?} {b:?}");
                let (x, q) = boxes[some[1].0];
                let x = x - left as f32;
                close(v.area((left as f32, left as f32 + 9.0), (0.0, z.plate())), rect(0.0, bottom - z.plate(), 9.0, bottom));
                close(v.icon(boxes[some[1].0], 11.0), rect(x, bottom - z.pad - q - 11.0, x + q, bottom - z.pad - 11.0));
                close(v.dot(boxes[some[1].0], 7.0), rect(x + (q - 7.0) / 2.0, bottom - z.pad * 0.4 - 3.5, x + (q + 7.0) / 2.0, bottom - z.pad * 0.4 + 3.5));
                let name = ((x + q / 2.0 - 40.0).clamp(4.0, w as f32 - 84.0).round(), (bottom - z.pad - q - 9.0 * s - 31.0).round());
                assert_eq!(v.label(boxes[some[1].0], (80.0, 31.0), s), name);
                let cut = RECT { left: 100, top: (bottom - z.plate() + z.pad * 1.6) as i32, right: 101, bottom: (bottom - z.pad * 1.6) as i32 };
                assert_eq!(v.divider(left as f32 + 100.75), [(cut, 0.75), (RECT { left: 101, right: 102, ..cut }, 0.25)]);
            }
        }
    }

    /// Every icon count and size, the mouse everywhere along the edge: all of it is on the screen, nothing covers
    /// anything, and the icon that gets a click is the one that is drawn there.
    #[test]
    fn everything_has_its_place_on_every_side() {
        let s = 1.25;
        for (side, (f, room)) in ALL.map(|side| (side, stage(side))) {
            for ((size, mag, gap), n) in [(40.0, 1.5, 6.0), (24.0, 2.2, 0.0), (96.0, 2.2, 40.0), (64.0, 1.0, 12.0)].into_iter().flat_map(|c| [2, 3, 9, 14, 23, 40].map(|n| (c, n))) {
                let c = sizes(size, mag, gap);
                let of = |n| Size::of(n, &c, s, room.1 - room.0, side.upright());
                let (z, p) = (of(n), (n * 2 / 3).max(1));
                let row = rest(n, p, 1, &z, room);
                let long = row[n + 3] - row[n + 2];
                let name = (200.0, 31.0);
                let (w, h) = picture(side, &z, long, of(0).height(), name.0, room, s);
                let (from, (x0, y0)) = corner(f, room, w, h);
                let v = View { floor: Floor { side, w: w as f32, h: h as f32 }, from: from as f32, base: base(&z, 1.0, s), z: &z };
                let on = |r: D2D_RECT_F| rect(r.left + x0 as f32, r.top + y0 as f32, r.right + x0 as f32, r.bottom + y0 as f32);
                let what = |i: usize, m: f32| format!("{side:?}, icon {i} of {n}, size {size}, growth {mag}, mouse {m}");
                let within = |r: &D2D_RECT_F, o: &D2D_RECT_F| r.left >= o.left - 0.01 && r.top >= o.top - 0.01 && r.right <= o.right + 0.01 && r.bottom <= o.bottom + 0.01;
                let screen = rect(0.0, if side.upright() { 35.0 } else { 0.0 }, 1920.0, 1200.0);
                let paper = rect(x0 as f32, y0 as f32, (x0 + w) as f32, (y0 + h) as f32);
                assert!(within(&paper, &screen), "{paper:?}");
                // At the bottom a very long and very magnified dock has always grown over both ends.
                if !side.upright() && long + z.icon * REACH * (z.mag - 1.0) > 1920.0 {
                    continue;
                }
                for k in 0..=170 {
                    let (m, grow) = (room.0 + (room.1 - room.0) * k as f32 / 170.0, [1.0, 0.4, 0.0][k % 3]);
                    let (boxes, ends) = spread(&row, &z, Some((m, grow)));
                    let plate = on(v.area((ends[2], ends[3]), (0.0, z.plate())));
                    assert!(within(&plate, &paper), "{plate:?} {}", what(0, m));
                    for i in 0..n {
                        let r = on(v.icon(boxes[i], 0.0));
                        assert!(within(&r, &paper) && within(&on(v.icon(boxes[i], z.icon * 0.44)), &paper), "{r:?} {}", what(i, m));
                        // Growing icons stand on one line at the edge and reach for the middle of the screen.
                        let outer = [1200.0 - r.bottom, r.left, 1920.0 - r.right][side as usize];
                        assert!((outer - z.gap - z.pad).abs() < 0.01, "{}", what(i, m));
                        // One after the other, from left to right or from top to bottom.
                        let (start, end) = if side.upright() { (r.top, r.bottom) } else { (r.left, r.right) };
                        assert!((start - boxes[i].0).abs() < 0.01, "{}", what(i, m));
                        if i + 1 < n {
                            let next = on(v.icon(boxes[i + 1], 0.0));
                            assert!(if side.upright() { next.top } else { next.left } > end + 1.0, "{}", what(i, m));
                        }
                        // Its dot is between it and the edge, inside the glass.
                        let d = on(v.dot(boxes[i], 4.75));
                        assert!(within(&d, &plate) && match side {
                            Side::Bottom => d.top >= r.bottom,
                            Side::Left => d.right <= r.left,
                            Side::Right => d.left >= r.right,
                        }, "{}", what(i, m));
                        for t in [0.02, 0.5, 0.98] {
                            let (x, y) = (r.left + (r.right - r.left) * t, r.top + (r.bottom - r.top) * t);
                            assert_eq!(hit(f.back(x, y).0, &boxes, p, 1, z.space), Some(i), "{}", what(i, m));
                        }
                        // Its name is beside or above it.
                        let (x, y) = v.label(boxes[i], name, s);
                        let t = on(rect(x, y, x + name.0, y + name.1));
                        assert!(within(&t, &paper) && match side {
                            Side::Bottom => t.bottom < r.top - 8.0,
                            Side::Left => t.left > r.right + 8.0,
                            Side::Right => t.right < r.left - 8.0,
                        }, "{t:?} {r:?} {}", what(i, m));
                        if side.upright() {
                            let end = t.top <= paper.top + 4.5 || t.bottom >= paper.bottom - 4.5; // there it stays on the screen
                            assert!(end || ((t.top + t.bottom) - (r.top + r.bottom)).abs() < 2.1, "{t:?} {r:?} {}", what(i, m));
                        }
                    }
                    // The dividers cross the glass between two icons.
                    for (cut, i) in [(ends[0], p), (ends[1], n - 1)] {
                        assert!(boxes[i - 1].0 + boxes[i - 1].1 < cut && cut < boxes[i].0, "{}", what(i, m));
                        let (q, _) = v.divider(cut)[0];
                        let (wide, high) = (q.right - q.left, q.bottom - q.top);
                        assert!(if side.upright() { high == 1 && wide > 5 } else { wide == 1 && high > 5 }, "{wide} {high}");
                        assert_eq!(hit(cut, &boxes, p, 1, z.space), None, "{}", what(i, m));
                    }
                }
            }
        }
    }

    #[test]
    fn icons_shrink_when_the_edge_is_too_short() {
        let c = sizes(40.0, 1.5, 6.0);
        let icon = |n, side: Side| Size::of(n, &c, 1.25, if side.upright() { 1165.0 } else { 1920.0 }, side.upright()).icon;
        for side in ALL {
            assert!((1..60).all(|n| icon(n + 1, side) <= icon(n, side)), "{side:?}");
            assert_eq!(icon(14, side), 50.0, "the usual number has its full size");
        }
        assert!(icon(25, Side::Bottom) == 50.0 && icon(25, Side::Left) < 36.0 && icon(25, Side::Left) == icon(25, Side::Right));
    }

    #[test]
    fn it_slides_away_over_its_own_edge() {
        let strips = ALL.map(|side| whole(stage(side).0.area(stage(side).1, (0.0, 1.0))));
        assert_eq!(strips, [RECT { left: 0, top: 1199, right: 1920, bottom: 1200 }, RECT { left: 0, top: 35, right: 1, bottom: 1200 }, RECT { left: 1919, top: 35, right: 1920, bottom: 1200 }]);
        for (side, (f, room)) in ALL.map(|side| (side, stage(side))) {
            let z = Size::of(9, &sizes(40.0, 1.5, 6.0), 1.25, room.1 - room.0, side.upright());
            let row = rest(9, 6, 1, &z, room);
            let at = |shown: f32| View { floor: f, from: 0.0, base: base(&z, shown, 1.25), z: &z }.area((row[11], row[12]), (0.0, z.plate()));
            let out = |r: D2D_RECT_F| [r.top - 1200.0, -r.right, r.left - 1920.0][side as usize]; // how far it is beyond the edge
            assert_eq!(out(at(1.0)), -(z.gap + z.plate()), "{side:?}");
            assert!(out(at(0.0)) >= 47.0, "{side:?}: the shadow is gone too");
            let mut last = at(1.0);
            for k in 1..=20 {
                let now = at(1.0 - k as f32 / 20.0);
                assert!(out(now) > out(last), "{side:?}");
                let still = if side.upright() { (now.top, now.bottom) == (last.top, last.bottom) } else { (now.left, now.right) == (last.left, last.right) };
                assert!(still, "{side:?}: it only moves towards its edge");
                last = now;
            }
        }
    }

    #[test]
    fn menus_open_beside_the_icon() {
        let at = |side| beside(stage(side).0, 600.0, 101.5);
        assert!(matches!(at(Side::Bottom), At::Above(600, 1099)));
        assert!(matches!(at(Side::Left), At::RightOf(101, 600)));
        assert!(matches!(at(Side::Right), At::LeftOf(1819, 600)));
    }

    /// Holds an icon at places on the screen, as the mouse does.
    #[test]
    fn icons_can_be_dragged_on_every_side() {
        for (side, (f, room)) in ALL.map(|side| (side, stage(side))) {
            let home = rest(9, 6, 1, &SIZE, room);
            let drop = |(x, y): (f32, f32), i: usize, was: Land| {
                let (along, up) = f.back(x, y);
                land(along, far(up, was == Land::Gone, &SIZE), i, was, &home, 6, &SIZE)
            };
            for k in 1..6 {
                assert_eq!(drop(f.xy(home[k], 40.0), 2, Land::Pin(1)), Land::Pin(k - 1), "{side:?}");
                assert_eq!(drop(f.xy(home[k], 170.0), 2, Land::Pin(1)), Land::Gone, "{side:?}: dragged towards the middle of the screen");
                assert_eq!(drop(f.xy(home[k], 155.0), 2, Land::Pin(1)), Land::Pin(k - 1), "{side:?}");
                assert_eq!(drop(f.xy(home[k], 155.0), 2, Land::Gone), Land::Gone, "{side:?}: it takes a little more to come back");
            }
            assert_eq!(drop((960.0, 600.0), 3, Land::Pin(2)), Land::Gone, "{side:?}");
            assert_eq!(drop((960.0, 600.0), 7, Land::Home), Land::Home, "{side:?}: an app that is only open goes back");
        }
    }

    /// With LUMRA_DOCK set, a picture is written there (PPM): three docks on one small screen, light and dark, above at
    /// rest and below with the mouse on an icon, a starting app and a name.
    #[test]
    fn every_side_can_be_drawn() {
        let g = Gfx::new().unwrap();
        g.use_font("Inter");
        let s = 1.25;
        let (sw, sh, bar) = (1400i32, 960i32, 35.0);
        let c = sizes(40.0, 1.5, 6.0);
        let names = ["Apps", "Files", "Browser", "Letters", "Music", "A program with quite a long name", "Editor", "Paint", "Bin"];
        let colours = [(0.35, 0.36, 0.40), (0.16, 0.55, 0.95), (0.95, 0.55, 0.15), (0.25, 0.72, 0.38), (0.92, 0.26, 0.38), (0.52, 0.36, 0.85), (0.10, 0.62, 0.66), (0.93, 0.76, 0.20), (0.62, 0.64, 0.68)];
        let icons: Vec<Sprite> = colours.iter().map(|c| {
            let paint = |rt: &ID2D1RenderTarget| unsafe {
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, 75.0, 75.0), radiusX: 17.0, radiusY: 17.0 }, &brush(rt, rgba(c.0, c.1, c.2, 1.0))?);
                rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: 37.5, Y: 30.0 }, radiusX: 14.0, radiusY: 14.0 }, &brush(rt, rgba(1.0, 1.0, 1.0, 0.9))?);
                rt.FillRectangle(&rect(18.0, 52.0, 57.0, 58.0), &brush(rt, rgba(1.0, 1.0, 1.0, 0.9))?);
                Ok(())
            };
            g.sprite(75, 75, paint).unwrap()
        }).collect();
        let mut all = vec![0u32; (sw * 2 * sh * 2) as usize];
        for (cell, (light, busy)) in [(true, false), (false, false), (true, true), (false, true)].into_iter().enumerate() {
            let mut docks = vec![];
            for side in ALL {
                let (f, room) = (Floor { side, w: sw as f32, h: sh as f32 }, if side.upright() { (bar, sh as f32) } else { (0.0, sw as f32) });
                let of = |n| Size::of(n, &c, s, room.1 - room.0, side.upright());
                let (n, z) = (names.len(), of(names.len()));
                let row = rest(n, 6, 1, &z, room);
                let (boxes, ends) = spread(&row, &z, busy.then_some((row[5], 1.0)));
                let mut art = Art::new(&g, &z, row[n + 3] - row[n + 2], side.upright(), 0.0, s, light).unwrap();
                let most = if side.upright() { LONGEST * s } else { f32::INFINITY };
                let name = label_width(&g, names[5], s).unwrap().min(most);
                let (w, h) = picture(side, &z, row[n + 3] - row[n + 2], of(0).height(), name, room, s);
                let (from, at) = corner(f, room, w, h);
                let v = View { floor: Floor { side, w: w as f32, h: h as f32 }, from: from as f32, base: base(&z, 1.0, s), z: &z };
                let surf = Surface::new(&g, HWND::default(), w, h).unwrap();
                let to = surf.canvas();
                let shown = (0..n).map(|i| Shown { i, at: boxes[i], hop: if busy && i == 1 { z.icon * 0.44 } else { 0.0 }, dot: [None, Some(Dot::Open), None, Some(Dot::Front), None, None, Some(Dot::Open), Some(Dot::Open), None][i], badge: 0 });
                art.draw(&to, &v, ends, shown, |i, x, y, s| to.put(&icons[i], x, y, s, s));
                if busy {
                    let t = art.label(&g, names[5], most).unwrap();
                    let (x, y) = v.label(boxes[5], (t.width(), t.height()), s);
                    to.put(t, x, y, t.width(), t.height());
                }
                docks.push((surf, at, View { floor: f, from: 0.0, ..v }.area((ends[2], ends[3]), (0.0, z.plate())), art.radius));
            }
            let back = g.sprite(sw, sh, |rt| unsafe {
                let ink = |a: f32| if light { rgba(1.0, 1.0, 1.0, a) } else { rgba(0.0, 0.0, 0.0, a) };
                rt.FillRectangle(&rect(0.0, 0.0, sw as f32, sh as f32), &brush(rt, if light { rgba(0.55, 0.66, 0.80, 1.0) } else { rgba(0.16, 0.20, 0.34, 1.0) })?);
                rt.FillRectangle(&rect(0.0, 0.0, sw as f32, bar), &brush(rt, ink(0.3))?);
                for (_, _, r, radius) in &docks {
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: *r, radiusX: *radius, radiusY: *radius }, &brush(rt, ink(0.35))?);
                }
                Ok(())
            }).unwrap();
            let (cx, cy) = (cell as i32 % 2 * sw, cell as i32 / 2 * sh);
            for y in 0..sh {
                for x in 0..sw {
                    let mut p = back.pixels()[((y + 1) * (sw + 2) + x + 1) as usize];
                    for (surf, at, ..) in &docks {
                        let (x, y) = (x - at.0, y - at.1);
                        if x >= 0 && y >= 0 && x < surf.w && y < surf.h {
                            let o = surf.pixels()[(y * surf.w + x) as usize];
                            let mix = |k: u32| ((o >> k & 255) + (p >> k & 255) * (255 - (o >> 24)) / 255).min(255) << k;
                            p = mix(0) | mix(8) | mix(16);
                        }
                    }
                    all[((cy + y) * sw * 2 + cx + x) as usize] = p;
                }
            }
            // The docks at the left and right are the same picture, seen in a mirror: only the light on the icons is not.
            let (l, r) = (&docks[1].0, &docks[2].0);
            assert_eq!((l.w, l.h, docks[1].1.0, docks[1].1.1, docks[2].1.0), (r.w, r.h, 0, docks[2].1.1, sw - r.w));
            let dock = |s: &Surface, x: i32, y: i32| s.pixels()[(y * s.w + x) as usize] >> 24 != 0;
            assert!((0..l.h).all(|y| (0..20).all(|x| dock(l, x, y) == dock(r, r.w - 1 - x, y))));
        }
        if let Some(p) = std::env::var_os("LUMRA_DOCK") {
            let mut out = format!("P6 {} {} 255\n", sw * 2, sh * 2).into_bytes();
            out.extend(all.iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            fs::write(p, out).unwrap();
        }
    }

    #[test]
    fn only_an_app_that_is_really_in_front_lists_its_windows() {
        let w = |n: isize| HWND(n as *mut _);
        let (two, desktop) = ([w(1), w(2)], w(9));
        assert_eq!(chosen(&two, w(1), w(1)), Some(w(1)));
        assert_eq!(chosen(&two, w(1), desktop), None, "both were minimised, or the desktop was clicked: they come to the front");
        assert_eq!(chosen(&two[..1], w(1), desktop), Some(w(1)), "the only one goes and comes");
        assert_eq!(chosen(&two, w(5), w(5)), None);
    }

    #[test]
    fn a_part_drawn_anew_is_the_same_picture() {
        let g = Gfx::new().unwrap();
        g.use_font("Inter");
        let (s, n, c) = (1.5, 16, sizes(40.0, 1.5, 6.0));
        let icon = g.sprite(90, 90, |rt| unsafe {
            rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: 45.0, Y: 45.0 }, radiusX: 44.0, radiusY: 40.0 }, &brush(rt, rgba(0.9, 0.5, 0.2, 0.8))?);
            Ok(())
        }).unwrap();
        for side in ALL {
            let (f, room) = (Floor { side, w: 2400.0, h: 1500.0 }, if side.upright() { (40.0, 1500.0) } else { (0.0, 2400.0) });
            let z = Size::of(n, &c, s, room.1 - room.0, side.upright());
            let row = rest(n, 9, 3, &z, room);
            let mut art = Art::new(&g, &z, row[n + 3] - row[n + 2], side.upright(), 0.0, s, false).unwrap();
            art.want_badge(&g, "3", false, z.icon).unwrap();
            art.want_badge(&g, "3", true, z.icon * z.mag).unwrap();
            let (w, h) = picture(side, &z, row[n + 3] - row[n + 2], Size::of(0, &c, s, room.1 - room.0, side.upright()).height(), 200.0, room, s);
            let (from, corner) = corner(f, room, w, h);
            let v = View { floor: Floor { side, w: w as f32, h: h as f32 }, from: from as f32, base: base(&z, 1.0, s), z: &z };
            let frame = |k: usize, art: &mut Art| {
                let m = row[2] + (row[n - 3] - row[2]) * (k as f32 / 23.0);
                let (boxes, ends) = spread(&row, &z, Some((m, (k as f32 / 4.0).min(1.0))));
                let icons = (0..n).map(|i| Shown { i, at: boxes[i], hop: if i == 12 && k > 15 { k as f32 } else { 0.0 }, dot: (i == k / 6 || i == 14).then_some(Dot::Open), badge: if i == 11 && k > 8 || i == 5 { 3 } else { 0 } }).collect();
                let name = (k != 7).then(|| {
                    let i = hit(m, &boxes, 9, 3, z.space).unwrap_or(3);
                    let t = art.label(&g, ["Files", "Browser", "A longer name"][i % 3], 200.0).unwrap();
                    let (w, h) = (t.width(), t.height());
                    let (l, t) = v.label(boxes[i], (w, h), s);
                    (i, D2D_RECT_F { left: l, top: t, right: l + w, bottom: t + h })
                });
                Drawn { corner, base: v.base, ends, icons, name }
            };
            let draw = |to: &Canvas, d: &Drawn, art: &mut Art| {
                art.draw(to, &v, d.ends, d.icons.iter().copied(), |i, x, y, s| {
                    to.put(&icon, x, y, s, s);
                    if d.icons[i].badge > 0 {
                        art.put_badge(to, "3", (x, y, s), z.icon, z.space * 0.5);
                    }
                });
                if let Some((i, r)) = d.name {
                    to.put(art.label(&g, ["Files", "Browser", "A longer name"][i % 3], 200.0).unwrap(), r.left, r.top, r.right - r.left, r.bottom - r.top);
                }
            };
            let (kept, whole) = (Surface::new(&g, HWND::default(), w, h).unwrap(), Surface::new(&g, HWND::default(), w, h).unwrap());
            let (mut old, mut parts, mut drawn) = (None::<Drawn>, 0, 0);
            for k in (0..24).chain([23]) {
                let now = frame(k, &mut art);
                let part = old.as_ref().and_then(|o| now.changed(o, &v, z.space)).map(|p| strip(side, p, &kept));
                if let Some(p) = part {
                    parts += 1;
                    drawn += (p.right - p.left) * (p.bottom - p.top);
                }
                draw(&part.map_or_else(|| kept.canvas(), |p| kept.canvas().only(p)), &now, &mut art);
                draw(&whole.canvas(), &now, &mut art);
                assert!(kept.pixels() == whole.pixels(), "{side:?}, picture {k}, part {part:?}");
                old = Some(now);
            }
            assert!(frame(23, &mut art).changed(&old.unwrap(), &v, z.space) == Some(0..0), "nothing moved");
            assert!(parts > 15 && (drawn / parts) as f32 / ((w * h) as f32) < 0.7, "{side:?}: {parts} parts of {}% each", drawn / parts * 100 / (w * h));
        }
    }

    /// A dock with Apps, five pinned icons, two open apps and the bin.
    fn nine() -> Vec<f32> {
        rest(9, 6, 1, &SIZE, SCREEN)
    }

    #[test]
    fn folders_stay_beside_the_bin() {
        for (n, p, q) in [(4, 1, 3), (9, 4, 3), (12, 6, 5), (10, 6, 4)] {
            let r = rest(n, p, q, &SIZE, SCREEN);
            let gaps: Vec<_> = r[..n].windows(2).map(|w| w[1] - w[0]).collect();
            let wide: Vec<_> = (1..n).filter(|i| gaps[i - 1] > SIZE.icon + SIZE.space + 1.0).collect();
            assert_eq!(wide, if p + q < n { vec![p, n - q] } else { vec![p] }, "the dividers of {n} {p} {q}");
            assert!(r[n - q - 1] < r[n + 1] && r[n + 1] < r[n - q]);
            for i in 0..n {
                for (to, open) in [(Land::Pin(0), true), (Land::Pin(p.saturating_sub(1)), false), (Land::Gone, true), (Land::Gone, false)] {
                    let (v, _) = order(n, p, q, i, to, open);
                    assert_eq!(v[v.len() - q..], (n - q..n).collect::<Vec<_>>()[..], "{n} {p} {q} {i} {to:?}");
                    assert_eq!(v[0], 0);
                }
            }
        }
    }

    #[test]
    fn a_held_icon_finds_its_place() {
        let home = nine();
        let (step, divider) = (62.5, home[9]);
        let at = |x: f32, i: usize, was: Land| land(x, false, i, was, &home, 6, &SIZE);
        for i in 1..6 {
            assert_eq!(at(home[i], i, Land::Pin(i - 1)), Land::Pin(i - 1), "a lifted icon starts where it was");
            for k in 1..6 {
                assert_eq!(at(home[k], i, Land::Pin(i - 1)), Land::Pin(k - 1));
            }
            assert_eq!((at(-500.0, i, Land::Pin(2)), at(3000.0, i, Land::Pin(2))), (Land::Pin(0), Land::Pin(4)), "never past Apps or the divider");
            assert_eq!(land(home[i], true, i, Land::Pin(i - 1), &home, 6, &SIZE), Land::Gone);
            assert_eq!(at(home[3], i, Land::Gone), Land::Pin(2), "and it can come back");
        }
        // A trembling hand between two places changes its mind once at most.
        let mut was = Land::Pin(1);
        let mut turns = 0;
        for k in 0..200 {
            let to = at(home[2] + step * 0.6 + if k % 2 == 0 { 2.0 } else { -2.0 }, 2, was);
            turns += (to != was) as u32;
            was = to;
        }
        assert_eq!((turns, was), (1, Land::Pin(2)));
        // An open app is pinned as soon as it passes the divider, and has one place more to choose from.
        for i in [6, 7] {
            assert_eq!(at(home[i], i, Land::Home), Land::Home);
            assert_eq!(at(divider + 1.0, i, Land::Home), Land::Home);
            assert_eq!(at(divider - 1.0, i, Land::Home), Land::Pin(5));
            assert_eq!(at(divider + 1.0, i, Land::Pin(5)), Land::Pin(5));
            assert_eq!(at(home[7], i, Land::Pin(5)), Land::Home);
            assert_eq!(at(home[1], i, Land::Pin(5)), Land::Pin(0));
            assert_eq!(land(home[2], true, i, Land::Pin(1), &home, 6, &SIZE), Land::Home, "nothing to remove");
        }
        let bare = rest(3, 1, 1, &SIZE, SCREEN); // no pinned icons yet
        assert_eq!(land(bare[0], false, 1, Land::Home, &bare, 1, &SIZE), Land::Pin(0));
    }

    #[test]
    fn a_drop_gives_the_new_order() {
        // 0 Apps, 1 to 3 pinned, 4 and 5 open, 6 bin
        assert_eq!(order(7, 4, 1, 1, Land::Pin(2), false), (vec![0, 2, 3, 1, 4, 5, 6], 4));
        assert_eq!(order(7, 4, 1, 3, Land::Pin(0), true), (vec![0, 3, 1, 2, 4, 5, 6], 4));
        assert_eq!(order(7, 4, 1, 2, Land::Pin(1), false), ((0..7).collect(), 4));
        assert_eq!(order(7, 4, 1, 5, Land::Pin(1), true), (vec![0, 1, 5, 2, 3, 4, 6], 5)); // pins an open app
        assert_eq!(order(7, 4, 1, 4, Land::Pin(3), true), ((0..7).collect(), 5));
        assert_eq!(order(7, 4, 1, 2, Land::Gone, false), (vec![0, 1, 3, 4, 5, 6], 3));
        assert_eq!(order(7, 4, 1, 2, Land::Gone, true), (vec![0, 1, 3, 4, 5, 2, 6], 3)); // still open, so it stays visible
        assert_eq!(order(3, 2, 1, 1, Land::Gone, true), (vec![0, 1, 2], 1));
    }

    #[test]
    fn nothing_gets_lost_and_apps_and_bin_never_move() {
        for (n, open) in (2..10).flat_map(|n| [(n, true), (n, false)]) {
            for (p, i) in (1..n).flat_map(|p| (0..n).map(move |i| (p, i))) {
                for to in (0..n + 2).map(Land::Pin).chain([Land::Home, Land::Gone]) {
                    let (v, q) = order(n, p, 1, i, to, open);
                    let mut all = v.clone();
                    all.sort();
                    let gone = to == Land::Gone && !open && i > 0 && i + 1 < n;
                    assert_eq!(all, (0..n).filter(|&k| !gone || k != i).collect::<Vec<_>>(), "{n} {p} {i} {to:?}");
                    assert_eq!((v[0], v[v.len() - 1]), (0, n - 1));
                    assert!(q >= 1 && q < v.len());
                    let others = |v: &[usize]| v.iter().copied().filter(|&k| k != i).collect::<Vec<_>>();
                    assert_eq!(others(&v), others(&(0..n).collect::<Vec<_>>()), "the others keep their order");
                    // The gap is exactly where the icon lands, so nothing moves after the drop.
                    if to != Land::Gone {
                        let (gap, done) = (parted(n, p, 1, i, to, 0.0, &SIZE, SCREEN), rest(n, q, 1, &SIZE, SCREEN));
                        assert!(v.iter().enumerate().all(|(j, &o)| gap[o] == done[j]) && gap[n..] == done[n..]);
                    }
                }
            }
        }
    }

    #[test]
    fn the_saved_list_keeps_every_pin() {
        let list = |s: &str| s.split(' ').map(String::from).collect::<Vec<_>>();
        assert_eq!(pin_before(list("a b c d"), "d", Some("b")), list("a d b c"));
        assert_eq!(pin_before(list("a b c d"), "a", None), list("b c d a"));
        assert_eq!(pin_before(list("a gone b c"), "c", Some("b")), list("a gone c b")); // "gone" is not installed right now
        assert_eq!(pin_before(list("a b"), "new", Some("a")), list("new a b"));
        assert_eq!(pin_before(list("App a APP b"), "app", Some("B")), list("a app b")); // never twice
        assert_eq!(pin_before(list("a b"), "b", Some("missing")), list("a b"));
        assert_eq!(pin_before(vec![], "a", None), list("a"));
    }

    #[test]
    fn places_glide_the_same_at_any_frame_rate() {
        let run = |ms: f32, time: f32| {
            let (mut s, mut worst, mut t) = (Spot { x: 100.0, v: 0.0 }, 0.0f32, 0.0);
            while t < time {
                let old = s.x;
                s.glide(162.5, ms);
                assert!(s.x >= old && s.x <= 162.5, "it never turns back or swings over");
                (worst, t) = (worst.max((s.x - old) / ms), t + ms);
            }
            (s, worst)
        };
        let ((a, worst), (b, _), (c, _)) = (run(6.0, 192.0), run(1.0, 192.0), run(16.0, 192.0)); // about 165, 1000 and 60 frames per second
        assert!((a.x - b.x).abs() < 0.05 && (a.x - c.x).abs() < 0.05, "{} {} {}", a.x, b.x, c.x);
        assert!(worst < 0.52, "at most 0.52 pixels per millisecond, which is 3 per frame at 165 frames per second: {worst}");
        let (end, _) = run(16.0, 600.0);
        assert_eq!((end.x, end.v), (162.5, 0.0)); // it comes to rest, so the dock can stop drawing
    }

    /// Drags one icon through the whole dock, up and out of it, and back, and looks at every icon once per millisecond.
    #[test]
    fn hops_end_on_the_ground() {
        for t in [0.0, 0.1, 0.62, 0.9, 3.3, 9.9] {
            let end = Launch::rest(t);
            assert!(end >= t - 0.001 && end - t <= Launch::HOP + 0.001 && end >= Launch::HOP - 0.001, "{t} ends at {end}");
            assert!(Launch::arc(end - 0.002) < 0.05 && Launch::arc(end + 0.002) < 0.05, "{t}");
        }
        assert!((Launch::arc(Launch::HOP / 2.0) - 1.0).abs() < 0.001);
    }

    #[test]
    fn a_drag_never_makes_icons_jump() {
        let z = SIZE;
        for (n, p, i) in [(9, 6, 1), (9, 6, 5), (9, 6, 7), (4, 2, 2), (3, 1, 1)] {
            let home = rest(n, p, 1, &z, SCREEN);
            let mut row: Vec<Spot> = home.iter().map(|x| Spot { x: *x, v: 0.0 }).collect();
            let mut to = if i < p { Land::Pin(i - 1) } else { Land::Home };
            let (l, r) = (home[0] - 100.0, home[n - 1] + 100.0);
            let (mut worst, mut seen) = (0.0f32, vec![]);
            let mut tick = |x: f32, far: bool, to: &mut Land| {
                *to = land(x, far, i, *to, &home, p, &z);
                if seen.last() != Some(to) {
                    seen.push(*to);
                }
                let goal = parted(n, p, 1, i, *to, row[i].x, &z, SCREEN);
                let mut calm = true;
                for (k, (s, x)) in row.iter_mut().zip(&goal).enumerate() {
                    let old = s.x;
                    calm &= s.glide(*x, 1.0);
                    if k != i {
                        worst = worst.max((s.x - old).abs());
                    }
                }
                calm
            };
            for k in 0..=((r - l) * 2.0) as i32 {
                let x = if k as f32 <= r - l { l + k as f32 } else { 2.0 * r - l - k as f32 }; // there and back, 1000 pixels per second
                tick(x, false, &mut to);
            }
            (0..60).for_each(|k| _ = tick(home[i], k % 20 < 10, &mut to)); // nervously in and out of the dock
            let calm = (0..800).fold(false, |_, _| tick(home[i], false, &mut to));
            assert!(calm, "everything comes to rest");
            assert_eq!(to, if i < p { Land::Pin(i - 1) } else { Land::Home }, "back where it started");
            assert!(row.iter().zip(&home).all(|(s, x)| (s.x - x).abs() < 0.01));
            assert!(worst < 0.7, "an icon moved {worst} pixels in one millisecond");
            let pins = seen.iter().filter(|s| matches!(s, Land::Pin(_))).count();
            assert!(pins >= p - (i < p) as usize, "it was offered every place: {seen:?}");
        }
    }
}
