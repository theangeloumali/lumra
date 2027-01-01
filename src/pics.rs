//! The pictures of files in Files: small copies of images, the icons Windows has, and our own drawing of a folder. Only what
//! is near the part one looks at is kept, and only that is read.
use crate::{app::App, apps::Pixels, files::Item, gfx::*, icons, signs::{self, Sign, To, sign}};
use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::mpsc::{Sender, channel},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::{Common::*, *}, Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM, Imaging::*},
        System::{Com::*, Threading::*},
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::*,
};
use windows_numerics::Vector2;

pub struct Pic {
    pub w: u32,
    pub h: u32,
    px: Vec<u32>,
}

impl Pic {
    pub fn new(w: u32, h: u32, px: Vec<u32>) -> Self {
        Self { w, h, px }
    }

    pub fn of(p: Pixels) -> Self {
        Self { w: p.size, h: p.size, px: p.data.chunks_exact(4).map(|c| u32::from_le_bytes([c[0], c[1], c[2], c[3]])).collect() }
    }

    /// A picture that no file has to exist for.
    #[cfg(test)]
    pub fn made(w: u32, h: u32, c: impl Fn(f32, f32) -> [f32; 3]) -> Self {
        let px = (0..w * h).map(|i| c((i % w) as f32 / w as f32, (i / w) as f32 / h as f32)).map(|c| pixel(rgba(c[0], c[1], c[2], 1.0))).collect();
        Self { w, h, px }
    }

    /// Draws it in the middle of `r`, as large as it is or smaller.
    pub fn draw(&self, rt: &ID2D1RenderTarget, r: D2D_RECT_F, round: f32, alpha: f32) -> Result<D2D_RECT_F> {
        let format = D2D1_BITMAP_PROPERTIES { pixelFormat: D2D1_PIXEL_FORMAT { format: DXGI_FORMAT_B8G8R8A8_UNORM, alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED }, dpiX: 96.0, dpiY: 96.0 };
        let (w, h) = (self.w as f32, self.h as f32);
        let k = ((r.right - r.left) / w).min((r.bottom - r.top) / h).min(1.0);
        let (x, y) = (((r.left + r.right - w * k) / 2.0).round(), ((r.top + r.bottom - h * k) / 2.0).round());
        let to = rect(x, y, x + w * k, y + h * k);
        unsafe {
            let b = rt.CreateBitmap(D2D_SIZE_U { width: self.w, height: self.h }, Some(self.px.as_ptr().cast()), self.w * 4, &format)?;
            if round > 0.0 {
                let b = rt.CreateBitmapBrush(&b, None, None)?;
                b.SetInterpolationMode(D2D1_BITMAP_INTERPOLATION_MODE_LINEAR);
                b.SetTransform(&windows_numerics::Matrix3x2 { M11: k, M12: 0.0, M21: 0.0, M22: k, M31: x, M32: y });
                b.SetOpacity(alpha);
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: to, radiusX: round, radiusY: round }, &b);
            } else {
                rt.DrawBitmap(&b, Some(&to), alpha, D2D1_BITMAP_INTERPOLATION_MODE_LINEAR, None);
            }
        }
        Ok(to)
    }

    /// Turns it by quarters, to the right.
    fn turned(self, quarters: u32) -> Self {
        let (w, h) = (self.w as usize, self.h as usize);
        let at = |x: usize, y: usize| self.px[y * w + x];
        let (nw, nh) = if quarters % 2 == 1 { (h, w) } else { (w, h) };
        let px = (0..nw * nh).map(|i| (i % nw, i / nw)).map(|(x, y)| match quarters {
            1 => at(y, h - 1 - x),
            2 => at(w - 1 - x, h - 1 - y),
            3 => at(w - 1 - y, x),
            _ => at(x, y),
        });
        Self { px: px.collect(), w: nw as u32, h: nh as u32 }
    }
}

const IMAGES: [&str; 13] = ["png", "jpg", "jpeg", "jfif", "bmp", "dib", "gif", "tif", "tiff", "webp", "heic", "heif", "avif"];
/// Each of these has an icon of its own.
const OWN: [&str; 12] = ["exe", "lnk", "ico", "url", "scr", "cpl", "msc", "appref-ms", "cur", "ani", "com", "website"];

pub fn is_image(i: &Item) -> bool {
    !i.dir && i.title.is_none() && IMAGES.contains(&i.ending().as_str())
}

/// A picture of a certain size.
#[derive(Clone, PartialEq, Eq, Hash, Debug)]
pub struct Key {
    pub what: String,
    pub n: i32,
}

#[derive(Clone, Debug, PartialEq)]
enum From {
    Image(PathBuf),
    Icon(String),
}

/// Something to show, as soon as it is there.
#[derive(Clone, Debug, PartialEq)]
pub struct Wish {
    pub key: Key,
    from: From,
}

/// What to show for a file, the best first. Content that is still in the cloud is not touched.
pub fn wishes(dir: Option<&Path>, i: &Item, n: i32) -> Vec<Wish> {
    if i.dir {
        return vec![]; // our own drawing
    }
    let Some(path) = dir.map(|d| d.join(&i.rel)) else {
        let id = i.rel.to_string_lossy().into_owned();
        return vec![Wish { key: Key { what: format!("app {id}"), n }, from: From::Icon(id) }];
    };
    let end = i.ending();
    let text = path.to_string_lossy().into_owned();
    let icon = if OWN.contains(&end.as_str()) && !i.away() { Key { what: format!("{text} {}", i.date), n } } else { Key { what: format!(".{end}"), n } };
    let mut v = vec![];
    if (is_image(i) || end == "pdf" && n >= COVER) && !i.away() {
        v.push(Wish { key: Key { what: format!("{text} {}", i.date), n }, from: From::Image(path) });
    }
    v.push(Wish { key: icon, from: From::Icon(text) });
    v
}

const COVER: i32 = 128;
const LARGEST_ICON: i32 = 256;

pub fn large_wishes(dir: Option<&Path>, i: &Item, n: i32) -> Vec<Wish> {
    let large = wishes(dir, i, n).into_iter().filter(|w| matches!(w.from, From::Image(_)));
    large.chain(wishes(dir, i, n.min(LARGEST_ICON))).collect()
}

type Shot = (Key, Option<Pic>);

pub struct Pics {
    owner: HWND,
    images: Sender<(Key, PathBuf)>,
    have: RefCell<HashMap<Key, Option<Rc<Pic>>>>, // none: there is no such picture
    want: RefCell<Vec<Wish>>,
    asked: RefCell<[Option<Wish>; 2]>, // one image and one icon at a time, so that a fast scroll leaves nothing to do
}

impl Pics {
    /// `msg` brings an image.
    pub fn new(owner: HWND, msg: u32) -> Self {
        let (images, rx) = channel::<(Key, PathBuf)>();
        let to = owner.0 as isize;
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
            let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            for (key, path) in rx {
                let pic = small(&path, key.n as u32).ok();
                let b = Box::into_raw(Box::new((key, pic)));
                if PostMessageW(Some(HWND(to as *mut _)), msg, WPARAM(0), LPARAM(b as isize)).is_err() {
                    drop(Box::from_raw(b));
                }
            }
        });
        Self { owner, images, have: Default::default(), want: Default::default(), asked: Default::default() }
    }

    /// The first picture that is there. Later ones only stand in while a better one may still come.
    pub fn get(&self, w: &[Wish]) -> Option<(Rc<Pic>, bool)> {
        let have = self.have.borrow();
        w.iter().find_map(|w| have.get(&w.key).cloned().flatten().map(|p| (p, matches!(w.from, From::Image(_)))))
    }

    /// Exactly these are of use now. All others are forgotten, and the missing ones are read, one after the other.
    pub fn near(&self, all: Vec<Wish>) {
        let keys: std::collections::HashSet<&Key> = all.iter().map(|w| &w.key).collect();
        self.have.borrow_mut().retain(|k, _| keys.contains(k) || k.what.starts_with('\\'));
        *self.want.borrow_mut() = all;
        self.next();
    }

    fn next(&self) {
        let (have, want, mut asked) = (self.have.borrow(), self.want.borrow(), self.asked.borrow_mut());
        for (i, slot) in asked.iter_mut().enumerate().filter(|a| a.1.is_none()) {
            let Some(w) = want.iter().find(|w| matches!(w.from, From::Icon(_)) == (i == 1) && !have.contains_key(&w.key)) else { continue };
            match &w.from {
                From::Image(p) => drop(self.images.send((w.key.clone(), p.clone()))),
                From::Icon(id) => icons::want_plain(self.owner, id, w.key.n),
            }
            *slot = Some(w.clone());
        }
    }

    fn arrived(&self, slot: usize, pic: Option<Pic>) {
        let Some(w) = self.asked.borrow_mut()[slot].take() else { return };
        if self.want.borrow().iter().any(|o| o.key == w.key) {
            self.have.borrow_mut().insert(w.key, pic.map(Rc::new));
        }
        self.next();
    }

    pub fn image(&self, l: LPARAM) {
        let (_, pic) = *unsafe { Box::from_raw(l.0 as *mut Shot) };
        self.arrived(0, pic);
    }

    pub fn icon(&self, l: LPARAM) {
        let (_, _, px) = icons::plain(l);
        self.arrived(1, px.map(Pic::of));
    }

    /// One of our own drawings, made once for each size.
    pub fn own(&self, g: &Gfx, d: Drawing, n: i32) -> Option<Rc<Pic>> {
        let key = Key { what: format!("\\{d:?}"), n };
        if let Some(p) = self.have.borrow().get(&key) {
            return p.clone();
        }
        let p = drawing(g, d, n).ok().map(Rc::new);
        self.have.borrow_mut().insert(key, p.clone());
        p
    }

    pub fn clear(&self) {
        self.have.borrow_mut().clear();
    }

    #[cfg(test)]
    pub fn put(&self, w: &Wish, p: Pic) {
        self.have.borrow_mut().insert(w.key.clone(), Some(Rc::new(p)));
    }

    /// How many pictures there are, and their memory in bytes.
    pub fn size(&self) -> (usize, usize) {
        let h = self.have.borrow();
        (h.len(), h.values().flatten().map(|p| p.px.len() * 4).sum())
    }
}

fn small(path: &Path, n: u32) -> Result<Pic> {
    if path.extension().is_some_and(|e| e.eq_ignore_ascii_case("pdf")) {
        return crate::reader::cover(path, n).map(|(w, h, px)| Pic { w, h, px }).ok_or_else(Error::empty);
    }
    fitted(path, n, n)
}

/// A copy of an image that fits into this many pixels. The file is read bit by bit and never kept as a whole.
pub fn fitted(path: &Path, wide: u32, high: u32) -> Result<Pic> {
    unsafe {
        let f: IWICImagingFactory = CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER)?;
        let d = f.CreateDecoderFromFilename(&HSTRING::from(path), None, GENERIC_READ, WICDecodeMetadataCacheOnDemand)?;
        let frame = d.GetFrame(0)?;
        let (mut w, mut h) = (0, 0);
        frame.GetSize(&mut w, &mut h)?;
        // Phones write down how they were held.
        let held = frame.GetMetadataQueryReader().ok().and_then(|q| {
            let mut v = Default::default();
            q.GetMetadataByName(w!("System.Photo.Orientation"), &mut v).ok()?;
            u32::try_from(&v).ok()
        });
        let turn = match held { Some(6) => 1, Some(3) => 2, Some(8) => 3, _ => 0 };
        let (wide, high) = if turn % 2 == 1 { (high, wide) } else { (wide, high) };
        let k = (wide as f64 / w.max(1) as f64).min(high as f64 / h.max(1) as f64).min(1.0);
        let fit = |v: u32| ((v as f64 * k).round() as u32).max(1);
        // Scaled first: a decoder for photos can then skip most of the work.
        let s = f.CreateBitmapScaler()?;
        s.Initialize(&frame, fit(w), fit(h), WICBitmapInterpolationModeFant)?;
        let c = f.CreateFormatConverter()?;
        c.Initialize(&s, &GUID_WICPixelFormat32bppPBGRA, WICBitmapDitherTypeNone, None, 0.0, WICBitmapPaletteTypeCustom)?;
        c.GetSize(&mut w, &mut h)?;
        let mut px = vec![0u32; (w * h) as usize];
        c.CopyPixels(std::ptr::null(), w * 4, std::slice::from_raw_parts_mut(px.as_mut_ptr().cast(), px.len() * 4))?;
        Ok(Pic { w, h, px }.turned(turn))
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Drawing {
    Folder,
    Page,
}

pub fn drawing(g: &Gfx, d: Drawing, n: i32) -> Result<Pic> {
    let s = g.sprite(n, n, |rt| match d {
        Drawing::Folder => folder(rt, n as f32),
        Drawing::Page => page(rt, n as f32),
    })?;
    // Without the clear pixels around it.
    let wide = n as usize + 2;
    let px = s.pixels().chunks_exact(wide).skip(1).take(n as usize).flat_map(|l| l[1..=n as usize].iter().copied()).collect();
    Ok(Pic { w: n as u32, h: n as u32, px })
}

/// A blue folder: the back with its tab, a sheet that looks out, and a front of brighter glass.
pub fn folder(rt: &ID2D1RenderTarget, n: f32) -> Result<()> {
    let k = n / 100.0;
    let at = |x: f32, y: f32| Vector2 { X: x * k, Y: y * k };
    let stop = |p: f32, c: [f32; 3]| D2D1_GRADIENT_STOP { position: p, color: rgba(c[0], c[1], c[2], 1.0) };
    let fade = |t: f32, b: f32, a: [f32; 3], c: [f32; 3]| gradient(rt, &[stop(0.0, a), stop(1.0, c)], (0.0, t * k), (0.0, b * k));
    let round = |l: f32, t: f32, r: f32, b: f32, q: f32| D2D1_ROUNDED_RECT { rect: rect(l * k, t * k, r * k, b * k), radiusX: q * k, radiusY: q * k };
    use To::*;
    unsafe {
        let back = signs::path(rt, (5.0, 80.0), &[Line(5.0, 21.0), Curve([5.0, 16.5, 8.5, 13.0, 13.0, 13.0]), Line(34.0, 13.0), Curve([41.0, 13.0, 41.5, 21.0, 48.0, 21.0]), Line(87.0, 21.0), Curve([91.5, 21.0, 95.0, 24.5, 95.0, 29.0]), Line(95.0, 80.0)], true, at)?;
        rt.FillGeometry(&back, &fade(13.0, 60.0, [0.26, 0.66, 0.92], [0.14, 0.52, 0.84])?, None);
        if n >= 28.0 {
            rt.FillRoundedRectangle(&round(11.0, 26.0, 89.0, 60.0, 3.0), &brush(rt, rgba(1.0, 1.0, 1.0, 0.85))?);
        }
        rt.FillRoundedRectangle(&round(5.0, 32.0, 95.0, 87.6, 8.0), &brush(rt, rgba(0.0, 0.12, 0.30, 0.22))?);
        rt.FillRoundedRectangle(&round(5.0, 31.0, 95.0, 86.0, 8.0), &fade(31.0, 86.0, [0.50, 0.84, 1.0], [0.25, 0.66, 0.96])?);
        let light = whites(rt, &[(0.0, 0.75), (0.12, 0.18), (1.0, 0.10)], (0.0, 31.0 * k), (0.0, 86.0 * k))?;
        let w = 1.0f32.max(0.9 * k);
        rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(5.0 * k + w / 2.0, 31.0 * k + w / 2.0, 95.0 * k - w / 2.0, 86.0 * k - w / 2.0), radiusX: 7.6 * k, radiusY: 7.6 * k }, &light, w, None);
    }
    Ok(())
}

/// A white sheet with a folded corner.
fn page(rt: &ID2D1RenderTarget, n: f32) -> Result<()> {
    let k = n / 100.0;
    let at = |x: f32, y: f32| Vector2 { X: x * k, Y: y * k };
    use To::*;
    unsafe {
        let sheet = |d: f32| signs::path(rt, (22.0, 5.0 + d), &[Line(60.0, 5.0 + d), Line(82.0, 27.0 + d), Line(82.0, 91.0 + d), Curve([82.0, 93.5, 80.5, 95.0, 78.0, 95.0 + d]), Line(22.0, 95.0 + d), Curve([19.5, 95.0 + d, 18.0, 93.5, 18.0, 91.0 + d]), Line(18.0, 9.0 + d), Curve([18.0, 6.5, 19.5, 5.0 + d, 22.0, 5.0 + d])], true, at);
        rt.FillGeometry(&sheet(1.2)?, &brush(rt, rgba(0.0, 0.0, 0.0, 0.14))?, None);
        let s = sheet(0.0)?;
        rt.FillGeometry(&s, &brush(rt, rgba(0.985, 0.985, 0.99, 1.0))?, None);
        rt.DrawGeometry(&s, &brush(rt, rgba(0.0, 0.0, 0.0, 0.20))?, 0.8f32.max(k), None);
        let fold = signs::path(rt, (60.0, 5.0), &[Line(60.0, 23.0), Curve([60.0, 25.5, 61.5, 27.0, 64.0, 27.0]), Line(82.0, 27.0)], true, at)?;
        rt.FillGeometry(&fold, &brush(rt, rgba(0.80, 0.81, 0.84, 1.0))?, None);
    }
    Ok(())
}

/// A sign on the front of a folder, a little darker than it.
pub fn mark(rt: &ID2D1RenderTarget, s: Sign, r: D2D_RECT_F) -> Result<()> {
    let n = r.right - r.left;
    sign(rt, s, rect(r.left, r.top + n * 0.17, r.right, r.bottom), n * 0.27, &brush(rt, rgba(0.05, 0.38, 0.72, 0.80))?)
}

/// The kind of a file on its empty sheet.
pub fn ending(g: &Gfx, rt: &ID2D1RenderTarget, end: &str, r: D2D_RECT_F) -> Result<()> {
    let n = r.right - r.left;
    if n >= 40.0 && !end.is_empty() && end.chars().count() <= 5 {
        text(rt, &g.font(n * 0.15, 700)?, &end.to_uppercase(), rect(r.left, r.top + n * 0.62, r.right, r.top + n * 0.86), &brush(rt, App::ink_on(true, 0.42))?, Align::Center);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::{Temp, item};

    #[test]
    fn each_file_gets_the_right_picture() {
        let d = Some(Path::new("C:\\t"));
        let keys = |name: &str| wishes(d, &item(name, 1, 5), 80).into_iter().map(|w| w.key.what).collect::<Vec<_>>();
        assert_eq!(keys("in\\"), Vec::<String>::new());
        assert_eq!(keys("a.TXT"), [".txt"], "one icon for all of a kind");
        assert_eq!(keys("a.jpg"), ["C:\\t\\a.jpg 5", ".jpg"]);
        assert_eq!(keys("b.exe"), ["C:\\t\\b.exe 5"]);
        let cloud = |n: &str| { let mut i = item(n, 1, 5); i.attr = 0x400000; wishes(d, &i, 80) };
        assert_eq!(cloud("a.jpg").len(), 1, "a picture in the cloud is not downloaded");
        assert_eq!(cloud("b.exe")[0].key.what, ".exe");
    }

    #[test]
    fn pictures_turn() {
        let p = || Pic { w: 3, h: 2, px: vec![1, 2, 3, 4, 5, 6] };
        let t = |q| { let p = p().turned(q); (p.w, p.h, p.px) };
        assert_eq!(t(0), (3, 2, vec![1, 2, 3, 4, 5, 6]));
        assert_eq!(t(1), (2, 3, vec![4, 1, 5, 2, 6, 3]));
        assert_eq!(t(2), (3, 2, vec![6, 5, 4, 3, 2, 1]));
        assert_eq!(t(3), (2, 3, vec![3, 6, 2, 5, 1, 4]));
    }

    #[test]
    fn an_image_is_made_smaller() {
        let _ = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let t = Temp::new("pics");
        // The simplest image there is: 64 x 32 pixels, all of them red.
        let (w, h) = (64i32, 32i32);
        let mut b = b"BM".to_vec();
        for v in [54 + w * h * 4, 0, 54, 40, w, h] {
            b.extend(v.to_le_bytes());
        }
        b.extend([1, 0, 32, 0]);
        b.extend([0; 24]);
        b.extend([0u8, 0, 255, 255].repeat((w * h) as usize));
        let f = t.0.join("red.bmp");
        std::fs::write(&f, b).unwrap();
        let p = small(&f, 16).unwrap();
        assert_eq!((p.w, p.h, p.px[20]), (16, 8, 0xffff0000));
        assert_eq!(small(&f, 100).map(|p| (p.w, p.h)).unwrap(), (64, 32), "never larger than it is");
        assert!(small(&t.file("no.png"), 16).is_err());
    }
}
