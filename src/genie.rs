//! The genie: a window that is minimised bends into its icon in the dock and comes back out of it, as on a Mac.
//! Windows' compositor does the drawing: it gets one picture of the window and shows it as a stack of pieces, each bent a
//! little more than the one above. This process only says where the pieces go, all in the same moment, and keeps the
//! picture no longer than the way takes. It needs no graphics device.
use crate::{
    app::app,
    apps,
    pace::Pace,
    side::Side,
    switcher, trace, win,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    collections::HashMap,
    rc::Rc,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::Common::D2D_RECT_F, DirectComposition::*, Dwm::*, Gdi::*},
        Storage::Xps::*,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};
use windows_numerics::Matrix4x4;

const STEP: u32 = WM_APP + 2; // the next screen refresh, see pace.rs
const ASKED: u32 = WM_APP + 3; // a window was minimised without us
const MS: f32 = 400.0; // from the window's place into the icon
const PIECES: usize = 32;
const LEVELS: usize = 6; // of the picture, each half as wide as the one before
const GAP: usize = 2; // pixels beside each of them
const START: f32 = 0.07; // the first bit of the way is too small to see, so it would only look like waiting

#[derive(Clone, Copy, Debug, PartialEq)]
struct Area {
    l: f32,
    t: f32,
    r: f32,
    b: f32,
}
impl From<RECT> for Area {
    fn from(r: RECT) -> Self {
        Self { l: r.left as f32, t: r.top as f32, r: r.right as f32, b: r.bottom as f32 }
    }
}

fn mix(a: f32, b: f32, k: f32) -> f32 {
    a + (b - a) * k
}
/// Starts and ends gently.
fn soft(k: f32) -> f32 {
    let k = k.clamp(0.0, 1.0);
    k * k * (3.0 - 2.0 * k)
}

/// The same place, turned so that the dock is below. All curves are made for that.
fn turned(a: Area, side: Side) -> Area {
    match side {
        Side::Bottom => a,
        Side::Left => Area { l: a.t, t: -a.r, r: a.b, b: -a.l },
        Side::Right => Area { l: a.t, t: a.l, r: a.b, b: a.r },
    }
}

/// Where a line of the window is on its way: its height on the screen and its two ends. `v` is 0 for the top line and 1 for
/// the bottom one, `p` goes from 0, at its place, to 1, in the icon. First the lower end reaches for the icon and the sides
/// bend, then everything slides down between them.
fn line(from: &Area, icon: &Area, p: f32, v: f32) -> (f32, f32, f32) {
    let (reach, slide) = (soft(p / 0.5), soft((p - 0.12) / 0.88));
    let goal = (icon.t + icon.b) / 2.0;
    let y = mix(mix(from.t, goal, slide), mix(from.b, goal, reach), v);
    let bend = soft((y - from.t) / (goal - from.t).max(1.0)) * reach;
    (y, mix(from.l, icon.l, bend), mix(from.r, icon.r, bend))
}

/// Puts the lines `s0` to `s1` of a picture this wide between two lines on the screen, each with its height and its ends.
/// The sides stay straight and meet those of the next piece. Things further "away" are smaller, that makes the slant.
fn fit(wide: f32, (s0, s1): (f32, f32), a: (f32, f32, f32), b: (f32, f32, f32)) -> Matrix4x4 {
    let (w0, w1) = (wide / (a.2 - a.1).max(1.0), wide / (b.2 - b.1).max(1.0));
    let along = |v0: f32, v1: f32| {
        let k = (v1 - v0) / (s1 - s0);
        (k, v0 - s0 * k)
    };
    let ((m21, m41), (m22, m42), (m24, m44)) = (along(a.1 * w0, b.1 * w1), along(a.0 * w0, b.0 * w1), along(w0, w1));
    Matrix4x4 { M11: 1.0, M21: m21, M22: m22, M24: m24, M33: 1.0, M41: m41, M42: m42, M44: m44, ..Default::default() }
}

/// Piece `i` of all: which part of the window's picture it shows and how that lies on the screen, counted from `corner`.
/// Towards a dock at the left or right the pieces are not lines but columns, and the first is the one furthest from it.
fn piece(side: Side, size: (f32, f32), (from, to): (Area, Area), corner: (f32, f32), p: f32, i: usize) -> (D2D_RECT_F, Matrix4x4) {
    let upright = side.upright();
    let (wide, high) = if upright { (size.1, size.0) } else { size };
    let (from, to) = (turned(from, side), turned(to, side));
    let row = |i: usize| {
        let (y, a, b) = line(&from, &to, p, i as f32 / PIECES as f32);
        match side {
            Side::Bottom => (y - corner.1, a - corner.0, b - corner.0),
            Side::Left => (-y - corner.0, a - corner.1, b - corner.1),
            Side::Right => (y - corner.0, a - corner.1, b - corner.1),
        }
    };
    let (a, b) = (row(i), row(i + 1));
    let (s0, s1) = (high * i as f32 / PIECES as f32, high * (i + 1) as f32 / PIECES as f32);
    let tall = if side == Side::Left { a.0 - b.0 } else { b.0 - a.0 };
    // Each piece reaches a little under the next one, or their soft edges would let the desktop shine through.
    let more = if tall > 0.05 { (2.0 * (s1 - s0) / tall).min(s1 - s0) } else { 0.0 };
    let cut = match side {
        _ if tall <= 0.05 => D2D_RECT_F::default(),
        Side::Bottom => D2D_RECT_F { left: 0.0, top: s0, right: wide, bottom: s1 + more },
        Side::Left => D2D_RECT_F { left: high - s1 - more, top: 0.0, right: high - s0, bottom: wide },
        Side::Right => D2D_RECT_F { left: s0, top: 0.0, right: s1 + more, bottom: wide },
    };
    let at = |s: f32| if side == Side::Left { high - s } else { s };
    let m = fit(wide, (at(s0), at(s1)), a, b);
    (cut, if upright { swapped(&m) } else { m })
}

/// `piece`, for the level of the picture that fits.
fn shown(side: Side, size: (f32, f32), way: (Area, Area), corner: (f32, f32), p: f32, i: usize) -> (D2D_RECT_F, Matrix4x4) {
    let wide = if side.upright() { size.1 } else { size.0 };
    let (at, n) = levels(wide as usize)[level(side, wide, way, p, i)];
    let size = if side.upright() { (size.0, n as f32) } else { (n as f32, size.1) };
    moved(piece(side, size, way, corner, p, i), at as f32, side.upright())
}

/// Which level of the picture piece `i` should use: the one that is at most twice as wide as the piece on the screen. With a
/// wider one the compositor would skip whole columns, and the edges and letters would flicker between black and white.
fn level(side: Side, wide: f32, (from, to): (Area, Area), p: f32, i: usize) -> usize {
    let (_, l, r) = line(&turned(from, side), &turned(to, side), p, (i as f32 + 0.5) / PIECES as f32);
    ((wide / (r - l).max(1.0)).log2() + 0.01).clamp(0.0, LEVELS as f32 - 1.0) as usize
}

/// The same place on the screen for a picture that starts `by` pixels further, to the right or, `upright`, further down.
fn moved((cut, m): (D2D_RECT_F, Matrix4x4), by: f32, upright: bool) -> (D2D_RECT_F, Matrix4x4) {
    let (x, y) = if upright { (0.0, by) } else { (by, 0.0) };
    let cut = if cut.right > cut.left { D2D_RECT_F { left: cut.left + x, top: cut.top + y, right: cut.right + x, bottom: cut.bottom + y } } else { cut };
    (cut, Matrix4x4 { M41: m.M41 - x * m.M11 - y * m.M21, M42: m.M42 - x * m.M12 - y * m.M22, M44: m.M44 - x * m.M14 - y * m.M24, ..m })
}

/// Where each level starts and how wide it is, for a picture this wide.
fn levels(wide: usize) -> [(usize, usize); LEVELS] {
    let (mut at, mut n) = (GAP, wide);
    std::array::from_fn(|_| {
        let one = (at, n);
        at += n + 2 * GAP;
        n = n.div_ceil(2);
        one
    })
}

/// The mean of two pixels.
fn mean(a: u32, b: u32) -> u32 {
    (a & b) + (((a ^ b) & 0xfefe_fefe) >> 1)
}

/// Writes all levels of a picture side by side, or `upright` one below the other. `line` is the length of a line there.
/// The outermost pixels of each are repeated beside it, because the compositor mixes neighbours.
fn spread(all: &[u32], wide: usize, upright: bool, out: &mut [u32], line: usize) {
    let high = all.len() / wide;
    let at = levels(if upright { high } else { wide });
    if !upright {
        for (row, out) in all.chunks_exact(wide).zip(out.chunks_exact_mut(line)) {
            out[at[0].0..][..wide].copy_from_slice(row);
            for w in at.windows(2) {
                let (big, small) = out.split_at_mut(w[1].0);
                let big = &big[w[0].0..][..w[0].1];
                for (s, two) in small.iter_mut().zip(big.chunks(2)) {
                    *s = mean(two[0], two[two.len() - 1]);
                }
            }
            for (l, n) in at {
                let (a, b) = (out[l], out[l + n - 1]);
                out[l - GAP..l].fill(a);
                out[l + n..][..GAP].fill(b);
            }
        }
        return;
    }
    for (y, row) in all.chunks_exact(wide).enumerate() {
        out[(at[0].0 + y) * line..][..wide].copy_from_slice(row);
    }
    for w in at.windows(2) {
        let (big, small) = out.split_at_mut(w[1].0 * line);
        for y in 0..w[1].1 {
            let row = |y: usize| &big[(w[0].0 + y.min(w[0].1 - 1)) * line..][..wide];
            for ((s, a), b) in small[y * line..][..wide].iter_mut().zip(row(2 * y)).zip(row(2 * y + 1)) {
                *s = mean(*a, *b);
            }
        }
    }
    for (t, n) in at {
        for g in 1..=GAP {
            out.copy_within(t * line..t * line + wide, (t - g) * line);
            out.copy_within((t + n - 1) * line..(t + n - 1) * line + wide, (t + n - 1 + g) * line);
        }
    }
}

/// The same with x and y exchanged, in the picture and on the screen.
fn swapped(m: &Matrix4x4) -> Matrix4x4 {
    Matrix4x4 { M11: m.M22, M12: m.M21, M14: m.M24, M21: m.M12, M22: m.M11, M24: m.M14, M41: m.M42, M42: m.M41, ..*m }
}

/// Where a minimised window belongs, as Windows wrote it down, cut to the size of its picture: around that is an invisible
/// border on three sides. `area` is the part of the screen for windows.
fn home(normal: RECT, large: bool, area: RECT, size: SIZE) -> RECT {
    if large {
        return area;
    }
    let left = normal.left + area.left + (normal.right - normal.left - size.cx) / 2;
    let top = normal.top + area.top;
    RECT { left, top, right: left + size.cx, bottom: top + size.cy }
}

#[derive(Clone, Copy, PartialEq)]
enum Now {
    Waiting(Instant), // the pieces are there, and the window underneath still has to go
    Moving,
    Landed(Instant), // at its place again. Windows was asked to show the real one
    Shown(Instant),
}

/// The copy has black where a window with round corners lets the desktop through. This makes it clear again. A window
/// with square corners has a colour there and stays as it is.
pub fn round(all: &mut [u32], wide: usize, radius: f32) {
    let (high, n) = (all.len() / wide, radius.ceil() as usize);
    if wide < 2 * n || high < 2 * n || [0, wide - 1, all.len() - wide, all.len() - 1].iter().any(|&i| all[i] & 0xff_ffff != 0) {
        return;
    }
    // Some windows are rounder than usual. The black part of the first line and of the first column tells how much.
    let black = |step: usize| (0..4 * n).take_while(|i| all.get(i * step).is_some_and(|p| p & 0xff_ffff == 0)).count();
    let (a, b) = (black(1), black(wide));
    // A circle of radius r leaves r - sqrt(2 r) - 0.5 pixels of the first line black.
    let r = ((2f32.sqrt() + (4.0 * a as f32 + 4.0).sqrt()) / 2.0).powi(2);
    let fits = a.abs_diff(b) < 3 && a < 4 * n && wide.min(high) as f32 > 2.0 * r && r > radius + 1.0;
    let (radius, n) = if fits { (r, r.ceil() as usize) } else { (radius, n) };
    for (x, y) in (0..n).flat_map(|y| (0..n).map(move |x| (x, y))) {
        let away = (radius - x as f32 - 0.5).hypot(radius - y as f32 - 0.5);
        let a = ((radius - away + 0.5).clamp(0.0, 1.0) * 255.0) as u32;
        for i in [y * wide + x, y * wide + wide - 1 - x, (high - 1 - y) * wide + x, (high - 1 - y) * wide + wide - 1 - x] {
            let part = |s: u32| (all[i] >> s & 255).min(a) << s; // the edge is already mixed with black
            all[i] = a << 24 | part(16) | part(8) | part(0);
        }
    }
}

/// Takes the thin frame away that Windows draws around a window, at the two sides that bend. Squeezed together it would be a
/// row of dark dashes. The round corners keep theirs.
fn unframe(all: &mut [u32], wide: usize, upright: bool, frame: usize, corner: usize) {
    let high = all.len() / wide;
    let (across, along) = if upright { (high, wide) } else { (wide, high) };
    if across < 4 * frame || along < 2 * corner {
        return;
    }
    for a in corner..along - corner {
        let at = |c: usize| if upright { c * wide + a } else { a * wide + c };
        for c in 0..frame {
            all[at(c)] = all[at(frame)];
            all[at(across - 1 - c)] = all[at(across - 1 - frame)];
        }
    }
}

/// A copy of what a window looks like, also of a minimised one, in all levels. It lies in a hidden window of ours, where the
/// compositor finds it.
struct Picture(HWND);

impl Picture {
    /// `host` shows the window already.
    fn of(host: HWND, size: SIZE, scale: f32, upright: bool) -> Result<Self> {
        unsafe {
            let me = Self(win::create(w!("lumra picture"), false)?);
            let dc = CreateCompatibleDC(None);
            let mut bits = std::ptr::null_mut();
            let (wide, high) = (size.cx as usize, size.cy as usize);
            let (at, n) = levels(if upright { high } else { wide })[LEVELS - 1];
            let whole = (at + n + GAP) as i32;
            let full = if upright { SIZE { cy: whole, ..size } } else { SIZE { cx: whole, ..size } };
            let info = BITMAPINFO {
                bmiHeader: BITMAPINFOHEADER { biSize: size_of::<BITMAPINFOHEADER>() as u32, biWidth: full.cx, biHeight: -full.cy, biPlanes: 1, biBitCount: 32, ..Default::default() },
                ..Default::default()
            };
            let bmp = CreateDIBSection(Some(dc), &info, DIB_RGB_COLORS, &mut bits, None, 0)?;
            let old = SelectObject(dc, bmp.into());
            let ok = PrintWindow(host, dc, PRINT_WINDOW_FLAGS(PW_RENDERFULLCONTENT)).as_bool();
            let _ = GdiFlush();
            let (out, line) = (std::slice::from_raw_parts_mut(bits as *mut u32, full.cx as usize * full.cy as usize), full.cx as usize);
            let mut all = Vec::with_capacity(wide * high);
            out.chunks_exact(line).take(high).for_each(|l| all.extend_from_slice(&l[..wide]));
            let radius = 8.0 * scale;
            round(&mut all, wide, radius);
            unframe(&mut all, wide, upright, scale.ceil() as usize, 2 * radius.ceil() as usize);
            spread(&all, wide, upright, out, line);
            hide(me.0, true);
            let r = UpdateLayeredWindow(
                me.0,
                None,
                Some(&POINT::default()),
                Some(&full),
                Some(dc),
                Some(&POINT::default()),
                COLORREF(0),
                Some(&BLENDFUNCTION { BlendOp: AC_SRC_OVER as u8, SourceConstantAlpha: 255, AlphaFormat: AC_SRC_ALPHA as u8, ..Default::default() }),
                ULW_ALPHA,
            );
            let _ = ShowWindow(me.0, SW_SHOWNOACTIVATE);
            SelectObject(dc, old);
            let _ = DeleteObject(bmp.into());
            let _ = DeleteDC(dc);
            if ok { r.map(|_| me) } else { Err(E_FAIL.into()) }
        }
    }
}

impl Drop for Picture {
    fn drop(&mut self) {
        let _ = unsafe { DestroyWindow(self.0) };
    }
}

/// Windows shows another window in ours as long as this lives.
struct Live(isize, HWND);

impl Drop for Live {
    fn drop(&mut self) {
        unsafe {
            let _ = ShowWindow(self.1, SW_HIDE);
            let _ = DwmUnregisterThumbnail(self.0);
        }
    }
}

/// Keeps one of our windows out of sight while Windows goes on drawing it.
fn hide(h: HWND, on: bool) {
    let v = BOOL(on as i32);
    let _ = unsafe { DwmSetWindowAttribute(h, DWMWA_CLOAK, &v as *const _ as *const _, size_of::<BOOL>() as u32) };
}

/// The compositor's side of our window.
struct Stage {
    dev: IDCompositionDesktopDevice,
    root: IDCompositionVisual2,
    _target: IDCompositionTarget,
}

impl Stage {
    fn new(h: HWND) -> Result<Self> {
        unsafe {
            let dev: IDCompositionDesktopDevice = DCompositionCreateDevice2(None)?;
            let target = dev.CreateTargetForHwnd(h, true)?;
            let root = dev.CreateVisual()?;
            target.SetRoot(&root)?;
            Ok(Self { dev, root, _target: target })
        }
    }

    fn pieces(&self, of: &Picture) -> Result<Vec<IDCompositionVisual3>> {
        unsafe {
            let all = self.dev.CreateSurfaceFromHwnd(of.0)?;
            (0..PIECES)
                .map(|_| {
                    let v: IDCompositionVisual3 = self.dev.CreateVisual()?.cast()?;
                    v.SetContent(&all)?;
                    v.SetBorderMode(DCOMPOSITION_BORDER_MODE_SOFT)?;
                    v.SetBitmapInterpolationMode(DCOMPOSITION_BITMAP_INTERPOLATION_MODE_LINEAR)?;
                    self.root.AddVisual(&v, false, None)?; // in front of the others
                    Ok(v)
                })
                .collect()
        }
    }
}

/// One window on its way.
struct Run {
    window: HWND,
    pieces: Vec<IDCompositionVisual3>,
    _picture: Picture,
    size: SIZE, // of its picture
    from: RECT,
    to: RECT,
    side: Side,         // where the dock was when it started
    corner: (i32, i32), // where our own window starts
    p: Cell<f32>,
    back: Cell<bool>, // it comes out of the dock
    now: Cell<Now>,
    last: Cell<Instant>,
    count: Cell<(u32, f32, f32)>, // pictures, time, and the longest wait between two of them
}

/// Switches Windows' own animation for this window off or on. Some windows do not let us.
fn still(h: HWND, on: bool) -> bool {
    let v = BOOL(on as i32);
    unsafe { DwmSetWindowAttribute(h, DWMWA_TRANSITIONS_FORCEDISABLED, &v as *const _ as *const _, size_of::<BOOL>() as u32) }.is_ok()
}

fn small(h: HWND) -> bool {
    unsafe { IsIconic(h) }.as_bool()
}

/// The visible part of a window on the screen.
pub fn frame(h: HWND) -> Option<RECT> {
    let mut r = RECT::default();
    unsafe { DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut r as *mut _ as *mut _, size_of::<RECT>() as u32) }.ok()?;
    (r.right > r.left && r.bottom > r.top && !small(h)).then_some(r)
}

/// The setting, and Windows' own switch for all animations of this kind.
fn wanted() -> bool {
    let mut a = ANIMATIONINFO { cbSize: size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 1 };
    let _ = unsafe { SystemParametersInfoW(SPI_GETANIMATION, a.cbSize, Some(&mut a as *mut _ as *mut _), Default::default()) };
    a.iMinAnimate != 0 && app().cfg().s("dock.minimize", "genie") == "genie"
}

pub struct Genie {
    pub hwnd: HWND,
    host: HWND, // shows the window as it is, for the picture and until that is ready
    stage: OnceCell<Stage>, // made when it is first needed
    pace: Pace,
    run: RefCell<Option<Run>>,
    asked: Cell<Option<(HWND, RECT)>>,
    places: RefCell<HashMap<isize, RECT>>, // where windows were when last seen
    said: RefCell<String>,                 // about the last one, for tests
}

impl Genie {
    pub fn new() -> Result<Rc<Self>> {
        let hwnd = win::create_bare(w!("lumra genie"))?;
        let g = Rc::new(Self { hwnd, host: win::create_bare(w!("lumra stand-in"))?, stage: OnceCell::new(), pace: Pace::new(hwnd, STEP), run: Default::default(), asked: Default::default(), places: Default::default(), said: Default::default() });
        win::attach(hwnd, g.clone());
        Ok(g)
    }

    /// Remembers where the window in front is. Later, when it is already minimised, Windows no longer says it for windows
    /// that were placed at the side of the screen.
    pub fn seen(&self, h: HWND) {
        let Some(r) = frame(h) else { return };
        let mut all = self.places.borrow_mut();
        if all.len() > 60 {
            all.retain(|h, _| unsafe { IsWindow(Some(HWND(*h as *mut _))) }.as_bool());
        }
        all.insert(h.0 as isize, r);
    }

    /// The place of a minimised window whose picture has this size.
    fn place(&self, h: HWND, size: SIZE) -> Option<RECT> {
        let fits = |r: &RECT| (r.right - r.left - size.cx).abs() < 3 && (r.bottom - r.top - size.cy).abs() < 3;
        if let Some(r) = self.places.borrow().get(&(h.0 as isize)).copied().filter(fits) {
            return Some(r);
        }
        let (mut q, mut area) = (WINDOWPLACEMENT { length: size_of::<WINDOWPLACEMENT>() as u32, ..Default::default() }, RECT::default());
        unsafe {
            GetWindowPlacement(h, &mut q).ok()?;
            SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut area as *mut _ as *mut _), Default::default()).ok()?;
        }
        Some(home(q.rcNormalPosition, q.flags.contains(WPF_RESTORETOMAXIMIZED), area, size))
    }

    /// Takes the picture and shows it. `back` is for a window that comes out of its icon `to`.
    fn start(&self, h: HWND, to: RECT, back: bool, now: Now) -> Result<()> {
        self.end();
        let _t = trace::Span::new("genie");
        if self.stage.get().is_none() {
            let _ = self.stage.set(Stage::new(self.hwnd)?);
        }
        let stage = self.stage.get().ok_or(E_FAIL)?;
        // First a stand-in: Windows shows the window in ours, live and at the same place.
        let live = Live(unsafe { DwmRegisterThumbnail(self.host, h)? }, self.host);
        let size = unsafe { DwmQueryThumbnailSourceSize(live.0)? };
        let from = frame(h).or_else(|| self.place(h, size)).ok_or(E_FAIL)?;
        let side = app().dock.get().map_or(Side::Bottom, |d| d.side());
        let (f, t) = (turned(from.into(), side), turned(to.into(), side));
        if size.cx < 1 || size.cy < 1 || f.t >= (t.t + t.b) / 2.0 {
            return Err(E_FAIL.into()); // nothing to see, or it lies beyond its icon
        }
        hide(self.host, back);
        unsafe {
            SetWindowPos(self.host, None, from.left, from.top, size.cx, size.cy, SWP_NOACTIVATE | SWP_NOZORDER)?;
            let p = DWM_THUMBNAIL_PROPERTIES {
                dwFlags: DWM_TNP_RECTDESTINATION | DWM_TNP_VISIBLE | DWM_TNP_OPACITY,
                rcDestination: RECT { left: 0, top: 0, right: size.cx, bottom: size.cy },
                opacity: 255,
                fVisible: true.into(),
                ..Default::default()
            };
            DwmUpdateThumbnailProperties(live.0, &p)?;
            let _ = ShowWindow(self.host, SW_SHOWNOACTIVATE);
        }
        self.raise();
        let _ = unsafe { DwmFlush() };
        if !still(h, true) {
            return Err(E_FAIL.into());
        }
        let picture = Picture::of(self.host, size, app().scale, side.upright())?;
        let corner = (from.left.min(to.left), from.top.min(to.top));
        let (w, b) = (from.right.max(to.right) - corner.0, from.bottom.max(to.bottom) - corner.1);
        let run = Run {
            window: h,
            pieces: stage.pieces(&picture)?,
            _picture: picture,
            size,
            from,
            to,
            side,
            corner,
            p: if back { 1.0 } else if now == Now::Moving { START } else { 0.0 }.into(),
            back: back.into(),
            now: now.into(),
            last: Instant::now().into(),
            count: Default::default(),
        };
        self.draw(&run)?;
        *self.run.borrow_mut() = Some(run);
        unsafe {
            SetWindowPos(self.hwnd, None, corner.0, corner.1, w, b, SWP_NOACTIVATE | SWP_NOZORDER | SWP_SHOWWINDOW)?;
            self.raise();
            let _ = DwmFlush(); // the pieces are there before the stand-in goes
        }
        self.pace.set(true);
        Ok(())
    }

    fn raise(&self) {
        if let Some(d) = app().dock.get() {
            d.raise();
        }
    }

    /// Our windows from front to back, while there is something to see. They belong between the dock's icons and its glass.
    pub fn layers(&self) -> Option<[HWND; 2]> {
        (self.shows() || unsafe { IsWindowVisible(self.host) }.as_bool()).then_some([self.hwnd, self.host])
    }

    fn shows(&self) -> bool {
        self.run.borrow().is_some()
    }

    fn draw(&self, r: &Run) -> Result<()> {
        let stage = self.stage.get().ok_or(E_FAIL)?;
        let (size, corner) = ((r.size.cx as f32, r.size.cy as f32), (r.corner.0 as f32, r.corner.1 as f32));
        for (i, v) in r.pieces.iter().enumerate() {
            let (cut, m) = shown(r.side, size, (r.from.into(), r.to.into()), corner, r.p.get(), i);
            unsafe {
                v.SetClip2(&cut)?;
                v.SetTransform2(&m)?;
            }
        }
        unsafe { stage.dev.Commit() }
    }

    /// Minimises this window. False when that has to happen in the usual way.
    pub fn send(&self, h: HWND) -> bool {
        if small(h) || !wanted() {
            return false;
        }
        self.seen(h);
        let Some(icon) = app().dock.get().and_then(|d| d.place_of(h)) else { return false };
        if !self.go_from(h, icon, false, Now::Waiting(Instant::now())) {
            return false;
        }
        unsafe {
            let _ = DwmFlush(); // so that the pieces are there before the window goes
            apps::show(h, SW_MINIMIZE);
        }
        true
    }

    /// Windows asks where this window goes, because its own button or a key minimises it. Until it has the answer the
    /// window is locked, and asking for its picture would make both of us wait. So that comes right after. Windows' own
    /// animation can no longer be switched off by then, but with an empty place as the answer the window only fades where
    /// it is, in about 60 ms, and ours covers that.
    pub fn asked(&self, h: HWND, icon: RECT) -> RECT {
        if !small(h) || self.shows() || self.asked.get().is_some() || !wanted() {
            return icon;
        }
        self.asked.set(Some((h, icon)));
        let _ = unsafe { PostMessageW(Some(self.hwnd), ASKED, WPARAM(0), LPARAM(0)) };
        RECT::default()
    }

    /// Brings a minimised window back out of its icon and to the front. False when that has to happen in the usual way.
    pub fn come(&self, h: HWND) -> bool {
        if !small(h) || !wanted() {
            return false;
        }
        if let Some(r) = self.run.borrow().as_ref().filter(|r| r.window == h) {
            r.back.set(true); // it is already on its way, one way or the other
            return true;
        }
        let Some(icon) = app().dock.get().and_then(|d| d.place_of(h)) else { return false };
        self.go_from(h, icon, true, Now::Moving)
    }

    fn go_from(&self, h: HWND, icon: RECT, back: bool, now: Now) -> bool {
        let ok = self.start(h, icon, back, now).is_ok();
        if !ok {
            still(h, false);
        }
        ok
    }

    /// Sends a window that is still on its way in the other direction.
    pub fn turn(&self, h: HWND) -> bool {
        match &*self.run.borrow() {
            Some(r) if r.window == h && matches!(r.now.get(), Now::Moving) => {
                r.back.set(!r.back.get());
                true
            }
            _ => false,
        }
    }

    fn step(&self) {
        let over = match &*self.run.borrow() {
            None => true,
            Some(r) => self.go(r),
        };
        if over {
            self.end();
        }
    }

    /// One step of the way. True when it is over.
    fn go(&self, r: &Run) -> bool {
        let now = Instant::now();
        let ms = (now - r.last.replace(now)).as_secs_f32() * 1000.0;
        let past = |t: Instant| (now - t).as_millis();
        match r.now.get() {
            Now::Waiting(_) if small(r.window) => {
                r.p.set(START);
                r.now.set(Now::Moving);
                return self.draw(r).is_err();
            }
            Now::Waiting(t) => return past(t) > 500, // it does not want to go
            Now::Landed(t) if small(r.window) => return past(t) > 1000,
            Now::Landed(_) => r.now.set(Now::Shown(now)),
            Now::Shown(t) => return past(t) > 50, // its first pictures are there
            Now::Moving if !small(r.window) => return true, // something else brought it back, or it was closed
            Now::Moving => {
                let (n, all, most) = r.count.get();
                r.count.set((n + 1, all + ms, if n > 0 { most.max(ms) } else { 0.0 }));
                let k = ms.min(34.0) / MS;
                r.p.set((r.p.get() + if r.back.get() { -k } else { k }).clamp(0.0, 1.0));
                if self.draw(r).is_err() {
                    return true;
                }
                if !r.back.get() {
                    if let Some(d) = app().dock.get() {
                        d.wait(); // a dock that hides stays until the window is in
                    }
                    return r.p.get() == 1.0;
                }
                if r.p.get() == 0.0 {
                    r.now.set(Now::Landed(now));
                    switcher::nudge();
                    unsafe {
                        apps::show(r.window, SW_RESTORE);
                        let _ = SetForegroundWindow(r.window);
                    }
                }
            }
        }
        false
    }

    fn end(&self) {
        self.pace.set(false);
        let Some(r) = self.run.take() else { return };
        let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        still(r.window, false);
        if let Some(s) = self.stage.get() {
            let _ = unsafe { s.root.RemoveAllVisuals().and_then(|_| s.dev.Commit()) };
        }
        if r.back.get() && r.now.get() == Now::Moving && small(r.window) {
            apps::show(r.window, SW_RESTORE); // the next window needs the pieces, so this one jumps
        }
        let (n, all, most) = r.count.get();
        *self.said.borrow_mut() = format!("last={}\npictures={n}\nms={all:.0}\nlongest={most:.0}\n", if r.back.get() { "back" } else { "in" });
    }

    pub fn describe(&self) -> String {
        format!("moving={}\n{}", self.shows(), self.said.borrow())
    }
}

impl win::Win for Genie {
    fn msg(&self, _: HWND, m: u32, _: WPARAM, _: LPARAM) -> Option<LRESULT> {
        match m {
            STEP => {
                self.step();
                self.pace.done();
            }
            ASKED => {
                if let Some((h, icon)) = self.asked.take() {
                    self.go_from(h, icon, false, Now::Moving);
                }
            }
            WM_NCHITTEST => return Some(LRESULT(HTTRANSPARENT as isize)),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FROM: Area = Area { l: 1100.0, t: 200.0, r: 1800.0, b: 700.0 };
    const ICON: Area = Area { l: 900.0, t: 1120.0, r: 940.0, b: 1160.0 };

    #[test]
    fn starts_at_its_place_and_ends_in_the_icon() {
        for i in 0..=10 {
            let v = i as f32 / 10.0;
            assert_eq!(line(&FROM, &ICON, 0.0, v), (mix(200.0, 700.0, v), 1100.0, 1800.0));
            assert_eq!(line(&FROM, &ICON, 1.0, v), (1140.0, 900.0, 940.0));
        }
    }

    #[test]
    fn bends_without_folding() {
        for p in 1..100 {
            let all: Vec<_> = (0..=50).map(|v| line(&FROM, &ICON, p as f32 / 100.0, v as f32 / 50.0)).collect();
            for w in all.windows(2) {
                assert!(w[1].0 >= w[0].0, "the lines keep their order");
                assert!(w[1].2 - w[1].1 <= w[0].2 - w[0].1 + 0.01, "it gets narrower towards the icon");
            }
            assert!(all.iter().all(|a| a.2 > a.1 && a.0 >= 200.0 && a.0 <= 1140.0));
        }
        let half = line(&FROM, &ICON, 0.5, 1.0);
        assert!((half.0 - 1140.0).abs() < 0.1 && half.2 - half.1 < 41.0, "the lower end is in the icon first: {half:?}");
        assert!(line(&FROM, &ICON, 0.5, 0.0).0 < 700.0, "while the title is still up there");
    }

    #[test]
    fn pieces_meet() {
        let at = |m: &Matrix4x4, x: f32, y: f32| {
            let w = y * m.M24 + m.M44;
            ((x * m.M11 + y * m.M21 + m.M41) / w, (y * m.M22 + m.M42) / w)
        };
        let near = |a: (f32, f32), b: (f32, f32)| assert!((a.0 - b.0).abs() < 0.05 && (a.1 - b.1).abs() < 0.05, "{a:?} {b:?}");
        let rows: Vec<_> = (0..=8).map(|i| line(&FROM, &ICON, 0.4, i as f32 / 8.0)).collect();
        for i in 0..8 {
            let m = fit(700.0, (i as f32 * 62.5, (i + 1) as f32 * 62.5), rows[i], rows[i + 1]);
            for (r, y) in [(rows[i], i as f32 * 62.5), (rows[i + 1], (i + 1) as f32 * 62.5)] {
                near(at(&m, 0.0, y), (r.1, r.0));
                near(at(&m, 700.0, y), (r.2, r.0));
            }
        }
    }

    /// Where a spot of the window's picture comes out.
    fn seen(m: &Matrix4x4, (x, y): (f32, f32)) -> (f32, f32) {
        let w = x * m.M14 + y * m.M24 + m.M44;
        ((x * m.M11 + y * m.M21 + m.M41) / w, (x * m.M12 + y * m.M22 + m.M42) / w)
    }

    #[test]
    fn bends_towards_every_side() {
        let (window, size) = (Area { l: 600.0, t: 300.0, r: 1300.0, b: 800.0 }, (700.0, 500.0));
        for (side, icon) in [
            (Side::Bottom, Area { l: 900.0, t: 1120.0, r: 940.0, b: 1160.0 }),
            (Side::Left, Area { l: 24.0, t: 700.0, r: 64.0, b: 740.0 }),
            (Side::Right, Area { l: 1856.0, t: 420.0, r: 1896.0, b: 460.0 }),
        ] {
            // Both ends of the line where piece `i` begins, in the picture of the window. Piece 0 begins furthest from the dock.
            let edge = |i: usize| {
                let k = i as f32 / PIECES as f32;
                match side {
                    Side::Bottom => [(0.0, 500.0 * k), (700.0, 500.0 * k)],
                    Side::Left => [(700.0 * (1.0 - k), 0.0), (700.0 * (1.0 - k), 500.0)],
                    Side::Right => [(700.0 * k, 0.0), (700.0 * k, 500.0)],
                }
            };
            // How far a spot of the screen is on its way to the dock.
            let way = |(x, y): (f32, f32)| match side {
                Side::Bottom => y,
                Side::Left => -x,
                Side::Right => x,
            };
            let near = |a: (f32, f32), b: (f32, f32), by: f32| assert!((a.0 - b.0).abs() < by && (a.1 - b.1).abs() < by, "{side:?}: {a:?} {b:?}");
            for p in 0..=100 {
                let all: Vec<_> = (0..PIECES).map(|i| piece(side, size, (window, icon), (0.0, 0.0), p as f32 / 100.0, i)).collect();
                for (i, (cut, m)) in all.iter().enumerate() {
                    if cut.right <= cut.left {
                        continue; // all of it is in the icon
                    }
                    let [a, b, c, d] = [edge(i)[0], edge(i)[1], edge(i + 1)[0], edge(i + 1)[1]].map(|q| seen(m, q));
                    for q in [a, b, c, d] {
                        assert!(q.0 > window.l.min(icon.l) - 0.5 && q.0 < window.r.max(icon.r) + 0.5 && q.1 > window.t.min(icon.t) - 0.5 && q.1 < window.b.max(icon.b) + 0.5, "{side:?} {p} {i}: {q:?}");
                    }
                    assert!((way(a) - way(b)).abs() < 0.1 && (way(c) - way(d)).abs() < 0.1 && way(c) > way(a), "{side:?} {p} {i}: it keeps its direction");
                    let long = |a: (f32, f32), b: (f32, f32)| (a.0 - b.0).hypot(a.1 - b.1);
                    assert!(long(c, d) <= long(a, b) + 0.05, "{side:?} {p} {i}: it gets narrower towards the icon");
                    if let Some((next, m)) = all.get(i + 1).filter(|n| n.0.right > n.0.left) {
                        assert!(next.left < cut.right && next.top < cut.bottom, "the next one lies over the end of this one");
                        near(c, seen(m, edge(i + 1)[0]), 0.1);
                        near(d, seen(m, edge(i + 1)[1]), 0.1);
                    }
                    // The part that shows is the piece and a little of the next one, inside the picture.
                    for q in edge(i).into_iter().chain(edge(i + 1)) {
                        assert!(q.0 >= cut.left - 0.01 && q.0 <= cut.right + 0.01 && q.1 >= cut.top - 0.01 && q.1 <= cut.bottom + 0.01, "{side:?} {p} {i}");
                    }
                    if p == 0 {
                        for q in edge(i).into_iter().chain(edge(i + 1)) {
                            near(seen(m, q), (600.0 + q.0, 300.0 + q.1), 0.05);
                        }
                    }
                }
                if p == 50 {
                    let end = all.iter().rposition(|a| a.0.right > a.0.left).unwrap();
                    let (a, b) = (seen(&all[end].1, edge(end + 1)[0]), seen(&all[end].1, edge(end + 1)[1]));
                    assert!([a, b].iter().all(|q| q.0 > icon.l - 1.0 && q.0 < icon.r + 1.0 && q.1 > icon.t - 1.0 && q.1 < icon.b + 1.0), "{side:?}: the end reaches the icon first: {a:?} {b:?}");
                }
                assert!(p < 100 || all.iter().all(|a| a.0.right <= a.0.left), "{side:?}: at the end nothing is left");
            }
        }
    }

    #[test]
    fn every_level_lies_at_the_same_place() {
        let (window, size) = (Area { l: 600.0, t: 300.0, r: 1300.0, b: 800.0 }, (700.0, 500.0));
        for (side, icon) in [(Side::Bottom, ICON), (Side::Left, Area { l: 24.0, t: 700.0, r: 64.0, b: 740.0 }), (Side::Right, Area { l: 1856.0, t: 420.0, r: 1896.0, b: 460.0 })] {
            let wide = if side.upright() { size.1 } else { size.0 };
            let mut most = 0;
            for (p, i) in (0..100).flat_map(|p| (0..PIECES).map(move |i| (p as f32 / 100.0, i))) {
                let (a, b) = (piece(side, size, (window, icon), (0.0, 0.0), p, i), shown(side, size, (window, icon), (0.0, 0.0), p, i));
                most = most.max(level(side, wide, (window, icon), p, i));
                if a.0.right <= a.0.left {
                    continue;
                }
                let ends = |c: &D2D_RECT_F, m| [seen(m, (c.left, c.top)), seen(m, (c.right, c.bottom))];
                for (a, b) in ends(&a.0, &a.1).into_iter().zip(ends(&b.0, &b.1)) {
                    assert!((a.0 - b.0).abs() < 0.1 && (a.1 - b.1).abs() < 0.1, "{side:?} {p} {i}: {a:?} {b:?}");
                }
            }
            assert!(most >= 3, "{side:?}: small pieces use small pictures");
            assert_eq!(level(side, wide, (window, icon), 0.0, 5), 0);
        }
    }

    #[test]
    fn levels_are_means_with_the_same_edges() {
        for upright in [false, true] {
            // Black and white in turns: one half of it is grey.
            let (w, h) = (9usize, 7usize);
            let all: Vec<u32> = (0..w * h).map(|i| if (if upright { i / w } else { i % w }) % 2 == 0 { 0xffff_ffff } else { 0xff00_0000 }).collect();
            let at = levels(if upright { h } else { w });
            let whole = at[LEVELS - 1].0 + at[LEVELS - 1].1 + GAP;
            let line = if upright { w } else { whole };
            let mut out = vec![1u32; if upright { w * whole } else { whole * h }];
            spread(&all, w, upright, &mut out, line);
            assert!(!out.contains(&1), "everything is written");
            let get = |n: usize| if upright { out[n * line + 3] } else { out[3 * line + n] };
            assert_eq!((get(at[0].0), get(at[0].0 + 1), get(at[0].0 - 1)), (0xffff_ffff, 0xff00_0000, 0xffff_ffff));
            assert_eq!((get(at[1].0), get(at[2].0)), (0xff7f_7f7f, 0xff7f_7f7f));
            assert_eq!(get(at[1].0 + at[1].1), 0xffff_ffff, "the last one has no partner");
        }
    }

    #[test]
    fn the_frame_goes_at_the_sides_that_bend() {
        let (w, h) = (30usize, 20usize);
        for upright in [false, true] {
            let mut all: Vec<u32> = (0..w * h).map(|i| if i % w == 0 || i % w == w - 1 || i / w == 0 || i / w == h - 1 { 0xff00_0000 } else { 0xffff_ffff }).collect();
            unframe(&mut all, w, upright, 1, 4);
            let (side, top) = (all[10 * w], all[15]);
            assert_eq!((side, top), if upright { (0xff00_0000, 0xffff_ffff) } else { (0xffff_ffff, 0xff00_0000) });
            assert_eq!(all[0], 0xff00_0000);
        }
    }

    #[test]
    fn only_round_corners_become_clear() {
        let mut all = vec![0xffff_ffffu32; 60 * 40];
        round(&mut all, 60, 10.0);
        assert!(all.iter().all(|p| *p == 0xffff_ffff), "a window with square corners stays as it is");
        for i in [0, 59, 60 * 39, 60 * 40 - 1] {
            all[i] = 0xff00_0000;
        }
        round(&mut all, 60, 10.0);
        assert!([0, 59, 60 * 39, 60 * 40 - 1, 1, 60].iter().all(|i| all[*i] == 0));
        assert_eq!((all[20 * 60 + 30], all[10], all[10 * 60]), (0xffff_ffff, 0xffff_ffff, 0xffff_ffff));
        assert!(all.iter().all(|p| (p >> 16 & 255) <= p >> 24), "no colour is stronger than its pixel");
    }

    #[test]
    fn rounder_windows_too() {
        let (w, h) = (300, 200);
        for real in [10.0f32, 16.0, 22.0, 27.5] {
            let clear = |x: usize, y: usize| (real - x.min(w - 1 - x) as f32 - 0.5).max(0.0).hypot((real - y.min(h - 1 - y) as f32 - 0.5).max(0.0)) > real + 0.5;
            let mut all: Vec<u32> = (0..w * h).map(|i| if clear(i % w, i / w) { 0xff00_0000 } else { 0xffff_ffff }).collect();
            round(&mut all, w, 10.0);
            let black = all.iter().filter(|p| **p == 0xff00_0000).count();
            assert!(black <= 12, "{black} black pixels are left at a corner of {real}");
            assert_eq!(all[(real as usize) * w + real as usize], 0xffff_ffff);
        }
    }

    #[test]
    fn no_jumps() {
        for v in [0.0, 0.5, 1.0] {
            for p in 0..200 {
                let (a, b) = (line(&FROM, &ICON, p as f32 / 200.0, v), line(&FROM, &ICON, (p + 1) as f32 / 200.0, v));
                assert!((a.0 - b.0).abs() < 20.0 && (a.1 - b.1).abs() < 25.0, "at {p}: {a:?} {b:?}");
            }
        }
    }

    #[test]
    fn knows_where_a_minimised_window_belongs() {
        let area = RECT { left: 0, top: 35, right: 1920, bottom: 1200 };
        let normal = RECT { left: 1100, top: 185, right: 1800, bottom: 685 };
        assert_eq!(home(normal, false, area, SIZE { cx: 684, cy: 492 }), RECT { left: 1108, top: 220, right: 1792, bottom: 712 });
        assert_eq!(home(normal, true, area, SIZE { cx: 1920, cy: 1165 }), area);
    }
}
