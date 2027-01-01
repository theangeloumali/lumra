//! Preview: shows pictures and PDFs. A window of its own for each file, see own.rs. sheets.rs says where everything lies and
//! reader.rs reads the file on a thread. Nothing is ever written to it.
use crate::{
    app::{App, app},
    cfg,
    gfx::*,
    own::{self, CORNER, Frame, Inside, PREVIEW},
    pace::Pace,
    reader::{About, Answer, KINDS, READY, Reader, Shot, Trouble, end},
    sheets::{Area, Sheets, Wish, beside, matrix},
    signs::{Sign, sign},
    win::*,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    hash::{DefaultHasher, Hash, Hasher},
    path::{Path, PathBuf},
    rc::Rc,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
            Imaging::*,
        },
        System::{Com::*, DataExchange::*, Ole::OleInitialize},
        UI::{
            Controls::{WM_MOUSEHOVER, WM_MOUSELEAVE},
            Input::KeyboardAndMouse::*,
            Shell::{Common::COMDLG_FILTERSPEC, *},
            WindowsAndMessaging::*,
        },
    },
    core::*,
};
use windows_numerics::Matrix3x2;

const LEAST: (f32, f32) = (520.0, 340.0);
const FIRST: (f32, f32) = (640.0, 460.0); // when nothing is known about the file yet
const BAR: f32 = 52.0;
const SIDE: f32 = 152.0; // the list of pages
const THUMB: (f32, f32) = (96.0, 124.0); // a page in it is at most this large
const CELL: f32 = 158.0;
const KEY: f32 = 34.0; // a button in the bar
const STEP: u32 = WM_APP + 32; // the next screen refresh, see pace.rs
const REST: usize = 1; // the size has not changed for a moment, so everything is read in that size
const LATE: usize = 2; // opening takes long
const FILE: PCWSTR = w!("lumra file"); // on the window: which file it shows

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Close,
    Mini,
    Grow,
    Side,
    Back,
    Next,
    Less,
    More,
    Turn,
    Open,
    Folder,
    /// A page in the list.
    Page(usize),
    /// Where the bar for scrolling is.
    Scroll,
}

impl Zone {
    fn sign(self) -> Option<Sign> {
        Some(match self {
            Zone::Side => Sign::Side,
            Zone::Back => Sign::Arrow(false),
            Zone::Next => Sign::Arrow(true),
            Zone::Less => Sign::Loupe(false),
            Zone::More => Sign::Loupe(true),
            Zone::Turn => Sign::Turn,
            Zone::Open => Sign::Out,
            Zone::Folder => Sign::Folder,
            _ => return None,
        })
    }

    fn name(self) -> &'static str {
        match self {
            Zone::Side => "Pages",
            Zone::Back => "Previous",
            Zone::Next => "Next",
            Zone::Less => "Zoom Out",
            Zone::More => "Zoom In",
            Zone::Turn => "Turn Right",
            Zone::Open => "Open With...",
            Zone::Folder => "Show in Folder",
            _ => "",
        }
    }
}

/// An open file and what was read of it so far.
struct Doc {
    sheets: Sheets,
    shots: Vec<Shot>,
    small: Vec<Shot>,
}

impl Doc {
    fn new(a: About, s: f32) -> Self {
        // A page has its real size in 1/96 inch, a picture has it when each of its pixels is one of the screen.
        let k = if a.pdf { s as f64 } else { 1.0 };
        Self { sheets: Sheets::new(a.sizes.iter().map(|z| (z.0 * k, z.1 * k)).collect(), a.pdf, a.pose, s as f64), shots: vec![], small: vec![] }
    }

    /// Takes something that was read, and drops what that replaces.
    fn take(&mut self, new: Shot) {
        let w = new.wish;
        let all = if w.small { &mut self.small } else { &mut self.shots };
        all.retain(|o| o.wish.sheet != w.sheet || !w.whole() && o.wish.whole());
        all.push(new);
    }
}

/// Everything that the picture shows.
#[derive(Default)]
struct View {
    size: (f32, f32), // of the window, before scaling
    name: String,
    doc: Option<Doc>,
    trouble: Option<Trouble>,
    late: bool,
    side: bool,
    down: f32,            // how far the list of pages is scrolled
    beside: (bool, bool), // there is a picture before this one, and one after it
    hover: Option<Zone>,
    pressed: Option<Zone>,
    tip: Option<Zone>,
}

impl View {
    fn pdf(&self) -> bool {
        self.doc.as_ref().is_some_and(|d| d.sheets.pdf)
    }

    /// The list of pages is there. It takes the left side of the window.
    fn listed(&self) -> bool {
        self.side && self.pdf()
    }

    fn left(&self) -> f32 {
        if self.listed() { SIDE } else { 0.0 }
    }

    /// The buttons of the bar in groups, from left to right.
    fn keys(&self) -> Vec<Vec<(Zone, D2D_RECT_F)>> {
        let mut groups = vec![vec![Zone::Less, Zone::More], vec![Zone::Turn], vec![Zone::Open, Zone::Folder]];
        if !self.pdf() && (self.beside.0 || self.beside.1) {
            groups.insert(0, vec![Zone::Back, Zone::Next]);
        }
        let mut x = self.size.0 - 12.0;
        let mut v = vec![];
        for g in groups.into_iter().rev() {
            let from = x - KEY * g.len() as f32;
            x = from - 8.0;
            v.push(g.into_iter().enumerate().map(|(i, z)| (z, rect(from + KEY * i as f32, 11.0, from + KEY * (i + 1) as f32, 41.0))).collect());
        }
        if self.pdf() {
            let l = if self.side { SIDE - 12.0 - KEY } else { 80.0 };
            v.push(vec![(Zone::Side, rect(l, 11.0, l + KEY, 41.0))]);
        }
        v.reverse();
        v
    }

    fn works(&self, z: Zone) -> bool {
        match z {
            Zone::Back => self.beside.0,
            Zone::Next => self.beside.1,
            Zone::Less | Zone::More | Zone::Turn => self.doc.is_some(),
            _ => true,
        }
    }

    /// The largest value of `down`.
    fn lowest(&self) -> f32 {
        let n = self.doc.as_ref().map_or(0, |d| d.sheets.len());
        (CELL * n as f32 + 12.0 - (self.size.1 - BAR)).max(0.0)
    }

    /// The pages in the list that can be seen, and their places in the window.
    fn cells(&self) -> Vec<(usize, D2D_RECT_F)> {
        let Some(d) = self.doc.as_ref().filter(|_| self.listed()) else { return vec![] };
        let top = |i: usize| BAR + 6.0 + CELL * i as f32 - self.down;
        ((self.down / CELL) as usize..d.sheets.len()).take_while(|i| top(*i) < self.size.1).map(|i| (i, rect(14.0, top(i), SIDE - 14.0, top(i) + CELL - 6.0))).collect()
    }

    fn zones(&self) -> Vec<(Zone, D2D_RECT_F)> {
        let mut v = vec![(Zone::Close, rect(13.0, 13.0, 31.0, 31.0)), (Zone::Mini, rect(33.0, 13.0, 51.0, 31.0)), (Zone::Grow, rect(53.0, 13.0, 71.0, 31.0))];
        v.extend(self.keys().into_iter().flatten());
        v.extend(self.cells().into_iter().map(|(i, r)| (Zone::Page(i), rect(r.left, r.top.max(BAR), r.right, r.bottom.min(self.size.1)))).filter(|(_, r)| r.bottom > r.top));
        if self.doc.as_ref().is_some_and(|d| d.sheets.moves().1) {
            v.push((Zone::Scroll, rect(self.size.0 - 15.0, BAR, self.size.0, self.size.1 - CORNER)));
        }
        v
    }

    fn zone_at(&self, x: f32, y: f32) -> Option<Zone> {
        self.zones().into_iter().find(|(z, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom && self.works(*z)).map(|z| z.0)
    }

    /// The part of the window for the pictures, in pixels of the screen.
    fn body(&self, s: f32) -> D2D_RECT_F {
        rect((self.left() * s).round(), (BAR * s).round(), (self.size.0 * s).round(), (self.size.1 * s).round())
    }

    fn lay(&mut self, s: f32) {
        let b = self.body(s);
        if let Some(d) = &mut self.doc {
            d.sheets.room((b.right - b.left) as f64, (b.bottom - b.top) as f64);
        }
        self.down = self.down.min(self.lowest());
    }

    /// Scrolls the list so that the page that is read can be seen in it.
    fn follow(&mut self) {
        if let Some(d) = self.doc.as_ref().filter(|_| self.listed()) {
            let (top, high) = (CELL * d.sheets.page() as f32, self.size.1 - BAR);
            self.down = self.down.clamp((top + CELL + 12.0 - high).min(top).max(0.0), top).min(self.lowest());
        }
    }

    /// What stands below the name.
    fn about(&self) -> String {
        match &self.doc {
            Some(_) if self.late => "Opening...".into(),
            Some(d) if d.sheets.pdf => format!("Page {} of {}", d.sheets.page() + 1, d.sheets.len()),
            Some(d) => {
                let (w, h) = d.sheets.pose.size(d.sheets.natural(0));
                format!("{w} × {h}")
            }
            None => String::new(),
        }
    }

    /// Where a page is drawn in the list, in whole pixels.
    fn thumb(&self, d: &Doc, i: usize, r: &D2D_RECT_F, s: f32) -> Area {
        let (w, h) = d.sheets.pose.size(d.sheets.natural(i));
        let k = (THUMB.0 as f64 / w).min(THUMB.1 as f64 / h) * s as f64;
        let (w, h) = ((w * k).round().max(1.0), (h * k).round().max(1.0));
        let (x, y) = (((r.left + r.right) / 2.0 * s) as f64, ((r.top + 6.0 + THUMB.1 / 2.0) * s) as f64);
        Area { x: (x - w / 2.0).round(), y: (y - h / 2.0).round(), w, h }
    }

    /// What has to be read for what is seen now. What is not worth keeping is dropped.
    fn wishes(&mut self, s: f32) -> Vec<Wish> {
        let cells = self.cells();
        if let Some(d) = &mut self.doc {
            let near = |i: usize| cells.first().zip(cells.last()).is_some_and(|(a, b)| i + 12 > a.0 && i < b.0 + 12);
            d.shots.retain(|o| d.sheets.near(o.wish.sheet));
            d.small.retain(|o| near(o.wish.sheet));
        }
        let Some(d) = &self.doc else { return vec![] };
        let have: Vec<Wish> = d.shots.iter().map(|o| o.wish).collect();
        let mut v = d.sheets.wishes(&have);
        for (i, r) in &cells {
            let a = self.thumb(d, *i, r, s);
            let w = Wish::all(*i, d.sheets.pose.size((a.w as u32, a.h as u32)), true);
            if !d.small.iter().any(|o| o.wish == w) {
                v.push(w);
            }
        }
        v
    }
}

/// How large a window starts: a picture in its own size and a page as wide as it is, if the screen has room for that.
/// `room` is the free part of the screen before scaling.
fn first_size(a: &About, s: f32, room: (f32, f32)) -> (f32, f32) {
    let most = (room.0 * 0.88, room.1 * 0.90);
    let (w, h) = a.pose.size(a.sizes[0]);
    let (w, h) = (w as f32, h as f32);
    let (w, h) = if a.pdf && a.sizes.len() > 1 {
        (a.sizes.iter().map(|z| z.0 as f32).fold(0.0, f32::max) + 32.0 + SIDE, most.1)
    } else if a.pdf {
        (w + 32.0, h * ((most.0 - 32.0) / w).min(1.0) + 32.0 + BAR)
    } else {
        let k = (most.0 * s / w).min((most.1 - BAR) * s / h).min(1.0);
        (w * k / s, h * k / s + BAR)
    };
    (w.min(most.0).max(LEAST.0).ceil(), h.min(most.1).max(LEAST.1).ceil())
}

fn say(t: Trouble, name: &str) -> (String, String) {
    match t {
        Trouble::Gone => (format!("“{name}” is not there."), "It may have been moved, renamed or deleted.".into()),
        Trouble::Refused => (format!("“{name}” cannot be read."), "Another program may be using it, or you are not allowed to open it.".into()),
        Trouble::Password => (format!("“{name}” is locked with a password."), "Preview cannot open such a PDF. Another program can ask you for the password.".into()),
        Trouble::Codec(kind) => {
            let what = match kind {
                "HEIC" => "“HEIF Image Extension” and “HEVC Video Extensions”",
                "AVIF" => "“AV1 Video Extension”",
                _ => "“WebP Image Extension”",
            };
            (format!("Windows cannot read {kind} pictures yet."), format!("It needs {what} from the Microsoft Store."))
        }
        Trouble::Broken => (format!("“{name}” cannot be opened."), "It may be damaged, or it is neither a picture nor a PDF.".into()),
    }
}

const BLUE: [f32; 3] = [0.0, 0.48, 1.0];

/// Where the bar for scrolling lies between two places, when this part of everything is seen. It never gets very short.
fn thumb(seen: (f64, f64), from: f32, to: f32) -> (f32, f32) {
    let (n, part) = (to - from, seen.1 - seen.0);
    let long = (n * part as f32).max(24.0).min(n);
    let at = from + (n - long) * (seen.0 / (1.0 - part).max(1e-9)).min(1.0) as f32;
    (at, at + long)
}

/// The other way round: which part of everything is at the top when the bar starts here.
fn thumb_to(seen: (f64, f64), from: f32, to: f32, at: f32) -> f64 {
    let (a, b) = thumb(seen, from, to);
    ((at - from) / (to - from - (b - a)).max(1.0)).clamp(0.0, 1.0) as f64 * (1.0 - (seen.1 - seen.0))
}

/// Puts something that was read at its place. `m` is from sheets.rs, `x` and `y` are where those numbers count from.
fn put(rt: &ID2D1RenderTarget, shot: &Shot, m: [f64; 6], (x, y): (f32, f32), clip: D2D_RECT_F, shape: &D2D1_ROUNDED_RECT) -> Result<()> {
    let Some(px) = &shot.px else { return Ok(()) };
    let [_, _, w, h] = shot.wish.part;
    let m = Matrix3x2 { M11: m[0] as f32, M12: m[1] as f32, M21: m[2] as f32, M22: m[3] as f32, M31: m[4] as f32 + x, M32: m[5] as f32 + y };
    // Its other corner, to know what it covers.
    let (ex, ey) = (m.M31 + m.M11 * w as f32 + m.M21 * h as f32, m.M32 + m.M12 * w as f32 + m.M22 * h as f32);
    let on = rect(m.M31.min(ex).max(clip.left), m.M32.min(ey).max(clip.top), m.M31.max(ex).min(clip.right), m.M32.max(ey).min(clip.bottom));
    if on.left >= on.right || on.top >= on.bottom {
        return Ok(());
    }
    unsafe {
        // Direct2D reads the pixels where they are, without a copy.
        let lock = px.Lock(&WICRect { X: 0, Y: 0, Width: w as i32, Height: h as i32 }, WICBitmapLockRead.0 as u32)?;
        let format = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
        let mut b = None;
        rt.CreateSharedBitmap(&IWICBitmapLock::IID, lock.as_raw(), Some(&format), &mut b)?;
        let b = rt.CreateBitmapBrush(b.as_ref().ok_or(E_FAIL)?, None, None)?;
        // From close up one wants to see the pixels.
        let far = m.M11.hypot(m.M12) < 3.0;
        b.SetInterpolationMode(if far { D2D1_BITMAP_INTERPOLATION_MODE_LINEAR } else { D2D1_BITMAP_INTERPOLATION_MODE_NEAREST_NEIGHBOR });
        b.SetTransform(&m);
        rt.PushAxisAlignedClip(&on, D2D1_ANTIALIAS_MODE_ALIASED);
        rt.FillRoundedRectangle(shape, &b);
        rt.PopAxisAlignedClip();
    }
    Ok(())
}

fn paint(g: &Gfx, rt: &ID2D1RenderTarget, s: f32, light: bool, active: bool, solid: bool, v: &View) -> Result<()> {
    let (w, h) = v.size;
    let big = |r: D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
    let round = |r: D2D_RECT_F, k: f32| D2D1_ROUNDED_RECT { rect: big(r), radiusX: k * s, radiusY: k * s };
    let hot = |z: Zone| v.works(z) && (v.hover == Some(z) || v.pressed == Some(z));
    let tone = |a: f32| brush(rt, App::ink_on(light, a));
    let (all, body, left) = (round(rect(0.0, 0.0, w, h), CORNER), v.body(s), v.left());
    unsafe {
        let (ink, soft, line, off, warm) = (tone(1.0)?, tone(0.55)?, tone(0.09)?, tone(0.16)?, tone(0.07)?);
        let font = |n: f32, w: i32| g.font_cut(n * s, w);
        // the bar at the top and the list at the side are glass, the rest is solid
        let part = |r: D2D_RECT_F, c: D2D1_COLOR_F| -> Result<()> {
            let b = brush(rt, c)?;
            rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_ALIASED);
            rt.FillRoundedRectangle(&all, &b);
            rt.PopAxisAlignedClip();
            Ok(())
        };
        let glass = |a: f32| {
            let a = if solid { 1.0 } else { a };
            if light { rgba(0.94, 0.94, 0.96, a) } else { rgba(0.17, 0.17, 0.19, a) }
        };
        part(rect(body.left, 0.0, body.right, body.top), glass(0.55))?;
        part(rect(0.0, 0.0, body.left, body.bottom), glass(0.45))?;
        part(body, if light { rgba(0.905, 0.905, 0.920, 1.0) } else { rgba(0.118, 0.118, 0.128, 1.0) })?;
        if let Some(d) = &v.doc {
            // Whatever goes wrong in there, the clip must be taken off again.
            rt.PushAxisAlignedClip(&body, D2D1_ANTIALIAS_MODE_ALIASED);
            let r = sheets(rt, s, light, d, &body, &all);
            rt.PopAxisAlignedClip();
            r?;
        }
        if left > 0.0 {
            rt.PushAxisAlignedClip(&rect(0.0, body.top, body.left, body.bottom), D2D1_ANTIALIAS_MODE_ALIASED);
            let r = list(g, rt, s, light, active, v, &all);
            rt.PopAxisAlignedClip();
            r?;
            rt.FillRectangle(&big(rect(left - 0.4, 0.0, left + 0.4, h)), &line);
        }
        rt.FillRectangle(&big(rect(left, BAR - 0.4, w, BAR + 0.4)), &line);
        panel_edge(rt, w * s, h * s, CORNER * s, light)?;
        own::lights(rt, s, light, active, matches!(v.hover, Some(Zone::Close | Zone::Mini | Zone::Grow)), true)?;
        // the buttons
        let keys = v.keys();
        for group in &keys {
            let (Some(a), Some(b)) = (group.first(), group.last()) else { continue };
            if a.0 != Zone::Side {
                rt.FillRoundedRectangle(&round(rect(a.1.left, a.1.top, b.1.right, b.1.bottom), 15.0), &warm);
            }
            for (z, r) in group {
                if hot(*z) {
                    rt.FillRoundedRectangle(&round(rect(r.left + 1.0, r.top + 1.0, r.right - 1.0, r.bottom - 1.0), 14.0), if v.pressed == Some(*z) { &off } else { &warm });
                }
                if let Some(of) = z.sign() {
                    sign(rt, of, big(*r), if matches!(z, Zone::Back | Zone::Next) { 13.0 } else { 15.0 } * s, if v.works(*z) { &ink } else { &off })?;
                }
            }
        }
        // the name
        let x = if left > 0.0 { left + 16.0 } else if v.pdf() { 122.0 } else { 86.0 };
        let end = keys.iter().filter_map(|k| k.first()).filter(|k| k.0 != Zone::Side).map(|k| k.1.left).fold(w, f32::min) - 12.0;
        let about = v.about();
        let up = if about.is_empty() { 17.0 } else { 9.0 };
        text(rt, &font(13.0, 700)?, &v.name, big(rect(x, up, end, up + 18.0)), &ink, Align::Left);
        text(rt, &font(11.0, 400)?, &about, big(rect(x, 26.0, end, 41.0)), &soft, Align::Left);
        // instead of a picture
        let mid = ((left + w) / 2.0, (BAR + h) / 2.0);
        if let Some(t) = v.trouble {
            let (title, note) = say(t, &v.name);
            sign(rt, if t == Trouble::Password { Sign::Lock } else { Sign::Picture }, big(rect(mid.0 - 30.0, mid.1 - 86.0, mid.0 + 30.0, mid.1 - 26.0)), 46.0 * s, &off)?;
            text(rt, &font(15.0, 700)?, &title, big(rect(left + 24.0, mid.1 - 12.0, w - 24.0, mid.1 + 12.0)), &ink, Align::Center);
            text(rt, &font(12.0, 400)?, &note, big(rect(left + 24.0, mid.1 + 12.0, w - 24.0, mid.1 + 32.0)), &soft, Align::Center);
        } else if v.late && v.doc.is_none() {
            text(rt, &font(13.0, 500)?, "Opening...", big(rect(left, mid.1 - 12.0, w, mid.1 + 12.0)), &soft, Align::Center);
        }
        // what a button is for
        if let Some((z, r)) = v.tip.and_then(|t| keys.iter().flatten().find(|k| k.0 == t)) {
            let f = font(11.0, 500)?;
            let half = text_width(g, &f, z.name())? / s / 2.0 + 9.0;
            let x = ((r.left + r.right) / 2.0).min(w - half - 10.0);
            let b = rect(x - half, BAR + 5.0, x + half, BAR + 27.0);
            for (o, a) in [(3.0, 0.04), (1.5, 0.07)] {
                rt.FillRoundedRectangle(&round(rect(b.left - o, b.top - o + 1.0, b.right + o, b.bottom + o + 1.0), 7.0 + o), &brush(rt, rgba(0.0, 0.0, 0.0, a))?);
            }
            rt.FillRoundedRectangle(&round(b, 7.0), &brush(rt, if light { rgba(0.98, 0.98, 0.99, 1.0) } else { rgba(0.24, 0.24, 0.255, 1.0) })?);
            rt.DrawRoundedRectangle(&round(rect(b.left + 0.4, b.top + 0.4, b.right - 0.4, b.bottom - 0.4), 6.6), &line, 0.8 * s, None);
            text(rt, &f, z.name(), big(b), &ink, Align::Center);
        }
    }
    Ok(())
}

/// A page before anything of it is there: white, with a soft shadow. Nothing of it may show outside of the round corners of
/// the window, `all`.
fn paper(rt: &ID2D1RenderTarget, s: f32, light: bool, r: D2D_RECT_F, all: &D2D1_ROUNDED_RECT) -> Result<()> {
    let part = |r: D2D_RECT_F, b: ID2D1SolidColorBrush| unsafe {
        rt.PushAxisAlignedClip(&r, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.FillRoundedRectangle(all, &b);
        rt.PopAxisAlignedClip();
    };
    for (o, a) in [(4.0, 0.025), (2.5, 0.04), (1.0, 0.09)] {
        let (o, a) = (o * s, if light { a } else { a * 2.5 });
        part(rect(r.left - o, r.top - o + 0.8 * s, r.right + o, r.bottom + o + 0.8 * s), brush(rt, rgba(0.0, 0.0, 0.0, a))?);
    }
    part(r, brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?);
    Ok(())
}

/// The picture, or the pages that can be seen, and how far one is.
fn sheets(rt: &ID2D1RenderTarget, s: f32, light: bool, d: &Doc, body: &D2D_RECT_F, all: &D2D1_ROUNDED_RECT) -> Result<()> {
    let from = (body.left, body.top);
    for i in d.sheets.seen() {
        let a = d.sheets.place(i);
        let place = rect(from.0 + a.x as f32, from.1 + a.y as f32, from.0 + (a.x + a.w) as f32, from.1 + (a.y + a.h) as f32);
        let clip = rect(place.left.max(body.left), place.top.max(body.top), place.right.min(body.right), place.bottom.min(body.bottom));
        if d.sheets.pdf {
            paper(rt, s, light, place, all)?;
        }
        // first all of it, then the part that was read in more detail
        for whole in [true, false] {
            for shot in d.shots.iter().filter(|o| o.wish.sheet == i && o.wish.whole() == whole) {
                put(rt, shot, d.sheets.matrix(&shot.wish), from, clip, all)?;
            }
        }
    }
    // It lies on pictures of any colour, so it has a rim.
    let ink = brush(rt, App::ink_on(light, 0.42))?;
    let rim = brush(rt, if light { rgba(1.0, 1.0, 1.0, 0.45) } else { rgba(0.0, 0.0, 0.0, 0.35) })?;
    let bar = |l: f32, t: f32, r: f32, b: f32| unsafe {
        let one = |o: f32| D2D1_ROUNDED_RECT { rect: rect((l - o) * s, (t - o) * s, (r + o) * s, (b + o) * s), radiusX: (2.0 + o) * s, radiusY: (2.0 + o) * s };
        rt.FillRoundedRectangle(&one(0.8), &rim);
        rt.FillRoundedRectangle(&one(0.0), &ink);
    };
    let (across, down) = d.sheets.moves();
    let (l, r, h) = (body.left / s, body.right / s, body.bottom / s);
    if down {
        let (a, b) = thumb(d.sheets.bar(), BAR + 5.0, h - CORNER);
        bar(r - 11.0, a, r - 7.0, b);
    }
    if across {
        let (a, b) = thumb(d.sheets.bar_across(), l + CORNER, r - CORNER);
        bar(a, h - 11.0, b, h - 7.0);
    }
    Ok(())
}

/// The small pages at the side.
fn list(g: &Gfx, rt: &ID2D1RenderTarget, s: f32, light: bool, active: bool, v: &View, all: &D2D1_ROUNDED_RECT) -> Result<()> {
    let Some(d) = &v.doc else { return Ok(()) };
    let big = |r: D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
    let (soft, off, warm) = (brush(rt, App::ink_on(light, 0.62))?, brush(rt, App::ink_on(light, 0.16))?, brush(rt, App::ink_on(light, 0.07))?);
    let hue = crate::hue::now(light);
    let (select, select_ink) = (brush(rt, hue.select)?, brush(rt, hue.select_ink)?);
    let (font, now) = (g.font_cut(11.0 * s, 500)?, d.sheets.page());
    for (i, r) in v.cells() {
        let here = i == now;
        if here || v.hover == Some(Zone::Page(i)) {
            let b = if !here { &warm } else if active { &select } else { &off };
            unsafe { rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: big(r), radiusX: 9.0 * s, radiusY: 9.0 * s }, b) };
        }
        let a = v.thumb(d, i, &r, s);
        let place = rect(a.x as f32, a.y as f32, (a.x + a.w) as f32, (a.y + a.h) as f32);
        paper(rt, s * 0.6, light, place, all)?;
        if let Some(o) = d.small.iter().find(|o| o.wish.sheet == i) {
            put(rt, o, matrix(d.sheets.pose, a, &o.wish), (0.0, 0.0), rect(place.left, place.top.max(BAR * s), place.right, place.bottom), all)?;
        }
        text(rt, &font, &(i + 1).to_string(), big(rect(r.left, r.bottom - 20.0, r.right, r.bottom - 3.0)), if here && active { &select_ink } else { &soft }, Align::Center);
    }
    Ok(())
}

struct Preview {
    frame: Frame,
    reader: Reader,
    view: RefCell<View>,
    busy: Cell<bool>,           // a file is being opened, so nothing more is read for the one that is seen
    next: RefCell<Option<Doc>>, // it takes the place of the old one as soon as there is something to see
    path: RefCell<PathBuf>,
    folder: RefCell<Vec<PathBuf>>,
    file: Cell<usize>, // the number of the answers about this file
    others: usize,     // windows like this one that were open before
    shown: Cell<bool>,
    mouse: Cell<isize>,
    drag: Cell<Option<(i32, i32)>>,
    grab: Cell<f32>,         // where the bar for scrolling was taken
    glide: Cell<(f64, bool)>, // how far it still has to scroll, and whether that is the list of pages
    ticked: Cell<Option<Instant>>,
    pace: OnceCell<Pace>,
}

impl Inside for Preview {
    fn frame(&self) -> &Frame {
        &self.frame
    }

    fn render(&self) -> Result<()> {
        let (a, v) = (app(), self.view.borrow());
        self.frame.surf().draw(|rt| paint(&a.gfx, rt, a.scale, a.light(), self.frame.active.get(), self.frame.solid.get(), &v))?;
        self.frame.present()
    }

    fn grip(&self, x: f32, y: f32) -> bool {
        y < BAR && self.view.borrow().zone_at(x, y).is_none()
    }

    fn resized(&self) {
        let mut v = self.view.borrow_mut();
        v.size = self.frame.size();
        v.lay(app().scale);
        v.follow();
        drop(v);
        self.later();
    }
}

/// A copy with its own settings folder is a test: it only writes down what it would have done.
fn only_said(what: &str) -> bool {
    let test = std::env::var_os("LUMRA_CONFIG").is_some();
    if test {
        let _ = std::fs::write(cfg::dir().join("preview-did.txt"), what);
    }
    test
}

impl Preview {
    fn show(&self) -> Result<()> {
        app().tint(&self.frame.glass)?;
        self.render()
    }

    /// Opens another file in this window. What was there stays until there is something of the new one to see.
    fn open(&self, p: PathBuf) {
        let name = p.file_name().map_or_else(|| p.to_string_lossy(), |n| n.to_string_lossy()).to_string();
        unsafe {
            let _ = SetWindowTextW(self.frame.hwnd, PCWSTR(wide(&name).as_ptr()));
            let _ = SetPropW(self.frame.hwnd, FILE, Some(HANDLE(mark(&p) as *mut _)));
            SetTimer(Some(self.frame.hwnd), LATE, 400, None);
        }
        self.still();
        self.next.take();
        self.busy.set(true);
        self.file.set(self.reader.open(&p));
        let mut v = self.view.borrow_mut();
        (v.name, v.trouble, v.late) = (name, None, false);
        drop(v);
        self.path.replace(p);
        self.arrows();
    }

    /// Says which of the arrows lead to another picture.
    fn arrows(&self) {
        let (all, now) = (self.folder.borrow(), self.path.borrow());
        self.view.borrow_mut().beside = (beside(&all, &now, -1).is_some(), beside(&all, &now, 1).is_some());
    }

    fn flip(&self, by: isize) {
        let to = beside(&self.folder.borrow(), &self.path.borrow(), by);
        if let Some(p) = to {
            self.open(p);
            let _ = self.render();
        }
    }

    /// Shows the window for the first time.
    fn appear(&self) {
        if !self.shown.replace(true) {
            let _ = self.show();
            self.frame.show();
        }
    }

    /// The first file decides how large the window is. Several windows lie on the screen like cards.
    fn place(&self, a: &About) {
        let (s, r) = (app().scale, self.frame.room());
        let room = ((r.right - r.left) as f32 / s, (r.bottom - r.top) as f32 / s);
        let (w, h) = first_size(a, s, room);
        let more = 26.0 * (self.others % 6) as f32;
        let at = |free: f32, k: f32| (free * k + more).min(free).max(0.0);
        let n = |v: f32| (v * s).round() as i32;
        let _ = unsafe { SetWindowPos(self.frame.hwnd, None, r.left + n(at(room.0 - w, 0.5)), r.top + n(at(room.1 - h, 0.42)), n(w), n(h), SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    fn answer(&self, file: usize, a: Answer) {
        if file != self.file.get() {
            if let Answer::Copy(g, _) = a {
                let _ = unsafe { GlobalFree(Some(g)) };
            }
            return; // about a file that is not open any more
        }
        let s = app().scale;
        match a {
            Answer::Opened(Ok(a)) => {
                if a.pdf {
                    self.view.borrow_mut().side = a.sizes.len() > 1;
                }
                if !self.shown.get() {
                    self.place(&a);
                }
                // It gets its room as if it were there already, to know what to read first.
                let mut v = self.view.borrow_mut();
                let old = v.doc.replace(Doc::new(a, s));
                v.lay(s);
                let wishes = v.wishes(s);
                *self.next.borrow_mut() = std::mem::replace(&mut v.doc, old);
                drop(v);
                self.reader.want(wishes);
            }
            Answer::Opened(Err(t)) => self.fail(t),
            Answer::Read(shot) => {
                if let Some(mut d) = self.next.take() {
                    if shot.px.is_none() && !d.sheets.pdf {
                        return self.fail(Trouble::Broken);
                    }
                    d.take(shot);
                    let mut v = self.view.borrow_mut();
                    (v.doc, v.trouble, v.down) = (Some(d), None, 0.0);
                    v.lay(s);
                    drop(v);
                    self.settled();
                    return self.ask();
                }
                let mut v = self.view.borrow_mut();
                let Some(d) = &mut v.doc else { return };
                // A page that was read only in case it is needed does not change the picture.
                let seen = shot.wish.small || d.sheets.seen().contains(&shot.wish.sheet);
                d.take(shot);
                drop(v);
                if seen {
                    let _ = self.render();
                }
            }
            Answer::Folder(all) => {
                self.folder.replace(all);
                self.arrows();
                let _ = self.render();
            }
            Answer::Copy(g, size) => {
                if only_said(&format!("copy {} x {}", size.0, size.1)) || self.keep(g).is_err() {
                    let _ = unsafe { GlobalFree(Some(g)) };
                }
            }
        }
    }

    fn fail(&self, t: Trouble) {
        let mut v = self.view.borrow_mut();
        (v.doc, v.trouble) = (None, Some(t));
        drop(v);
        self.settled();
    }

    /// There is something to see of the new file.
    fn settled(&self) {
        let _ = unsafe { KillTimer(Some(self.frame.hwnd), LATE) };
        self.busy.set(false);
        self.view.borrow_mut().late = false;
        if self.shown.get() {
            let _ = self.render();
        }
        self.appear();
        self.reader.folder(&self.path.borrow());
    }

    /// Asks for what is missing in the window now.
    fn ask(&self) {
        let _ = unsafe { KillTimer(Some(self.frame.hwnd), REST) };
        if !self.busy.get() {
            let w = self.view.borrow_mut().wishes(app().scale);
            self.reader.want(w);
        }
    }

    /// The same as soon as the size has not changed for a moment.
    fn later(&self) {
        unsafe { SetTimer(Some(self.frame.hwnd), REST, 90, None) };
    }

    /// Changes what is seen. With `sharp` the size stays, so everything new can be read at once. `f` gets the middle of the
    /// window.
    fn change(&self, sharp: bool, f: impl FnOnce(&mut Sheets, (f64, f64)) -> bool) -> bool {
        let mut v = self.view.borrow_mut();
        let b = v.body(app().scale);
        let mid = ((b.right - b.left) as f64 / 2.0, (b.bottom - b.top) as f64 / 2.0);
        let was = v.doc.as_ref().map(|d| d.sheets.page());
        if !v.doc.as_mut().is_some_and(|d| f(&mut d.sheets, mid)) {
            return false;
        }
        if v.doc.as_ref().map(|d| d.sheets.page()) != was {
            v.follow();
        }
        drop(v);
        if sharp { self.ask() } else { self.later() }
        let _ = self.render();
        true
    }

    fn go(&self, dx: f64, dy: f64) -> bool {
        self.change(true, |s, _| s.go(dx, dy))
    }

    fn zoom(&self, f: impl FnOnce(&mut Sheets, (f64, f64))) {
        self.still();
        self.change(false, |s, mid| {
            f(s, mid);
            true
        });
    }

    /// Ends the scrolling that still goes on.
    fn still(&self) {
        self.glide.set((0.0, false));
        self.ticked.set(None);
        if let Some(p) = self.pace.get() {
            p.set(false);
        }
    }

    /// Scrolls so far, not at once but in a moment. `side` means the list of pages.
    fn scroll(&self, by: f64, side: bool) {
        let (left, was) = self.glide.get();
        self.glide.set((by + if was == side { left } else { 0.0 }, side));
        self.pace.get_or_init(|| Pace::new(self.frame.hwnd, STEP)).set(true);
    }

    /// One picture of the scrolling: a part of what is left, so that it ends gently.
    fn tick(&self) {
        let (left, side) = self.glide.get();
        let past = self.ticked.replace(Some(Instant::now())).map_or(0.016, |t| t.elapsed().as_secs_f64().min(0.05));
        let by = if left.abs() < 2.0 { left } else { (left * (1.0 - (-past / 0.045).exp())).abs().ceil() * left.signum() };
        self.glide.set((left - by, side));
        if !self.move_now(by, side) || left == by {
            self.still();
        }
        if let Some(p) = self.pace.get() {
            p.done();
        }
    }

    /// False when it is at the end.
    fn move_now(&self, by: f64, side: bool) -> bool {
        if !side {
            return self.go(0.0, by);
        }
        let mut v = self.view.borrow_mut();
        let to = (v.down + by as f32 / app().scale).clamp(0.0, v.lowest());
        let moved = std::mem::replace(&mut v.down, to) != to;
        drop(v);
        if moved {
            self.ask();
            let _ = self.render();
        }
        moved
    }

    /// `x` and `y` are on the screen.
    fn wheel(&self, by: i32, x: i32, y: i32, ctrl: bool, across: bool) {
        let (s, p) = (app().scale, self.frame.corner());
        let (x, y, far) = ((x - p.0) as f32, (y - p.1) as f32, by as f64 / 120.0);
        let v = self.view.borrow();
        let (b, side) = (v.body(s), x < v.left() * s);
        drop(v);
        let by = -far * 100.0 * s as f64;
        if ctrl {
            self.zoom(|s, _| s.zoom_to(s.zoom * 1.2f64.powf(far), (x - b.left) as f64, (y - b.top) as f64));
        } else if across {
            self.go(-by, 0.0);
        } else if far.fract() == 0.0 {
            self.scroll(by, side);
        } else {
            self.move_now(by.round(), side); // a touchpad sends small steps that are smooth already
        }
    }

    fn run(&self, z: Zone) {
        match z {
            Zone::Close => unsafe { PostQuitMessage(0) },
            Zone::Mini => own::minimise(self),
            Zone::Grow => self.frame.zoom(),
            Zone::Side => {
                let mut v = self.view.borrow_mut();
                v.side = !v.side;
                v.lay(app().scale);
                v.follow();
                drop(v);
                self.ask();
                let _ = self.render();
            }
            Zone::Back => self.flip(-1),
            Zone::Next => self.flip(1),
            Zone::Less | Zone::More => self.zoom(|s, mid| s.step(z == Zone::More, mid.0, mid.1)),
            Zone::Turn => self.zoom(|s, _| s.turn(1)),
            Zone::Open | Zone::Folder => self.hand_over(z == Zone::Open),
            Zone::Page(i) => {
                self.still();
                self.change(true, |s, _| s.show(i));
            }
            Zone::Scroll => {}
        }
    }

    /// Windows' own list of programs for this file, or its folder in Explorer. Both can take long, so not here.
    fn hand_over(&self, open: bool) {
        if only_said(if open { "open with" } else { "show in folder" }) {
            return;
        }
        let (p, me) = (HSTRING::from(self.path.borrow().as_path()), self.frame.hwnd.0 as isize);
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let _ = AllowSetForegroundWindow(ASFW_ANY);
            if open {
                let _ = SHOpenWithDialog(Some(HWND(me as *mut _)), &OPENASINFO { pcszFile: PCWSTR(p.as_ptr()), pcszClass: PCWSTR::null(), oaifInFlags: OAIF_EXEC });
            } else {
                let mut id = std::ptr::null_mut();
                if SHParseDisplayName(&p, None, &mut id, 0, None).is_ok() {
                    let _ = SHOpenFolderAndSelectItems(id, None, 0);
                    CoTaskMemFree(Some(id as *const _));
                }
            }
            CoUninitialize();
        });
    }

    /// Reads the picture, or the page that is seen, for the clipboard.
    fn copy(&self) {
        const MOST: f64 = 32e6; // pixels
        let v = self.view.borrow();
        let Some(d) = v.doc.as_ref().filter(|_| !self.busy.get()) else { return };
        let i = d.sheets.page();
        let (w, h) = d.sheets.natural(i);
        let k = if d.sheets.pdf { 2.0 / app().scale as f64 } else { 1.0 };
        let k = k.min((MOST / (w * h)).sqrt());
        self.reader.copy(Wish::all(i, (((w * k).round() as u32).max(1), ((h * k).round() as u32).max(1)), false), d.sheets.pose);
    }

    /// Puts it on the clipboard, which owns it from then on.
    fn keep(&self, g: HGLOBAL) -> Result<()> {
        const CF_DIB: u32 = 8;
        unsafe {
            OpenClipboard(Some(self.frame.hwnd))?;
            let r = EmptyClipboard().and_then(|_| SetClipboardData(CF_DIB, Some(HANDLE(g.0))));
            let _ = CloseClipboard();
            r.map(|_| ())
        }
    }

    fn key(&self, k: VIRTUAL_KEY) -> bool {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let v = self.view.borrow();
        let (s, b) = (app().scale as f64, v.body(app().scale));
        let (pdf, wide, most) = (v.pdf(), v.doc.as_ref().is_some_and(|d| d.sheets.moves().0), (b.bottom - b.top) as f64 * 0.9);
        drop(v);
        if down(VK_CONTROL) {
            match k {
                VK_W => self.run(Zone::Close),
                VK_OEM_PLUS | VK_ADD => self.run(Zone::More),
                VK_OEM_MINUS | VK_SUBTRACT => self.run(Zone::Less),
                VK_0 | VK_NUMPAD0 => self.zoom(|s, _| s.fit()),
                VK_1 | VK_NUMPAD1 => self.zoom(|s, mid| s.zoom_to(1.0, mid.0, mid.1)),
                VK_C => self.copy(),
                _ => return false,
            }
            return true;
        }
        let on = matches!(k, VK_RIGHT | VK_NEXT);
        match k {
            VK_ESCAPE => self.run(Zone::Close),
            VK_R => self.zoom(|s, _| s.turn(if down(VK_SHIFT) { 3 } else { 1 })),
            VK_UP => self.scroll(-60.0 * s, false),
            VK_DOWN => self.scroll(60.0 * s, false),
            // While there is more at the sides than fits, the arrows move it.
            VK_LEFT | VK_RIGHT if wide => drop(self.go(if on { 60.0 * s } else { -60.0 * s }, 0.0)),
            VK_LEFT | VK_RIGHT if pdf => {
                self.still();
                self.change(true, |s, _| s.page().checked_add_signed(if on { 1 } else { -1 }).is_some_and(|i| s.show(i)));
            }
            VK_PRIOR | VK_NEXT if pdf => self.scroll(if on { most } else { -most }, false),
            VK_LEFT | VK_RIGHT | VK_PRIOR | VK_NEXT => self.flip(if on { 1 } else { -1 }),
            VK_SPACE => self.scroll(if down(VK_SHIFT) { -most } else { most }, false),
            VK_HOME | VK_END => {
                self.still();
                self.go(0.0, if k == VK_HOME { -1e12 } else { 1e12 });
            }
            _ => return false,
        }
        true
    }

    /// Follows the mouse with the bar for scrolling. `y` is from the top of the window.
    fn pull(&self, y: f32) {
        let (to, at) = (self.view.borrow().size.1 - CORNER, y - self.grab.get());
        self.change(true, |s, _| s.go_to(thumb_to(s.bar(), BAR + 5.0, to, at)));
    }

    fn press(&self, x: i32, y: i32, twice: bool) {
        let s = app().scale;
        let (lx, ly) = (x as f32 / s, y as f32 / s);
        let mut v = self.view.borrow_mut();
        let z = v.zone_at(lx, ly);
        (v.pressed, v.tip) = (z, None);
        let (body, high) = (v.body(s), v.size.1);
        let bar = v.doc.as_ref().map(|d| thumb(d.sheets.bar(), BAR + 5.0, high - CORNER));
        drop(v);
        if let (Some(Zone::Scroll), Some((a, b))) = (z, bar) {
            // Beside the bar it jumps there, with its middle under the mouse.
            self.grab.set(if ly >= a && ly < b { ly - a } else { (b - a) / 2.0 });
            self.still();
            unsafe { SetCapture(self.frame.hwnd) };
            self.pull(ly);
        } else if z.is_none() && x as f32 >= body.left && y as f32 >= body.top {
            if twice {
                let (x, y) = ((x as f32 - body.left) as f64, (y as f32 - body.top) as f64);
                return self.zoom(|s, _| if !s.fit { s.fit() } else { s.zoom_to(if s.zoom > 0.99 { 2.0 * s.zoom } else { 1.0 }, x, y) });
            }
            self.still();
            self.drag.set(Some((x, y)));
            unsafe { SetCapture(self.frame.hwnd) };
        }
        let _ = self.render();
    }

    /// What is shown and where everything is on the screen, for the tests. No names of files.
    fn describe(&self) -> String {
        let (s, p, v) = (app().scale, self.frame.corner(), self.view.borrow());
        let at = |v: f32, from: i32| from + v.round() as i32;
        let mut t = format!("trouble={:?} active={} beside={:?} side={} tip={:?} loading={}\n", v.trouble, self.frame.active.get(), v.beside, v.listed(), v.tip, self.busy.get());
        if let Some(d) = &v.doc {
            let all = d.shots.iter().chain(&d.small).filter(|o| o.px.is_some());
            let bytes: u64 = all.map(|o| o.wish.part[2] as u64 * o.wish.part[3] as u64 * 4).sum();
            let k = &d.sheets;
            let sharp = k.wishes(&d.shots.iter().map(|o| o.wish).collect::<Vec<_>>()).is_empty();
            t += &format!("pdf={} about={} page={} zoom={:.3} fit={} turns={} read={} small={} sharp={sharp} bytes={bytes}\n", k.pdf, v.about(), k.page() + 1, k.zoom, k.fit, k.pose.turns, d.shots.len(), d.small.len());
            let b = v.body(s);
            for i in k.seen() {
                let a = k.place(i);
                let (x, y) = (b.left + a.x as f32, b.top + a.y as f32);
                t += &format!("sheet={} | {} {} {} {}\n", i + 1, at(x, p.0), at(y, p.1), at(x + a.w as f32, p.0), at(y + a.h as f32, p.1));
            }
        }
        for (z, r) in v.zones() {
            t += &format!("{z:?} | {} {} {} {}\n", at(r.left * s, p.0), at(r.top * s, p.1), at(r.right * s, p.0), at(r.bottom * s, p.1));
        }
        t
    }
}

/// A number for a file, to see on another window whether it shows the same one.
fn mark(p: &Path) -> usize {
    let mut h = DefaultHasher::new();
    p.to_string_lossy().to_lowercase().hash(&mut h);
    h.finish() as usize | 1
}

/// Asks for a file with Windows' own window.
fn ask() -> Option<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER).ok()?;
        let kinds = wide(&KINDS.iter().chain(&["pdf"]).map(|k| format!("*.{k}")).collect::<Vec<_>>().join(";"));
        d.SetFileTypes(&[COMDLG_FILTERSPEC { pszName: w!("Pictures and PDFs"), pszSpec: PCWSTR(kinds.as_ptr()) }, COMDLG_FILTERSPEC { pszName: w!("All files"), pszSpec: w!("*.*") }]).ok()?;
        d.Show(None).ok()?; // an error is Cancel
        let p = d.GetResult().ok()?.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = HSTRING::from_wide(p.as_wide());
        CoTaskMemFree(Some(p.0.cast()));
        Some(s.to_os_string().into())
    }
}

/// How far the wheel was turned, with everything that waits already, so that it cannot get ahead of the pictures.
fn turned(h: HWND, m: u32, w: WPARAM) -> i32 {
    let by = |w: WPARAM| (w.0 >> 16) as i16 as i32;
    let (mut all, mut msg) = (by(w), MSG::default());
    while unsafe { PeekMessageW(&mut msg, Some(h), m, m, PM_REMOVE) }.as_bool() {
        all += by(msg.wParam);
    }
    all
}

struct Shell(Rc<Preview>);

impl Win for Shell {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let me = &self.0;
        if let Some(r) = own::msg(&**me, h, m, w, l) {
            return r;
        }
        let s = app().scale;
        let zone = |l: LPARAM| me.view.borrow().zone_at(lo(l) as f32 / s, hi(l) as f32 / s);
        unsafe {
            match m {
                READY => me.answer(w.0, Reader::take(l)),
                STEP => me.tick(),
                WM_TIMER if w.0 == REST => me.ask(),
                WM_TIMER => {
                    let _ = KillTimer(Some(h), LATE);
                    me.view.borrow_mut().late = true;
                    let _ = me.render();
                    me.appear();
                }
                WM_MOUSEMOVE if me.mouse.replace(l.0) == l.0 => {}
                WM_MOUSEMOVE => {
                    if let Some((x, y)) = me.drag.get() {
                        me.drag.set(Some((lo(l), hi(l))));
                        me.go((x - lo(l)) as f64, (y - hi(l)) as f64);
                    } else if GetCapture() == h {
                        me.pull(hi(l) as f32 / s);
                    } else {
                        let z = zone(l);
                        let was = std::mem::replace(&mut me.view.borrow_mut().hover, z);
                        if was != z {
                            me.view.borrow_mut().tip = None;
                            let _ = me.render();
                            let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE | TME_HOVER, hwndTrack: h, dwHoverTime: 600 });
                        }
                    }
                }
                WM_MOUSEHOVER => {
                    let mut v = me.view.borrow_mut();
                    let tip = v.hover.filter(|z| z.sign().is_some() && v.pressed.is_none());
                    v.tip = tip;
                    drop(v);
                    if tip.is_some() {
                        let _ = me.render();
                    }
                }
                WM_MOUSELEAVE => {
                    let mut v = me.view.borrow_mut();
                    let was = v.hover.take();
                    v.tip = None;
                    drop(v);
                    if was.is_some() {
                        let _ = me.render();
                    }
                }
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => me.press(lo(l), hi(l), m == WM_LBUTTONDBLCLK),
                WM_LBUTTONUP => {
                    let z = me.view.borrow_mut().pressed.take();
                    if me.drag.take().is_some() || z == Some(Zone::Scroll) {
                        let _ = ReleaseCapture();
                    } else if let Some(z) = z.filter(|z| zone(l) == Some(*z)) {
                        me.run(z);
                    }
                    let _ = me.render();
                }
                WM_CAPTURECHANGED => {
                    me.drag.take();
                    let mut v = me.view.borrow_mut();
                    v.pressed = v.pressed.filter(|z| *z != Zone::Scroll);
                }
                WM_SETCURSOR if me.drag.get().is_some() && me.view.borrow().doc.as_ref().is_some_and(|d| d.sheets.moves() != (false, false)) => {
                    SetCursor(LoadCursorW(None, IDC_SIZEALL).ok());
                }
                WM_MOUSEWHEEL => me.wheel(turned(h, m, w), lo(l), hi(l), w.0 & 8 != 0, w.0 & 4 != 0),
                WM_MOUSEHWHEEL => me.wheel(turned(h, m, w), lo(l), hi(l), false, true),
                WM_KEYDOWN => return me.key(VIRTUAL_KEY(w.0 as u16)).then_some(LRESULT(0)),
                WM_DROPFILES => {
                    let files = HDROP(w.0 as *mut _);
                    let mut name = vec![0u16; DragQueryFileW(files, 0, None) as usize + 1];
                    let n = DragQueryFileW(files, 0, Some(&mut name)) as usize;
                    DragFinish(files);
                    if n > 0 {
                        me.open(HSTRING::from_wide(&name[..n]).to_os_string().into());
                        let _ = me.render();
                        let _ = SetForegroundWindow(h);
                    }
                }
                WM_SETTINGCHANGE | WM_THEMECHANGED => {
                    let _ = me.show(); // light or dark
                    return None;
                }
                WM_CLOSE => PostQuitMessage(0),
                crate::COMMAND if w.0 == 0 => drop(std::fs::write(cfg::dir().join("preview.txt"), me.describe())),
                crate::COMMAND => {}
                _ => return None,
            }
        }
        Some(LRESULT(0))
    }
}

/// The whole program behind "lumra preview". Without a file it asks for one.
pub fn run(file: Option<&str>) -> Result<()> {
    unsafe { OleInitialize(None)? };
    let Some(p) = file.map(PathBuf::from).or_else(ask) else { return Ok(()) };
    let p = std::path::absolute(&p).unwrap_or(p);
    let open: Vec<HWND> = PREVIEW.windows().collect();
    if let Some(h) = open.iter().find(|h| unsafe { GetPropW(**h, FILE) }.0 as usize == mark(&p)) {
        own::front(*h);
        return Ok(());
    }
    let frame = Frame::new(&PREVIEW, FIRST.0, FIRST.1, Some(LEAST))?;
    let me = Rc::new(Preview {
        reader: Reader::new(frame.hwnd),
        view: RefCell::new(View { size: frame.size(), ..Default::default() }),
        frame,
        busy: Default::default(),
        next: Default::default(),
        path: Default::default(),
        folder: Default::default(),
        file: Default::default(),
        others: open.len(),
        shown: Default::default(),
        mouse: Cell::new(-1),
        drag: Default::default(),
        grab: Default::default(),
        glide: Default::default(),
        ticked: Default::default(),
        pace: Default::default(),
    });
    attach(me.frame.hwnd, Rc::new(Shell(me.clone())));
    unsafe { DragAcceptFiles(me.frame.hwnd, true) };
    // The window appears with the picture in it, or a little later without one.
    me.open(p);
    me.frame.stay();
    end(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::reader::tests::{Folder, apart, com, made, opened, write};

    const S: f32 = 1.25;

    fn about(pdf: bool, sizes: &[(f64, f64)]) -> About {
        About { pdf, sizes: sizes.to_vec(), pose: Default::default() }
    }

    #[test]
    fn a_window_starts_as_large_as_the_picture() {
        let room = (1536.0, 800.0);
        assert_eq!(first_size(&about(false, &[(1000.0, 500.0)]), S, room), (800.0, 452.0));
        assert_eq!(first_size(&about(false, &[(16.0, 16.0)]), S, room), LEAST);
        let (w, h) = first_size(&about(false, &[(8000.0, 6000.0)]), S, room);
        assert_eq!(h, 720.0);
        assert!((w / (h - BAR) - 8.0 / 6.0).abs() < 0.01, "{w} x {h}");
        // a page as wide as it is, and the list only where there is more than one
        assert_eq!(first_size(&about(true, &[(794.0, 1123.0)]), S, room), (826.0, 720.0));
        assert_eq!(first_size(&about(true, &[(794.0, 1123.0); 3]), S, room), (826.0 + SIDE, 720.0));
    }

    #[test]
    fn the_bar_for_scrolling_goes_from_end_to_end() {
        assert_eq!(thumb((0.0, 0.5), 10.0, 110.0), (10.0, 60.0));
        assert_eq!(thumb((0.5, 1.0), 10.0, 110.0), (60.0, 110.0));
        assert_eq!(thumb((0.0, 1.0), 10.0, 110.0), (10.0, 110.0));
        let long = |at: f64| (at, at + 0.001); // it is not as short as that
        assert_eq!(thumb(long(0.999), 10.0, 110.0), (86.0, 110.0));
        for at in [0.0, 0.3, 0.8, 0.999] {
            let (a, _) = thumb(long(at), 10.0, 110.0);
            assert!((thumb_to(long(at), 10.0, 110.0, a) - at).abs() < 1e-3, "{at}");
        }
        assert_eq!(thumb_to((0.2, 0.7), 10.0, 110.0, 500.0), 0.5);
    }

    #[test]
    fn new_pixels_take_the_place_of_old_ones() {
        let shot = |w: Wish| Shot { wish: w, px: None };
        let mut d = Doc::new(about(true, &[(800.0, 1000.0); 4]), S);
        let all = Wish::all(1, (400, 500), false);
        let part = |x: u32| Wish { sheet: 1, size: (1600, 2000), part: [x, 0, 100, 100], small: false };
        d.take(shot(all));
        d.take(shot(Wish::all(2, (400, 500), false)));
        d.take(shot(part(0)));
        d.take(shot(part(50)));
        assert_eq!(d.shots.iter().map(|o| o.wish).collect::<Vec<_>>(), [all, Wish::all(2, (400, 500), false), part(50)]);
        d.take(shot(Wish::all(1, (800, 1000), false)));
        assert_eq!(d.shots.len(), 2);
        d.take(shot(Wish::all(1, (80, 100), true)));
        assert_eq!((d.shots.len(), d.small.len()), (2, 1));
    }

    #[test]
    fn the_buttons_lie_beside_each_other() {
        for (pdf, side) in [(false, false), (true, false), (true, true)] {
            let mut v = View { size: LEAST, side, beside: (true, false), doc: Some(Doc::new(about(pdf, &[(800.0, 1000.0); 9]), S)), ..Default::default() };
            v.lay(S);
            let mut all: Vec<_> = v.zones().into_iter().filter(|z| z.1.top < BAR && z.0 != Zone::Scroll).map(|z| z.1).collect();
            all.sort_by(|a, b| a.left.total_cmp(&b.left));
            assert!(all.windows(2).all(|p| p[0].right <= p[1].left), "{pdf} {side}");
            assert!(all.last().unwrap().right <= LEAST.0);
            let less = v.zones().into_iter().find(|z| z.0 == Zone::Less).unwrap().1;
            assert_eq!(v.zone_at(less.left + 1.0, 20.0), Some(Zone::Less));
            assert_eq!(v.zone_at(400.0, 200.0), None);
        }
        // the first picture of a folder has nothing before it
        let v = View { size: LEAST, beside: (false, true), doc: Some(Doc::new(about(false, &[(800.0, 1000.0)]), S)), ..Default::default() };
        let back = v.zones().into_iter().find(|z| z.0 == Zone::Back).unwrap().1;
        assert_eq!((v.zone_at(back.left + 1.0, 20.0), v.zone_at(back.right + 1.0, 20.0)), (None, Some(Zone::Next)));
    }

    #[test]
    fn the_list_follows_the_page() {
        let mut v = View { size: (900.0, 600.0), side: true, doc: Some(Doc::new(about(true, &[(800.0, 1000.0); 40]), S)), ..Default::default() };
        v.lay(S);
        assert_eq!(v.cells().first().map(|c| c.0), Some(0));
        v.doc.as_mut().unwrap().sheets.show(20);
        v.follow();
        let cell = v.cells().into_iter().find(|c| c.0 == 20).unwrap().1;
        assert!(cell.top >= BAR && cell.bottom <= 600.0, "{} {}", cell.top, cell.bottom);
        let w = v.wishes(S);
        assert_eq!(w.iter().filter(|w| w.small).count(), v.cells().len());
        assert!(w.iter().any(|w| !w.small && w.sheet == 20));
        v.doc.as_mut().unwrap().sheets.show(39);
        v.follow();
        assert_eq!(v.down, v.lowest());
        v.doc.as_mut().unwrap().sheets.show(0);
        v.follow();
        assert_eq!(v.down, 0.0);
    }

    #[test]
    fn the_same_file_is_the_same_in_capitals() {
        assert_eq!(mark(Path::new("C:\\a\\Photo.JPG")), mark(Path::new("c:\\A\\photo.jpg")));
        assert_ne!(mark(Path::new("C:\\a\\1.jpg")), mark(Path::new("C:\\a\\2.jpg")));
        assert_ne!(mark(Path::new("")), 0);
    }

    /// A made-up photo: hills in the evening.
    fn photo(w: u32, h: u32) -> impl Fn(u32, u32) -> u32 {
        move |x, y| {
            let (u, v) = (x as f32 / w as f32, y as f32 / h as f32);
            let mix = |a: [f32; 3], b: [f32; 3], k: f32| [0, 1, 2].map(|i| a[i] + (b[i] - a[i]) * k.clamp(0.0, 1.0));
            let mut c = mix([0.16, 0.24, 0.50], [0.98, 0.66, 0.42], v / 0.62);
            c = mix(c, [1.0, 0.95, 0.78], (0.055 - (u - 0.68).hypot((v - 0.42) * h as f32 / w as f32)) * 90.0);
            for (i, (base, high, of)) in [(0.56, 0.10, 5.0), (0.68, 0.09, 8.0), (0.82, 0.07, 11.0f32)].into_iter().enumerate() {
                let top = base + high * ((u * of + i as f32 * 1.7).sin() * 0.6 + (u * of * 2.3).sin() * 0.3);
                if v > top {
                    c = mix([0.42, 0.34, 0.50], [0.07, 0.12, 0.20], i as f32 / 2.0 + (v - top) * 0.5);
                }
            }
            let c = c.map(|c| (c * 255.0) as u32);
            0xff00_0000 | c[0] << 16 | c[1] << 8 | c[2]
        }
    }

    /// With LUMRA_PREVIEW set, a picture of the window is written there (PPM): photos, PDFs and messages, light and dark.
    #[test]
    fn every_state_can_be_drawn() {
        apart("preview::tests::every_state_can_be_drawn", draw);
    }

    fn draw() {
        com();
        let g = Gfx::new().unwrap();
        g.use_font("Inter");
        let d = Folder::new("states");
        let (pic, pages, one) = (d.0.join("a.png"), d.0.join("b.pdf"), d.0.join("c.pdf"));
        write(&pic, &GUID_ContainerFormatPng, 1600, 1100, None, photo(1600, 1100)).unwrap();
        std::fs::write(&pages, made(&[(612, 792), (792, 612), (612, 792), (612, 792), (612, 792)])).unwrap();
        std::fs::write(&one, made(&[(420, 300)])).unwrap();
        let size = (760.0, 560.0);
        let view = |p: &Path, name: &str, f: &dyn Fn(&mut View)| {
            let (file, a) = opened(p).unwrap();
            let mut v = View { size, name: name.into(), side: a.pdf && a.sizes.len() > 1, doc: Some(Doc::new(a, S)), ..Default::default() };
            v.lay(S);
            f(&mut v);
            v.follow();
            for w in v.wishes(S) {
                v.doc.as_mut().unwrap().take(file.read(&w));
            }
            v
        };
        let states = [
            view(&pic, "Evening above the hills.png", &|v| (v.beside, v.hover) = ((true, true), Some(Zone::More))),
            view(&pic, "Evening above the hills, a photo with a very long name.png", &|v| {
                v.beside = (false, true);
                v.doc.as_mut().unwrap().sheets.zoom_to(1.6, 500.0, 300.0);
                (v.hover, v.tip) = (Some(Zone::Folder), Some(Zone::Folder));
            }),
            view(&pages, "A report.pdf", &|v| {
                let d = &mut v.doc.as_mut().unwrap().sheets;
                d.show(1);
                d.go(0.0, 60.0);
                v.hover = Some(Zone::Page(0));
            }),
            view(&one, "A card.pdf", &|v| {
                let d = &mut v.doc.as_mut().unwrap().sheets;
                d.turn(1);
                d.zoom_to(3.0, 400.0, 300.0);
            }),
            View { size, name: "Holiday.png".into(), trouble: Some(Trouble::Broken), ..Default::default() },
            View { size, name: "Letter.pdf".into(), trouble: Some(Trouble::Password), beside: (true, true), ..Default::default() },
        ];
        let (w, h) = ((size.0 * S) as i32 + 16, (size.1 * S) as i32 + 16);
        let pic = g
            .sprite(w * 3, h * 4, |rt| unsafe {
                for (row, light) in [true, false].into_iter().enumerate() {
                    for (i, v) in states.iter().enumerate() {
                        let (x, y) = ((i as i32 % 3 * w) as f32, ((row * 2 + i / 3) as i32 * h) as f32);
                        rt.SetTransform(&Matrix3x2::translation(x, y));
                        rt.FillRectangle(&rect(0.0, 0.0, w as f32, h as f32), &brush(rt, if light { rgba(0.55, 0.62, 0.72, 1.0) } else { rgba(0.10, 0.12, 0.20, 1.0) })?);
                        rt.SetTransform(&Matrix3x2::translation(x + 8.0, y + 8.0));
                        paint(&g, rt, S, light, i != 3, false, v)?;
                    }
                }
                Ok(())
            })
            .unwrap();
        assert!(pic.pixels().iter().any(|p| *p != 0));
        if let Some(p) = std::env::var_os("LUMRA_PREVIEW") {
            let mut out = format!("P6 {} {} 255\n", pic.width() as i32 + 2, pic.height() as i32 + 2).into_bytes();
            out.extend(pic.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(p, out).unwrap();
        }
    }
}
