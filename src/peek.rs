//! Quick Look: a large picture of the chosen file, or its icon with a few words about it, as long as one wants to see it.
//! It never takes the keys away from the window below.
use crate::{
    app::{App, app},
    apps::Pixels,
    files::{Item, date_text, now, size_text},
    gfx::*,
    glass::Glass,
    icons,
    pics::{self, Drawing, Pic},
    signs::{Sign, sign},
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    path::{Path, PathBuf},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::*,
        System::Com::*,
        UI::WindowsAndMessaging::*,
    },
    core::*,
};
use windows_numerics::Vector2;

const HEAD: f32 = 40.0;
const CARD: (f32, f32) = (470.0, 236.0);
const ICON: f32 = 128.0;
const ROUND: f32 = 18.0;
const IMAGE: u32 = WM_APP + 21;

/// The file that is shown.
#[derive(Default)]
struct Shown {
    path: PathBuf,
    name: String,
    lines: Vec<String>, // kind, size and date
    icon: Option<Pic>,
    image: Option<Pic>,
}

pub struct Peek {
    hwnd: HWND,
    glass: Glass,
    surf: RefCell<Option<Surface>>,
    shown: RefCell<Shown>,
    pub open: Cell<bool>,
    hot: Cell<bool>, // the mouse is on the button that closes it
}

/// What one can say about a file without opening it.
fn about(i: &Item, now: u64) -> Vec<String> {
    let mut v = vec![i.kind.to_string()];
    if !i.dir && i.title.is_none() {
        v.push(size_text(i.size));
    }
    if i.date > 0 {
        v.push(format!("Changed {}", date_text(i.date, now).replacen("Today", "today", 1).replacen("Yesterday", "yesterday", 1)));
    }
    if i.away() {
        v.push("Only in the cloud".into());
    }
    v
}

/// How large the window is for a picture, in pixels.
fn size(s: f32, image: Option<(u32, u32)>) -> (i32, i32) {
    match image {
        Some((w, h)) => ((w as f32).max(300.0 * s).ceil() as i32, (h as f32).max(120.0 * s).ceil() as i32 + (HEAD * s).ceil() as i32),
        None => ((CARD.0 * s).ceil() as i32, (CARD.1 * s).ceil() as i32),
    }
}

impl Peek {
    pub fn new(owner: HWND) -> Result<Rc<Self>> {
        let p = Rc::new(Self { hwnd: create_on(w!("lumra look"), false, Some(owner))?, glass: Glass::new(&app().compose).and_then(|g| g.liquid(crate::glass::Kind::Text))?, surf: Default::default(), shown: Default::default(), open: Default::default(), hot: Default::default() });
        attach(p.hwnd, p.clone());
        Ok(p)
    }

    pub fn show(&self, dir: Option<&Path>, i: &Item) -> Result<()> {
        let a = app();
        let path = dir.map_or_else(|| PathBuf::from(&i.rel), |d| d.join(&i.rel));
        let n = (ICON * a.scale).ceil() as i32;
        let icon = pics::drawing(&a.gfx, if i.dir { Drawing::Folder } else { Drawing::Page }, n).ok();
        if !i.dir {
            icons::want_plain(self.hwnd, &path.to_string_lossy(), n);
        }
        if pics::is_image(i) && !i.away() {
            let (to, path, most) = (self.hwnd.0 as isize, path.clone(), (a.sw * 7 / 10, a.sh * 7 / 10 - (HEAD * a.scale) as i32));
            std::thread::spawn(move || unsafe {
                let _ = CoInitializeEx(None, COINIT_MULTITHREADED);
                let pic = pics::fitted(&path, most.0.max(1) as u32, most.1.max(1) as u32).ok();
                let b = Box::into_raw(Box::new((path, pic)));
                if PostMessageW(Some(HWND(to as *mut _)), IMAGE, WPARAM(0), LPARAM(b as isize)).is_err() {
                    drop(Box::from_raw(b));
                }
            });
        }
        *self.shown.borrow_mut() = Shown { path, name: i.name(), lines: about(i, now()), icon, image: None };
        self.place()
    }

    /// The window gets the size of its picture, in the middle of the screen.
    fn place(&self) -> Result<()> {
        let a = app();
        let (w, h) = size(a.scale, self.shown.borrow().image.as_ref().map(|i| (i.w, i.h)));
        let (x, y) = ((a.sw - w) / 2, (a.sh - h) / 2);
        *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, w, h)?);
        a.tint(&self.glass)?;
        self.glass.place(x, y, w, h, ROUND * a.scale)?;
        self.render()?;
        if !self.open.replace(true) {
            self.glass.show(true);
            let _ = unsafe { ShowWindow(self.hwnd, SW_SHOWNOACTIVATE) };
        }
        stack(&[self.hwnd, self.glass.hwnd]);
        Ok(())
    }

    fn render(&self) -> Result<()> {
        let a = app();
        let (w, h) = size(a.scale, self.shown.borrow().image.as_ref().map(|i| (i.w, i.h)));
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        surf.draw(|rt| paint(&a.gfx, rt, a.scale, a.light(), (w as f32, h as f32), &self.shown.borrow(), self.hot.get()))?;
        surf.present((a.sw - w) / 2, (a.sh - h) / 2, 255)
    }

    pub fn close(&self) {
        if self.open.replace(false) {
            self.glass.show(false);
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
            *self.surf.borrow_mut() = None; // nothing is kept while it is closed
            *self.shown.borrow_mut() = Default::default();
        }
    }
}

fn paint(g: &Gfx, rt: &ID2D1RenderTarget, s: f32, light: bool, (w, h): (f32, f32), t: &Shown, hot: bool) -> Result<()> {
    let tone = |a: f32| brush(rt, App::ink_on(light, a));
    unsafe {
        panel_edge(rt, w, h, ROUND * s, light)?;
        let c = Vector2 { X: 22.0 * s, Y: HEAD * s / 2.0 };
        rt.FillEllipse(&D2D1_ELLIPSE { point: c, radiusX: 10.0 * s, radiusY: 10.0 * s }, &tone(if hot { 0.22 } else { 0.11 })?);
        sign(rt, Sign::Cross, rect(c.X - 10.0 * s, c.Y - 10.0 * s, c.X + 10.0 * s, c.Y + 10.0 * s), 9.0 * s, &tone(0.75)?)?;
        if let Some(p) = &t.image {
            text(rt, &g.font_cut(13.0 * s, 600)?, &t.name, rect(44.0 * s, 0.0, w - 44.0 * s, HEAD * s), &tone(1.0)?, Align::Center);
            // The picture ends in the corners of the window.
            let shape = D2D1_ROUNDED_RECT { rect: rect(2.0, -ROUND * s, w - 2.0, h - 2.0), radiusX: ROUND * s, radiusY: ROUND * s };
            let round = rt.GetFactory()?.CreateRoundedRectangleGeometry(&shape)?;
            let layer = D2D1_LAYER_PARAMETERS { contentBounds: rect(0.0, 0.0, w, h), geometricMask: std::mem::ManuallyDrop::new(Some(round.cast()?)), maskAntialiasMode: D2D1_ANTIALIAS_MODE_PER_PRIMITIVE, maskTransform: windows_numerics::Matrix3x2::identity(), opacity: 1.0, ..Default::default() };
            rt.PushLayer(&layer, None);
            let r = p.draw(rt, rect(0.0, HEAD * s, w, h), 0.0, 1.0);
            rt.PopLayer();
            drop(std::mem::ManuallyDrop::into_inner(layer.geometricMask));
            return r.map(|_| ());
        }
        let (x, y) = ((30.0 * s).round(), ((h - ICON * s) / 2.0 + 6.0 * s).round());
        if let Some(p) = &t.icon {
            p.draw(rt, rect(x, y, x + ICON * s, y + ICON * s), 0.0, 1.0)?;
        }
        let x = x + (ICON + 26.0) * s;
        let f = g.font_cut(17.0 * s, 700)?;
        let two = line_count(g, &f, &t.name, w - 24.0 * s - x) > 1;
        let top = y + if two { 4.0 } else { 16.0 } * s;
        paragraph(rt, &f, &t.name, rect(x, top, w - 24.0 * s, top + if two { 44.0 } else { 22.0 } * s), 22.0 * s, &tone(1.0)?);
        let (small, soft) = (g.font_cut(13.0 * s, 400)?, tone(0.6)?);
        let first = top + if two { 52.0 } else { 30.0 } * s;
        for (i, l) in t.lines.iter().enumerate() {
            let y = first + 20.0 * s * i as f32;
            text(rt, &small, l, rect(x, y, w - 20.0 * s, y + 20.0 * s), &soft, Align::Left);
        }
    }
    Ok(())
}

impl Win for Peek {
    fn msg(&self, _: HWND, m: u32, _: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let s = app().scale;
        let on = |l: LPARAM| ((lo(l) as f32 / s - 22.0).hypot(hi(l) as f32 / s - HEAD / 2.0)) < 13.0;
        match m {
            icons::LOADED => {
                let (id, n, px) = icons::plain(l);
                let mut t = self.shown.borrow_mut();
                if let (Some(px), true) = (px, t.path.to_string_lossy() == id) {
                    let px: Pixels = px;
                    t.icon = Some(Pic::of(px));
                    drop(t);
                    let _ = (n, self.render());
                }
            }
            IMAGE => {
                let (path, pic) = *unsafe { Box::from_raw(l.0 as *mut (PathBuf, Option<Pic>)) };
                if let (Some(pic), true) = (pic, self.open.get() && self.shown.borrow().path == path) {
                    self.shown.borrow_mut().image = Some(pic);
                    let _ = self.place();
                }
            }
            WM_MOUSEACTIVATE => return Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_MOUSEMOVE => {
                if self.hot.replace(on(l)) != on(l) {
                    let _ = self.render();
                }
            }
            WM_LBUTTONUP if on(l) => self.close(),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::tests::item;

    #[test]
    fn a_few_words_about_a_file() {
        let t = 134_112_000_000_000_000;
        let a = about(&item("a.txt", 2048, t), t);
        assert_eq!(a[..2], ["TXT File", "2 KB"]);
        assert!(a.len() == 3 && a[2].starts_with("Changed today at "));
        assert_eq!(about(&item("in\\", 5, t), t).len(), 2, "how much is in a folder is not known");
        assert_eq!(size(1.0, Some((800, 600))), (800, 640));
        assert_eq!(size(1.0, Some((20, 10))), (300, 160), "a tiny picture gets some room");
    }

    /// With LUMRA_PEEK set, a picture is written there (PPM): a file, a long name, an image, light and dark.
    #[test]
    fn it_can_be_drawn() {
        let g = Gfx::new().unwrap();
        g.use_font("Inter");
        let (s, t) = (1.25, 134_112_000_000_000_000);
        let one = |i: Item, d| Shown { name: i.name(), lines: about(&i, t), icon: pics::drawing(&g, d, 160).ok(), ..Default::default() };
        let mut all = [one(item("Budget.xlsx", 48_100, t), Drawing::Page), one(item("Everything about the garden and the lake behind it\\", 0, t), Drawing::Folder), one(item("Lake.jpg", 1, t), Drawing::Page)];
        all[2].image = Some(Pic::made(600, 320, |x, y| if y > 0.55 + 0.1 * (x * 7.0).sin() { [0.25, 0.5 - 0.2 * y, 0.3] } else { [0.45 + 0.4 * y, 0.7, 0.95] }));
        let pic = g
            .sprite(1900, 800, |rt| unsafe {
                for (row, light) in [true, false].into_iter().enumerate() {
                    for (i, v) in all.iter().enumerate() {
                        let (w, h) = size(s, v.image.as_ref().map(|p| (p.w, p.h)));
                        rt.SetTransform(&windows_numerics::Matrix3x2::translation(630.0 * i as f32, 400.0 * row as f32));
                        rt.FillRectangle(&rect(0.0, 0.0, 640.0, 400.0), &brush(rt, if light { rgba(0.82, 0.84, 0.88, 1.0) } else { rgba(0.16, 0.17, 0.21, 1.0) })?);
                        rt.SetTransform(&windows_numerics::Matrix3x2::translation(630.0 * i as f32 + 12.0, 400.0 * row as f32 + 12.0));
                        paint(&g, rt, s, light, (w as f32, h as f32), v, i == 1)?;
                    }
                }
                Ok(())
            })
            .unwrap();
        if let Some(p) = std::env::var_os("LUMRA_PEEK") {
            let mut out = format!("P6 {} {} 255\n", pic.width() as i32 + 2, pic.height() as i32 + 2).into_bytes();
            out.extend(pic.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(p, out).unwrap();
        }
    }
}
