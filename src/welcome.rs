//! The window that greets after installing, and tells what is new after an update. It needs no internet: the texts are here.
use crate::{
    app::app,
    apps, cfg, full,
    gfx::*,
    hue, icons, lock,
    own::{self, CORNER, Frame, Inside, WELCOME},
    signs::{Sign, sign},
    update,
    win::*,
};
use std::{
    cell::Cell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::*, *},
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

struct Line {
    sign: Sign,
    colour: [f32; 3],
    title: &'static str,
    text: &'static str,
    tag: Tag,
}

#[derive(Clone, Copy, PartialEq)]
enum Tag {
    None,
    New,
    Fixed,
}

const BLUE: [f32; 3] = [0.20, 0.60, 0.95];
const DARK: [f32; 3] = [0.13, 0.13, 0.15];
const GREY: [f32; 3] = [0.45, 0.46, 0.50];
const GREEN: [f32; 3] = [0.20, 0.72, 0.36];
const VIOLET: [f32; 3] = [0.40, 0.36, 0.86];

const fn line(sign: Sign, colour: [f32; 3], title: &'static str, text: &'static str, tag: Tag) -> Line {
    Line { sign, colour, title, text, tag }
}

/// What there is to know at first. The keys are the usual ones, see config.default.toml.
const FIRST: &[Line] = &[
    line(Sign::Dock, DARK, "The Dock", "Your apps at the bottom of the screen. Right-click an icon to keep it there, drag to move it.", Tag::None),
    line(Sign::Search, GREY, "Search with Alt+Space", "Finds apps and files by name, opens settings and does sums. The Windows key shows all apps.", Tag::None),
    line(Sign::Windows, VIOLET, "All windows at once", "Windows+Tab shows every open window, and Alt+Tab switches between apps.", Tag::None),
    line(Sign::Control, BLUE, "Control Center and notifications", "Click the two switches at the top right for Wi-Fi, sound and brightness, or the clock for notifications.", Tag::None),
    line(Sign::Island, DARK, "The Island", "The black pill at the top shows music, volume and the charger. Click it for a quick timer.", Tag::None),
    line(Sign::Gear, GREY, "Make it yours", "\u{2318} at the top left has Desktop Settings, widgets, and Quit Lumra when you want Windows' own desktop.", Tag::None),
];

/// What is new in this version. A test makes sure that it is written for each one.
const VERSION: &str = "0.2.4";
const NEWS: &[Line] = &[
    line(Sign::Again, BLUE, "Update from Settings", "Desktop Settings > Lumra looks for a newer version and installs it with one click. Your settings stay.", Tag::New),
    line(Sign::Badge, VIOLET, "Know when there is one", "Lumra only asks GitHub when you click Check Now, or once a day if you switch that on. An orange dot beside \u{2318} tells.", Tag::New),
    line(Sign::Windows, GREY, "One menu at a time", "The Windows key closes Windows' own Start menu when that is open. Before, both could be open at once.", Tag::Fixed),
];

const W: f32 = 560.0;
const TOP: f32 = 146.0;
const ROW: f32 = 60.0;
const FOOT: f32 = 70.0;
const M: f32 = 40.0;
/// As high as the longer list needs, so nothing moves when the page is turned.
const H: f32 = TOP + ROW * if FIRST.len() > NEWS.len() { FIRST.len() } else { NEWS.len() } as f32 + FOOT;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Close,
    Mini,
    Done,
    More,
}

/// The pages: 0 for a new user, 1 after an update.
const HELLO: usize = 0;
pub const NEW: usize = 1;

fn page(n: usize) -> (&'static [Line], String, &'static str, &'static str, &'static str) {
    if n == NEW {
        (NEWS, format!("What's New in Lumra {VERSION}"), "Thank you for updating.", "Continue", "All Changes...")
    } else {
        (FIRST, "Welcome to Lumra".into(), "A light desktop for Windows 11. This is all you need to begin.", "Get Started", "What's New...")
    }
}

fn zones() -> [(Zone, D2D_RECT_F); 4] {
    let y = H - FOOT + 14.0;
    [
        (Zone::Close, rect(13.0, 13.0, 31.0, 31.0)),
        (Zone::Mini, rect(33.0, 13.0, 51.0, 31.0)),
        (Zone::Done, rect(W - M - 132.0, y, W - M, y + 34.0)),
        (Zone::More, rect(M, y, M + 132.0, y + 34.0)),
    ]
}

fn row(i: usize) -> D2D_RECT_F {
    rect(M, TOP + ROW * i as f32, W - M, TOP + ROW * (i + 1) as f32)
}

fn paper() -> PathBuf {
    cfg::dir().join("welcome.txt")
}

/// Which page this start needs. `last` is the version that was shown before, and `known` tells that Lumra ran here already:
/// versions before 0.2.3 did not write down what they showed.
fn due(last: Option<&str>, known: bool, now: &str) -> Option<usize> {
    match last {
        Some(l) if l.trim().is_empty() => Some(HELLO),
        Some(l) => update::older(l, now).then_some(NEW),
        None => Some(if known { NEW } else { HELLO }),
    }
}

fn put_off(paper: &Path, page: usize) {
    if page == HELLO {
        let _ = fs::write(paper, "");
    }
}

/// Lumra has started. `known` tells that it ran here before.
pub fn greet(known: bool) {
    let last = fs::read_to_string(paper()).ok();
    // A copy with its own settings folder is a test. Only one that brings this file is about this window.
    if last.is_none() && std::env::var_os("LUMRA_CONFIG").is_some() {
        return;
    }
    let now = env!("CARGO_PKG_VERSION");
    let Some(p) = due(last.as_deref(), known, now) else { return };
    if full::busy() || lock::locked() {
        return put_off(&paper(), p); // the next start is soon enough
    }
    // First of all, so it can never come again and again. If that is not possible, it does not come at all.
    if fs::write(paper(), now).is_ok() {
        WELCOME.open(p);
    }
}

struct Welcome {
    frame: Frame,
    page: Cell<usize>,
    hover: Cell<Option<Zone>>,
    pressed: Cell<Option<Zone>>,
}

impl Welcome {
    fn zone_at(&self, x: f32, y: f32) -> Option<Zone> {
        zones().into_iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|z| z.0)
    }

    fn turn(&self, p: usize) {
        self.page.set(p.min(NEW));
        self.hover.set(None);
        let _ = Inside::render(self);
    }

    fn run(&self, z: Zone) {
        match z {
            Zone::Close | Zone::Done => unsafe { PostQuitMessage(0) },
            Zone::Mini => own::minimise(self),
            Zone::More if self.page.get() == HELLO => self.turn(NEW),
            Zone::More => apps::open(update::PAGE),
        }
    }

    /// Places for the tests.
    fn describe(&self) -> String {
        let (s, p) = (app().scale, self.frame.corner());
        let mut t = format!("page={} lines={} version={VERSION}\n", self.page.get(), page(self.page.get()).0.len());
        for (z, r) in zones() {
            let at = |v: f32| (v * s) as i32;
            t += &format!("{z:?} | {} {} {} {}\n", p.0 + at(r.left), p.1 + at(r.top), p.0 + at(r.right), p.1 + at(r.bottom));
        }
        t
    }
}

fn draw(rt: &ID2D1RenderTarget, n: usize, s: f32, light: bool, look: (bool, bool), hot: Option<Zone>) -> Result<()> {
    let (active, solid) = look;
    let a = app();
    let big = |r: D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
    let round = |r: D2D_RECT_F, k: f32| D2D1_ROUNDED_RECT { rect: big(r), radiusX: k * s, radiusY: k * s };
    let font = |n: f32, w: i32| a.gfx.font_cut(n * s, w);
    let ink = |k: f32| brush(rt, if light { rgba(0.0, 0.0, 0.0, 0.88 * k) } else { rgba(1.0, 1.0, 1.0, 0.92 * k) });
    let (list, title, under, done, more) = page(n);
    let hue = hue::now(light);
    unsafe {
        let thick = if solid { 1.0 } else { 0.72 };
        rt.FillRoundedRectangle(&round(rect(0.0, 0.0, W, H), CORNER), &brush(rt, if light { rgba(0.96, 0.96, 0.975, thick) } else { rgba(0.13, 0.13, 0.145, thick) })?);
        panel_edge(rt, W * s, H * s, CORNER * s, light)?;
        own::lights(rt, s, light, active, matches!(hot, Some(Zone::Close | Zone::Mini)), false)?;
        // the icon of Lumra
        let (x, y) = (((W - 52.0) / 2.0 * s).round(), (24.0 * s).round());
        rt.SetTransform(&windows_numerics::Matrix3x2::translation(x, y));
        let drawn = icons::lumra(rt, (52.0 * s).round(), light);
        rt.SetTransform(&windows_numerics::Matrix3x2::identity());
        drawn?;
        text(rt, &font(22.0, 700)?, &title, big(rect(M, 82.0, W - M, 110.0)), &ink(1.0)?, Align::Center);
        text(rt, &font(13.0, 400)?, under, big(rect(M, 110.0, W - M, 130.0)), &ink(0.6)?, Align::Center);
        let white = brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?;
        for (i, l) in list.iter().enumerate() {
            let r = row(i);
            let t = rect(r.left, r.top + 8.0, r.left + 38.0, r.top + 46.0);
            rt.FillRoundedRectangle(&round(t, 10.0), &brush(rt, rgba(l.colour[0], l.colour[1], l.colour[2], 1.0))?);
            rt.DrawRoundedRectangle(&round(rect(t.left + 0.5, t.top + 0.5, t.right - 0.5, t.bottom - 0.5), 9.5), &brush(rt, rgba(1.0, 1.0, 1.0, 0.20))?, 0.8 * s, None);
            sign(rt, l.sign, big(t), 21.0 * s, &white)?;
            let (from, head) = (r.left + 52.0, font(14.0, 600)?);
            text(rt, &head, l.title, big(rect(from, r.top + 3.0, r.right, r.top + 21.0)), &ink(1.0)?, Align::Left);
            if let Some((word, c)) = match l.tag { Tag::None => None, Tag::New => Some(("New", BLUE)), Tag::Fixed => Some(("Fixed", GREEN)) } {
                let f = font(10.5, 600)?;
                let at = from + text_width(&a.gfx, &head, l.title)? / s + 8.0;
                let q = rect(at, r.top + 4.5, at + text_width(&a.gfx, &f, word)? / s + 13.0, r.top + 20.0);
                rt.FillRoundedRectangle(&round(q, 7.75), &brush(rt, rgba(c[0], c[1], c[2], 0.20))?);
                let k = if light { 0.72 } else { 1.25 };
                text(rt, &f, word, big(q), &brush(rt, rgba(c[0] * k, c[1] * k, c[2] * k, 1.0))?, Align::Center);
            }
            paragraph(rt, &font(12.5, 400)?, l.text, big(rect(from, r.top + 21.5, r.right, r.top + 55.0)), 16.0 * s, &ink(0.62)?);
        }
        for (z, r) in zones() {
            let hot = hot == Some(z);
            match z {
                Zone::Done => {
                    rt.FillRoundedRectangle(&round(r, 10.0), &brush(rt, hue::faded(hue.accent, if hot { 0.85 } else { 1.0 }))?);
                    text(rt, &font(13.0, 600)?, done, big(r), &brush(rt, hue.accent_ink)?, Align::Center);
                }
                Zone::More => {
                    rt.FillRoundedRectangle(&round(r, 10.0), &ink(if hot { 0.16 } else { 0.09 })?);
                    text(rt, &font(13.0, 500)?, more, big(r), &ink(1.0)?, Align::Center);
                }
                _ => {}
            }
        }
    }
    Ok(())
}

impl Inside for Welcome {
    fn frame(&self) -> &Frame {
        &self.frame
    }
    fn render(&self) -> Result<()> {
        let a = app();
        self.frame.surf().draw(|rt| draw(rt, self.page.get(), a.scale, a.light(), (self.frame.active.get(), self.frame.solid.get()), self.pressed.get().or(self.hover.get())))?;
        self.frame.present()
    }
    fn grip(&self, x: f32, y: f32) -> bool {
        self.zone_at(x, y).is_none()
    }
}

struct Shell(Rc<Welcome>);

impl Win for Shell {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let me = &self.0;
        if let Some(r) = own::msg(&**me, h, m, w, l) {
            return r;
        }
        let s = app().scale;
        let zone = |l: LPARAM| me.zone_at(lo(l) as f32 / s, hi(l) as f32 / s);
        unsafe {
            match m {
                WM_MOUSEMOVE => {
                    let z = zone(l);
                    if me.hover.replace(z) != z {
                        let _ = Inside::render(&**me);
                        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
                    }
                }
                WM_MOUSELEAVE => {
                    me.pressed.set(None);
                    if me.hover.take().is_some() {
                        let _ = Inside::render(&**me);
                    }
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => me.pressed.set(zone(l)),
                WM_LBUTTONUP => {
                    if let Some(z) = me.pressed.take().filter(|z| zone(l) == Some(*z)) {
                        me.run(z);
                    }
                }
                WM_KEYDOWN => match VIRTUAL_KEY(w.0 as u16) {
                    VK_RETURN | VK_ESCAPE => me.run(Zone::Done),
                    _ => return None,
                },
                WM_SETTINGCHANGE | WM_THEMECHANGED => {
                    let _ = app().tint(&me.frame.glass).and_then(|_| Inside::render(&**me)); // light or dark
                    return None;
                }
                WM_CLOSE => PostQuitMessage(0),
                crate::COMMAND if w.0 == 1 => me.turn(l.0 as usize),
                crate::COMMAND => {
                    let _ = fs::write(cfg::dir().join("welcome-list.txt"), me.describe());
                }
                _ => return None,
            }
        }
        Some(LRESULT(0))
    }
}

/// The whole program behind "lumra welcome".
pub fn run(page: usize) -> Result<()> {
    if WELCOME.already(page) {
        return Ok(());
    }
    let me = Rc::new(Welcome { frame: Frame::new(&WELCOME, W, H, None)?, page: Cell::new(page.min(NEW)), hover: Default::default(), pressed: Default::default() });
    app().tint(&me.frame.glass)?;
    Inside::render(&*me)?;
    attach(me.frame.hwnd, Rc::new(Shell(me.clone())));
    me.frame.show();
    let h = me.frame.hwnd;
    if unsafe { GetForegroundWindow() } != h {
        // Another app is in use, and Windows does not let us take the keyboard from it. It comes only once, so it has to be seen.
        for top in [HWND_TOPMOST, HWND_NOTOPMOST] {
            let _ = unsafe { SetWindowPos(h, Some(top), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
        }
        me.frame.active.set(false);
        Inside::render(&*me)?;
    }
    me.frame.stay();
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_comes_once_after_installing_and_after_each_update() {
        assert_eq!(due(None, false, "0.2.3"), Some(HELLO), "a new user");
        assert_eq!(due(None, true, "0.2.3"), Some(NEW), "an update from before this window");
        assert_eq!(due(Some("0.2.2\r\n"), true, "0.2.3"), Some(NEW));
        assert_eq!(due(Some("0.2.9"), true, "0.2.10"), Some(NEW), "10 is more than 9");
        assert_eq!(due(Some("0.2.3"), true, "0.2.3"), None, "seen");
        assert_eq!(due(Some("0.3.0"), true, "0.2.3"), None, "back to an older one");
        assert_eq!(due(Some(""), true, "0.2.3"), Some(HELLO), "asked for by a test");
    }

    #[test]
    fn a_new_user_is_still_greeted_as_one_at_the_next_start() {
        let paper = std::env::temp_dir().join(format!("lumra-welcome-{}.txt", std::process::id()));
        put_off(&paper, HELLO);
        let last = fs::read_to_string(&paper).ok();
        let _ = fs::remove_file(&paper);
        assert_eq!(due(last.as_deref(), true, "0.2.3"), Some(HELLO));
        put_off(&paper, NEW);
        assert!(!paper.exists(), "the news come at the next start anyway");
    }

    #[test]
    fn the_news_are_those_of_this_version() {
        assert_eq!(VERSION, env!("CARGO_PKG_VERSION"), "write NEWS and VERSION for the new version");
    }

    #[test]
    fn every_text_fits() {
        let g = Gfx::new().unwrap();
        let (head, body) = (g.font_cut(14.0, 600).unwrap(), g.font_cut(12.5, 400).unwrap());
        for l in FIRST.iter().chain(NEWS) {
            let wide = W - 2.0 * M - 52.0;
            assert!(line_count(&g, &body, l.text, wide) <= 2, "{}", l.title);
            assert!(text_width(&g, &head, l.title).unwrap() + 60.0 < wide, "{}", l.title);
        }
        assert!(H <= 580.0, "small screens: {H}");
    }

    #[test]
    fn the_buttons_lie_below_the_lines() {
        let lowest = row(FIRST.len().max(NEWS.len()) - 1).bottom;
        for (z, r) in zones().into_iter().filter(|z| matches!(z.0, Zone::Done | Zone::More)) {
            assert!(r.top >= lowest && r.bottom < H - 10.0 && r.left >= M && r.right <= W - M, "{z:?}");
        }
    }
}
