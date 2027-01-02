//! Control Center as in macOS 27: every control is a piece of glass of its own. Wi-Fi, Bluetooth, dark mode, hiding the
//! dock, settings, brightness, sound and how clear the glass is. The Wi-Fi list takes the place of all of them.
use crate::{
    app::app,
    apps,
    gfx::*,
    glass::{Compose, Glass},
    nets::{Around, List, Near, Spot},
    radio::{self, Job, Kind, Radios},
    signs::{Sign, sign},
    sys,
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::D2D_RECT_F, *},
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::{Matrix3x2, Vector2};

#[derive(Clone, Copy, PartialEq, Debug)]
enum Part {
    Wifi,
    WifiMore,
    Bluetooth,
    BluetoothMore,
    Dark,
    Hiding,
    Settings,
    Display,
    Sound,
    Clear,
    More,
    /// In the Wi-Fi list.
    Wlan(Spot),
}
use Part::*;

impl Part {
    fn slides(self) -> bool {
        matches!(self, Display | Sound | Clear)
    }
}

/// Everything the panel shows. It is only drawn again when something in here changed.
#[derive(Clone, PartialEq, Default, Debug)]
struct Shown {
    dark: bool,
    hiding: bool, // the dock hides itself
    screen: Option<u32>,
    sound: Option<(u32, bool)>,
    glass: Option<u32>, // 0 is clear, 100 is tinted. None while Windows' transparency effects are off
    radios: Option<Radios>, // not known until Windows has answered
}

pub struct Control {
    hwnd: HWND,
    glass: Glass,
    surf: RefCell<Option<Surface>>,
    shown: RefCell<Shown>,
    pos: Cell<(i32, i32)>,
    hover: Cell<Option<Part>>,
    pressed: Cell<Option<Part>>,
    focus: Cell<Option<Part>>, // chosen with the keyboard
    asked: Cell<usize>,        // number of the last question about the radios
    waiting: Cell<bool>,
    list: Cell<bool>, // the Wi-Fi list is there instead
    first: Cell<usize>, // its first line, after scrolling
    looks: Cell<u32>, // how often the list was read since it opened
    joining: RefCell<Option<(String, Instant)>>,
    failed: RefCell<Option<String>>,
    aim: RefCell<String>, // the network under the mouse when the button went down
    pub open: Cell<bool>,
}

// Sizes from Apple's picture of Control Center in macOS 27: circles, pills two circles wide, and sliders over the full width.
const ONE: f32 = 64.0;
const GAP: f32 = 12.0;
const TWO: f32 = 2.0 * ONE + GAP;
const W: f32 = 2.0 * TWO + GAP;
const BUTTON: f32 = 58.0; // the part of a pill that switches, the rest opens more
const LAST: f32 = 28.0;
const TRACK: f32 = 38.0; // from the edge of a tile to its slider
const KNOB: f32 = 22.0;
/// Windows does not say that joining failed. After this time without the network it did.
const JOINING: Duration = Duration::from_secs(20);

/// Where everything is, before scaling, and the height of the panel.
fn layout(screen: bool, sound: bool, glass: bool) -> (Vec<(Part, D2D_RECT_F)>, f32) {
    let mut v = vec![];
    for (i, (switch, more)) in [(Wifi, WifiMore), (Bluetooth, BluetoothMore)].into_iter().enumerate() {
        let l = (TWO + GAP) * i as f32;
        v.push((switch, rect(l, 0.0, l + BUTTON, ONE)));
        v.push((more, rect(l + BUTTON, 0.0, l + TWO, ONE)));
    }
    let mut y = ONE + GAP;
    v.push((Dark, rect(0.0, y, TWO, y + ONE)));
    v.push((Hiding, rect(TWO + GAP, y, TWO + GAP + ONE, y + ONE)));
    v.push((Settings, rect(W - ONE, y, W, y + ONE)));
    y += ONE + GAP;
    for p in [(Display, screen), (Sound, sound), (Clear, glass)].into_iter().filter(|p| p.1) {
        v.push((p.0, rect(0.0, y, W, y + ONE)));
        y += ONE + GAP;
    }
    v.push((More, rect(W / 2.0 - 95.0, y, W / 2.0 + 95.0, y + LAST)));
    (v, y + LAST)
}

/// The pieces of glass: each part has its own, only a switch and what opens beside it share one.
fn pieces(v: &[(Part, D2D_RECT_F)]) -> Vec<(Part, D2D_RECT_F)> {
    let joined = |p| v.iter().find(|i| i.0 == p).map(|i| i.1.right);
    v.iter()
        .filter(|i| !matches!(i.0, WifiMore | BluetoothMore))
        .map(|(p, r)| {
            let right = match p {
                Wifi => joined(WifiMore),
                Bluetooth => joined(BluetoothMore),
                _ => None,
            };
            (*p, rect(r.left, r.top, right.unwrap_or(r.right), r.bottom))
        })
        .collect()
}

/// The value (0 to 100) for a mouse position on a slider.
fn value(x: f32, tile: &D2D_RECT_F) -> u32 {
    let (l, r) = (tile.left + TRACK + KNOB / 2.0, tile.right - TRACK - KNOB / 2.0);
    ((x - l) / (r - l) * 100.0).round().clamp(0.0, 100.0) as u32
}

/// The left end of the panel when its right end is here, or as near to it as the edge of the screen and a dock there allow.
fn left(right: i32) -> i32 {
    let a = app();
    right.min(a.right() - (6.0 * a.scale) as i32) - (W * a.scale).ceil() as i32
}

impl Control {
    pub fn new(c: &Compose) -> Result<Rc<Self>> {
        let m = Rc::new(Self {
            hwnd: create(w!("lumra control"), true)?,
            glass: Glass::new(c).and_then(|g| g.liquid(crate::glass::Kind::Text))?,
            surf: Default::default(),
            shown: Default::default(),
            pos: Default::default(),
            hover: Default::default(),
            pressed: Default::default(),
            focus: Default::default(),
            asked: Default::default(),
            waiting: Default::default(),
            list: Default::default(),
            first: Default::default(),
            looks: Default::default(),
            joining: Default::default(),
            failed: Default::default(),
            aim: Default::default(),
            open: Default::default(),
        });
        attach(m.hwnd, m.clone());
        Ok(m)
    }

    /// The Wi-Fi list as it is now, for the function.
    fn with_list<T>(&self, f: impl FnOnce(&List) -> T) -> T {
        let (s, joining, failed) = (self.shown.borrow(), self.joining.borrow(), self.failed.borrow());
        let none = Around::Unknown;
        let r = s.radios.as_ref();
        f(&List {
            on: r.map_or(Some(true), |r| r.wifi),
            around: r.map_or(&none, |r| &r.around),
            first: self.first.get(),
            joining: joining.as_ref().map(|j| j.0.as_str()),
            failed: failed.as_deref(),
        })
    }

    /// The network in this line of the list.
    fn near(&self, i: usize) -> Option<Near> {
        match self.shown.borrow().radios.as_ref().map(|r| &r.around) {
            Some(Around::Seen(v)) => v.get(i).cloned(),
            _ => None,
        }
    }

    fn layout(&self) -> (Vec<(Part, D2D_RECT_F)>, f32) {
        if self.list.get() {
            let (v, h) = self.with_list(|l| l.layout(W));
            return (v.into_iter().map(|(p, r)| (Wlan(p), r)).collect(), h);
        }
        let s = self.shown.borrow();
        layout(s.screen.is_some(), s.sound.is_some(), s.glass.is_some())
    }

    /// Opens the panel with its top right corner here.
    pub fn show(&self, right: i32, top: i32) -> Result<()> {
        self.hover.set(None);
        self.pressed.set(None);
        self.focus.set(None);
        self.list.set(false);
        self.read();
        self.pos.set((left(right), top));
        self.fit()?;
        self.open.set(true);
        self.glass.show(true);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            stack(&[self.hwnd, self.glass.hwnd]);
            let _ = SetForegroundWindow(self.hwnd);
        }
        self.ask(Job::Look);
        Ok(())
    }

    /// Makes the window as large as its contents, in today's colours, and draws it.
    fn fit(&self) -> Result<()> {
        let a = app();
        let (w, h) = ((W * a.scale).ceil() as i32, (self.layout().1 * a.scale).ceil() as i32);
        *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, w, h)?);
        a.tint(&self.glass)?;
        let (x, y) = self.pos.get();
        self.glass.place(x, y, w, h, 0.0)?;
        self.render()
    }

    pub fn close(&self) {
        if self.open.replace(false) {
            self.glass.show(false);
            unsafe {
                let _ = ReleaseCapture();
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            *self.surf.borrow_mut() = None; // free the pixels while it is closed
            unsafe {
                let _ = PostMessageW(Some(app().main), crate::REFRESH, WPARAM(0), LPARAM(0)); // the bar unmarks its icon
            }
        }
    }

    fn read(&self) {
        let mut s = self.shown.borrow_mut();
        s.dark = !app().light();
        s.hiding = app().cfg().b("dock.autohide", false);
        s.screen = sys::brightness();
        s.sound = sys::volume();
        s.glass = sys::transparency().then(|| (app().clear() * 100.0).round() as u32);
    }

    /// Something may have changed outside the panel. Called every two seconds, and when Windows changes its colours.
    pub fn refresh(&self) {
        if !self.open.get() || self.pressed.get().is_some_and(Part::slides) {
            return;
        }
        let old = self.shown.borrow().clone();
        self.read();
        let new = self.shown.borrow().clone();
        let form = |s: &Shown| (s.dark, s.screen.is_some(), s.sound.is_some(), s.glass.is_some());
        if form(&old) != form(&new) {
            let _ = self.fit();
        } else if old != new {
            let _ = self.render();
        }
        if self.joining.borrow().as_ref().is_some_and(|j| j.1.elapsed() > JOINING) {
            *self.failed.borrow_mut() = self.joining.take().map(|j| j.0);
            let _ = self.render();
        }
        if !self.waiting.get() {
            self.ask(self.look());
        }
    }

    /// The next look at the radios. With the list open also at the networks, and every ten seconds for new ones.
    fn look(&self) -> Job {
        if !self.list.get() {
            return Job::Look;
        }
        self.looks.set(self.looks.get() + 1);
        Job::List(self.looks.get() % 5 == 1)
    }

    fn ask(&self, job: Job) {
        self.asked.set(self.asked.get() + 1);
        self.waiting.set(true);
        radio::ask(app().main, self.asked.get(), job);
    }

    /// Opens the Wi-Fi list in the place of everything else, or goes back.
    fn turn(&self, list: bool) {
        self.list.set(list);
        self.first.set(0);
        self.looks.set(0);
        self.hover.set(None);
        self.focus.set(None);
        *self.failed.borrow_mut() = None;
        let _ = self.fit();
        self.ask(self.look());
    }

    fn join(&self, n: Near) {
        if n.here {
            return;
        }
        if n.profile.is_empty() {
            self.close();
            return apps::open("ms-availablenetworks:"); // Windows asks for the password
        }
        *self.failed.borrow_mut() = None;
        *self.joining.borrow_mut() = Some((n.name.clone(), Instant::now()));
        let _ = self.render();
        self.ask(Job::Join(n));
    }

    /// Windows answered. Only the answer to the last question counts.
    pub fn radios(&self, ask: usize, r: Radios) {
        if ask == self.asked.get() {
            self.waiting.set(false);
            let mut r = r;
            if self.list.get() && r.wifi == Some(true) && r.around == Around::Unknown {
                // An answer without the list, after a switch: the old one stays until the next look.
                if let Some(old) = self.shown.borrow().radios.as_ref() {
                    r.around = old.around.clone();
                }
            }
            let there = |name: &str| matches!(&r.around, Around::Seen(v) if v.iter().any(|n| n.here && n.name == name));
            let mut joining = self.joining.borrow_mut();
            if joining.as_ref().is_some_and(|j| there(&j.0)) {
                *joining = None;
            } else if r.refused {
                *self.failed.borrow_mut() = joining.take().map(|j| j.0);
            }
            drop(joining);
            let high = self.layout().1;
            let new = Some(r);
            if self.shown.borrow().radios != new {
                self.shown.borrow_mut().radios = new;
                let _ = if self.layout().1 != high { self.fit() } else { self.render() };
            }
        }
    }

    fn switch(&self, k: Kind) {
        let mut s = self.shown.borrow_mut();
        let Some(r) = s.radios.as_mut() else { return };
        let it = if k == Kind::Wifi { &mut r.wifi } else { &mut r.bluetooth };
        let Some(on) = it.as_mut() else { return };
        *on = !*on; // shown at once, and corrected by the answer if Windows refuses
        let on = *on;
        drop(s);
        self.ask(Job::Switch(k, on));
    }

    fn set(&self, p: Part, v: u32) {
        let mut s = self.shown.borrow_mut();
        let sound = Some((v, v == 0 && s.sound.is_some_and(|s| s.1))); // any sound at all also ends a mute
        match p {
            Display if s.screen != Some(v) => {
                sys::set_brightness(v);
                s.screen = Some(v);
            }
            Sound if s.sound != sound => {
                sys::set_volume(v);
                s.sound = sound;
            }
            Clear if s.glass != Some(v) => {
                s.glass = Some(v);
                let a = app();
                a.sliding.set(Some(v as f32 / 100.0));
                let _ = a.tint(&self.glass);
                if let Some(d) = a.dock.get() {
                    d.retint();
                }
                crate::widgets::tint();
            }
            _ => return,
        }
        drop(s);
        let _ = self.render();
        if p == Sound {
            unsafe {
                let _ = PostMessageW(Some(app().main), crate::REFRESH, WPARAM(0), LPARAM(0)); // the bar shows the volume too
            }
        }
    }

    /// Writes the glass slider's value to the settings once it rests. Everything is already drawn that way.
    fn keep(&self) {
        let a = app();
        if let Some(v) = a.sliding.take() {
            let _ = crate::cfg::set("look", "glass", &format!("{v:.2}"));
            if let Ok(c) = crate::cfg::Cfg::read() {
                *a.cfg.borrow_mut() = Rc::new(c);
            }
        }
    }

    fn step(&self, p: Part, d: i32) {
        let now = match p {
            Display => self.shown.borrow().screen,
            Clear => self.shown.borrow().glass,
            _ => self.shown.borrow().sound.map(|s| if s.1 { 0 } else { s.0 }),
        };
        if let Some(now) = now {
            self.set(p, (now as i32 + d).clamp(0, 100) as u32);
            self.keep();
        }
    }

    fn run(&self, p: Part) {
        match p {
            Wifi => self.switch(Kind::Wifi),
            Bluetooth => self.switch(Kind::Bluetooth),
            Dark => {
                let on = !self.shown.borrow().dark;
                sys::set_dark(on);
                if app().cfg().s("look.theme", "auto") != "auto" {
                    let _ = crate::cfg::set("look", "theme", if on { "\"dark\"" } else { "\"light\"" });
                    crate::apply_settings();
                }
                self.read();
                let _ = self.fit();
                return;
            }
            Hiding => {
                crate::dock::toggle_hiding();
                self.read();
                let (x, y) = self.pos.get();
                self.pos.set((left(x + (W * app().scale).ceil() as i32), y)); // makes way for a dock that comes out there
                let _ = self.fit();
                return;
            }
            WifiMore if self.shown.borrow().radios.as_ref().is_some_and(|r| r.wifi.is_some()) => return self.turn(true),
            Wlan(Spot::Back) => return self.turn(false),
            Wlan(Spot::Switch) => {
                self.switch(Kind::Wifi);
                let _ = self.fit();
                return;
            }
            Wlan(Spot::Net(i)) => return self.near(i).map_or((), |n| self.join(n)),
            WifiMore | BluetoothMore | Settings | More | Wlan(Spot::Location | Spot::Settings) => {
                self.close();
                match p {
                    WifiMore => apps::open("ms-availablenetworks:"),
                    BluetoothMore => apps::open("ms-settings:bluetooth"),
                    Settings => crate::settings::open(0),
                    Wlan(Spot::Location) => apps::open("ms-settings:privacy-location"),
                    Wlan(_) => apps::open("ms-settings:network-wifi"),
                    _ => drop(crate::bar::win_combo(b'A')), // Windows' own panel
                }
                return;
            }
            Display | Sound | Clear => return,
        }
        let _ = self.render();
    }

    fn render(&self) -> Result<()> {
        if self.list.get() {
            return self.render_list();
        }
        let a = app();
        let s = a.scale;
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        let now = self.shown.borrow();
        let light = !now.dark;
        let (parts, _) = self.layout();
        let at = |p: Part| parts.iter().find(|i| i.0 == p).map(|i| i.1);
        let big = |r: D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
        let whole = |r: D2D_RECT_F| rect((r.left * s).round(), (r.top * s).round(), (r.right * s).round(), (r.bottom * s).round());
        let round = |r: D2D_RECT_F, k: f32| D2D1_ROUNDED_RECT { rect: big(r), radiusX: k * s, radiusY: k * s };
        let curve = |p: Part, r: &D2D_RECT_F| {
            let half = (r.bottom - r.top) / 2.0;
            if p.slides() { (a.corner() * 1.2).min(half) } else { half }
        };
        let glass: Vec<_> = pieces(&parts).into_iter().map(|(p, r)| { let r = whole(r); (r, curve(p, &r)) }).collect();
        self.glass.panes(&glass, false)?;
        surf.draw(|rt| unsafe {
            // Windows sends clicks on fully clear pixels to the window below, so a piece of glass is never fully clear.
            let hit = brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?;
            for (r, k) in &glass {
                rt.SetTransform(&Matrix3x2::translation(r.left, r.top));
                let (w, h) = (r.right - r.left, r.bottom - r.top);
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, w, h), radiusX: *k, radiusY: *k }, &hit);
                panel_edge(rt, w, h, *k, light)?;
            }
            rt.SetTransform(&Matrix3x2::identity());
            let ink = brush(rt, a.ink(1.0))?;
            let soft = brush(rt, a.ink(0.70))?;
            let white = brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?;
            let hue = crate::hue::now(light);
            let (accent, sign_on) = (brush(rt, hue.accent)?, brush(rt, if hue.select.a < 1.0 { rgba(0.11, 0.11, 0.13, 1.0) } else { hue.accent })?);
            let off = brush(rt, a.ink(0.15))?;
            let warm = brush(rt, a.ink(0.07))?;
            let name = a.gfx.font_cut(13.0 * s, 600)?;
            let small = a.gfx.font_cut(12.0 * s, 500)?;
            let hot = |p: Part| self.hover.get() == Some(p) || self.pressed.get() == Some(p);
            // A round button: white with a blue symbol while it is on.
            let button = |p: Part, x: f32, y: f32, r: f32, of: Sign, on: bool, plain: bool| -> Result<()> {
                let e = |k: f32| D2D1_ELLIPSE { point: Vector2 { X: x * s, Y: y * s }, radiusX: (r + k) * s, radiusY: (r + k) * s };
                if on {
                    if light {
                        rt.FillEllipse(&e(0.8), &brush(rt, rgba(0.0, 0.0, 0.0, 0.10))?);
                    }
                    rt.FillEllipse(&e(0.0), &white);
                } else if !plain {
                    rt.FillEllipse(&e(0.0), &off);
                }
                if hot(p) {
                    rt.FillEllipse(&e(0.0), &brush(rt, if on { rgba(0.0, 0.0, 0.0, 0.08) } else { a.ink(0.10) })?);
                }
                let n = if plain { 23.0 } else { 20.0 };
                sign(rt, of, big(rect(x - r, y - r, x + r, y + r)), n * s, if on { &sign_on } else { &ink })
            };
            // Wi-Fi, Bluetooth and dark mode
            let (none, waiting) = (Radios::default(), now.radios.is_none());
            let r = now.radios.as_ref().unwrap_or(&none);
            for (p, more, of, label, on, detail) in [
                (Wifi, WifiMore, Sign::Wifi, "Wi-Fi", r.wifi, r.network.as_str()),
                (Bluetooth, BluetoothMore, Sign::Bluetooth, "Bluetooth", r.bluetooth, ""),
                (Dark, Dark, Sign::Halves, "Dark Mode", Some(now.dark), ""),
            ] {
                let (Some(b), Some(m)) = (at(p), at(more)) else { continue };
                let y = (b.top + b.bottom) / 2.0;
                if hot(more) {
                    rt.FillRoundedRectangle(&round(rect(b.left + 3.0, b.top + 3.0, m.right - 3.0, b.bottom - 3.0), ONE / 2.0 - 3.0), &warm);
                }
                button(p, b.left + 31.0, y, 18.0, of, on == Some(true), false)?;
                let state = match on {
                    None if waiting => "",
                    None => "Not available",
                    Some(false) => "Off",
                    Some(true) if detail.is_empty() => "On",
                    Some(true) => detail,
                };
                let l = b.left + BUTTON;
                text(rt, &name, label, big(rect(l, y - 17.0, m.right - 6.0, y + 1.0)), &ink, Align::Left);
                text(rt, &small, state, big(rect(l, y, m.right - 12.0, y + 17.0)), &soft, Align::Left);
            }
            for (p, of, on) in [(Hiding, Sign::Dock, now.hiding), (Settings, Sign::Gear, false)] {
                if let Some(b) = at(p) {
                    button(p, (b.left + b.right) / 2.0, (b.top + b.bottom) / 2.0, if on { ONE / 2.0 - 4.0 } else { ONE / 2.0 - 2.0 }, of, on, true)?;
                }
            }
            // sliders: a thin line, the knob only shows while the mouse is there
            let sound = now.sound.unwrap_or_default();
            let level = if sound.1 { 0 } else { sound.0 };
            for (p, label, v, low, high) in [
                (Display, "Display", now.screen.unwrap_or(0), Sign::Sun(false), Sign::Sun(true)),
                (Sound, "Sound", level, Sign::Sound(if level == 0 { 0 } else { 1 }), Sign::Sound(3)),
                (Clear, "Glass", now.glass.unwrap_or(0), Sign::Drop(false), Sign::Drop(true)),
            ] {
                let Some(t) = at(p) else { continue };
                let y = t.bottom - 21.0;
                text(rt, &name, label, big(rect(t.left + 17.0, t.top + 9.0, t.right - 70.0, t.top + 28.0)), &ink, Align::Left);
                let muted = p == Sound && sound.1;
                if hot(p) || muted {
                    let note = match (p, v) {
                        _ if muted => "Muted".into(),
                        (Clear, 0) => "Clear".into(),
                        (Clear, 100) => "Tinted".into(),
                        _ => format!("{v}%"),
                    };
                    text(rt, &small, &note, big(rect(t.right - 80.0, t.top + 9.0, t.right - 17.0, t.top + 28.0)), &soft, Align::Right);
                }
                sign(rt, low, big(rect(t.left + 15.0, y - 10.0, t.left + 31.0, y + 10.0)), 15.0 * s, &ink)?;
                sign(rt, high, big(rect(t.right - 32.0, y - 10.0, t.right - 14.0, y + 10.0)), 16.0 * s, &ink)?;
                let (l, r) = (t.left + TRACK, t.right - TRACK);
                rt.FillRoundedRectangle(&round(rect(l, y - 2.4, r, y + 2.4), 2.4), &off);
                if v > 0 {
                    rt.FillRoundedRectangle(&round(rect(l, y - 2.4, l + ((r - l) * v as f32 / 100.0).max(4.8), y + 2.4), 2.4), if light { &accent } else { &white });
                }
                if hot(p) {
                    let x = l + KNOB / 2.0 + (r - l - KNOB) * v as f32 / 100.0;
                    let knob = |o: f32, d: f32| round(rect(x - KNOB / 2.0 - o, y - 7.0 - o + d, x + KNOB / 2.0 + o, y + 7.0 + o + d), 7.0 + o);
                    rt.FillRoundedRectangle(&knob(1.0, 1.0), &brush(rt, rgba(0.0, 0.0, 0.0, 0.12))?);
                    rt.FillRoundedRectangle(&knob(0.4, 0.4), &brush(rt, rgba(0.0, 0.0, 0.0, 0.18))?);
                    rt.FillRoundedRectangle(&knob(0.0, 0.0), &white);
                }
            }
            if let Some(m) = at(More) {
                if hot(More) {
                    rt.FillRoundedRectangle(&round(rect(m.left + 2.0, m.top + 2.0, m.right - 2.0, m.bottom - 2.0), LAST / 2.0 - 2.0), &warm);
                }
                text(rt, &small, "Windows Quick Settings...", big(m), &ink, Align::Center);
            }
            if let Some((p, f)) = self.focus.get().and_then(|p| at(p).map(|f| (p, f))) {
                let k = if p.slides() { a.corner() / s } else { (f.bottom - f.top) / 2.0 - 3.0 };
                rt.DrawRoundedRectangle(&round(rect(f.left + 3.0, f.top + 3.0, f.right - 3.0, f.bottom - 3.0), k), &accent, 2.0 * s, None);
            }
            Ok(())
        })?;
        let (x, y) = self.pos.get();
        surf.present(x, y, 255)
    }

    fn render_list(&self) -> Result<()> {
        let a = app();
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        let light = !self.shown.borrow().dark;
        let (w, h) = ((W * a.scale).round(), (self.layout().1 * a.scale).round());
        let k = (a.corner() * 1.2).min(32.0 * a.scale);
        self.glass.panes(&[(rect(0.0, 0.0, w, h), k)], false)?;
        let spot = |p: Option<Part>| if let Some(Wlan(s)) = p { Some(s) } else { None };
        surf.draw(|rt| {
            unsafe { rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, w, h), radiusX: k, radiusY: k }, &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?) };
            panel_edge(rt, w, h, k, light)?;
            self.with_list(|l| l.draw(rt, &a.gfx, W, a.scale, light, spot(self.pressed.get().or(self.hover.get())), spot(self.focus.get())))
        })?;
        let (x, y) = self.pos.get();
        surf.present(x, y, 255)
    }

    /// Moves the list by so many lines.
    fn scroll(&self, by: i32) {
        let to = (self.first.get() as i32 + by).clamp(0, self.with_list(|l| l.end()) as i32) as usize;
        if self.first.replace(to) != to {
            let _ = self.fit();
        }
    }

    fn hit(&self, l: LPARAM) -> (Option<Part>, f32) {
        self.part_at(lo(l), hi(l))
    }

    /// The name of the network that is meant. The list can change while the mouse button is down.
    fn aimed(&self, p: Option<Part>) -> String {
        if let Some(Wlan(Spot::Net(i))) = p { self.near(i).map_or(String::new(), |n| n.name) } else { String::new() }
    }

    fn part_at(&self, x: i32, y: i32) -> (Option<Part>, f32) {
        let s = app().scale;
        let (x, y) = (x as f32 / s, y as f32 / s);
        let p = self.layout().0.into_iter().find(|(p, r)| x >= r.left && x < r.right && y >= if p.slides() { r.bottom - 36.0 } else { r.top } && y < r.bottom);
        (p.map(|p| p.0), x)
    }

    fn drag(&self, p: Part, x: f32) {
        if let Some(t) = self.layout().0.iter().find(|i| i.0 == p) {
            self.set(p, value(x, &t.1));
        }
    }

    fn key(&self, k: VIRTUAL_KEY) -> bool {
        let parts = self.layout().0;
        let i = parts.iter().position(|p| Some(p.0) == self.focus.get());
        let back = k == VK_UP || k == VK_LEFT || k == VK_TAB && unsafe { GetKeyState(VK_SHIFT.0 as i32) } < 0;
        match (k, self.focus.get()) {
            (VK_ESCAPE, _) if self.list.get() => self.turn(false),
            (VK_ESCAPE, _) => self.close(),
            (VK_NEXT | VK_PRIOR, _) if self.list.get() => self.scroll(if k == VK_NEXT { 6 } else { -6 }),
            (VK_LEFT | VK_RIGHT, Some(p)) if p.slides() => self.step(p, if back { -5 } else { 5 }),
            (VK_SPACE | VK_RETURN, Some(p)) => self.run(p),
            (VK_TAB | VK_UP | VK_DOWN | VK_LEFT | VK_RIGHT, _) => {
                let n = parts.len();
                let i = match i {
                    Some(i) => (i + if back { n - 1 } else { 1 }) % n,
                    None if back => n - 1,
                    None => 0,
                };
                self.focus.set(Some(parts[i].0));
                let _ = self.render();
            }
            _ => return false,
        }
        true
    }

    /// Positions on the screen and the current state, for the tests.
    pub fn describe(&self) -> String {
        let s = app().scale;
        let (x, y) = self.pos.get();
        let now = self.shown.borrow();
        let mut t = format!(
            "open={} list={} waiting={} dark={} hiding={} screen={:?} sound={:?} glass={:?} radios={:?} focus={:?}\n",
            self.open.get(), self.list.get(), self.waiting.get(), now.dark, now.hiding, now.screen, now.sound, now.glass, now.radios, self.focus.get()
        );
        for (p, r) in self.layout().0 {
            t += &format!("{p:?} {} {} {} {}\n", x + (r.left * s) as i32, y + (r.top * s) as i32, x + (r.right * s) as i32, y + (r.bottom * s) as i32);
        }
        t
    }
}

impl Win for Control {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_ACTIVATE if w.0 & 0xffff == 0 => self.close(),
            WM_MOUSEMOVE => {
                let (p, x) = self.hit(l);
                if let Some(s) = self.pressed.get().filter(|p| p.slides()) {
                    self.drag(s, x);
                } else if self.hover.replace(p) != p || self.focus.take().is_some() {
                    let _ = self.render();
                    unsafe {
                        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
                    }
                }
            }
            WM_MOUSELEAVE => {
                if self.hover.take().is_some() {
                    let _ = self.render();
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let (p, x) = self.hit(l);
                self.pressed.set(p);
                *self.aim.borrow_mut() = self.aimed(p);
                if let Some(p) = p.filter(|p| p.slides()) {
                    unsafe { SetCapture(h) };
                    self.drag(p, x);
                }
            }
            WM_LBUTTONUP => {
                let was = self.pressed.take();
                if was.is_some_and(Part::slides) {
                    unsafe {
                        let _ = ReleaseCapture();
                    }
                    self.keep();
                    let _ = self.render();
                } else if let Some(p) = was.filter(|p| self.hit(l).0 == Some(*p) && self.aimed(was) == *self.aim.borrow()) {
                    self.run(p);
                }
            }
            WM_CAPTURECHANGED => {
                self.pressed.set(None);
                self.keep();
            }
            WM_MOUSEWHEEL => {
                if self.list.get() {
                    self.scroll(if (w.0 >> 16) as i16 > 0 { -2 } else { 2 });
                    return Some(LRESULT(0));
                }
                let (x, y) = self.pos.get(); // the wheel reports a place on the screen
                if let Some(p) = self.part_at(lo(l) - x, hi(l) - y).0.filter(|p| p.slides()) {
                    self.step(p, if (w.0 >> 16) as i16 > 0 { 4 } else { -4 });
                }
            }
            WM_KEYDOWN => return self.key(VIRTUAL_KEY(w.0 as u16)).then_some(LRESULT(0)),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_do_not_overlap() {
        for n in 0..8 {
            let (screen, sound, glass) = (n & 1 != 0, n & 2 != 0, n & 4 != 0);
            let (v, h) = layout(screen, sound, glass);
            assert_eq!(v.len(), 8 + screen as usize + sound as usize + glass as usize);
            for (i, (p, a)) in v.iter().enumerate() {
                assert!(a.left >= 0.0 && a.right <= W && a.top >= 0.0 && a.bottom <= h, "{p:?} is outside");
                for (q, b) in &v[i + 1..] {
                    assert!(a.right <= b.left || b.right <= a.left || a.bottom <= b.top || b.bottom <= a.top, "{p:?} overlaps {q:?}");
                }
            }
        }
    }

    #[test]
    fn sliders_reach_both_ends() {
        let t = rect(0.0, 0.0, W, ONE);
        assert_eq!((value(0.0, &t), value(W / 2.0, &t), value(W, &t)), (0, 50, 100));
        let all: std::collections::HashSet<u32> = (0..2 * W as i32).map(|x| value(x as f32 / 2.0, &t)).collect();
        assert_eq!(all.len(), 101, "every percent can be chosen");
    }
}
