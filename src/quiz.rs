//! "Was Chess a game?": a small card at the top right after a full-screen app that game mode does not know. It does not take the
//! keyboard, and goes by itself when nobody answers.
use crate::{
    app::app,
    game,
    gfx::*,
    glass::Glass,
    signs::{Sign, sign},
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

const OVER: usize = 1; // timer
const STAYS: u32 = 30_000;

const W: f32 = 316.0;
const H: f32 = 106.0;
const PAD: f32 = 14.0;
const TILE: f32 = 36.0;
const BUTTON: (f32, f32) = (74.0, 26.0);
const NO: usize = 0;
const YES: usize = 1;

fn button(n: usize) -> D2D_RECT_F {
    let r = W - PAD - (1 - n) as f32 * (BUTTON.0 + 8.0);
    rect(r - BUTTON.0, H - PAD - BUTTON.1, r, H - PAD)
}

struct Quiz {
    hwnd: HWND,
    glass: Glass,
    surf: Surface,
    file: String,
    pos: (i32, i32),
    hover: Cell<Option<usize>>,
    pressed: Cell<Option<usize>>,
}

thread_local!(static NOW: RefCell<Option<Rc<Quiz>>> = const { RefCell::new(None) });

/// "Some game" for "some_game.exe".
fn name(file: &str) -> String {
    let t = file.trim_end_matches(".exe").replace(['_', '-'], " ");
    let mut c = t.chars();
    c.next().map_or(String::new(), |f| f.to_uppercase().collect::<String>() + c.as_str())
}

pub fn show(file: &str) -> Result<()> {
    close();
    let a = app();
    let s = a.scale;
    let hwnd = create(w!("lumra quiz"), false)?;
    let (w, h) = ((W * s).ceil() as i32, (H * s).ceil() as i32);
    let gap = (10.0 * s) as i32;
    let pos = (a.right() - w - gap, a.bar.get().map_or(0, |b| b.bottom()) + gap);
    let make = || -> Result<Rc<Quiz>> {
        Ok(Rc::new(Quiz { hwnd, glass: Glass::new(&a.compose).and_then(|g| g.liquid(crate::glass::Kind::Text))?, surf: Surface::new(&a.gfx, hwnd, w, h)?, file: file.into(), pos, hover: Default::default(), pressed: Default::default() }))
    };
    let q = make().inspect_err(|_| destroy(hwnd))?;
    attach(hwnd, q.clone());
    NOW.set(Some(q.clone()));
    a.tint(&q.glass)?;
    q.glass.place(pos.0, pos.1, w, h, a.corner())?;
    q.render()?;
    q.glass.show(true);
    unsafe {
        let _ = ShowWindow(hwnd, SW_SHOWNOACTIVATE);
        stack(&[hwnd, q.glass.hwnd]);
        SetTimer(Some(hwnd), OVER, STAYS, None);
    }
    Ok(())
}

/// Takes it away, and tells which program it was about.
pub fn close() -> Option<String> {
    let q = NOW.take()?;
    destroy(q.hwnd);
    Some(q.file.clone())
}

/// For the tests: the question, and where the buttons are.
pub fn describe() -> String {
    NOW.with_borrow(|q| {
        q.as_ref().map_or("open=false\n".into(), |q| {
            let s = app().scale;
            let at = |n| { let r = button(n); format!("{} {}", q.pos.0 + ((r.left + r.right) / 2.0 * s) as i32, q.pos.1 + ((r.top + r.bottom) / 2.0 * s) as i32) };
            format!("open=true\nfile={}\nno={}\nyes={}\n", q.file, at(NO), at(YES))
        })
    })
}

impl Quiz {
    fn at(&self, l: LPARAM) -> Option<usize> {
        let (x, y) = (lo(l) as f32 / app().scale, hi(l) as f32 / app().scale);
        [NO, YES].into_iter().find(|n| { let r = button(*n); x >= r.left && x < r.right && y >= r.top && y < r.bottom })
    }

    fn render(&self) -> Result<()> {
        let a = app();
        let (s, k) = (a.scale, a.corner());
        let big = |r: D2D_RECT_F| rect((r.left * s).round(), (r.top * s).round(), (r.right * s).round(), (r.bottom * s).round());
        let round = |r: D2D_RECT_F, k: f32| D2D1_ROUNDED_RECT { rect: r, radiusX: k, radiusY: k };
        self.surf.draw(|rt| unsafe {
            let (w, h) = (self.surf.w as f32, self.surf.h as f32);
            panel_edge(rt, w, h, k, a.light())?;
            // Windows only sends the mouse to pixels that are not fully clear.
            rt.FillRoundedRectangle(&round(rect(0.0, 0.0, w, h), k), &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?);
            let (ink, soft, white) = (brush(rt, a.ink(1.0))?, brush(rt, a.ink(0.7))?, brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?);
            let tile = big(rect(PAD, PAD, PAD + TILE, PAD + TILE));
            rt.FillRoundedRectangle(&round(tile, 9.0 * s), &brush(rt, rgba(0.20, 0.68, 0.36, 1.0))?);
            sign(rt, Sign::Pad, tile, 21.0 * s, &white)?;
            let l = PAD + TILE + 11.0;
            text(rt, &a.gfx.font_cut(13.0 * s, 600)?, &format!("Was {} a game?", name(&self.file)), big(rect(l, PAD - 1.0, W - PAD, PAD + 18.0)), &ink, Align::Left);
            text(rt, &a.gfx.font_cut(11.5 * s, 400)?, "Then game mode turns on for it by itself", big(rect(l, PAD + 18.0, W - PAD, PAD + 36.0)), &soft, Align::Left);
            let hue = crate::hue::now(a.light());
            let on_accent = brush(rt, hue.accent_ink)?;
            for (n, label) in [(NO, "No"), (YES, "Yes")] {
                let (r, k) = (big(button(n)), BUTTON.1 / 2.0 * s);
                rt.FillRoundedRectangle(&round(r, k), &brush(rt, if n == YES { hue.accent } else { a.ink(0.12) })?);
                if self.hover.get() == Some(n) {
                    let down = self.pressed.get() == Some(n);
                    rt.FillRoundedRectangle(&round(r, k), &brush(rt, if down { rgba(0.0, 0.0, 0.0, 0.18) } else if n == YES { rgba(1.0, 1.0, 1.0, 0.12) } else { a.ink(0.06) })?);
                }
                text(rt, &a.gfx.font(12.5 * s, 500)?, label, r, if n == YES { &on_accent } else { &ink }, Align::Center);
            }
            Ok(())
        })?;
        self.surf.present(self.pos.0, self.pos.1, 255)
    }
}

impl Win for Quiz {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEACTIVATE => return Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_MOUSEMOVE | WM_MOUSELEAVE => {
                let n = if m == WM_MOUSEMOVE { self.at(l) } else { None };
                if self.hover.replace(n) != n {
                    let mut t = TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 };
                    let _ = unsafe { TrackMouseEvent(&mut t) };
                    let _ = self.render();
                }
            }
            WM_LBUTTONDOWN => {
                (self.hover.set(self.at(l)), self.pressed.set(self.at(l)));
                let _ = self.render();
            }
            WM_LBUTTONUP => match self.pressed.take().filter(|n| self.at(l) == Some(*n)) {
                Some(n) => {
                    close();
                    game::answer(&self.file, n == YES);
                }
                None => _ = self.render(),
            },
            WM_TIMER if w.0 == OVER => {
                if self.hover.get().is_none() {
                    close(); // nobody wants to answer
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

    #[test]
    fn it_reads_well_and_everything_fits() {
        assert_eq!([name("chess.exe"), name("some_old-game.exe"), name("")], ["Chess", "Some old game", ""]);
        let (no, yes) = (button(NO), button(YES));
        assert!(no.right < yes.left && yes.right == W - PAD && no.top > PAD + TILE && no.left > PAD);
    }
}
