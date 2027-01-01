//! Edit Widgets: pictures of all widgets in both sizes on a piece of glass above the dock. A click puts one on the desktop,
//! its cross takes it away again. While this is open, the widgets on the desktop have a cross too.
use super::{
    faces::{self, Facts, cross},
    grid::{GAP, KINDS, Kind, SIZES, SMALL, Size},
};
use crate::{
    app::{App, app},
    gfx::*,
    glass::Glass,
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::D2D_RECT_F, *},
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Matrix3x2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Zone {
    Done,
    Drop(Kind, Size),
    Add(Kind, Size),
}

const PAD: f32 = 24.0;
const HEAD: f32 = 66.0;
const TITLE: f32 = 24.0; // above the two pictures of a widget
const UNDER: f32 = 20.0; // the size below each
const APART: f32 = 28.0;
const BESIDE: f32 = 12.0;
const CROSS: f32 = 20.0;

/// Where everything is. `k` is how much smaller the pictures are than the widgets.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Shelf {
    pub w: f32,
    pub h: f32,
    pub k: f32,
    pub titles: Vec<(Kind, D2D_RECT_F)>,
    pub tiles: Vec<(Kind, Size, D2D_RECT_F)>,
}

impl Shelf {
    /// As large as the free part of the screen allows, with the widgets in as few rows as possible.
    pub fn new(room: (f32, f32)) -> Self {
        let size = |k: f32, cols: usize| {
            let (n, rows) = (cols as f32, KINDS.len().div_ceil(cols) as f32);
            let one = (SMALL + Size::Medium.width()) * k + BESIDE;
            (2.0 * PAD + n * one + (n - 1.0) * APART, HEAD + rows * (TITLE + SMALL * k + UNDER) + (rows - 1.0) * 12.0 + PAD - 8.0, one)
        };
        let all = [0.62, 0.55, 0.48, 0.41, 0.34, 0.27, 0.2].into_iter().flat_map(|k| [3, 2, 1].map(|c| (k, c)));
        let fits = |(k, c): &(f32, usize)| size(*k, *c).0 <= room.0 && size(*k, *c).1 <= room.1;
        let (k, cols) = all.clone().find(fits).unwrap_or((0.2, 3));
        let (w, h, one) = size(k, cols);
        let mut s = Self { w, h, k, ..Default::default() };
        for (i, kind) in KINDS.into_iter().enumerate() {
            let (x, y) = (PAD + (one + APART) * (i % cols) as f32, HEAD + (TITLE + SMALL * k + UNDER + 12.0) * (i / cols) as f32);
            s.titles.push((kind, rect(x, y, x + one, y + TITLE)));
            let mut l = x;
            for size in SIZES {
                s.tiles.push((kind, size, rect(l, y + TITLE, l + size.width() * k, y + TITLE + SMALL * k)));
                l += size.width() * k + BESIDE;
            }
        }
        s
    }

    fn done(&self) -> D2D_RECT_F {
        rect(self.w - PAD - 74.0, 20.0, self.w - PAD, 50.0)
    }

    /// The first one that fits counts. `there` says whether such a widget is on the desktop.
    pub fn zones(&self, there: impl Fn(Kind, Size) -> bool) -> Vec<(Zone, D2D_RECT_F)> {
        let mut v = vec![(Zone::Done, self.done())];
        v.extend(self.tiles.iter().filter(|(k, s, _)| there(*k, *s)).map(|(k, s, r)| (Zone::Drop(*k, *s), corner(r))));
        v.extend(self.tiles.iter().map(|(k, s, r)| (Zone::Add(*k, *s), *r)));
        v
    }
}

/// The place of the cross, over the corner of a picture.
fn corner(r: &D2D_RECT_F) -> D2D_RECT_F {
    let (l, t) = (r.left - 10.0, r.top - 6.0);
    rect(l, t, l + CROSS, t + CROSS)
}

/// Draws the whole gallery without its glass.
#[allow(clippy::too_many_arguments)]
pub fn paint(g: &Gfx, rt: &ID2D1RenderTarget, s: f32, light: bool, radius: f32, v: &Shelf, hover: Option<Zone>, full: bool, facts: impl Fn(Kind) -> Facts, there: impl Fn(Kind, Size) -> bool) -> Result<()> {
    let big = |r: &D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
    let round = |r: &D2D_RECT_F, k: f32| D2D1_ROUNDED_RECT { rect: big(r), radiusX: k * s, radiusY: k * s };
    let tone = |a: f32| brush(rt, App::ink_on(light, a));
    let (ink, soft) = (tone(1.0)?, tone(0.6)?);
    let hue = crate::hue::now(light);
    let accent = brush(rt, hue.accent)?;
    let font = |n: f32, w: i32| g.font_cut(n * s, w);
    let mut base = Matrix3x2::identity();
    unsafe {
        rt.GetTransform(&mut base);
        // Windows only sends the mouse to pixels that are not fully clear.
        let all = rect(0.0, 0.0, v.w, v.h);
        rt.FillRoundedRectangle(&round(&all, radius), &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?);
        panel_edge(rt, v.w * s, v.h * s, radius * s, light)?;
        text(rt, &font(17.0, 700)?, "Edit Widgets", big(&rect(PAD, 15.0, v.w - 120.0, 37.0)), &ink, Align::Left);
        let hint = if full { "There is no room for another widget of this size. Take one away first." } else { "Click a widget to put it on the desktop. There you can drag it to another place." };
        text(rt, &font(12.5, 400)?, hint, big(&rect(PAD, 36.0, v.w - 120.0, 54.0)), if full { &ink } else { &soft }, Align::Left);
        let r = v.done();
        rt.FillRoundedRectangle(&round(&r, 15.0), &accent);
        if hover == Some(Zone::Done) {
            rt.FillRoundedRectangle(&round(&r, 15.0), &brush(rt, rgba(1.0, 1.0, 1.0, 0.14))?);
        }
        text(rt, &font(13.0, 500)?, "Done", big(&r), &brush(rt, hue.accent_ink)?, Align::Center);
        for (kind, r) in &v.titles {
            text(rt, &font(13.0, 600)?, kind.name(), big(&rect(r.left + 1.0, r.top - 1.0, r.right, r.bottom - 3.0)), &ink, Align::Left);
        }
        let curve = 24.0 * v.k;
        for (kind, size, r) in &v.tiles {
            let hot = matches!(hover, Some(Zone::Add(k, z) | Zone::Drop(k, z)) if (k, z) == (*kind, *size));
            let r = {
                let b = big(r);
                rect(b.left.round(), b.top.round(), b.right.round(), b.bottom.round())
            };
            let plate = D2D1_ROUNDED_RECT { rect: r, radiusX: curve * s, radiusY: curve * s };
            rt.FillRoundedRectangle(&plate, &brush(rt, if light { rgba(1.0, 1.0, 1.0, if hot { 0.85 } else { 0.5 }) } else { rgba(1.0, 1.0, 1.0, if hot { 0.20 } else { 0.10 }) })?);
            rt.SetTransform(&(Matrix3x2::translation(r.left, r.top) * base));
            let drawn = faces::paint(g, rt, s * v.k, light, *size, 24.0, &facts(*kind), None, *kind);
            rt.SetTransform(&base);
            drawn?;
            rt.DrawRoundedRectangle(&plate, &if hot { accent.clone() } else { tone(0.10)? }, if hot { 1.6 * s } else { 1.0 }, None);
            text(rt, &font(11.0, 400)?, size.name(), rect(r.left, r.bottom + 2.0 * s, r.right, r.bottom + UNDER * s), &soft, Align::Center);
        }
        for (kind, size, r) in v.tiles.iter().filter(|(k, z, _)| there(*k, *z)) {
            cross(rt, big(&corner(r)), light, hover == Some(Zone::Drop(*kind, *size)))?;
        }
    }
    Ok(())
}

pub struct Gallery {
    pub hwnd: HWND,
    glass: Glass,
    surf: RefCell<Option<Surface>>,
    shelf: RefCell<Shelf>,
    pos: Cell<(i32, i32)>,
    hover: Cell<Option<Zone>>,
    pressed: Cell<Option<Zone>>,
    full: Cell<bool>, // the last one had no room
    pub open: Cell<bool>,
}

impl Gallery {
    pub fn new() -> Result<Rc<Self>> {
        let g = Rc::new(Self {
            hwnd: create(w!("lumra widgets"), true)?,
            glass: Glass::new(&app().compose)?,
            surf: Default::default(),
            shelf: Default::default(),
            pos: Default::default(),
            hover: Default::default(),
            pressed: Default::default(),
            full: Default::default(),
            open: Default::default(),
        });
        attach(g.hwnd, g.clone());
        Ok(g)
    }

    /// Opens in the middle above the dock.
    pub fn show(&self, area: RECT) -> Result<()> {
        let a = app();
        let s = a.scale;
        let shelf = Shelf::new(((area.right - area.left) as f32 / s - 2.0 * GAP, (area.bottom - area.top) as f32 / s - 2.0 * GAP));
        let (w, h) = ((shelf.w * s).ceil() as i32, (shelf.h * s).ceil() as i32);
        *self.shelf.borrow_mut() = shelf;
        (self.hover.set(None), self.pressed.set(None), self.full.set(false));
        self.pos.set(((area.left + area.right - w) / 2, area.bottom - h - (GAP * s) as i32));
        *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, w, h)?);
        a.tint(&self.glass)?;
        self.glass.place(self.pos.get().0, self.pos.get().1, w, h, self.radius() * s)?;
        self.render()?;
        self.open.set(true);
        self.glass.show(true);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            stack(&[self.hwnd, self.glass.hwnd]);
            let _ = SetForegroundWindow(self.hwnd);
        }
        Ok(())
    }

    pub fn close(&self) {
        if self.open.replace(false) {
            self.glass.show(false);
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            *self.surf.borrow_mut() = None; // free the pixels while it is closed
            super::edited();
        }
    }

    fn radius(&self) -> f32 {
        app().corner() / app().scale * 1.3
    }

    pub fn render(&self) -> Result<()> {
        let a = app();
        let (surf, shelf) = (self.surf.borrow(), self.shelf.borrow());
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        surf.draw(|rt| paint(&a.gfx, rt, a.scale, a.light(), self.radius(), &shelf, self.hover.get(), self.full.get(), super::sample, super::there))?;
        surf.present(self.pos.get().0, self.pos.get().1, 255)
    }

    pub fn zones(&self) -> Vec<(Zone, D2D_RECT_F)> {
        self.shelf.borrow().zones(super::there)
    }

    fn at(&self, l: LPARAM) -> Option<Zone> {
        let s = app().scale;
        let (x, y) = (lo(l) as f32 / s, hi(l) as f32 / s);
        self.zones().into_iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|z| z.0)
    }

    fn run(&self, z: Zone) {
        match z {
            Zone::Done => return self.close(),
            Zone::Add(k, s) => self.full.set(!super::add(k, s)),
            Zone::Drop(k, s) => {
                self.full.set(false);
                super::take_away(k, s);
            }
        }
        let _ = self.render();
    }

    /// Where everything is on the screen, for the test.
    pub fn describe(&self) -> String {
        let (s, p) = (app().scale, self.pos.get());
        let one = |(z, r): (Zone, D2D_RECT_F)| {
            let name = format!("{z:?}").replace(", ", " ").replace(['(', ')'], " ");
            format!("{} | {} {} {} {}\n", name.trim(), p.0 + (r.left * s) as i32, p.1 + (r.top * s) as i32, p.0 + (r.right * s) as i32, p.1 + (r.bottom * s) as i32)
        };
        if self.open.get() { self.zones().into_iter().map(one).collect() } else { String::new() }
    }
}

impl Win for Gallery {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            // Its own menu does not count as another window.
            WM_ACTIVATE if w.0 & 0xffff == 0 && HWND(l.0 as *mut _) != app().menu().hwnd => self.close(),
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                let z = if m == WM_MOUSEMOVE { self.at(l) } else { None };
                if self.hover.replace(z) != z {
                    let _ = self.render();
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = unsafe { TrackMouseEvent(&mut t) };
                }
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => self.pressed.set(self.at(l)),
            WM_LBUTTONUP => {
                if let Some(z) = self.pressed.take().filter(|z| self.at(l) == Some(*z)) {
                    self.run(z);
                }
            }
            WM_KEYDOWN if matches!(VIRTUAL_KEY(w.0 as u16), VK_ESCAPE | VK_RETURN) && l.0 & 0x4000_0000 == 0 => self.close(),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_gallery_fits_on_every_screen() {
        for (w, h) in [(1536.0, 862.0), (1280.0, 620.0), (1093.0, 514.0), (960.0, 440.0), (1080.0, 1820.0), (640.0, 700.0)] {
            let v = Shelf::new((w, h));
            assert!(v.w <= w && v.h <= h, "{w}x{h}: {} {}", v.w, v.h);
            assert_eq!((v.titles.len(), v.tiles.len()), (6, 12));
            let z = v.zones(|_, _| true);
            for (i, (a, r)) in z.iter().enumerate() {
                assert!(r.left >= 0.0 && r.top >= 0.0 && r.right <= v.w && r.bottom + UNDER <= v.h, "{a:?}");
                for (b, q) in &z[i + 1..] {
                    let apart = r.right <= q.left || q.right <= r.left || r.bottom <= q.top || q.bottom <= r.top;
                    assert!(apart || matches!((a, b), (Zone::Drop(k, s), Zone::Add(l, t)) if (k, s) == (l, t)), "{a:?} {b:?}");
                }
            }
            assert_eq!(v.zones(|k, s| k == Kind::Clock && s == Size::Small).len(), 14, "a cross only for what is there");
        }
        assert_eq!(Shelf::new((1536.0, 862.0)).k, 0.62);
    }
}
