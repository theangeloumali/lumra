//! A question on a piece of glass, such as the one before restarting. The blue button and Enter say yes. Escape, the other
//! button and going to another window say no.
use crate::{
    app::app,
    gfx::*,
    glass::{Compose, Glass},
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

#[derive(Clone)]
pub struct Question {
    pub glyph: &'static str,
    pub title: String,
    pub text: String,
    pub yes: String,
    pub act: Rc<dyn Fn()>,
    /// It cannot be taken back: red, and Enter says no until the other button is chosen.
    pub careful: bool,
}

/// Asks on the screen of this program: the desktop, or one of our windows.
pub fn show(q: Question) -> Result<()> {
    let a = app();
    let w = match a.ask.get() {
        Some(w) => w,
        None => {
            let w = Ask::new(&a.compose)?;
            a.ask.get_or_init(|| w)
        }
    };
    w.show(q)
}

const NO: usize = 0;
const YES: usize = 1;

const W: f32 = 300.0;
const PAD: f32 = 20.0;
const ICON: f32 = 46.0;
const TITLE: f32 = 19.0; // between two lines
const TEXT: f32 = 16.5;
const BUTTON: f32 = 32.0;
const GAP: f32 = 8.0;

/// Top of the title, top of the text and height of the panel, before scaling.
fn heights(title: u32, text: u32) -> (f32, f32, f32) {
    let t = PAD + ICON + 14.0;
    let x = t + title as f32 * TITLE + 6.0;
    (t, x, x + text as f32 * TEXT + 18.0 + BUTTON + PAD)
}

/// The two buttons side by side at the bottom, as on a Mac: no on the left, yes on the right.
fn button(n: usize, h: f32) -> D2D_RECT_F {
    let w = (W - 2.0 * PAD - GAP) / 2.0;
    let l = PAD + n as f32 * (w + GAP);
    rect(l, h - PAD - BUTTON, l + w, h - PAD)
}

pub struct Ask {
    hwnd: HWND,
    glass: Glass,
    surf: RefCell<Option<Surface>>,
    what: RefCell<Option<Question>>,
    pos: Cell<(i32, i32)>,
    hover: Cell<Option<usize>>,
    pressed: Cell<Option<usize>>,
    focus: Cell<Option<usize>>, // chosen with the keyboard
    pub open: Cell<bool>,
}

impl Ask {
    pub fn new(c: &Compose) -> Result<Rc<Self>> {
        let m = Rc::new(Self {
            hwnd: create(w!("lumra question"), true)?,
            glass: Glass::new(c).and_then(|g| g.liquid(crate::glass::Kind::Text))?,
            surf: Default::default(),
            what: Default::default(),
            pos: Default::default(),
            hover: Default::default(),
            pressed: Default::default(),
            focus: Default::default(),
            open: Default::default(),
        });
        attach(m.hwnd, m.clone());
        Ok(m)
    }

    pub fn show(&self, q: Question) -> Result<()> {
        let a = app();
        let s = a.scale;
        let wide = (W - 2.0 * PAD) * s;
        let lines = |f, t: &str| line_count(&a.gfx, f, t, wide);
        let (_, _, h) = heights(lines(&a.gfx.font(14.5 * s, 600)?, &q.title), lines(&a.gfx.font(12.5 * s, 400)?, &q.text));
        let (w, h) = ((W * s).ceil() as i32, (h * s).ceil() as i32);
        let (x, y) = ((a.sw - w) / 2, ((a.sh - h) as f32 * 0.4) as i32);
        let first = q.careful.then_some(NO);
        *self.what.borrow_mut() = Some(q);
        (self.hover.set(None), self.pressed.set(None), self.focus.set(first));
        self.pos.set((x, y));
        *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, w, h)?);
        a.tint(&self.glass)?;
        self.glass.place(x, y, w, h, self.radius())?;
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
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            *self.surf.borrow_mut() = None; // free the pixels while it is closed
            *self.what.borrow_mut() = None;
        }
    }

    fn answer(&self, n: usize) {
        let act = self.what.borrow().as_ref().map(|q| q.act.clone());
        self.close();
        if let Some(f) = act.filter(|_| n == YES) {
            f();
        }
    }

    fn radius(&self) -> f32 {
        app().corner() * 1.3
    }

    fn height(&self) -> f32 {
        self.surf.borrow().as_ref().map_or(0.0, |s| s.h as f32) / app().scale
    }

    fn at(&self, l: LPARAM) -> Option<usize> {
        let (s, h) = (app().scale, self.height());
        let (x, y) = (lo(l) as f32 / s, hi(l) as f32 / s);
        [NO, YES].into_iter().find(|n| {
            let r = button(*n, h);
            x >= r.left && x < r.right && y >= r.top && y < r.bottom
        })
    }

    fn render(&self) -> Result<()> {
        let (a, h) = (app(), self.height());
        let s = a.scale;
        let (surf, what) = (self.surf.borrow(), self.what.borrow());
        let (Some(surf), Some(q)) = (surf.as_ref(), what.as_ref()) else { return Ok(()) };
        let big = |r: D2D_RECT_F| rect((r.left * s).round(), (r.top * s).round(), (r.right * s).round(), (r.bottom * s).round());
        let round = |r: D2D_RECT_F, k: f32| D2D1_ROUNDED_RECT { rect: r, radiusX: k * s, radiusY: k * s };
        surf.draw(|rt| unsafe {
            let (w, full) = (surf.w as f32, surf.h as f32);
            panel_edge(rt, w, full, self.radius(), a.light())?;
            // Windows only sends the mouse to pixels that are not fully clear.
            rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, w, full), radiusX: self.radius(), radiusY: self.radius() }, &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?);
            let hue = crate::hue::now(a.light());
            let (accent, on) = if q.careful { (rgba(0.90, 0.22, 0.20, 1.0), rgba(1.0, 1.0, 1.0, 1.0)) } else { (hue.accent, hue.accent_ink) };
            let (ink, soft, on) = (brush(rt, a.ink(1.0))?, brush(rt, a.ink(0.72))?, brush(rt, on)?);

            let tile = big(rect(PAD, PAD, PAD + ICON, PAD + ICON));
            rt.FillRoundedRectangle(&round(tile, 12.0), &brush(rt, accent)?);
            text(rt, &a.gfx.icon_font(23.0 * s)?, q.glyph, tile, &on, Align::Center);

            let (head, body) = (a.gfx.font(14.5 * s, 600)?, a.gfx.font(12.5 * s, 400)?);
            let (t, x, _) = heights(line_count(&a.gfx, &head, &q.title, (W - 2.0 * PAD) * s), 1);
            paragraph(rt, &head, &q.title, rect(PAD * s, t * s, (W - PAD) * s, x * s), TITLE * s, &ink);
            paragraph(rt, &body, &q.text, rect(PAD * s, x * s, (W - PAD) * s, (h - PAD - BUTTON) * s), TEXT * s, &soft);

            let f = a.gfx.font(13.0 * s, 500)?;
            for (n, label) in [(NO, "Cancel"), (YES, q.yes.as_str())] {
                let r = big(button(n, h));
                let k = BUTTON / 2.0;
                rt.FillRoundedRectangle(&round(r, k), &brush(rt, if n == YES { accent } else { a.ink(0.12) })?);
                // A hint darker while pressed, a hint brighter below the mouse.
                let veil = match (self.pressed.get(), self.hover.get()) {
                    (Some(p), Some(o)) if p == n && o == n => Some(rgba(0.0, 0.0, 0.0, 0.18)),
                    (None, Some(o)) if o == n => Some(if n == YES { rgba(1.0, 1.0, 1.0, 0.12) } else { a.ink(0.06) }),
                    _ => None,
                };
                if let Some(c) = veil {
                    rt.FillRoundedRectangle(&round(r, k), &brush(rt, c)?);
                }
                if self.focus.get() == Some(n) {
                    let o = 2.5 * s;
                    let ring = rect(r.left - o, r.top - o, r.right + o, r.bottom + o);
                    rt.DrawRoundedRectangle(&round(ring, k + 2.5), &brush(rt, crate::hue::faded(accent, 0.6))?, 2.0 * s, None);
                }
                text(rt, &f, label, r, if n == YES { &on } else { &ink }, Align::Center);
            }
            Ok(())
        })?;
        surf.present(self.pos.get().0, self.pos.get().1, 255)
    }

    /// For tools/test-ask.ps1: what is shown, and where the buttons are on the screen.
    pub fn describe(&self) -> String {
        let (s, h, p) = (app().scale, self.height(), self.pos.get());
        let at = |n| {
            let r = button(n, h);
            (p.0 + ((r.left + r.right) / 2.0 * s) as i32, p.1 + ((r.top + r.bottom) / 2.0 * s) as i32)
        };
        let q = self.what.borrow();
        let (title, yes) = q.as_ref().map_or(("", ""), |q| (&q.title, &q.yes));
        format!("open={}\ntitle={title}\nyes={yes}\nfocus={:?}\nno_at={:?}\nyes_at={:?}\n", self.open.get(), self.focus.get(), at(NO), at(YES))
    }
}

impl Win for Ask {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_ACTIVATE if w.0 & 0xffff == 0 => self.close(),
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                let n = if m == WM_MOUSEMOVE { self.at(l) } else { None };
                if self.hover.replace(n) != n {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = unsafe { TrackMouseEvent(&mut t) };
                    let _ = self.render();
                }
            }
            WM_LBUTTONDOWN => {
                self.hover.set(self.at(l));
                self.pressed.set(self.at(l));
                let _ = self.render();
            }
            WM_LBUTTONUP => {
                // Only a click that began and ended on the same button counts.
                let was = self.pressed.take();
                match was.filter(|n| self.at(l) == Some(*n)) {
                    Some(n) => self.answer(n),
                    None => {
                        let _ = self.render();
                    }
                }
            }
            WM_KEYDOWN if l.0 & 0x4000_0000 != 0 => {} // still held down from before, for example from choosing the menu item
            WM_KEYDOWN => match VIRTUAL_KEY(w.0 as u16) {
                VK_ESCAPE => self.answer(NO),
                VK_RETURN => self.answer(self.focus.get().unwrap_or(YES)),
                VK_SPACE => {
                    if let Some(n) = self.focus.get() {
                        self.answer(n);
                    }
                }
                VK_TAB | VK_LEFT | VK_RIGHT => {
                    self.focus.set(Some(self.focus.get().map_or(NO, |n| 1 - n)));
                    let _ = self.render();
                }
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
    fn everything_fits() {
        for (title, body) in [(1, 1), (2, 2), (3, 4)] {
            let (t, x, h) = heights(title, body);
            assert!(t >= PAD + ICON && x >= t + title as f32 * TITLE);
            let (no, yes) = (button(NO, h), button(YES, h));
            assert!(no.top >= x + body as f32 * TEXT, "the text ends above the buttons");
            assert!(no.right < yes.left && no.left == PAD && yes.right == W - PAD && yes.bottom == h - PAD);
        }
    }
}
