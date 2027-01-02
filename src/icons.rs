//! App icons on matching rounded tiles, shared by the dock and the search window.
use crate::{
    app::app,
    apps::{self, Pixels, QUESTION},
    gfx::*,
    own,
    signs::{self, Sign, sign},
    stack, sys,
};
use std::{
    cell::RefCell,
    collections::HashMap,
    io::{self, Read, Write},
    process::{Child, Command, Stdio},
    sync::{
        OnceLock,
        mpsc::{RecvTimeoutError, Sender, channel},
    },
    time::Duration,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{
            Direct2D::{Common::*, *},
            Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM,
        },
        System::Ole::OleInitialize,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};
use windows_numerics::{Matrix3x2, Vector2};

pub const BIN: &str = "::{645FF040-5081-101B-9F08-00AA002F954E}";
pub const APPS: &str = "lumra:apps";
pub const LOADED: u32 = WM_APP + 1;

struct Art {
    px: Pixels,
    pale: bool, // nearly white, so it needs a dark tile to be visible
    full: bool, // the picture already fills its square, so it needs no tile behind it
}

pub struct Icons {
    owner: HWND,
    tiles: RefCell<HashMap<String, Tile>>,
}

/// One finished tile. The original picture is dropped as soon as the tile is drawn.
#[derive(Default)]
struct Tile {
    size: i32, // largest size asked for
    pic: Option<Sprite>,
}

type Job = (isize, String, i32);

/// Icons come from disk, so one thread asks for them and posts the result to the window that wants it.
fn loader() -> &'static Sender<Job> {
    static S: OnceLock<Sender<Job>> = OnceLock::new();
    S.get_or_init(|| {
        let (tx, jobs) = channel::<Job>();
        std::thread::spawn(move || {
            let mut helper: Option<Helper> = None;
            loop {
                let next = if helper.is_some() { jobs.recv_timeout(Duration::from_secs(1)) } else { jobs.recv().map_err(Into::into) };
                let (to, id, px) = match next {
                    Ok(j) => j,
                    Err(RecvTimeoutError::Timeout) => {
                        helper = None;
                        continue;
                    }
                    Err(RecvTimeoutError::Disconnected) => return,
                };
                let mut pic = None;
                for _ in 0..2 {
                    // A broken icon handler can only take the helper down. Try once more with a new one.
                    match helper.take().map_or_else(Helper::start, Ok).and_then(|mut h| h.ask(&id, px).map(|p| (h, p))) {
                        Ok((h, p)) => {
                            (helper, pic) = (Some(h), p);
                            break;
                        }
                        Err(_) => continue,
                    }
                }
                let r = Box::into_raw(Box::new((id, px, pic)));
                if unsafe { PostMessageW(Some(HWND(to as *mut _)), LOADED, WPARAM(0), LPARAM(r as isize)) }.is_err() {
                    drop(unsafe { Box::from_raw(r) });
                }
            }
        });
        tx
    })
}

/// Asks for a plain icon without a tile. It comes with a LOADED message, for `plain`.
pub fn want_plain(owner: HWND, id: &str, px: i32) {
    let _ = loader().send((owner.0 as isize, id.into(), px));
}
pub fn plain(l: LPARAM) -> (String, i32, Option<Pixels>) {
    *unsafe { Box::from_raw(l.0 as *mut _) }
}

/// Windows' icon code keeps some 50 MB after reading many icons and never returns it. So it runs in a second,
/// short-lived copy of this program ("lumra icons"), and everything is free again once that has closed.
struct Helper(Child);

impl Helper {
    fn start() -> io::Result<Self> {
        Command::new(std::env::current_exe()?).arg("icons").stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().map(Self)
    }

    fn ask(&mut self, id: &str, px: i32) -> io::Result<Option<Pixels>> {
        let (Some(to), Some(from)) = (self.0.stdin.as_mut(), self.0.stdout.as_mut()) else { return Err(io::ErrorKind::BrokenPipe.into()) };
        writeln!(to, "{px} {id}")?;
        let mut n = [0; 4];
        from.read_exact(&mut n)?;
        let size = u32::from_le_bytes(n);
        if size == 0 || size > 4096 {
            return Ok(None);
        }
        let mut data = vec![0; (size * size * 4) as usize];
        from.read_exact(&mut data)?;
        Ok(Some(Pixels { size, data }))
    }
}

impl Drop for Helper {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// The helper's side: one icon per line until the other end closes.
pub fn serve() {
    let _ = unsafe { OleInitialize(None) };
    let mut out = io::stdout().lock();
    for line in io::stdin().lines().map_while(|l| l.ok()) {
        let Some((px, id)) = line.split_once(' ') else { continue };
        let px = px.parse().unwrap_or(64);
        let sent = match apps::icon(id, px).map(|p| shrink(p, px)) {
            Some(p) => out.write_all(&p.size.to_le_bytes()).and_then(|_| out.write_all(&p.data)),
            None => out.write_all(&[0; 4]),
        };
        if sent.and_then(|_| out.flush()).is_err() {
            return;
        }
    }
}

impl Icons {
    pub fn new(owner: HWND) -> Self {
        Self { owner, tiles: Default::default() }
    }

    pub fn clear(&self) {
        *self.tiles.borrow_mut() = HashMap::new();
    }

    /// Asks for every icon again, after the look changed. The old ones stay until the new ones are ready.
    pub fn renew(&self) {
        self.tiles.borrow_mut().values_mut().for_each(|t| t.size = 0);
    }

    /// Forgets one icon, so that it is drawn again.
    pub fn redo(&self, id: &str, px: i32) {
        self.tiles.borrow_mut().remove(id);
        self.want(id, px);
    }

    /// Asks for an icon that will be shown at most `px` pixels large.
    pub fn want(&self, id: &str, px: i32) {
        let mut tiles = self.tiles.borrow_mut();
        if tiles.get(id).is_some_and(|t| t.size >= px) {
            return;
        }
        let t = tiles.entry(id.into()).or_default();
        t.size = px;
        if id.is_empty() || id == APPS || id == QUESTION || own::by_id(id).is_some() || stack::path(id).is_some() || id == BIN && app().cfg().b("dock.icon_plates", true) {
            t.pic = self.draw(px, id, None).ok();
        } else {
            let _ = loader().send((self.owner.0 as isize, id.into(), px));
        }
    }

    /// Takes the picture out of a LOADED message.
    pub fn loaded(&self, l: LPARAM) {
        let (id, size, px) = *unsafe { Box::from_raw(l.0 as *mut (String, i32, Option<Pixels>)) };
        // Ignore icons nobody waits for any more, for example after the search window closed.
        let wanted = self.tiles.borrow().get(&id).is_some_and(|t| t.size == size);
        if let (Some(px), true) = (px, wanted) {
            let art = Art { pale: is_pale(&px), full: fills_square(&px), px };
            if let Ok(pic) = self.draw(size, &id, Some(&art)) {
                self.tiles.borrow_mut().insert(id, Tile { size, pic: Some(pic) });
            }
        }
    }

    fn draw(&self, n: i32, id: &str, art: Option<&Art>) -> Result<Sprite> {
        app().gfx.sprite(n, n, |rt| self.tile(rt, id, art, n as f32, app().light()))
    }

    pub fn paint(&self, to: &Canvas, id: &str, x: f32, y: f32, s: f32) {
        self.want("", s.ceil() as i32); // the empty tile stands in while an icon loads
        let _ = self.ready(to, id, x, y, s) || self.ready(to, "", x, y, s);
    }

    /// Paints an icon only if it has been loaded.
    pub fn ready(&self, to: &Canvas, id: &str, x: f32, y: f32, s: f32) -> bool {
        let tiles = self.tiles.borrow();
        let pic = tiles.get(id).and_then(|t| t.pic.as_ref());
        if let Some(p) = pic {
            to.put(p, x, y, s, s);
        }
        pic.is_some()
    }

    /// Draws one finished tile: background, picture and edge.
    fn tile(&self, rt: &ID2D1RenderTarget, id: &str, art: Option<&Art>, s: f32, light: bool) -> Result<()> {
        let plates = app().cfg().b("dock.icon_plates", true);
        let shape = squircle(rt, s, 0.5)?;
        unsafe {
            if id == BIN && plates {
                return signs::bin(rt, s, sys::bin_full(), light);
            }
            if let Some(p) = stack::path(id) {
                return stack::icon(rt, &p, s);
            }
            if id == APPS || id == own::WELCOME.id {
                return lumra(rt, s, light);
            }
            if id == QUESTION {
                shield(rt, &shape, s)?;
                return edge(rt, s, light);
            }
            if id == own::SETTINGS.id {
                rt.FillGeometry(&shape, &vertical(rt, s, [0.72, 0.73, 0.76], [0.45, 0.46, 0.50])?, None);
                let all = |d: f32| rect(0.0, d, s, s + d);
                sign(rt, Sign::Gear, all(s * 0.02), s * 0.66, &brush(rt, rgba(0.0, 0.0, 0.0, 0.22))?)?;
                sign(rt, Sign::Gear, all(0.0), s * 0.66, &brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?)?;
                return edge(rt, s, light);
            }
            if id == own::ACTIVITY.id {
                // A dark screen with a pulse on it.
                rt.FillGeometry(&shape, &vertical(rt, s, [0.24, 0.25, 0.28], [0.09, 0.09, 0.11])?, None);
                let faint = brush(rt, rgba(1.0, 1.0, 1.0, 0.09))?;
                for i in 1..5 {
                    let y = s * 0.2 * i as f32;
                    rt.DrawLine(Vector2 { X: s * 0.1, Y: y }, Vector2 { X: s * 0.9, Y: y }, &faint, s * 0.012, None);
                }
                let p = |x: f32, y: f32| signs::To::Line(x, y);
                let pulse = signs::path(rt, (0.12, 0.54), &[p(0.30, 0.54), p(0.37, 0.43), p(0.45, 0.76), p(0.57, 0.22), p(0.66, 0.62), p(0.71, 0.54), p(0.88, 0.54)], false, |x, y| Vector2 { X: x * s, Y: y * s })?;
                rt.DrawGeometry(&pulse, &brush(rt, rgba(0.30, 0.86, 0.40, 0.25))?, s * 0.11, None);
                rt.DrawGeometry(&pulse, &brush(rt, rgba(0.36, 0.92, 0.46, 1.0))?, s * 0.05, None);
                return edge(rt, s, light);
            }
            if id == own::PREVIEW.id {
                preview(rt, &shape, s)?;
                return edge(rt, s, light);
            }
            if id == own::FILES.id {
                return files(rt, &shape, s, light);
            }
            let Some(p) = art else {
                rt.FillGeometry(&shape, &brush(rt, app().ink(0.12))?, None); // still loading
                return Ok(());
            };
            let n = p.px.size;
            let format = |alpha| D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: alpha }, dpiX: 96.0, dpiY: 96.0 };
            let bitmap = |px: &[u8]| rt.CreateBitmap(D2D_SIZE_U { width: n, height: n }, Some(px.as_ptr() as *const _), n * 4, &format(D2D1_ALPHA_MODE_PREMULTIPLIED));
            let bmp = &bitmap(&p.px.data)?;
            let draw = |b: &ID2D1Bitmap, i: f32, down: f32, a: f32| rt.DrawBitmap(b, Some(&rect(i, i + down, s - i, s - i + down)), a, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            if !plates {
                draw(bmp, 0.0, 0.0, 1.0);
            } else if p.full {
                let k = s / n as f32;
                let b = rt.CreateBitmapBrush(bmp, None, None)?;
                b.SetInterpolationMode(D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
                b.SetTransform(&Matrix3x2::scale(k, k));
                rt.FillGeometry(&shape, &b, None);
                edge(rt, s, light)?;
            } else {
                let (hi, lo) = if p.pale { ([0.27, 0.27, 0.29], [0.10, 0.10, 0.115]) } else { ([1.0, 1.0, 1.0], [0.89, 0.90, 0.94]) };
                rt.FillGeometry(&shape, &vertical(rt, s, hi, lo)?, None);
                // The logo lies on the tile as a layer of its own, so it casts a small soft shadow.
                let dark: Vec<u8> = p.px.data.chunks_exact(4).flat_map(|c| [0, 0, 0, c[3]]).collect();
                let dark = bitmap(&dark)?;
                for (d, a) in [(0.010, 0.10), (0.022, 0.08), (0.036, 0.05)] {
                    draw(&dark, s * 0.14, s * d, a);
                }
                draw(bmp, s * 0.14, 0.0, 1.0);
                edge(rt, s, light)?;
            }
        }
        Ok(())
    }
}

fn shield(rt: &ID2D1RenderTarget, shape: &ID2D1PathGeometry, s: f32) -> Result<()> {
    use signs::To::{Curve, Line};
    let outline = |down: f32| {
        let sides = [
            Curve([0.60, 0.25, 0.69, 0.28, 0.77, 0.28]),
            Line(0.77, 0.49),
            Curve([0.77, 0.66, 0.66, 0.78, 0.50, 0.85]),
            Curve([0.34, 0.78, 0.23, 0.66, 0.23, 0.49]),
            Line(0.23, 0.28),
            Curve([0.31, 0.28, 0.40, 0.25, 0.50, 0.17]),
        ];
        signs::path(rt, (0.50, 0.17), &sides, true, |x, y| Vector2 { X: x * s, Y: (y + down) * s })
    };
    let quarter = |left: f32, top: f32| rect(left * s, top * s, (left + 0.5) * s, (top + 0.5) * s);
    unsafe {
        rt.FillGeometry(shape, &vertical(rt, s, [1.0, 1.0, 1.0], [0.89, 0.90, 0.94])?, None);
        rt.FillGeometry(&outline(0.02)?, &brush(rt, rgba(0.0, 0.0, 0.0, 0.18))?, None);
        let body = outline(0.0)?;
        rt.FillGeometry(&body, &vertical(rt, s, [0.99, 0.80, 0.25], [0.96, 0.66, 0.10])?, None);
        let other = vertical(rt, s, [0.62, 0.64, 0.68], [0.36, 0.38, 0.42])?;
        for q in [quarter(0.0, 0.0), quarter(0.5, 0.5)] {
            rt.PushAxisAlignedClip(&q, D2D1_ANTIALIAS_MODE_PER_PRIMITIVE);
            rt.FillGeometry(&body, &other, None);
            rt.PopAxisAlignedClip();
        }
        rt.DrawGeometry(&body, &brush(rt, rgba(0.0, 0.0, 0.0, 0.25))?, s * 0.012, None);
    }
    Ok(())
}

/// The Apps icon, which is that of Lumra too.
pub fn lumra(rt: &ID2D1RenderTarget, s: f32, light: bool) -> Result<()> {
    unsafe {
        // Our own drawing: a grid of coloured dots.
        rt.FillGeometry(&squircle(rt, s, 0.5)?, &vertical(rt, s, [1.0, 1.0, 1.0], [0.89, 0.90, 0.94])?, None);
        let cols = [(1.0, 0.27, 0.23), (1.0, 0.62, 0.04), (0.2, 0.78, 0.35), (0.04, 0.52, 1.0), (0.69, 0.32, 0.87), (1.0, 0.8, 0.0), (0.35, 0.78, 0.98), (1.0, 0.22, 0.45), (0.55, 0.55, 0.6)];
        for (i, c) in cols.iter().enumerate() {
            let (cx, cy, q) = (s * (0.27 + 0.23 * (i % 3) as f32), s * (0.27 + 0.23 * (i / 3) as f32), s * 0.082);
            let dot = |d: f32| D2D1_ROUNDED_RECT { rect: rect(cx - q, cy - q + d, cx + q, cy + q + d), radiusX: q * 0.62, radiusY: q * 0.62 };
            rt.FillRoundedRectangle(&dot(s * 0.012), &brush(rt, rgba(0.0, 0.0, 0.0, 0.16))?);
            rt.FillRoundedRectangle(&dot(0.0), &brush(rt, rgba(c.0, c.1, c.2, 1.0))?);
        }
        edge(rt, s, light)
    }
}

/// The icon of Preview: a picture of hills, and a magnifying glass on it.
fn preview(rt: &ID2D1RenderTarget, shape: &ID2D1PathGeometry, s: f32) -> Result<()> {
    let at = |x: f32, y: f32| Vector2 { X: x * s, Y: y * s };
    let solid = |c: [f32; 3], a: f32| brush(rt, rgba(c[0], c[1], c[2], a));
    let disc = |x: f32, y: f32, r: f32| D2D1_ELLIPSE { point: at(x, y), radiusX: r * s, radiusY: r * s };
    let stop = |p: f32, c: [f32; 3], a: f32| D2D1_GRADIENT_STOP { position: p, color: rgba(c[0], c[1], c[2], a) };
    let over = |from: f32, to: f32, a: [f32; 3], b: [f32; 3]| gradient(rt, &[stop(0.0, a, 1.0), stop(1.0, b, 1.0)], (0.0, from * s), (0.0, to * s));
    unsafe {
        rt.FillGeometry(shape, &vertical(rt, s, [1.0, 1.0, 1.0], [0.88, 0.90, 0.94])?, None);
        // the picture
        let frame = |i: f32, d: f32| D2D1_ROUNDED_RECT { rect: rect((0.13 - i) * s, (0.17 - i + d) * s, (0.87 + i) * s, (0.75 + i + d) * s), radiusX: (0.07 + i) * s, radiusY: (0.07 + i) * s };
        for (i, a) in [(0.022, 0.05), (0.012, 0.08), (0.004, 0.12)] {
            rt.FillRoundedRectangle(&frame(i, 0.012), &solid([0.0; 3], a)?);
        }
        rt.FillRoundedRectangle(&frame(0.0, 0.0), &over(0.17, 0.75, [0.20, 0.56, 0.98], [0.72, 0.89, 1.0])?);
        rt.FillEllipse(&disc(0.32, 0.33, 0.07), &solid([1.0, 0.86, 0.28], 1.0)?);
        // The hills end where the picture does.
        let clip = rt.GetFactory()?.CreateRoundedRectangleGeometry(&frame(0.0, 0.0))?;
        let hill = |from: (f32, f32), to: [f32; 6], a: [f32; 3], b: [f32; 3]| -> Result<()> {
            let g = signs::path(rt, (from.0, 0.80), &[signs::To::Line(from.0, from.1), signs::To::Curve(to), signs::To::Line(to[4], 0.80)], true, at)?;
            let f = rt.GetFactory()?.CreatePathGeometry()?;
            let k = f.Open()?;
            g.CombineWithGeometry(&clip, D2D1_COMBINE_MODE_INTERSECT, None, 0.05, &k)?;
            k.Close()?;
            rt.FillGeometry(&f, &over(0.40, 0.75, a, b)?, None);
            Ok(())
        };
        hill((0.30, 0.76), [0.50, 0.30, 0.66, 0.30, 0.95, 0.62], [0.24, 0.62, 0.52], [0.16, 0.50, 0.44])?;
        hill((0.10, 0.56), [0.30, 0.44, 0.46, 0.66, 0.92, 0.72], [0.45, 0.80, 0.36], [0.26, 0.64, 0.30])?;
        // the magnifying glass
        let (x, y, r) = (0.60, 0.56, 0.19);
        let ends = signs::round_ends(rt)?;
        let grip = |d: f32, w: f32, b: &ID2D1Brush| rt.DrawLine(at(x + r * 0.78, y + r * 0.78 + d), at(0.845, 0.805 + d), b, w * s, &ends);
        grip(0.014, 0.10, &solid([0.0; 3], 0.20)?.cast()?);
        grip(0.0, 0.088, &over(0.66, 0.86, [0.42, 0.43, 0.47], [0.20, 0.20, 0.23])?.cast()?);
        rt.FillEllipse(&disc(x, y, r), &solid([1.0; 3], 0.34)?);
        rt.DrawEllipse(&disc(x, y + 0.012, r + 0.012), &solid([0.0; 3], 0.16)?, 0.05 * s, None);
        rt.DrawEllipse(&disc(x, y, r), &over(y - r, y + r, [0.99, 0.99, 1.0], [0.72, 0.74, 0.79])?, 0.052 * s, None);
        rt.DrawEllipse(&disc(x, y, r + 0.027), &solid([0.0; 3], 0.22)?, 0.006 * s, None);
        rt.DrawEllipse(&disc(x, y, r - 0.027), &solid([0.0; 3], 0.20)?, 0.006 * s, None);
    }
    Ok(())
}

/// The icon of Files: two sheets in a folder of glass, whose upper edge glows.
fn files(rt: &ID2D1RenderTarget, shape: &ID2D1PathGeometry, s: f32, light: bool) -> Result<()> {
    let at = |x: f32, y: f32| Vector2 { X: x * s, Y: y * s };
    let stop = |p: f32, c: [f32; 3], a: f32| D2D1_GRADIENT_STOP { position: p, color: rgba(c[0], c[1], c[2], a) };
    let over = |from: f32, to: f32, a: ([f32; 3], f32), b: ([f32; 3], f32)| gradient(rt, &[stop(0.0, a.0, a.1), stop(1.0, b.0, b.1)], (0.0, from * s), (0.0, to * s));
    let sheet = |l: f32, t: f32, r: f32| D2D1_ROUNDED_RECT { rect: rect(l * s, t * s, r * s, 0.74 * s), radiusX: 0.045 * s, radiusY: 0.045 * s };
    use signs::To::*;
    unsafe {
        rt.FillGeometry(shape, &vertical(rt, s, [0.33, 0.40, 0.98], [0.10, 0.12, 0.52])?, None);
        rt.FillRoundedRectangle(&sheet(0.27, 0.19, 0.73), &over(0.19, 0.60, ([0.66, 0.78, 1.0], 1.0), ([0.42, 0.52, 0.98], 1.0))?);
        rt.FillRoundedRectangle(&sheet(0.22, 0.29, 0.78), &brush(rt, rgba(0.03, 0.05, 0.30, 0.20))?);
        rt.FillRoundedRectangle(&sheet(0.22, 0.30, 0.78), &over(0.30, 0.66, ([1.0; 3], 1.0), ([0.80, 0.86, 1.0], 1.0))?);
        // The front with its tab on the left. What lies behind it shines through a little.
        let front = |d: f32| {
            let to = [Line(0.15, 0.50 + d), Curve([0.15, 0.46 + d, 0.175, 0.435 + d, 0.215, 0.435 + d]), Line(0.40, 0.435 + d), Curve([0.455, 0.435 + d, 0.455, 0.505 + d, 0.51, 0.505 + d]), Line(0.785, 0.505 + d), Curve([0.825, 0.505 + d, 0.85, 0.53 + d, 0.85, 0.57 + d]), Line(0.85, 0.745 + d), Curve([0.85, 0.785 + d, 0.825, 0.81 + d, 0.785, 0.81 + d]), Line(0.215, 0.81 + d), Curve([0.175, 0.81 + d, 0.15, 0.785 + d, 0.15, 0.745 + d])];
            signs::path(rt, (0.15, 0.50 + d), &to, true, at)
        };
        for (d, a) in [(0.030, 0.10), (0.016, 0.16)] {
            rt.FillGeometry(&front(d)?, &brush(rt, rgba(0.02, 0.03, 0.25, a))?, None);
        }
        let glass = front(0.0)?;
        rt.FillGeometry(&glass, &over(0.43, 0.81, ([0.45, 0.80, 1.0], 0.90), ([0.16, 0.47, 1.0], 0.97))?, None);
        rt.DrawGeometry(&glass, &over(0.43, 0.66, ([1.0; 3], 0.95), ([1.0; 3], 0.12))?, 0.016 * s, None);
    }
    edge(rt, s, light)
}

/// The outline of an icon in macOS 27: the corners take a quarter of the width and bend softly into the sides.
/// `i` is how far it lies inside the square.
fn squircle(rt: &ID2D1RenderTarget, s: f32, i: f32) -> Result<ID2D1PathGeometry> {
    let n = s - 2.0 * i;
    let r = 0.245 * n;
    // One corner as three curves, measured from the corner in parts of its radius: along one side, then along the other.
    const BEND: [[f32; 6]; 3] = [
        [1.08849, 0.0, 0.86841, 0.0, 0.63149, 0.07491],
        [0.37282, 0.16906, 0.16906, 0.37282, 0.07491, 0.63149],
        [0.0, 0.86841, 0.0, 1.08849, 0.0, 1.52866],
    ];
    let mut to = vec![];
    // Where a point that lies `a` along and `b` across from a corner is, for each of the four corners in turn.
    let turn = |c: usize, a: f32, b: f32| match c {
        0 => (n - a * r, b * r),
        1 => (n - b * r, n - a * r),
        2 => (a * r, n - b * r),
        _ => (b * r, a * r),
    };
    for c in 0..4 {
        let (x, y) = turn(c, 1.52866, 0.0);
        to.push(signs::To::Line(x, y));
        for b in &BEND {
            let (p, q, o) = (turn(c, b[0], b[1]), turn(c, b[2], b[3]), turn(c, b[4], b[5]));
            to.push(signs::To::Curve([p.0, p.1, q.0, q.1, o.0, o.1]));
        }
    }
    signs::path(rt, turn(3, 0.0, 1.52866), &to, true, |x, y| Vector2 { X: x + i, Y: y + i })
}

/// A bell on a grey tile, for something without an icon of its own.
pub fn bell(rt: &ID2D1RenderTarget, g: &Gfx, s: f32, light: bool) -> Result<()> {
    unsafe { rt.FillGeometry(&squircle(rt, s, 0.5)?, &vertical(rt, s, [0.72, 0.73, 0.76], [0.45, 0.46, 0.50])?, None) };
    text(rt, &g.icon_font(s * 0.5)?, "\u{EA8F}", rect(0.0, 0.0, s, s), &brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?, Align::Center);
    edge(rt, s, light)
}

/// Light along the top and the bottom edge and a thin dark outline, so a tile reads as a piece of glass.
fn edge(rt: &ID2D1RenderTarget, s: f32, light: bool) -> Result<()> {
    unsafe {
        for (i, a) in [(1.0, 1.0), (1.9, 0.45), (2.8, 0.18)] {
            let b = whites(rt, &[(0.0, 0.85 * a), (0.22, 0.30 * a), (0.70, 0.12 * a), (1.0, 0.60 * a)], (0.0, 0.0), (0.0, s))?;
            rt.DrawGeometry(&squircle(rt, s, i)?, &b, 1.0, None);
        }
        rt.DrawGeometry(&squircle(rt, s, 0.5)?, &brush(rt, rgba(0.0, 0.0, 0.0, if light { 0.13 } else { 0.24 }))?, 0.8, None);
    }
    Ok(())
}

fn vertical(rt: &ID2D1RenderTarget, s: f32, a: [f32; 3], b: [f32; 3]) -> Result<ID2D1LinearGradientBrush> {
    let stop = |p: f32, c: [f32; 3]| D2D1_GRADIENT_STOP { position: p, color: rgba(c[0], c[1], c[2], 1.0) };
    gradient(rt, &[stop(0.0, a), stop(1.0, b)], (0.0, 0.0), (0.0, s))
}

/// Halves a picture until it is less than twice the size it is needed in. That keeps small icons crisp
/// and saves memory: Windows often hands out 256 pixels where 60 are shown.
pub fn shrink(mut p: Pixels, px: i32) -> Pixels {
    while p.size >= 2 * px.max(8) as u32 && p.size % 2 == 0 {
        let (n, h) = (p.size as usize, p.size as usize / 2);
        let mut d = Vec::with_capacity(h * h * 4);
        for y in 0..h {
            for x in 0..h {
                for c in 0..4 {
                    let at = |i: usize, j: usize| p.data[((2 * y + j) * n + 2 * x + i) * 4 + c] as u32;
                    d.push(((at(0, 0) + at(1, 0) + at(0, 1) + at(1, 1) + 2) / 4) as u8);
                }
            }
        }
        p = Pixels { size: h as u32, data: d };
    }
    p
}

/// True when almost every visible pixel is close to white.
fn is_pale(p: &Pixels) -> bool {
    let (mut seen, mut white) = (0u32, 0u32);
    for c in p.data.chunks_exact(4).filter(|c| c[3] > 128) {
        seen += 1;
        // Colours are stored multiplied by their opacity.
        white += c[..3].iter().all(|v| *v as u32 * 255 >= 225 * c[3] as u32) as u32;
    }
    seen > 0 && white * 100 >= seen * 90
}

/// True when the outer edge of the picture is solid, so it should fill the tile itself.
fn fills_square(p: &Pixels) -> bool {
    let n = p.size as usize;
    if n < 16 {
        return false;
    }
    let i = n / 12;
    let solid = |x: usize, y: usize| p.data[(y * n + x) * 4 + 3] > 230;
    let (mut hit, mut all) = (0, 0);
    for k in (n / 4..n * 3 / 4).step_by(2) {
        for (x, y) in [(k, i), (k, n - 1 - i), (i, k), (n - 1 - i, k)] {
            all += 1;
            hit += solid(x, y) as usize;
        }
    }
    hit * 100 >= all * 92 && [(i, i), (n - 1 - i, i), (i, n - 1 - i), (n - 1 - i, n - 1 - i)].iter().filter(|c| solid(c.0, c.1)).count() >= 3
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn large_icons_are_made_smaller() {
        let p = shrink(Pixels { size: 256, data: [10, 20, 30, 40].repeat(256 * 256) }, 60);
        assert_eq!((p.size, p.data.len()), (64, 64 * 64 * 4));
        assert_eq!(p.data[..4], [10, 20, 30, 40]);
        assert_eq!(shrink(p, 60).size, 64); // already small enough
    }

    /// With LUMRA_ICONS set, the icons of Preview and Files are written into that folder as pictures (PPM), large and as
    /// in the dock.
    #[test]
    fn our_programs_have_icons() {
        drawn("preview", |rt, s| preview(rt, &squircle(rt, s, 0.5)?, s).and_then(|_| edge(rt, s, true)));
        drawn("files", |rt, s| files(rt, &squircle(rt, s, 0.5)?, s, true));
    }

    fn drawn(name: &str, draw: impl Fn(&ID2D1RenderTarget, f32) -> Result<()>) {
        let g = Gfx::new().unwrap();
        let pic = g
            .sprite(700, 440, |rt| unsafe {
                rt.Clear(Some(&rgba(0.30, 0.36, 0.48, 1.0)));
                for (x, s) in [(20.0, 400.0), (440.0, 128.0), (590.0, 64.0), (660.0, 32.0)] {
                    rt.SetTransform(&Matrix3x2::translation(x, 20.0));
                    draw(rt, s)?;
                }
                Ok(())
            })
            .unwrap();
        assert!(pic.pixels().iter().filter(|p| **p >> 24 == 255).count() > 600 * 400);
        if let Some(p) = std::env::var_os("LUMRA_ICONS") {
            let mut out = format!("P6 {} {} 255\n", pic.width() as i32 + 2, pic.height() as i32 + 2).into_bytes();
            out.extend(pic.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(std::path::Path::new(&p).join(format!("{name}.ppm")), out).unwrap();
        }
    }
}
