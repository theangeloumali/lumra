//! The small symbols of the menu bar and Control Center, and the bin in the dock. All of them are our own drawings,
//! made of simple shapes: solid and rounded, as symbols on a Mac are, where Windows' symbol font has thin outlines.
use crate::{gfx::*, sys};
use windows::{Win32::Graphics::Direct2D::{Common::*, *}, core::*};
use windows_numerics::Vector2;

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Sign {
    Wifi,
    WifiOff,
    /// The lowest one, two or three parts of the Wi-Fi symbol, for the strength of a network.
    Waves(u8),
    Wired,
    Control,
    Search,
    /// 0 is muted, 1 to 3 are the waves.
    Sound(u8),
    Bluetooth,
    /// Half light, half dark.
    Halves,
    Gear,
    /// A screen with the dock at the bottom.
    Dock,
    /// A small and a large sun.
    Sun(bool),
    Bolt,
    /// Two windows, one behind the other.
    Windows,
    Lock,
    Play,
    Pause,
    /// To the song before, or to the next one.
    Skip(bool),
    Note,
    /// The Island on a screen.
    Island,
    /// A stopwatch.
    Timer,
    /// A controller for games.
    Pad,
    Cross,
    Plus,
    /// Two hills and the sun, in a frame.
    Picture,
    /// Once more: a circle with an arrow.
    Again,
    /// An empty and a filled drop of glass.
    Drop(bool),
    /// A magnifying glass with a minus or a plus.
    Loupe(bool),
    /// A sheet and an arrow that turns it to the right.
    Turn,
    Folder,
    /// A window with a list at the side.
    Side,
    /// Back or on.
    Arrow(bool),
    /// Out of this window into another program.
    Out,
    // for Files
    Home,
    Page,
    /// An arrow that points down, in a circle.
    Down,
    Film,
    Apps,
    Drive,
    Cloud,
    Corners,
    Bin,
    /// To the left, or to the right.
    Chevron(bool),
    Grid,
    Lines,
    Columns,
    Gallery,
    Sort,
    /// An icon with something new on its corner.
    Badge,
}

/// Draws lines and shapes on a square that is 16 units wide.
struct Pen<'a> {
    rt: &'a ID2D1RenderTarget,
    ink: &'a ID2D1SolidColorBrush,
    round: ID2D1StrokeStyle,
    x: f32,
    y: f32,
    k: f32,
}

pub fn round_ends(rt: &ID2D1RenderTarget) -> Result<ID2D1StrokeStyle> {
    let p = D2D1_STROKE_STYLE_PROPERTIES {
        startCap: D2D1_CAP_STYLE_ROUND,
        endCap: D2D1_CAP_STYLE_ROUND,
        dashCap: D2D1_CAP_STYLE_ROUND,
        lineJoin: D2D1_LINE_JOIN_ROUND,
        miterLimit: 1.0,
        dashStyle: D2D1_DASH_STYLE_SOLID,
        dashOffset: 0.0,
    };
    unsafe { rt.GetFactory()?.CreateStrokeStyle(&p, None) }
}

/// A closed shape or a line from a list of points, each reached straight or on a curve.
#[derive(Clone, Copy)]
pub enum To {
    Line(f32, f32),
    Curve([f32; 6]),
}

/// `map` turns the numbers of the drawing into places on the picture.
pub fn path(rt: &ID2D1RenderTarget, from: (f32, f32), to: &[To], closed: bool, map: impl Fn(f32, f32) -> Vector2) -> Result<ID2D1PathGeometry> {
    unsafe {
        let g = rt.GetFactory()?.CreatePathGeometry()?;
        let s = g.Open()?;
        s.BeginFigure(map(from.0, from.1), if closed { D2D1_FIGURE_BEGIN_FILLED } else { D2D1_FIGURE_BEGIN_HOLLOW });
        for t in to {
            match t {
                To::Line(x, y) => s.AddLine(map(*x, *y)),
                To::Curve(c) => s.AddBezier(&D2D1_BEZIER_SEGMENT { point1: map(c[0], c[1]), point2: map(c[2], c[3]), point3: map(c[4], c[5]) }),
            }
        }
        s.EndFigure(if closed { D2D1_FIGURE_END_CLOSED } else { D2D1_FIGURE_END_OPEN });
        s.Close()?;
        Ok(g)
    }
}

impl Pen<'_> {
    fn at(&self, x: f32, y: f32) -> Vector2 {
        Vector2 { X: self.x + x * self.k, Y: self.y + y * self.k }
    }
    fn dot(&self, x: f32, y: f32, r: f32) {
        unsafe { self.rt.FillEllipse(&D2D1_ELLIPSE { point: self.at(x, y), radiusX: r * self.k, radiusY: r * self.k }, self.ink) }
    }
    fn ring(&self, x: f32, y: f32, r: f32, wide: f32) {
        unsafe { self.rt.DrawEllipse(&D2D1_ELLIPSE { point: self.at(x, y), radiusX: r * self.k, radiusY: r * self.k }, self.ink, wide * self.k, None) }
    }
    fn line(&self, a: (f32, f32), b: (f32, f32), wide: f32) {
        unsafe { self.rt.DrawLine(self.at(a.0, a.1), self.at(b.0, b.1), self.ink, wide * self.k, &self.round) }
    }
    fn strip(&self, p: &[(f32, f32)], wide: f32) -> Result<()> {
        let to: Vec<_> = p[1..].iter().map(|p| To::Line(p.0, p.1)).collect();
        let g = path(self.rt, p[0], &to, false, |x, y| self.at(x, y))?;
        unsafe { self.rt.DrawGeometry(&g, self.ink, wide * self.k, &self.round) }
        Ok(())
    }
    fn frame(&self, l: f32, t: f32, r: f32, b: f32, round: f32) {
        let part = D2D1_ROUNDED_RECT { radiusX: round * self.k, radiusY: round * self.k, ..self.pill(l, t, r, b) };
        unsafe { self.rt.DrawRoundedRectangle(&part, self.ink, 1.4 * self.k, None) }
    }
    fn shape(&self, from: (f32, f32), to: &[To]) -> Result<()> {
        let g = path(self.rt, from, to, true, |x, y| self.at(x, y))?;
        unsafe { self.rt.FillGeometry(&g, self.ink, None) }
        Ok(())
    }
    /// Part of a circle, in degrees: 0 is right, 90 is up.
    fn arc(&self, x: f32, y: f32, r: f32, from: f32, to: f32, wide: f32) -> Result<()> {
        let n = 14;
        let p: Vec<_> = (0..=n).map(|i| (from + (to - from) * i as f32 / n as f32).to_radians()).map(|a| (x + r * a.cos(), y - r * a.sin())).collect();
        self.strip(&p, wide)
    }
    fn pill(&self, l: f32, t: f32, r: f32, b: f32) -> D2D1_ROUNDED_RECT {
        let (p, q) = (self.at(l, t), self.at(r, b));
        let n = ((r - l).min(b - t) / 2.0) * self.k;
        D2D1_ROUNDED_RECT { rect: rect(p.X, p.Y, q.X, q.Y), radiusX: n, radiusY: n }
    }
    /// Fills one shape and leaves another one open in it.
    fn cut(&self, outer: &ID2D1Geometry, hole: &ID2D1Geometry) -> Result<()> {
        unsafe {
            let g = self.rt.GetFactory()?.CreatePathGeometry()?;
            let s = g.Open()?;
            outer.CombineWithGeometry(hole, D2D1_COMBINE_MODE_EXCLUDE, None, 0.05, &s)?;
            s.Close()?;
            self.rt.FillGeometry(&g, self.ink, None);
        }
        Ok(())
    }
}

/// A triangle with round corners that points from `a` to `b`. `t` is its top.
fn triangle(p: &Pen, a: f32, b: f32, t: f32) -> Result<()> {
    let g = path(p.rt, (a, t), &[To::Line(b, 8.0), To::Line(a, 16.0 - t)], true, |x, y| p.at(x, y))?;
    unsafe {
        p.rt.FillGeometry(&g, p.ink, None);
        p.rt.DrawGeometry(&g, p.ink, 1.3 * p.k, &p.round);
    }
    Ok(())
}

/// Draws a symbol in the middle of `r`, `size` high.
pub fn sign(rt: &ID2D1RenderTarget, s: Sign, r: D2D_RECT_F, size: f32, ink: &ID2D1SolidColorBrush) -> Result<()> {
    let p = Pen { rt, ink, round: round_ends(rt)?, x: (r.left + r.right - size) / 2.0, y: (r.top + r.bottom - size) / 2.0, k: size / 16.0 };
    match s {
        Sign::Wifi | Sign::WifiOff | Sign::Waves(_) => {
            // Three parts of circles around one point, as wide as the gaps between them.
            let n = if let Sign::Waves(n) = s { n } else { 3 };
            for r in [10.6, 6.7].into_iter().skip(3 - n.clamp(1, 3) as usize) {
                p.arc(8.0, 13.2, r, 47.0, 133.0, 2.0)?;
            }
            let c = 2.9;
            let (a, b) = (8.0 - c * 0.80, 13.2 - c * 0.72);
            p.shape((8.0, 13.9), &[To::Curve([7.6, 13.9, a - 0.6, b + 0.9, a - 0.2, b + 0.2]), To::Curve([a + 0.8, b - 1.0, 16.0 - a - 0.8, b - 1.0, 16.2 - a, b + 0.2]), To::Curve([16.6 - a, b + 0.9, 8.4, 13.9, 8.0, 13.9])])?;
            if s == Sign::WifiOff {
                p.line((2.2, 1.8), (13.8, 14.6), 1.4);
            }
        }
        Sign::Wired => {
            // two arrows with a line of dots between them
            p.strip(&[(4.0, 4.4), (0.8, 8.0), (4.0, 11.6)], 1.5)?;
            p.strip(&[(12.0, 4.4), (15.2, 8.0), (12.0, 11.6)], 1.5)?;
            for x in [5.2, 8.0, 10.8] {
                p.dot(x, 8.0, 0.95);
            }
        }
        Sign::Control => {
            // Two switches: the upper one is off, the lower one on, with its knob left open.
            let f = unsafe { rt.GetFactory()? };
            let pill = |l, t, r, b| -> Result<ID2D1Geometry> { unsafe { f.CreateRoundedRectangleGeometry(&p.pill(l, t, r, b))?.cast() } };
            unsafe { rt.DrawRoundedRectangle(&p.pill(1.4, 1.9, 14.6, 7.0), ink, 1.3 * p.k, None) };
            unsafe { rt.FillRoundedRectangle(&p.pill(2.9, 3.3, 8.1, 5.6), ink) };
            p.cut(&pill(0.75, 8.6, 15.25, 15.0)?, &pill(8.0, 10.3, 13.6, 13.3)?)?;
        }
        Sign::Search => {
            p.ring(6.8, 6.8, 4.6, 1.6);
            p.line((10.3, 10.3), (13.9, 13.9), 1.8);
        }
        Sign::Sound(n) => {
            p.shape((1.2, 6.3), &[To::Line(3.6, 6.3), To::Line(7.0, 3.1), To::Curve([7.5, 2.7, 8.0, 3.0, 8.0, 3.5]), To::Line(8.0, 12.5), To::Curve([8.0, 13.0, 7.5, 13.3, 7.0, 12.9]), To::Line(3.6, 9.7), To::Line(1.2, 9.7), To::Curve([0.6, 9.7, 0.3, 9.4, 0.3, 8.9]), To::Line(0.3, 7.1), To::Curve([0.3, 6.6, 0.6, 6.3, 1.2, 6.3])])?;
            if n == 0 {
                p.line((10.6, 6.0), (14.6, 10.0), 1.4);
                p.line((14.6, 6.0), (10.6, 10.0), 1.4);
            }
            for i in 0..n.min(3) {
                p.arc(6.6, 8.0, 3.9 + 2.5 * i as f32, -38.0, 38.0, 1.4)?;
            }
        }
        Sign::Bluetooth => p.strip(&[(4.2, 4.9), (11.4, 11.2), (8.0, 14.3), (8.0, 1.7), (11.4, 4.8), (4.2, 11.1)], 1.4)?,
        Sign::Sun(large) => {
            p.dot(8.0, 8.0, if large { 3.3 } else { 3.6 });
            for i in 0..8 {
                let (s, c) = (i as f32 * std::f32::consts::FRAC_PI_4).sin_cos();
                if large {
                    p.line((8.0 + 5.3 * c, 8.0 + 5.3 * s), (8.0 + 7.1 * c, 8.0 + 7.1 * s), 1.3);
                } else {
                    p.dot(8.0 + 6.4 * c, 8.0 + 6.4 * s, 0.85); // dim: only points of light
                }
            }
        }
        Sign::Halves => {
            p.ring(8.0, 8.0, 6.3, 1.6);
            p.shape((8.0, 1.7), &[To::Curve([11.5, 1.7, 14.3, 4.5, 14.3, 8.0]), To::Curve([14.3, 11.5, 11.5, 14.3, 8.0, 14.3]), To::Line(8.0, 11.2), To::Curve([6.2, 11.2, 4.8, 9.8, 4.8, 8.0]), To::Curve([4.8, 6.2, 6.2, 4.8, 8.0, 4.8])])?;
        }
        Sign::Gear => {
            p.ring(8.0, 8.0, 4.3, 1.5);
            p.ring(8.0, 8.0, 1.5, 1.2);
            for i in 0..8 {
                let (s, c) = ((i as f32 + 0.5) * std::f32::consts::FRAC_PI_4).sin_cos();
                p.line((8.0 + 5.4 * c, 8.0 + 5.4 * s), (8.0 + 6.5 * c, 8.0 + 6.5 * s), 2.0);
            }
        }
        Sign::Dock => {
            let (a, b) = (p.at(0.9, 2.3), p.at(15.1, 13.7));
            unsafe { rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(a.X, a.Y, b.X, b.Y), radiusX: 2.8 * p.k, radiusY: 2.8 * p.k }, ink, 1.4 * p.k, None) };
            unsafe { rt.FillRoundedRectangle(&p.pill(3.8, 9.3, 12.2, 11.8), ink) };
        }
        Sign::Bolt => p.shape((9.6, 0.8), &[To::Line(3.0, 9.0), To::Line(7.2, 9.0), To::Line(6.2, 15.2), To::Line(13.0, 6.8), To::Line(8.7, 6.8)])?,
        Sign::Windows => unsafe {
            let part = |l, t, r, b| D2D1_ROUNDED_RECT { radiusX: 2.6 * p.k, radiusY: 2.6 * p.k, ..p.pill(l, t, r, b) };
            rt.DrawRoundedRectangle(&part(1.6, 1.6, 10.8, 10.8), ink, 1.4 * p.k, None);
            rt.FillRoundedRectangle(&part(5.6, 5.6, 15.0, 15.0), ink);
        },
        Sign::Lock => {
            unsafe { rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { radiusX: 2.0 * p.k, radiusY: 2.0 * p.k, ..p.pill(2.9, 7.0, 13.1, 15.0) }, ink) };
            p.arc(8.0, 5.0, 3.2, 0.0, 180.0, 1.6)?;
            p.line((4.8, 5.0), (4.8, 8.0), 1.6);
            p.line((11.2, 5.0), (11.2, 8.0), 1.6);
        }
        // The corners are round because the outline is drawn too.
        Sign::Play => triangle(&p, 4.2, 13.8, 2.6)?,
        Sign::Pause => {
            for l in [3.4, 9.4] {
                unsafe { rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { radiusX: 1.1 * p.k, radiusY: 1.1 * p.k, ..p.pill(l, 2.2, l + 3.4, 13.8) }, ink) };
            }
        }
        Sign::Skip(on) => {
            for (a, b) in if on { [(1.4, 7.6), (8.2, 14.4)] } else { [(14.6, 8.4), (7.8, 1.6)] } {
                triangle(&p, a, b, 4.1)?;
            }
        }
        Sign::Note => {
            p.dot(4.7, 12.4, 2.3);
            p.dot(11.9, 11.0, 2.3);
            p.strip(&[(6.4, 12.2), (6.4, 3.7), (13.6, 2.3), (13.6, 10.8)], 1.3)?;
            p.line((6.4, 5.0), (13.6, 3.6), 1.6);
        }
        Sign::Island => {
            let (a, b) = (p.at(0.9, 2.3), p.at(15.1, 13.7));
            unsafe { rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(a.X, a.Y, b.X, b.Y), radiusX: 2.8 * p.k, radiusY: 2.8 * p.k }, ink, 1.4 * p.k, None) };
            unsafe { rt.FillRoundedRectangle(&p.pill(4.6, 4.3, 11.4, 6.9), ink) };
        }
        Sign::Timer => {
            p.ring(8.0, 9.0, 5.7, 1.7);
            p.line((6.5, 1.0), (9.5, 1.0), 1.6);
            p.line((8.0, 1.2), (8.0, 3.2), 1.5);
            p.line((8.0, 9.0), (10.1, 6.5), 1.6);
        }
        Sign::Pad => {
            let to = [
                To::Line(11.0, 3.7),
                To::Curve([13.4, 3.7, 14.2, 5.6, 15.2, 9.6]),
                To::Curve([16.0, 12.9, 13.3, 13.9, 11.7, 11.8]),
                To::Curve([11.0, 10.9, 10.5, 10.6, 9.6, 10.6]),
                To::Line(6.4, 10.6),
                To::Curve([5.5, 10.6, 5.0, 10.9, 4.3, 11.8]),
                To::Curve([2.7, 13.9, 0.0, 12.9, 0.8, 9.6]),
                To::Curve([1.8, 5.6, 2.6, 3.7, 5.0, 3.7]),
            ];
            unsafe { rt.DrawGeometry(&path(rt, (5.0, 3.7), &to, true, |x, y| p.at(x, y))?, ink, 1.4 * p.k, None) };
            p.line((5.2, 5.9), (5.2, 8.5), 1.2);
            p.line((3.9, 7.2), (6.5, 7.2), 1.2);
            p.dot(10.2, 7.9, 0.85);
            p.dot(11.7, 6.4, 0.85);
        }
        Sign::Cross => {
            p.line((3.4, 3.4), (12.6, 12.6), 2.0);
            p.line((12.6, 3.4), (3.4, 12.6), 2.0);
        }
        Sign::Plus => {
            p.line((8.0, 2.4), (8.0, 13.6), 2.0);
            p.line((2.4, 8.0), (13.6, 8.0), 2.0);
        }
        Sign::Picture => {
            let (a, b) = (p.at(0.9, 2.3), p.at(15.1, 13.7));
            unsafe { rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(a.X, a.Y, b.X, b.Y), radiusX: 2.8 * p.k, radiusY: 2.8 * p.k }, ink, 1.4 * p.k, None) };
            p.dot(5.0, 5.9, 1.4);
            p.shape((2.6, 12.0), &[To::Line(6.0, 8.2), To::Line(7.9, 10.1), To::Line(10.7, 6.6), To::Line(13.5, 10.2), To::Line(13.5, 12.0)])?;
        }
        Sign::Again => {
            p.arc(8.0, 8.4, 5.7, 20.0, -265.0, 1.7)?;
            p.shape((7.6, -0.3), &[To::Line(11.9, 2.7), To::Line(7.6, 5.7)])?;
        }
        Sign::Drop(full) => {
            p.ring(8.0, 8.0, 6.2, 1.5);
            if full {
                p.dot(8.0, 8.0, 5.6);
            }
        }
        Sign::Loupe(more) => {
            p.ring(6.9, 6.9, 5.2, 1.5);
            p.line((10.8, 10.8), (14.4, 14.4), 1.9);
            p.line((4.6, 6.9), (9.2, 6.9), 1.4);
            if more {
                p.line((6.9, 4.6), (6.9, 9.2), 1.4);
            }
        }
        Sign::Turn => {
            unsafe { rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { radiusX: 1.8 * p.k, radiusY: 1.8 * p.k, ..p.pill(1.7, 6.7, 9.7, 14.7) }, ink, 1.5 * p.k, None) };
            p.arc(7.4, 8.0, 5.8, 95.0, 8.0, 1.5)?;
            p.shape((10.6, 7.2), &[To::Line(15.8, 7.2), To::Line(13.2, 10.9)])?;
        }
        Sign::Folder => {
            let g = path(rt, (1.5, 5.0), &[To::Curve([1.5, 3.9, 2.1, 3.2, 3.2, 3.2]), To::Line(5.4, 3.2), To::Curve([6.7, 3.2, 6.9, 5.0, 8.2, 5.0]), To::Line(12.8, 5.0), To::Curve([13.9, 5.0, 14.5, 5.6, 14.5, 6.7]), To::Line(14.5, 11.4), To::Curve([14.5, 12.5, 13.9, 13.1, 12.8, 13.1]), To::Line(3.2, 13.1), To::Curve([2.1, 13.1, 1.5, 12.5, 1.5, 11.4])], true, |x, y| p.at(x, y))?;
            unsafe { rt.DrawGeometry(&g, ink, 1.4 * p.k, &p.round) };
            p.line((1.9, 7.4), (14.1, 7.4), 1.2);
        }
        Sign::Corners => {
            for (x, y) in [(1.6, 2.6), (14.4, 2.6), (1.6, 13.4), (14.4, 13.4)] {
                let (dx, dy) = (if x < 8.0 { 3.6 } else { -3.6 }, if y < 8.0 { 3.2 } else { -3.2 });
                p.strip(&[(x + dx, y), (x, y), (x, y + dy)], 1.6)?;
            }
            p.ring(8.0, 8.0, 2.3, 1.5);
        }
        Sign::Side => {
            unsafe { rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { radiusX: 2.8 * p.k, radiusY: 2.8 * p.k, ..p.pill(0.9, 2.3, 15.1, 13.7) }, ink, 1.4 * p.k, None) };
            p.line((6.2, 2.8), (6.2, 13.2), 1.3);
            for y in [5.2, 7.4, 9.6] {
                p.line((3.0, y), (4.1, y), 1.1);
            }
        }
        Sign::Arrow(on) => {
            let x = |v: f32| if on { v } else { 16.0 - v };
            p.strip(&[(x(5.8), 2.8), (x(11.0), 8.0), (x(5.8), 13.2)], 1.9)?;
        }
        Sign::Out => {
            unsafe { rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { radiusX: 3.4 * p.k, radiusY: 3.4 * p.k, ..p.pill(1.5, 1.5, 14.5, 14.5) }, ink, 1.4 * p.k, None) };
            p.line((5.3, 10.7), (10.4, 5.6), 1.5);
            p.strip(&[(6.2, 5.3), (10.7, 5.3), (10.7, 9.8)], 1.5)?;
        }
        Sign::Home => {
            p.strip(&[(1.4, 8.0), (8.0, 2.0), (14.6, 8.0)], 1.5)?;
            p.strip(&[(3.3, 7.4), (3.3, 13.8), (12.7, 13.8), (12.7, 7.4)], 1.4)?;
            p.strip(&[(6.6, 13.6), (6.6, 10.0), (9.4, 10.0), (9.4, 13.6)], 1.3)?;
        }
        Sign::Page => {
            p.strip(&[(3.2, 8.0), (3.2, 1.6), (9.2, 1.6), (12.8, 5.2), (12.8, 14.4), (3.2, 14.4), (3.2, 8.0)], 1.4)?;
            p.strip(&[(9.0, 1.8), (9.0, 5.4), (12.6, 5.4)], 1.2)?;
        }
        Sign::Down => {
            p.ring(8.0, 8.0, 6.4, 1.4);
            p.line((8.0, 4.6), (8.0, 11.0), 1.4);
            p.strip(&[(5.4, 8.6), (8.0, 11.2), (10.6, 8.6)], 1.4)?;
        }
        Sign::Film => {
            p.frame(1.2, 2.9, 14.8, 13.1, 2.4);
            p.shape((6.3, 5.5), &[To::Line(10.8, 8.0), To::Line(6.3, 10.5)])?;
        }
        Sign::Apps => (0..9).for_each(|i| p.dot(3.0 + 5.0 * (i % 3) as f32, 3.0 + 5.0 * (i / 3) as f32, 1.55)),
        Sign::Drive => {
            p.frame(1.0, 4.2, 15.0, 11.8, 2.2);
            p.dot(12.0, 8.0, 1.0);
            p.line((3.9, 8.0), (7.6, 8.0), 1.2);
        }
        Sign::Cloud => {
            let c = |a, b, c, d, e, f| To::Curve([a, b, c, d, e, f]);
            let all = [c(2.2, 12.6, 0.8, 11.1, 0.8, 9.3), c(0.8, 7.6, 2.0, 6.3, 3.6, 6.1), c(4.1, 3.9, 5.9, 2.9, 7.7, 2.9), c(9.8, 2.9, 11.5, 4.3, 11.9, 6.3), c(13.9, 6.4, 15.2, 7.8, 15.2, 9.5), c(15.2, 11.3, 13.8, 12.6, 12.0, 12.6)];
            let g = path(rt, (4.4, 12.6), &all, true, |x, y| p.at(x, y))?;
            unsafe { rt.DrawGeometry(&g, ink, 1.4 * p.k, &p.round) };
        }
        Sign::Bin => {
            p.line((2.0, 4.0), (14.0, 4.0), 1.4);
            p.strip(&[(6.0, 3.8), (6.0, 1.8), (10.0, 1.8), (10.0, 3.8)], 1.2)?;
            p.strip(&[(3.5, 4.2), (4.3, 14.4), (11.7, 14.4), (12.5, 4.2)], 1.4)?;
            p.line((6.5, 6.8), (6.7, 11.8), 1.1);
            p.line((9.5, 6.8), (9.3, 11.8), 1.1);
        }
        Sign::Chevron(on) => {
            let x = |v: f32| if on { v } else { 16.0 - v };
            p.strip(&[(x(5.8), 2.8), (x(10.8), 8.0), (x(5.8), 13.2)], 1.9)?;
        }
        Sign::Grid => {
            for (l, t) in [(1.8, 1.8), (9.2, 1.8), (1.8, 9.2), (9.2, 9.2)] {
                p.frame(l, t, l + 5.0, t + 5.0, 1.3);
            }
        }
        Sign::Badge => {
            p.strip(&[(7.0, 4.0), (4.0, 4.0), (2.0, 6.0), (2.0, 12.0), (4.0, 14.0), (10.0, 14.0), (12.0, 12.0), (12.0, 9.2)], 1.5)?;
            p.dot(11.8, 4.2, 3.3);
        }
        Sign::Lines => {
            for y in [3.4, 8.0, 12.6] {
                p.dot(2.4, y, 1.0);
                p.line((5.6, y), (14.4, y), 1.5);
            }
        }
        Sign::Columns => {
            p.frame(1.6, 2.6, 14.4, 13.4, 1.3);
            p.line((5.9, 2.8), (5.9, 13.2), 1.2);
            p.line((10.1, 2.8), (10.1, 13.2), 1.2);
        }
        Sign::Gallery => {
            p.frame(1.6, 2.4, 14.4, 10.0, 1.3);
            for x in [3.2, 8.0, 12.8] {
                p.dot(x, 13.2, 1.1);
            }
        }
        Sign::Sort => {
            p.line((4.8, 13.2), (4.8, 3.0), 1.5);
            p.strip(&[(2.0, 5.8), (4.8, 2.8), (7.6, 5.8)], 1.5)?;
            p.line((11.2, 2.8), (11.2, 13.0), 1.5);
            p.strip(&[(8.4, 10.2), (11.2, 13.2), (14.0, 10.2)], 1.5)?;
        }
    }
    Ok(())
}

/// The bin: a glass basket with thin ribs, and crumpled paper in it when it is not empty.
pub fn bin(rt: &ID2D1RenderTarget, n: f32, full: bool, light: bool) -> Result<()> {
    let k = n / 100.0;
    let at = |x: f32, y: f32| Vector2 { X: x * k, Y: y * k };
    let shade = |v: f32, a: f32| brush(rt, rgba(v, v, v, a));
    unsafe {
        // the back of the rim, seen through the opening
        let rim = |i: f32| D2D1_ELLIPSE { point: at(50.0, 17.0), radiusX: (37.0 - i) * k, radiusY: (7.5 - i * 0.35) * k };
        rt.FillEllipse(&rim(0.0), &shade(0.35, 0.42)?);
        if full {
            for (x, y, r, v) in [(35.0, 17.0, 13.0, 0.93), (62.0, 15.0, 14.0, 0.97), (49.0, 9.0, 11.0, 1.0)] {
                let p: Vec<_> = (0..9).map(|i| { let a = i as f32 * std::f32::consts::TAU / 9.0; let q = r * (0.86 + 0.16 * ((i * i * 7 % 5) as f32 / 4.0)); (x + q * a.cos(), y + q * a.sin()) }).collect();
                let to: Vec<_> = p[1..].iter().map(|p| To::Line(p.0, p.1)).collect();
                let g = path(rt, p[0], &to, true, at)?;
                rt.FillGeometry(&g, &shade(v, 1.0)?, None);
                rt.DrawGeometry(&g, &shade(0.55, 0.55)?, 0.9 * k, None);
                rt.DrawLine(at(p[1].0, p[1].1), at(x - r * 0.2, y), &shade(0.6, 0.5)?, 0.9 * k, None);
                rt.DrawLine(at(p[4].0, p[4].1), at(x - r * 0.2, y), &shade(0.6, 0.5)?, 0.9 * k, None);
                rt.DrawLine(at(p[7].0, p[7].1), at(x - r * 0.2, y), &shade(0.6, 0.5)?, 0.9 * k, None);
            }
        }
        // the body, narrower at the bottom
        let body = path(
            rt,
            (13.0, 17.0),
            &[To::Curve([15.0, 27.0, 85.0, 27.0, 87.0, 17.0]), To::Line(78.0, 88.0), To::Curve([77.0, 97.0, 23.0, 97.0, 22.0, 88.0])],
            true,
            at,
        )?;
        let stop = |p: f32, v: f32, a: f32| D2D1_GRADIENT_STOP { position: p, color: rgba(v, v, v + 0.01, a) };
        let a = if light { 0.80 } else { 0.70 };
        let across = rt.CreateGradientStopCollection(
            &[stop(0.0, 0.84, a), stop(0.12, 1.0, a), stop(0.42, 0.94, a * 0.82), stop(0.72, 0.99, a), stop(1.0, 0.78, a)],
            D2D1_GAMMA_2_2,
            D2D1_EXTEND_MODE_CLAMP,
        )?;
        let glass = rt.CreateLinearGradientBrush(&D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES { startPoint: at(13.0, 0.0), endPoint: at(87.0, 0.0) }, None, &across)?;
        rt.FillGeometry(&body, &glass, None);
        for i in 0..9 {
            let t = (i as f32 - 4.0) / 4.0;
            let (top, low) = (50.0 + 33.0 * t, 50.0 + 25.5 * t);
            let sag = (1.0 - t * t).max(0.0).sqrt();
            let (a, b) = (at(top, 24.0 + 5.0 * sag), at(low, 85.0 + 5.5 * sag));
            rt.DrawLine(a, b, &shade(0.45, 0.24)?, 1.2 * k, None);
            rt.DrawLine(Vector2 { X: a.X + 1.2 * k, ..a }, Vector2 { X: b.X + 1.2 * k, ..b }, &shade(1.0, 0.55)?, 0.9 * k, None);
        }
        rt.DrawGeometry(&body, &shade(0.25, if light { 0.30 } else { 0.22 })?, 1.0 * k, None);
        rt.DrawEllipse(&rim(0.0), &shade(0.99, 0.95)?, 2.6 * k, None);
        rt.DrawEllipse(&rim(-1.4), &shade(0.2, 0.22)?, 0.8 * k, None);
    }
    Ok(())
}

/// A battery as one solid shape: the empty part is faint, the full part strong. The bolt means it is charging.
pub fn draw_battery(rt: &ID2D1RenderTarget, x: f32, cy: f32, s: f32, b: sys::Battery, ink: &ID2D1SolidColorBrush, white: bool) -> Result<()> {
    let (w, h) = (23.0 * s, 12.0 * s);
    let v = if white { 1.0 } else { 0.0 };
    let empty = brush(rt, rgba(v, v, v, 0.36))?;
    let low = brush(rt, rgba(1.0, 0.27, 0.23, 1.0))?;
    let body = D2D1_ROUNDED_RECT { rect: rect(x, cy - h / 2.0, x + w, cy + h / 2.0), radiusX: 3.7 * s, radiusY: 3.7 * s };
    let part = |l: f32, r: f32, c: &ID2D1SolidColorBrush| unsafe {
        rt.PushAxisAlignedClip(&rect(l, cy - h, r, cy + h), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.FillRoundedRectangle(&body, c);
        rt.PopAxisAlignedClip();
    };
    let full = x + w * (b.pct as f32 / 100.0).clamp(0.12, 1.0);
    part(x, full, if b.pct <= 20 && !b.plugged { &low } else { ink });
    part(full, x + w, &empty);
    // the small contact at the right
    unsafe {
        rt.PushAxisAlignedClip(&rect(x + w + 1.0 * s, cy - h, x + w + 4.0 * s, cy + h), D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
        rt.FillEllipse(&D2D1_ELLIPSE { point: windows_numerics::Vector2 { X: x + w + 0.9 * s, Y: cy }, radiusX: 1.7 * s, radiusY: 2.2 * s }, if b.pct >= 100 { ink } else { &empty });
        rt.PopAxisAlignedClip();
    }
    if b.plugged {
        let c = if white { 0.0 } else { 1.0 };
        sign(rt, Sign::Bolt, rect(x, cy - h / 2.0, x + w, cy + h / 2.0), 9.6 * s, &brush(rt, rgba(c, c, c, 0.88))?)?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Draws every symbol large and in its real size. With LUMRA_SHEET set, the sheet is written there as a picture (PPM).
    #[test]
    fn every_symbol_can_be_drawn() {
        let g = Gfx::new().unwrap();
        let all = [
            Sign::Wifi, Sign::WifiOff, Sign::Waves(1), Sign::Waves(2), Sign::Wired, Sign::Control, Sign::Search, Sign::Sound(0), Sign::Sound(1), Sign::Sound(2), Sign::Sound(3),
            Sign::Bluetooth, Sign::Halves, Sign::Gear, Sign::Dock, Sign::Sun(false), Sign::Sun(true), Sign::Bolt, Sign::Windows, Sign::Lock, Sign::Play, Sign::Pause, Sign::Skip(false), Sign::Skip(true), Sign::Note, Sign::Island, Sign::Timer, Sign::Pad, Sign::Cross, Sign::Again, Sign::Drop(false), Sign::Drop(true),
            Sign::Loupe(false), Sign::Loupe(true), Sign::Turn, Sign::Folder, Sign::Side, Sign::Corners, Sign::Arrow(false), Sign::Arrow(true), Sign::Out, Sign::Picture,
            Sign::Home, Sign::Page, Sign::Down, Sign::Film, Sign::Apps, Sign::Drive, Sign::Cloud, Sign::Bin, Sign::Chevron(false), Sign::Chevron(true), Sign::Grid, Sign::Lines, Sign::Columns, Sign::Gallery, Sign::Sort, Sign::Badge,
        ];
        let (w, h) = (all.len() as i32 * 80, 430);
        let s = g
            .sprite(w, h, |rt| {
                unsafe { rt.Clear(Some(&rgba(0.36, 0.33, 0.35, 1.0))) };
                let ink = brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?;
                for (i, s) in all.iter().enumerate() {
                    let x = i as f32 * 80.0;
                    sign(rt, *s, rect(x, 0.0, x + 80.0, 80.0), 56.0, &ink)?;
                    sign(rt, *s, rect(x, 80.0, x + 80.0, 120.0), 19.0, &ink)?;
                }
                let b = |pct, plugged| crate::sys::Battery { present: true, pct, plugged, charging: plugged, left: 0 };
                for (i, b) in [b(100, false), b(100, true), b(64, false), b(64, true), b(35, false), b(12, false), b(3, true)].into_iter().enumerate() {
                    draw_battery(rt, 20.0 + i as f32 * 130.0, 160.0, 3.4, b, &ink, true)?;
                    draw_battery(rt, 20.0 + i as f32 * 130.0, 208.0, 1.25, b, &ink, true)?;
                }
                for (i, (full, light)) in [(false, false), (true, false), (false, true), (true, true)].into_iter().enumerate() {
                    unsafe { rt.SetTransform(&windows_numerics::Matrix3x2::translation(20.0 + i as f32 * 220.0, 230.0)) };
                    bin(rt, 190.0, full, light)?;
                }
                Ok(())
            })
            .unwrap();
        let (cw, _, cover) = s.cover();
        for i in 0..all.len() {
            let n = (0..80 * 80).filter(|p| cover[(p / 80 + 1) * cw as usize + i * 80 + p % 80 + 1] == 255).count();
            assert_eq!(n, 80 * 80, "the ground is solid everywhere");
        }
        if let Some(p) = std::env::var_os("LUMRA_SHEET") {
            let mut out = format!("P6 {} {} 255\n", s.width() as i32 + 2, s.height() as i32 + 2).into_bytes();
            out.extend(s.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(p, out).unwrap();
        }
    }
}
