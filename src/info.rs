use crate::{
    app::app,
    files::{self, Item, count_text, date_text, size_text},
    folder::{self, Look, View, hit, usual},
    gfx::*,
    icons,
    own::{self, CORNER, FILES, Frame, Inside},
    pics::{Pics, wishes},
    tags::{self, Tag, Tags},
    win::*,
};
use std::{
    cell::RefCell,
    fs,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::*, *},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Vector2;

const W: f32 = 320.0;
const H: f32 = 384.0;
const M: f32 = 20.0;
const TEXT: f32 = 100.0;
const TAGS: f32 = 128.0;
const FACTS: f32 = 190.0;
const LINE: f32 = 23.0;
const PICTURE: f32 = 64.0;
const IMAGE: u32 = WM_APP + 21;
const WEIGHT: u32 = WM_APP + 22;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Close,
    Mini,
    Tag(Tag),
}

#[derive(Clone, Copy, Default, PartialEq, Debug)]
struct Weight {
    bytes: u64,
    things: usize,
    done: bool,
}

struct Sheet {
    path: PathBuf,
    item: Item,
    weight: Weight,
    offered: Vec<Tag>,
    tags: Vec<Tag>,
    look: View,
    pressed: Option<Zone>,
}

fn weigh(root: &Path, tell: &mut dyn FnMut(Weight) -> bool) {
    let (mut w, mut next, mut told) = (Weight::default(), vec![root.to_path_buf()], Instant::now());
    while let Some(dir) = next.pop() {
        for e in fs::read_dir(&dir).into_iter().flatten().flatten() {
            let Ok(m) = e.metadata() else { continue };
            w.things += 1;
            w.bytes += if m.is_file() { m.len() } else { 0 };
            if m.is_dir() && !m.is_symlink() {
                next.push(e.path());
            }
            if told.elapsed() > Duration::from_millis(250) {
                told = Instant::now();
                if !tell(w) {
                    return;
                }
            }
        }
    }
    tell(Weight { done: true, ..w });
}

fn exact(bytes: u64) -> String {
    let short = size_text(bytes);
    if bytes < 1024 { short } else { format!("{short} ({} bytes)", count_text(bytes as usize).split(' ').next().unwrap_or("")) }
}

impl Sheet {
    fn size(&self) -> String {
        match self.weight {
            _ if !self.item.dir => exact(self.item.size),
            Weight { things: 0, done: false, .. } => "Adding up...".into(),
            Weight { bytes, things, done } => format!("{}, {}{}", size_text(bytes), count_text(things), if done { "" } else { "..." }),
        }
    }

    fn facts(&self, now: u64) -> Vec<(&'static str, String)> {
        let date = |t: u64| if t == 0 { "--".into() } else { date_text(t, now) };
        let place = self.path.parent().map_or_else(|| "This PC".into(), |p| p.display().to_string());
        vec![("Kind", self.item.kind.to_string()), ("Size", self.size()), ("Created", date(self.item.born)), ("Changed", date(self.item.date)), ("Where", place)]
    }

    fn zones(&self) -> Vec<(Zone, D2D_RECT_F)> {
        let mut v = vec![(Zone::Close, rect(13.0, 13.0, 32.0, 31.0)), (Zone::Mini, rect(32.0, 13.0, 52.0, 31.0))];
        v.extend(self.offered.iter().enumerate().map(|(i, t)| {
            let x = TEXT + 27.0 * i as f32;
            (Zone::Tag(*t), rect(x - 4.0, TAGS - 3.0, x + 23.0, TAGS + 23.0))
        }));
        v
    }

    fn zone_at(&self, x: f32, y: f32) -> Option<Zone> {
        self.zones().into_iter().find(|z| hit(&z.1, x, y)).map(|z| z.0)
    }

    fn tag_names(&self) -> String {
        if self.tags.is_empty() { "None".into() } else { self.tags.iter().map(|t| t.name()).collect::<Vec<_>>().join(", ") }
    }

    fn pictures(&self, s: f32) -> i32 {
        (PICTURE * s).ceil() as i32
    }
}

fn paint(l: &Look, v: &Sheet, pics: &Pics) -> Result<()> {
    let (rt, s, g) = (l.rt, l.s, l.g);
    let (ink, soft) = (l.tone(1.0)?, l.tone(0.5)?);
    let (bold, small, tiny) = (g.font_cut(14.0 * s, 600)?, g.font_cut(12.0 * s, 400)?, g.font_cut(11.0 * s, 400)?);
    unsafe {
        let thick = if l.solid { 1.0 } else { 0.72 };
        rt.FillRoundedRectangle(&l.round(rect(0.0, 0.0, W, H), CORNER), &brush(rt, if l.light { rgba(0.97, 0.97, 0.98, thick) } else { rgba(0.13, 0.13, 0.145, thick) })?);
        panel_edge(rt, W * s, H * s, CORNER * s, l.light)?;
        own::lights(rt, s, l.light, l.active, false, false)?;
        let n = v.pictures(s);
        let (x, y) = ((M * s).round(), (48.0 * s).round());
        folder::picture(l, &v.look, pics, Some(Path::new("")), &Item { rel: v.path.clone().into_os_string(), ..v.item.clone() }, rect(x, y, x + n as f32, y + n as f32), n)?;
        let name = v.item.name();
        let high = 19.0 * line_count(g, &bold, &name, (W - M - TEXT) * s).clamp(1, 3) as f32;
        let top = 48.0 + (PICTURE - high) / 2.0;
        paragraph(rt, &bold, &name, l.big(rect(TEXT, top, W - M, top + high)), 19.0 * s, &ink);

        text(rt, &small, "Tags", l.big(rect(M, TAGS, TEXT - 6.0, TAGS + 20.0)), &soft, Align::Left);
        for (z, r) in v.zones() {
            let Zone::Tag(t) = z else { continue };
            let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
            folder::dot(l, x, y, 7.5, t)?;
            if v.tags.contains(&t) {
                let ring = D2D1_ELLIPSE { point: Vector2 { X: x * s, Y: y * s }, radiusX: 10.5 * s, radiusY: 10.5 * s };
                rt.DrawEllipse(&ring, &l.tone(0.55)?, 1.5 * s, None);
                rt.FillEllipse(&D2D1_ELLIPSE { radiusX: 2.6 * s, radiusY: 2.6 * s, ..ring }, &brush(rt, rgba(1.0, 1.0, 1.0, 1.0))?);
            }
        }
        text(rt, &tiny, &v.tag_names(), l.big(rect(TEXT, TAGS + 24.0, W - M, TAGS + 42.0)), &soft, Align::Left);
        rt.FillRectangle(&l.big(rect(M, FACTS - 10.4, W - M, FACTS - 9.6)), &l.tone(0.11)?);

        for (i, (what, value)) in v.facts(l.now).iter().enumerate() {
            let y = FACTS + LINE * i as f32;
            text(rt, &small, what, l.big(rect(M, y, TEXT - 6.0, y + 20.0)), &soft, Align::Left);
            if *what == "Where" {
                let lines = line_count(g, &small, value, (W - M - TEXT) * s).clamp(1, 4) as f32;
                paragraph(rt, &small, value, l.big(rect(TEXT, y + 2.0, W - M, y + 2.0 + 17.0 * lines)), 17.0 * s, &ink);
            } else {
                text(rt, &small, value, l.big(rect(TEXT, y, W - M, y + 20.0)), &ink, Align::Left);
            }
        }
    }
    Ok(())
}

struct Info {
    frame: Frame,
    sheet: RefCell<Sheet>,
    pics: Pics,
}

impl Inside for Info {
    fn frame(&self) -> &Frame {
        &self.frame
    }

    fn render(&self) -> Result<()> {
        let a = app();
        let v = self.sheet.borrow();
        self.pics.near(wishes(v.path.parent(), &v.item, v.pictures(a.scale)));
        self.frame.surf().draw(|rt| paint(&Look { g: &a.gfx, rt, s: a.scale, light: a.light(), active: self.frame.active.get(), solid: self.frame.solid.get(), now: files::now() }, &v, &self.pics))?;
        self.frame.present()
    }

    fn grip(&self, x: f32, y: f32) -> bool {
        y < TAGS - 8.0 && self.sheet.borrow().zone_at(x, y).is_none()
    }

    fn settings(&self) {
        self.read_tags();
        let _ = self.show();
    }
}

impl Info {
    fn show(&self) -> Result<()> {
        app().tint(&self.frame.glass)?;
        self.render()
    }

    fn read_tags(&self) {
        let (c, mut v) = (app().cfg(), self.sheet.borrow_mut());
        v.offered = tags::offered(&c);
        if let Ok(all) = Tags::shown(&c) {
            v.tags = all.of(&v.path).to_vec();
        }
    }

    fn run(&self, z: Zone) {
        match z {
            Zone::Close => unsafe { PostQuitMessage(0) },
            Zone::Mini => own::minimise(self),
            Zone::Tag(t) => {
                let path = self.sheet.borrow().path.clone();
                if tags::turn(&[path], t).is_ok() {
                    own::tell_settings();
                }
            }
        }
    }

    fn describe(&self) -> String {
        let (s, p, v) = (app().scale, self.frame.corner(), self.sheet.borrow());
        let mut t = format!("info size={} tags={}\n", v.size(), v.tag_names());
        for (z, r) in v.zones() {
            let at = |v: f32| (v * s) as i32;
            t += &format!("{} | {} {} {} {}\n", match z { Zone::Tag(t) => format!("Tag {}", t.name()), z => format!("{z:?}") }, p.0 + at(r.left), p.1 + at(r.top), p.0 + at(r.right), p.1 + at(r.bottom));
        }
        t
    }
}

struct Shell(Rc<Info>);

impl Win for Shell {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let me = &self.0;
        if let Some(r) = own::msg(&**me, h, m, w, l) {
            return r;
        }
        let s = app().scale;
        let zone = |l: LPARAM| me.sheet.borrow().zone_at(lo(l) as f32 / s, hi(l) as f32 / s);
        match m {
            WEIGHT => {
                me.sheet.borrow_mut().weight = *unsafe { Box::from_raw(l.0 as *mut Weight) };
                let _ = me.render();
            }
            IMAGE | icons::LOADED => {
                if m == IMAGE { me.pics.image(l) } else { me.pics.icon(l) }
                let _ = me.render();
            }
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => me.sheet.borrow_mut().pressed = zone(l),
            WM_LBUTTONUP => {
                let pressed = me.sheet.borrow_mut().pressed.take();
                if let Some(z) = pressed.filter(|z| zone(l) == Some(*z)) {
                    me.run(z);
                }
            }
            WM_KEYDOWN if w.0 == VK_ESCAPE.0 as usize || w.0 == VK_W.0 as usize && unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0 => me.run(Zone::Close),
            WM_CLOSE => me.run(Zone::Close),
            WM_SETTINGCHANGE | WM_THEMECHANGED => {
                let _ = me.show();
                return None;
            }
            crate::COMMAND if w.0 == 0 => drop(fs::write(crate::cfg::dir().join("files-list.txt"), me.describe())),
            crate::COMMAND => {}
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

pub fn open(path: &Path) {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if let Ok(e) = std::env::current_exe() {
        let _ = std::process::Command::new(e).arg("info").arg(path).spawn();
    }
}

pub fn run(path: &Path) -> Result<()> {
    let Ok(path) = std::path::absolute(path) else { return Ok(()) };
    let Ok(item) = Item::at(&path) else { return Ok(()) };
    let frame = Frame::new(&FILES, W, H, None)?;
    let (h, folder) = (frame.hwnd, item.dir);
    let _ = unsafe { SetWindowTextW(h, &HSTRING::from(format!("{} Info", item.name()))) };
    let look = View { usual: usual(), ..Default::default() };
    let sheet = Sheet { path: path.clone(), item, weight: Weight::default(), offered: vec![], tags: vec![], look, pressed: None };
    let me = Rc::new(Info { pics: Pics::new(h, IMAGE), frame, sheet: RefCell::new(sheet) });
    me.read_tags();
    me.show()?;
    attach(h, Rc::new(Shell(me.clone())));
    if folder {
        let to = h.0 as isize;
        std::thread::spawn(move || {
            weigh(&path, &mut |w| {
                let w = Box::into_raw(Box::new(w));
                let sent = unsafe { PostMessageW(Some(HWND(to as *mut _)), WEIGHT, WPARAM(0), LPARAM(w as isize)) }.is_ok();
                if !sent {
                    drop(unsafe { Box::from_raw(w) });
                }
                sent
            });
        });
    }
    me.frame.run();
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{files::tests::{Temp, item}, folder::tests::some};

    fn sheet(path: &str, item: Item) -> Sheet {
        Sheet { path: path.into(), item, weight: Weight::default(), offered: Tag::all().collect(), tags: vec![], look: some(), pressed: None }
    }

    #[test]
    fn a_folder_is_added_up_with_all_below_it() {
        let d = Temp::new("weigh");
        d.file("a.txt");
        d.file("Sub\\Deep\\bb.txt");
        let mut last = Weight::default();
        weigh(&d.0, &mut |w| {
            last = w;
            true
        });
        assert_eq!(last, Weight { bytes: ("a.txt".len() + "Sub\\Deep\\bb.txt".len()) as u64, things: 4, done: true });
    }

    #[test]
    fn sizes_are_said_exactly() {
        assert_eq!([12, 48_100].map(exact), ["12 bytes", "47 KB (48,100 bytes)"]);
        let mut v = sheet("C:\\x", item("x\\", 0, 1));
        assert_eq!(v.size(), "Adding up...");
        v.weight = Weight { bytes: 3 << 20, things: 1200, done: false };
        assert_eq!(v.size(), "3.0 MB, 1,200 items...");
    }

    #[test]
    fn every_tag_can_be_clicked() {
        let v = sheet("C:\\x", item("x\\", 0, 1));
        for (z, r) in v.zones() {
            assert!(r.left >= 0.0 && r.right <= W - 10.0, "{z:?}");
            assert_eq!(v.zone_at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), Some(z));
        }
        assert_eq!(v.zone_at(W / 2.0, FACTS + 30.0), None);
    }

    #[test]
    fn every_state_can_be_drawn() {
        let g = Gfx::new().unwrap();
        g.use_font("Inter");
        let pics = Pics::new(HWND::default(), 0);
        let now = 134_112_000_000_000_000;
        let long = "Letter to the landlord about the broken heating in the winter of this year.docx";
        let mut all = [sheet("C:\\Users\\Me\\Documents", item("Documents\\", 0, now)), sheet(&format!("C:\\Users\\Me\\Documents\\Flat\\A rather long name for a folder\\Another one\\{long}"), item(long, 48_100, now))];
        all[0].weight = Weight { bytes: 5 << 30, things: 3412, done: true };
        all[1].tags = Tag::all().step_by(3).collect();
        let s = 1.5;
        let (w, h) = ((W * s) as i32 + 16, (H * s) as i32 + 16);
        let pic = g
            .sprite(w * 2, h * 2, |rt| {
                for (row, v) in all.iter().enumerate() {
                    for (i, light) in [true, false].into_iter().enumerate() {
                        unsafe { rt.SetTransform(&windows_numerics::Matrix3x2::translation(i as f32 * w as f32 + 8.0, row as f32 * h as f32 + 8.0)) };
                        paint(&Look { g: &g, rt, s, light, active: true, solid: true, now }, v, &pics)?;
                    }
                }
                Ok(())
            })
            .unwrap();
        assert!(pic.pixels().iter().any(|p| *p != 0));
        if let Some(p) = std::env::var_os("LUMRA_INFO") {
            let mut out = format!("P6 {} {} 255\n", pic.width() as i32 + 2, pic.height() as i32 + 2).into_bytes();
            out.extend(pic.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            fs::write(p, out).unwrap();
        }
    }
}
