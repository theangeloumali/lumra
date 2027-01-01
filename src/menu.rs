//! Pop-up glass menus.
use crate::{app::{App, app}, gfx::*, glass::Glass, win::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::D2D1_COLOR_F, *},
        System::Threading::GetCurrentThreadId,
        UI::{
            Input::{KeyboardAndMouse::*, *},
            WindowsAndMessaging::*,
        },
    },
    core::*,
};
use windows_numerics::Vector2;

pub type Action = Rc<dyn Fn()>;

#[derive(Clone, Default)]
pub struct Item {
    pub label: String,
    pub detail: String,
    pub on: bool,
    pub dot: Option<D2D1_COLOR_F>,
    pub action: Option<Action>, // an item without an action is shown as plain information
}

impl Item {
    pub fn new(label: &str, f: impl Fn() + 'static) -> Self {
        Self { label: label.into(), action: Some(Rc::new(f)), ..Default::default() }
    }
    pub fn info(label: &str, detail: &str) -> Self {
        Self { label: label.into(), detail: detail.into(), ..Default::default() }
    }
    pub fn line() -> Self {
        Self::default()
    }
    pub fn detail(mut self, d: &str) -> Self {
        self.detail = d.into();
        self
    }
    pub fn check(mut self, on: bool) -> Self {
        self.on = on;
        self
    }
    pub fn dot(mut self, c: D2D1_COLOR_F) -> Self {
        self.dot = Some(c);
        self
    }
    fn is_line(&self) -> bool {
        self.label.is_empty()
    }
}

/// Where the menu grows from.
#[derive(Clone, Copy)]
pub enum At {
    Below(i32, i32),
    Above(i32, i32),   // centred on x, bottom edge at y
    RightOf(i32, i32), // left edge at x, centred on y
    LeftOf(i32, i32),  // right edge at x, centred on y
}

impl At {
    /// The corner of a menu of this size. It stays on the screen, with `m` pixels between them, and one beside something
    /// also below the menu bar, which ends at `bar`.
    pub fn corner(self, (w, h): (i32, i32), (sw, sh): (i32, i32), m: i32, bar: i32) -> (i32, i32) {
        let (x, y) = match self {
            At::Below(x, y) => (x, y),
            At::Above(x, y) => (x - w / 2, y - h),
            At::RightOf(x, y) => (x, (y - h / 2).max(bar + m)),
            At::LeftOf(x, y) => (x - w, (y - h / 2).max(bar + m)),
        };
        (x.min(sw - w - m).max(m), y.min(sh - h - m).max(0))
    }
}

pub struct Menu {
    pub hwnd: HWND,
    glass: Glass,
    surf: RefCell<Option<Surface>>,
    items: RefCell<Vec<Item>>,
    hover: Cell<Option<usize>>,
    pos: Cell<(i32, i32)>,
    pub open: Cell<bool>,
}

const ROW: f32 = 25.0;
const LINE: f32 = 11.0;
const PAD: f32 = 6.0;

/// Is the mouse on its way into this list? `from` is where it was a moment ago.
fn heads_for(list: RECT, from: (i32, i32), to: (i32, i32)) -> bool {
    let (dx, dy) = (to.0 - from.0, to.1 - from.1);
    if dy <= 0 || to.1 >= list.top {
        return false;
    }
    let x = to.0 as f32 + dx as f32 * (list.top - to.1) as f32 / dy as f32; // where it would arrive
    x >= list.left as f32 && x < list.right as f32
}

/// Left edge of the text. Check marks need room only when there are any.
fn indent(items: &[Item]) -> f32 {
    if items.iter().any(|i| i.on) { 25.0 } else { 16.0 }
}

#[allow(clippy::too_many_arguments)]
fn paint(g: &Gfx, rt: &ID2D1RenderTarget, (w, h): (f32, f32), s: f32, corner: f32, light: bool, items: &[Item], hover: Option<usize>) -> Result<()> {
    // Windows sends the mouse through fully clear pixels, so between the letters it would meet the program behind the list.
    unsafe { rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, w, h), radiusX: corner, radiusY: corner }, &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?) };
    panel_edge(rt, w, h, corner, light)?;
    let ink = brush(rt, App::ink_on(light, 1.0))?;
    let soft = brush(rt, App::ink_on(light, 0.5))?;
    let hue = crate::hue::now(light);
    let (select, select_ink) = (brush(rt, hue.select)?, brush(rt, hue.select_ink)?);
    let f = g.font(13.0 * s, 400)?;
    let tick = g.icon_font(10.0 * s)?;
    let mut y = PAD * s;
    let indent = indent(items);
    for (n, i) in items.iter().enumerate() {
        if i.is_line() {
            let line = brush(rt, App::ink_on(light, 0.14))?;
            let ly = (y + LINE * s / 2.0).round();
            unsafe { rt.FillRectangle(&rect(14.0 * s, ly, w - 14.0 * s, ly + 1.0), &line) };
            y += LINE * s;
            continue;
        }
        let hot = hover == Some(n) && i.action.is_some();
        if hot {
            unsafe { rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(5.0 * s, y, w - 5.0 * s, y + ROW * s), radiusX: 7.0 * s, radiusY: 7.0 * s }, &select) };
        }
        let main = if hot { &select_ink } else if i.action.is_some() { &ink } else { &soft };
        let row = |l: f32, r: f32| rect(l, y, r, y + ROW * s);
        if i.on {
            text(rt, &tick, "\u{E73E}", row(9.0 * s, 24.0 * s), main, Align::Left);
        }
        text(rt, &f, &i.label, row(indent * s, w - 14.0 * s), main, Align::Left);
        if let Some(c) = i.dot {
            let at = Vector2 { X: w - 20.0 * s, Y: y + ROW * s / 2.0 };
            unsafe { rt.FillEllipse(&D2D1_ELLIPSE { point: at, radiusX: 5.5 * s, radiusY: 5.5 * s }, &brush(rt, c)?) };
        }
        text(rt, &f, &i.detail, row(indent * s, w - 14.0 * s), if hot { &select_ink } else { &soft }, Align::Right);
        y += ROW * s;
    }
    Ok(())
}

fn listen(menu: HWND, on: bool) {
    let mouse = RAWINPUTDEVICE {
        usUsagePage: 1,
        usUsage: 2,
        dwFlags: if on { RIDEV_INPUTSINK } else { RIDEV_REMOVE },
        hwndTarget: if on { menu } else { HWND::default() },
    };
    let _ = unsafe { RegisterRawInputDevices(&[mouse], size_of::<RAWINPUTDEVICE>() as u32) };
}

fn is_press(buttons: u32) -> bool {
    buttons & (RI_MOUSE_LEFT_BUTTON_DOWN | RI_MOUSE_RIGHT_BUTTON_DOWN | RI_MOUSE_MIDDLE_BUTTON_DOWN) != 0
}

fn pressed_elsewhere(l: LPARAM) -> bool {
    unsafe {
        let mut r = RAWINPUT::default();
        let mut n = size_of::<RAWINPUT>() as u32;
        let got = GetRawInputData(HRAWINPUT(l.0 as _), RID_INPUT, Some((&raw mut r).cast()), &mut n, size_of::<RAWINPUTHEADER>() as u32);
        if got == u32::MAX || r.header.dwType != RIM_TYPEMOUSE.0 || !is_press(r.data.mouse.Anonymous.Anonymous.usButtonFlags as u32) {
            return false;
        }
        let mut at = POINT::default();
        GetCursorPos(&mut at).is_ok() && GetWindowThreadProcessId(WindowFromPoint(at), None) != GetCurrentThreadId()
    }
}

impl Menu {
    pub fn new(c: &crate::glass::Compose) -> Result<Rc<Self>> {
        let m = Rc::new(Self {
            hwnd: create(w!("lumra menu"), true)?,
            glass: Glass::new(c).and_then(|g| g.liquid(crate::glass::Kind::Text))?,
            surf: RefCell::new(None),
            items: Default::default(),
            hover: Cell::new(None),
            pos: Cell::new((0, 0)),
            open: Cell::new(false),
        });
        attach(m.hwnd, m.clone());
        Ok(m)
    }

    pub fn show(&self, at: At, items: Vec<Item>) -> Result<()> {
        let a = app();
        let s = a.scale;
        let f = a.gfx.font(13.0 * s, 400)?;
        let indent = indent(&items);
        let mut w: f32 = 170.0 * s;
        let mut h = 2.0 * PAD * s;
        for i in &items {
            let tw = text_width(&a.gfx, &f, &i.label)? + if i.detail.is_empty() { 0.0 } else { text_width(&a.gfx, &f, &i.detail)? + 28.0 * s };
            w = w.max(tw + (indent + 24.0) * s);
            h += if i.is_line() { LINE } else { ROW } * s;
        }
        let (w, h) = (w.ceil() as i32, h.ceil() as i32);
        let m = (6.0 * s) as i32;
        let (x, y) = at.corner((w, h), (a.sw, a.sh), m, a.bar.get().map_or(0, |b| b.bottom()));
        *self.items.borrow_mut() = items;
        self.hover.set(None);
        self.pos.set((x, y));
        *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, w, h)?);
        a.tint(&self.glass)?;
        self.glass.place(x, y, w, h, a.corner() * 0.6)?;
        self.render()?;
        self.open.set(true);
        listen(self.hwnd, true);
        self.glass.show(true);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            stack(&[self.hwnd, self.glass.hwnd]);
            let _ = SetForegroundWindow(self.hwnd);
        }
        Ok(())
    }

    /// Where the open list is, and which line the mouse is on, for the tests.
    pub fn place(&self) -> String {
        let (x, y) = self.pos.get();
        let of = |s: &Surface| format!("List {x} {y} {} {}\nhover={:?}\n", x + s.w, y + s.h, self.hover.get());
        self.surf.borrow().as_ref().filter(|_| self.open.get()).map_or(String::new(), of)
    }

    /// Is the mouse on its way into the open list? Then the titles that it crosses do not matter.
    pub fn wanted(&self, from: (i32, i32), to: (i32, i32)) -> bool {
        let (x, y) = self.pos.get();
        self.open.get() && self.surf.borrow().as_ref().is_some_and(|s| heads_for(RECT { left: x, top: y, right: x + s.w, bottom: y + s.h }, from, to))
    }

    pub fn close(&self) {
        if self.open.replace(false) {
            listen(self.hwnd, false);
            self.glass.show(false);
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            *self.surf.borrow_mut() = None; // free the pixels while the menu is closed
            unsafe {
                let _ = PostMessageW(Some(app().main), crate::REFRESH, WPARAM(0), LPARAM(0)); // the bar unmarks its title
            }
        }
    }

    fn render(&self) -> Result<()> {
        let a = app();
        let s = a.scale;
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        surf.draw(|rt| paint(&a.gfx, rt, (surf.w as f32, surf.h as f32), s, a.corner() * 0.6, a.light(), &self.items.borrow(), self.hover.get()))?;
        let (x, y) = self.pos.get();
        surf.present(x, y, 255)
    }

    fn at(&self, my: i32) -> Option<usize> {
        let s = app().scale;
        let mut y = PAD * s;
        for (n, i) in self.items.borrow().iter().enumerate() {
            let h = if i.is_line() { LINE } else { ROW } * s;
            if (my as f32) >= y && (my as f32) < y + h {
                return i.action.is_some().then_some(n);
            }
            y += h;
        }
        None
    }

    fn step(&self, d: i32) {
        let items = self.items.borrow();
        let n = items.len() as i32;
        let mut i = self.hover.get().map_or(if d > 0 { -1 } else { n }, |h| h as i32);
        for _ in 0..n {
            i = (i + d).rem_euclid(n);
            if items[i as usize].action.is_some() {
                self.hover.set(Some(i as usize));
                break;
            }
        }
        drop(items);
        let _ = self.render();
    }

    fn run(&self, n: Option<usize>) {
        let act = n.and_then(|n| self.items.borrow().get(n).and_then(|i| i.action.clone()));
        if let Some(f) = act {
            self.close();
            f();
        }
    }
}

impl Win for Menu {
    fn msg(&self, _: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_ACTIVATE if w.0 & 0xffff == 0 => self.close(),
            WM_INPUT => {
                if pressed_elsewhere(l) {
                    self.close();
                }
                return None;
            }
            WM_MOUSEMOVE => {
                let n = self.at(hi(l));
                if self.hover.replace(n) != n {
                    let _ = self.render();
                }
            }
            WM_LBUTTONUP | WM_RBUTTONUP => self.run(self.at(hi(l))),
            WM_KEYDOWN => match VIRTUAL_KEY(w.0 as u16) {
                VK_ESCAPE => self.close(),
                VK_DOWN => self.step(1),
                VK_UP => self.step(-1),
                VK_RETURN => self.run(self.hover.get()),
                _ => return None,
            },
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_slanted_way_into_the_list_is_seen() {
        // The list under the sound symbol, which is 40 wide and has other symbols on both sides.
        let list = RECT { left: 1580, top: 42, right: 1792, bottom: 260 };
        assert!(heads_for(list, (1600, 20), (1625, 30)), "to the middle of the list, across the next symbol");
        assert!(heads_for(list, (1600, 15), (1600, 25)), "straight down");
        assert!(!heads_for(list, (1600, 20), (1630, 21)), "along the bar to the next symbol");
        assert!(!heads_for(list, (1600, 20), (1570, 21)));
        assert!(!heads_for(list, (1600, 20), (1640, 20)), "exactly along the bar");
        assert!(!heads_for(list, (1625, 30), (1640, 22)), "back up");
        assert!(!heads_for(list, (1600, 30), (1560, 38)), "past the left side of the list");
    }

    #[test]
    fn the_mouse_meets_every_part_of_a_list() {
        let (g, s, corner) = (Gfx::new().unwrap(), 1.25, 15.0);
        g.use_font("Inter");
        let items = [Item::new("Loudspeaker", || {}).check(true), Item::line(), Item::info("Volume", "40%"), Item::new("Sound Settings...", || {})];
        let (w, h) = (240, ((2.0 * PAD + 3.0 * ROW + LINE) * s) as i32);
        for light in [true, false] {
            for hover in [None, Some(3)] {
                let p = g.sprite(w, h, |rt| paint(&g, rt, (w as f32, h as f32), s, corner, light, &items, hover)).unwrap();
                let (pw, ph, cover) = p.cover();
                let k = corner as i32 + 1; // outside the round corners there is nothing
                let holes = (1..ph - 1).flat_map(|y| (1..pw - 1).map(move |x| (x, y))).filter(|(x, y)| (*x > k && *x < pw - k) || (*y > k && *y < ph - k)).filter(|(x, y)| cover[(y * pw + x) as usize] == 0).count();
                assert_eq!(holes, 0, "Windows sends the mouse through pixels that are fully clear, to the program behind");
            }
        }
    }

    #[test]
    fn menus_grow_from_their_place_and_stay_on_the_screen() {
        let at = |a: At, h: i32| a.corner((240, h), (1920, 1200), 7, 35);
        assert_eq!((at(At::Below(100, 39), 300), at(At::Below(1800, 39), 300)), ((100, 39), (1673, 39)));
        assert_eq!((at(At::Above(960, 1090), 300), at(At::Above(20, 1090), 300)), ((840, 790), (7, 790)));
        assert_eq!((at(At::RightOf(100, 600), 300), at(At::LeftOf(1820, 600), 300)), ((100, 450), (1580, 450)));
        for y in [40, 1195] {
            for a in [At::RightOf(100, y), At::LeftOf(1820, y)] {
                let (_, top) = at(a, 300);
                assert!(top >= 42 && top + 300 <= 1193, "{y}: {top}");
            }
        }
        assert_eq!(at(At::RightOf(100, 600), 1190).1, 3, "one that is too long for that ends on the screen");
    }
}
