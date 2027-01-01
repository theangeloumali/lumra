//! Folders in the dock, beside the bin. A click shows what is in one of them on a sheet of glass above it.
use crate::{
    app::{App, app},
    cfg, deeds,
    files::*,
    folder::{self, Look},
    gfx::*,
    glass::Glass,
    icons,
    menu::{At, Item as Entry},
    pics::{self, Drawing, Pics, wishes},
    signs::{Sign, sign},
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    fs,
    path::{Path, PathBuf},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::*, *},
        System::Com::*,
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Vector2;

const LIST: u32 = WM_APP + 21; // the reader has something
const CHANGED: u32 = WM_APP + 22; // something happened in the folder
const IMAGE: u32 = WM_APP + 23;
/// Said to the running desktop by the window that asks for a folder.
pub const FOLDERS: usize = 62;

const MOST: usize = 8;
const MARK: &str = "lumra:folder:";

/// In which order a folder shows its things.
#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Order {
    #[default]
    Name,
    Added,
    Modified,
    Kind,
}

const ORDERS: [(Order, &str, &str); 4] = [(Order::Name, "name", "Name"), (Order::Added, "added", "Date Added"), (Order::Modified, "modified", "Date Modified"), (Order::Kind, "kind", "Kind")];

/// A folder that stands in the dock.
#[derive(Clone, PartialEq, Debug)]
pub struct Folder {
    path: PathBuf,
    order: Order,
}

impl Folder {
    pub fn name(&self) -> String {
        Place::Dir(self.path.clone()).name()
    }
    /// What its icon is called in the dock.
    pub fn id(&self) -> String {
        format!("{MARK}{}", self.path.display())
    }
    /// A line such as "C:\Users\me\Downloads | added". No name of a file can have a | in it.
    fn read(line: &str) -> Option<Self> {
        let (path, order) = line.split_once('|').unwrap_or((line, ""));
        let path = PathBuf::from(path.trim());
        let order = ORDERS.iter().find(|o| o.1 == order.trim()).map_or(Order::Name, |o| o.0);
        path.is_absolute().then_some(Self { path, order })
    }
    fn line(&self) -> String {
        format!("{} | {}", self.path.display(), ORDERS.iter().find(|o| o.0 == self.order).map_or("name", |o| o.1))
    }
}

/// The folder of an icon in the dock, if it is one.
pub fn path(id: &str) -> Option<PathBuf> {
    id.strip_prefix(MARK).map(Into::into)
}

fn file() -> PathBuf {
    cfg::dir().join("folders.txt")
}

/// As on a new Mac there is Downloads, until the user changes something.
fn saved() -> std::io::Result<Vec<Folder>> {
    Ok(match cfg::text_if_there(&file())? {
        Some(t) => t.lines().map(|l| l.trim_start_matches('\u{feff}')).filter(|l| !l.starts_with('#')).filter_map(Folder::read).take(MOST).collect(),
        None => known(&FOLDERID_Downloads).map(|path| Folder { path, order: Order::Added }).into_iter().collect(),
    })
}

pub fn folders() -> Vec<Folder> {
    saved().unwrap_or_default()
}

fn save(v: &[Folder]) {
    let _ = fs::create_dir_all(cfg::dir());
    let text: String = v.iter().map(|f| f.line() + "\n").collect();
    let _ = fs::write(file(), format!("# Folders in the dock, one per line, in order. After the | comes how it is sorted: name, added, modified or kind.\n{text}"));
    if crate::app::ready() {
        changed();
    } else if let Ok(h) = unsafe { FindWindowW(w!("LumraWindow"), crate::MAIN) } {
        let _ = unsafe { PostMessageW(Some(h), crate::COMMAND, WPARAM(FOLDERS), LPARAM(0)) };
    }
}

/// The list in the file is another one now.
pub fn changed() {
    if let Some(d) = app().dock.get() {
        let _ = d.reload();
    }
}

/// Puts a folder into the dock.
pub fn add(p: &Path) {
    let Ok(mut v) = saved() else { return };
    if p.is_dir() && v.len() < MOST && !v.iter().any(|f| same(&f.path, p)) {
        v.push(Folder { path: p.into(), order: Order::Name });
        save(&v);
    }
}

fn change(p: &Path, f: impl Fn(&mut Folder) -> bool) {
    let Ok(mut v) = saved() else { return };
    v.retain_mut(|o| !same(&o.path, p) || f(o));
    save(&v);
}

/// The menu of a folder in the dock.
pub fn menu(p: PathBuf) -> Vec<Entry> {
    let order = folders().iter().find(|f| same(&f.path, &p)).map_or(Order::Name, |f| f.order);
    let mut v = vec![Entry::info("Sort by", "")];
    v.extend(ORDERS.map(|(o, _, name)| {
        let p = p.clone();
        Entry::new(name, move || change(&p, |f| { f.order = o; true })).check(o == order)
    }));
    let (a, b, c) = (p.clone(), p.clone(), p);
    v.extend([
        Entry::line(),
        Entry::new("Remove from Dock", move || change(&a, |_| false)),
        Entry::line(),
        Entry::new("Open in Files", move || browse(&b)),
        Entry::new("Open in File Explorer", move || deeds::open(vec![c.clone()])),
    ]);
    v
}

fn browse(p: &Path) {
    if deeds::only_told(&format!("Files {p:?}")) {
        return;
    }
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if let Ok(e) = std::env::current_exe() {
        let _ = std::process::Command::new(e).arg("files").arg(p).spawn();
    }
}

/// Lets the user choose a folder. Windows' own window for that keeps much memory for good, so another copy of this program
/// shows it ("lumra folder-ask").
pub fn ask() {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if let Ok(e) = std::env::current_exe() {
        let _ = std::process::Command::new(e).arg("folder-ask").spawn();
    }
}

/// The side of that other copy.
pub fn choose() -> Result<()> {
    unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
    add(&pick(None, w!("Choose a folder for the dock"))?);
    Ok(())
}

pub fn pick(owner: Option<HWND>, title: PCWSTR) -> Result<PathBuf> {
    unsafe {
        let d: IFileOpenDialog = CoCreateInstance(&FileOpenDialog, None, CLSCTX_INPROC_SERVER)?;
        d.SetOptions(d.GetOptions()? | FOS_PICKFOLDERS | FOS_FORCEFILESYSTEM)?;
        d.SetTitle(title)?;
        d.Show(owner)?;
        let p = d.GetResult()?.GetDisplayName(SIGDN_FILESYSPATH)?;
        let path = PathBuf::from(p.to_hstring().to_os_string());
        CoTaskMemFree(Some(p.0.cast()));
        Ok(path)
    }
}

/// Draws the icon of a folder for the dock.
pub fn icon(rt: &ID2D1RenderTarget, p: &Path, n: f32) -> Result<()> {
    pics::folder(rt, n)?;
    match folder::usual().iter().find(|u| same(&u.2, p)) {
        Some(u) => pics::mark(rt, u.1, rect(0.0, 0.0, n, n)),
        None => Ok(()),
    }
}

// All before scaling.
const CELL: (f32, f32) = (98.0, 96.0);
const ICON: f32 = 52.0;
const HEAD: f32 = 40.0;
const FOOT: f32 = 38.0;
const SIDE: f32 = 12.0;
const ROWS: usize = 4;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Item(usize),
    Back,
    Files,
}

/// How many things stand side by side: a sheet that is a bit wider than high, until it is full.
fn columns(n: usize) -> usize {
    ((n as f32 * 1.3).sqrt().ceil() as usize).clamp(3, 7)
}

/// The size of the sheet for so many things.
fn sheet(n: usize) -> (f32, f32) {
    let cols = columns(n);
    (cols as f32 * CELL.0 + 2.0 * SIDE, HEAD + n.div_ceil(cols).clamp(1, ROWS) as f32 * CELL.1 + FOOT)
}

/// The place of the thing at this position on the sheet, counted from the first one that can be seen.
fn cell(cols: usize, k: usize) -> D2D_RECT_F {
    let (x, y) = (SIDE + (k % cols) as f32 * CELL.0, HEAD + (k / cols) as f32 * CELL.1);
    rect(x, y, x + CELL.0, y + CELL.1)
}

fn inside(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}

/// The first row that is shown, so that thing `i` can be seen.
fn follow(first: usize, i: usize, cols: usize) -> usize {
    first.clamp((i / cols + 1).saturating_sub(ROWS), i / cols)
}

#[derive(Default)]
struct View {
    root: Option<PathBuf>, // the folder in the dock. None while the sheet is closed
    dir: PathBuf,          // it or one inside it
    items: Vec<Item>,
    trouble: Option<Trouble>,
    first: usize, // the first row that can be seen
    hot: Option<Zone>,
}

impl View {
    fn cols(&self) -> usize {
        columns(self.items.len())
    }
    fn last(&self) -> usize {
        self.items.len().div_ceil(self.cols()).saturating_sub(ROWS)
    }
    fn deeper(&self) -> bool {
        self.root.as_ref().is_some_and(|r| !same(r, &self.dir))
    }
    /// The things on the sheet now.
    fn seen(&self) -> std::ops::Range<usize> {
        let from = (self.first * self.cols()).min(self.items.len());
        from..(from + ROWS * self.cols()).min(self.items.len())
    }
    fn zones(&self) -> Vec<(Zone, D2D_RECT_F)> {
        let (w, h) = sheet(self.items.len());
        let mut v: Vec<_> = self.seen().enumerate().map(|(k, i)| (Zone::Item(i), cell(self.cols(), k))).collect();
        v.push((Zone::Files, rect(w / 2.0 - 70.0, h - FOOT + 5.0, w / 2.0 + 70.0, h - 7.0)));
        if self.deeper() {
            v.push((Zone::Back, rect(10.0, 7.0, 38.0, 35.0)));
        }
        v
    }
    fn at(&self, x: f32, y: f32) -> Option<Zone> {
        self.zones().into_iter().find(|z| inside(&z.1, x, y)).map(|z| z.0)
    }
}

pub struct Stack {
    pub hwnd: HWND,
    glass: Glass,
    surf: RefCell<Option<Surface>>,
    view: RefCell<View>,
    at: Cell<Option<At>>,
    pos: Cell<(i32, i32)>,
    open: Cell<bool>, // it can be seen
    pics: Pics,
    reader: Reader,
    watch: RefCell<Option<Watch>>,
}

impl Stack {
    pub fn new(c: &crate::glass::Compose) -> Result<Rc<Self>> {
        let hwnd = create(w!("lumra folder"), true)?;
        let s = Rc::new(Self {
            hwnd,
            glass: Glass::new(c).and_then(|g| g.liquid(crate::glass::Kind::Text))?,
            surf: Default::default(),
            view: Default::default(),
            at: Default::default(),
            pos: Default::default(),
            open: Default::default(),
            pics: Pics::new(hwnd, IMAGE),
            reader: Reader::new(hwnd, LIST, CHANGED),
            watch: Default::default(),
        });
        attach(hwnd, s.clone());
        Ok(s)
    }

    /// Reads the folder, and shows the sheet with the first answer.
    pub fn show(&self, at: At, p: PathBuf) -> Result<()> {
        app().menu().close();
        self.at.set(Some(at));
        *self.view.borrow_mut() = View { root: Some(p.clone()), dir: p, ..Default::default() };
        self.read(false);
        Ok(())
    }

    fn order(&self) -> Order {
        let v = self.view.borrow();
        folders().iter().find(|f| v.root.as_ref().is_some_and(|r| same(r, &f.path))).map_or(Order::Name, |f| f.order)
    }

    fn read(&self, quiet: bool) {
        let by = if self.order() == Order::Kind { By::Kind } else { By::Name };
        let place = Place::Dir(self.view.borrow().dir.clone());
        self.reader.ask(Ask { place, find: String::new(), hidden: false, sort: Sort { by, ..Default::default() }, quiet });
    }

    /// Another folder on the same sheet.
    fn go(&self, p: PathBuf) {
        {
            let mut v = self.view.borrow_mut();
            (v.dir, v.first, v.hot) = (p, 0, None);
        }
        self.read(true);
    }

    fn arrived(&self, l: List) {
        if l.turn != self.reader.now() || self.view.borrow().root.is_none() {
            return;
        }
        let order = self.order();
        {
            let mut v = self.view.borrow_mut();
            v.items = l.items;
            // The newest first, whether it is a file or a folder.
            match order {
                Order::Added => v.items.sort_by_key(|i| std::cmp::Reverse(i.born)),
                Order::Modified => v.items.sort_by_key(|i| std::cmp::Reverse(i.date)),
                _ => {}
            }
            v.trouble = l.trouble;
            v.first = v.first.min(v.last());
            if matches!(v.hot, Some(Zone::Item(i)) if i >= v.items.len()) {
                v.hot = None;
            }
        }
        if l.done {
            *self.watch.borrow_mut() = l.watch;
        }
        let _ = self.place();
    }

    fn place(&self) -> Result<()> {
        let (a, Some(at)) = (app(), self.at.get()) else { return Ok(()) };
        let s = a.scale;
        let (w, h) = sheet(self.view.borrow().items.len());
        let (w, h) = ((w * s).ceil() as i32, (h * s).ceil() as i32);
        let (x, y) = at.corner((w, h), (a.sw, a.sh), (6.0 * s) as i32, a.bar.get().map_or(0, |b| b.bottom()));
        if self.surf.borrow().as_ref().is_none_or(|o| o.w != w || o.h != h) {
            *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, w, h)?);
        }
        self.pos.set((x, y));
        a.tint(&self.glass)?;
        self.glass.place(x, y, w, h, a.corner())?;
        self.render()?;
        if !self.open.replace(true) {
            self.glass.show(true);
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_SHOW);
                stack(&[self.hwnd, self.glass.hwnd]);
                let _ = SetForegroundWindow(self.hwnd);
            }
        }
        Ok(())
    }

    /// Whether it is open, or about to open.
    pub fn on(&self) -> bool {
        self.view.borrow().root.is_some()
    }

    /// Closes it, and tells which folder was shown.
    pub fn close(&self) -> Option<PathBuf> {
        let was = self.view.take().root?;
        self.reader.stop();
        *self.watch.borrow_mut() = None;
        if self.open.replace(false) {
            self.glass.show(false);
            let _ = unsafe { ShowWindow(self.hwnd, SW_HIDE) };
        }
        *self.surf.borrow_mut() = None; // nothing is kept while it is closed
        self.pics.near(vec![]);
        self.pics.clear();
        let _ = unsafe { PostMessageW(Some(app().main), crate::REFRESH, WPARAM(0), LPARAM(0)) }; // the dock may hide again
        Some(was)
    }

    fn render(&self) -> Result<()> {
        let a = app();
        let v = self.view.borrow();
        let n = (ICON * a.scale).round() as i32;
        let seen = v.seen();
        let next = seen.end..(seen.end + v.cols()).min(v.items.len());
        self.pics.near(seen.chain(next).flat_map(|i| wishes(Some(&v.dir), &v.items[i], n)).collect());
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        surf.draw(|rt| paint(&Look { g: &a.gfx, rt, s: a.scale, light: a.light(), active: true, solid: false, now: 0 }, &v, &self.pics, a.corner()))?;
        let (x, y) = self.pos.get();
        surf.present(x, y, 255)
    }

    fn heat(&self, z: Option<Zone>) {
        let was = std::mem::replace(&mut self.view.borrow_mut().hot, z);
        if was != z {
            let _ = self.render();
        }
    }

    fn scroll(&self, rows: i32) {
        {
            let mut v = self.view.borrow_mut();
            v.first = (v.first as i32 + rows).clamp(0, v.last() as i32) as usize;
        }
        let _ = self.render();
    }

    /// The arrow keys.
    fn step(&self, d: i32) {
        {
            let mut v = self.view.borrow_mut();
            let n = v.items.len() as i32;
            if n == 0 {
                return;
            }
            let i = match v.hot {
                Some(Zone::Item(i)) => (i as i32 + d).clamp(0, n - 1),
                _ => (v.first * v.cols()) as i32,
            } as usize;
            v.hot = Some(Zone::Item(i));
            v.first = follow(v.first, i, v.cols()).min(v.last());
        }
        let _ = self.render();
    }

    fn run(&self, z: Option<Zone>) {
        let (dir, item) = {
            let v = self.view.borrow();
            let item = match z { Some(Zone::Item(i)) => v.items.get(i).map(|i| (v.dir.join(&i.rel), i.dir)), _ => None };
            (v.dir.clone(), item)
        };
        match (z, item) {
            (Some(Zone::Item(_)), Some((p, true))) => self.go(p),
            (Some(Zone::Item(_)), Some((p, false))) => {
                deeds::open(vec![p]);
                self.close();
            }
            (Some(Zone::Back), _) => self.up(),
            (Some(Zone::Files), _) => {
                browse(&dir);
                self.close();
            }
            _ => {}
        }
    }

    fn up(&self) {
        let to = {
            let v = self.view.borrow();
            v.dir.parent().filter(|_| v.deeper()).map(PathBuf::from)
        };
        if let Some(p) = to {
            self.go(p);
        }
    }

    /// For the tests.
    pub fn describe(&self) -> String {
        let (v, s, (x, y)) = (self.view.borrow(), app().scale, self.pos.get());
        let zones = v.zones().into_iter().map(|(z, r)| {
            let name = match z { Zone::Item(i) => v.items[i].name(), z => format!("{z:?}") };
            format!("{name} | {} | {}\n", x + ((r.left + r.right) / 2.0 * s) as i32, y + ((r.top + r.bottom) / 2.0 * s) as i32)
        });
        format!("open={} deeper={} items={} first={} trouble={:?} hot={:?}\n", self.open.get(), v.deeper(), v.items.len(), v.first, v.trouble, v.hot) + &zones.collect::<String>()
    }
}

/// `corner` is scaled already.
fn paint(l: &Look, v: &View, pics: &Pics, corner: f32) -> Result<()> {
    let (rt, s, g) = (l.rt, l.s, l.g);
    let (w, h) = sheet(v.items.len());
    let big = |r: D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
    let round = |r: D2D_RECT_F, k: f32| D2D1_ROUNDED_RECT { rect: big(r), radiusX: k * s, radiusY: k * s };
    let tone = |a: f32| brush(rt, App::ink_on(l.light, a));
    let hot = |z: Zone| v.hot == Some(z);
    unsafe {
        let all = D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, (w * s).ceil(), (h * s).ceil()), radiusX: corner, radiusY: corner };
        rt.FillRoundedRectangle(&all, &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?); // Windows sends the mouse through fully clear pixels
        panel_edge(rt, (w * s).ceil(), (h * s).ceil(), corner, l.light)?;
        let (ink, soft) = (tone(1.0)?, tone(0.55)?);
        let title = g.font_cut(13.0 * s, 600)?;
        text(rt, &title, &Place::Dir(v.dir.clone()).name(), big(rect(44.0, 4.0, w - 44.0, HEAD)), &ink, Align::Center);
        if v.deeper() {
            let r = rect(10.0, 7.0, 38.0, 35.0);
            if hot(Zone::Back) {
                rt.FillRoundedRectangle(&round(r, 14.0), &tone(0.10)?);
            }
            sign(rt, Sign::Arrow(false), big(r), 13.0 * s, &ink)?;
        }
        if v.items.is_empty() {
            let f = g.font(13.0 * s, 400)?;
            let what = match v.trouble { None => "Nothing in here", Some(Trouble::Gone) => "This folder is not there any more", Some(_) => "This folder cannot be read" };
            text(rt, &f, what, big(rect(SIDE, HEAD, w - SIDE, h - FOOT)), &soft, Align::Center);
        }
        let f = g.font_cut(11.5 * s, 400)?;
        let n = (ICON * s).round();
        for (k, i) in v.seen().enumerate() {
            let (it, r) = (&v.items[i], cell(v.cols(), k));
            if hot(Zone::Item(i)) {
                rt.FillRoundedRectangle(&round(rect(r.left + 3.0, r.top, r.right - 3.0, r.bottom - 2.0), 11.0), &tone(0.10)?);
            }
            let (x, y) = (((r.left + r.right) / 2.0 * s - n / 2.0).round(), ((r.top + 6.0) * s).round());
            picture(l, v, pics, it, rect(x, y, x + n, y + n))?;
            let t = rect(r.left + 5.0, r.top + 62.0, r.right - 5.0, r.bottom - 4.0);
            let (lay, _) = l.label(&f, &it.name(), t)?;
            rt.DrawTextLayout(Vector2 { X: t.left * s, Y: t.top * s }, &lay, &ink, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        }
        if v.last() > 0 {
            let (top, room) = (HEAD, ROWS as f32 * CELL.1 - 6.0);
            let rows = (v.last() + ROWS) as f32;
            let long = (room * ROWS as f32 / rows).max(24.0);
            let y = top + (room - long) * v.first as f32 / v.last() as f32;
            rt.FillRoundedRectangle(&round(rect(w - 8.5, y, w - 4.5, y + long), 2.0), &tone(0.25)?);
        }
        let foot = rect(w / 2.0 - 70.0, h - FOOT + 5.0, w / 2.0 + 70.0, h - 7.0);
        if hot(Zone::Files) {
            rt.FillRoundedRectangle(&round(foot, 13.0), &tone(0.10)?);
        }
        text(rt, &g.font(12.5 * s, 500)?, "Open in Files", big(foot), &if hot(Zone::Files) { ink } else { soft }, Align::Center);
    }
    Ok(())
}

/// The picture of one thing, from the best that is there.
fn picture(l: &Look, v: &View, pics: &Pics, it: &Item, r: D2D_RECT_F) -> Result<()> {
    let n = (r.right - r.left) as i32;
    if it.dir {
        if let Some(p) = pics.own(l.g, Drawing::Folder, n) {
            p.draw(l.rt, r, 0.0, 1.0)?;
        }
    } else if let Some((p, image)) = pics.get(&wishes(Some(&v.dir), it, n)) {
        p.draw(l.rt, r, if image { 4.0 * l.s } else { 0.0 }, 1.0)?;
    } else if let Some(p) = pics.own(l.g, Drawing::Page, n) {
        let r = p.draw(l.rt, r, 0.0, 1.0)?;
        pics::ending(l.g, l.rt, &it.ending(), r)?;
    }
    Ok(())
}

impl Win for Stack {
    fn msg(&self, _: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let zone = || {
            let s = app().scale;
            self.view.borrow().at(lo(l) as f32 / s, hi(l) as f32 / s)
        };
        match m {
            WM_ACTIVATE if w.0 & 0xffff == 0 && self.open.get() => drop(self.close()),
            LIST => self.arrived(*unsafe { Box::from_raw(l.0 as *mut List) }),
            CHANGED if self.view.borrow().root.is_some() => self.read(true),
            IMAGE => {
                self.pics.image(l);
                let _ = self.render();
            }
            icons::LOADED => {
                self.pics.icon(l);
                let _ = self.render();
            }
            WM_MOUSEMOVE => self.heat(zone()),
            WM_LBUTTONUP => self.run(zone()),
            WM_MOUSEWHEEL => self.scroll(if (w.0 >> 16) as i16 > 0 { -1 } else { 1 }),
            WM_KEYDOWN => {
                let cols = self.view.borrow().cols() as i32;
                match VIRTUAL_KEY(w.0 as u16) {
                    VK_ESCAPE => drop(self.close()),
                    VK_BACK => self.up(),
                    VK_LEFT => self.step(-1),
                    VK_RIGHT => self.step(1),
                    VK_UP => self.step(-cols),
                    VK_DOWN => self.step(cols),
                    VK_RETURN => {
                        let z = self.view.borrow().hot;
                        self.run(z);
                    }
                    _ => return None,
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
    use crate::files::tests::item;

    #[test]
    fn folders_outlive_a_file_that_cannot_be_read() {
        cfg::tests::with_folder("stack::tests::folders_outlive_a_file_that_cannot_be_read", || {
            fs::write(file(), cfg::tests::utf16("# mine\nC:\\one | added\n")).unwrap();
            add(Path::new("C:\\Windows"));
            let all = || fs::read_to_string(file()).unwrap().lines().skip(1).collect::<Vec<_>>().join(", ");
            assert_eq!(all(), "C:\\one | added, C:\\Windows | name");
            let held = cfg::tests::locked(&file());
            add(Path::new("C:\\Users"));
            change(Path::new("C:\\one"), |_| false);
            drop(held);
            assert_eq!(all(), "C:\\one | added, C:\\Windows | name");
        });
    }

    #[test]
    fn a_line_in_the_file_is_a_folder() {
        let f = |l: &str| Folder::read(l);
        let me = |p: &str, order| Some(Folder { path: p.into(), order });
        assert_eq!(f("C:\\Users\\me\\Downloads | added"), me("C:\\Users\\me\\Downloads", Order::Added));
        assert_eq!((f("D:\\a b"), f("D:\\a b|whatever")), (me("D:\\a b", Order::Name), me("D:\\a b", Order::Name)));
        assert_eq!((f(""), f("Downloads"), f("| name")), (None, None, None));
        for (o, ..) in ORDERS {
            let one = Folder { path: "D:\\x".into(), order: o };
            assert_eq!(f(&one.line()), Some(one.clone()));
            assert_eq!(path(&one.id()), Some("D:\\x".into()));
        }
        assert_eq!((Folder { path: "D:\\".into(), order: Order::Name }.name(), path("lumra:apps")), ("D:\\".into(), None));
    }

    #[test]
    fn everything_has_a_place_on_the_sheet() {
        for n in [0, 1, 3, 9, 27, 28, 29, 400] {
            let v = View { root: Some("D:\\x".into()), dir: "D:\\x\\y".into(), items: (0..n).map(|i| item(&format!("{i}.txt"), 1, 1)).collect(), ..Default::default() };
            let (w, h) = sheet(n);
            assert!(w <= 7.0 * CELL.0 + 2.0 * SIDE && h <= HEAD + ROWS as f32 * CELL.1 + FOOT, "it fits above a dock: {n}");
            let z = v.zones();
            for (i, (a, r)) in z.iter().enumerate() {
                assert!(r.left >= 0.0 && r.right <= w && r.top >= 0.0 && r.bottom <= h, "{n} {a:?}");
                assert_eq!(v.at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), Some(*a));
                assert!(z[..i].iter().all(|(_, o)| r.left >= o.right || o.left >= r.right || r.top >= o.bottom || o.top >= r.bottom), "{n} {a:?} lies on another one");
            }
            assert_eq!(v.seen().len(), n.min(ROWS * v.cols()));
            assert_eq!(v.last() > 0, n > ROWS * v.cols());
        }
    }

    #[test]
    fn the_keys_bring_a_thing_into_sight() {
        assert_eq!((follow(0, 3, 7), follow(0, 28, 7), follow(5, 28, 7), follow(5, 0, 7)), (0, 1, 4, 0));
    }

    /// Set LUMRA_SHOTS to a folder to get a picture.
    #[test]
    fn the_sheet_can_be_drawn() {
        let (g, s) = (Gfx::new().unwrap(), 1.25);
        g.use_font("Inter");
        let pics = Pics::new(HWND::default(), 0);
        let mut v = View { root: Some("D:\\Downloads".into()), dir: "D:\\Downloads".into(), ..Default::default() };
        for (n, deeper) in [(0, false), (9, true), (60, false)] {
            v.items = (0..n).map(|i| Item { dir: i % 4 == 0, ..item(&["Holiday pictures.zip", "Report.pdf", "Setup with a very long name that needs two lines.exe", "x.txt"][i % 4], 1, 1) }).collect();
            v.dir = if deeper { "D:\\Downloads\\Inside".into() } else { "D:\\Downloads".into() };
            v.hot = Some(Zone::Item(1));
            let (w, h) = sheet(n);
            let (w, h) = ((w * s).ceil() as i32, (h * s).ceil() as i32);
            for light in [true, false] {
                let p = g.sprite(w, h, |rt| {
                    if std::env::var_os("LUMRA_SHOTS").is_some() {
                        unsafe { rt.Clear(Some(&if light { rgba(0.86, 0.88, 0.93, 1.0) } else { rgba(0.16, 0.17, 0.22, 1.0) })) };
                    }
                    paint(&Look { g: &g, rt, s, light, active: true, solid: false, now: 0 }, &v, &pics, 25.0)
                }).unwrap();
                let (pw, ph, cover) = p.cover();
                assert!(cover[(ph / 2 * pw + pw / 2) as usize] > 0, "the mouse meets it everywhere");
                if let Some(d) = std::env::var_os("LUMRA_SHOTS") {
                    let mut b = format!("P7\nWIDTH {pw}\nHEIGHT {ph}\nDEPTH 4\nMAXVAL 255\nTUPLTYPE RGB_ALPHA\nENDHDR\n").into_bytes();
                    b.extend(p.pixels().iter().flat_map(|c| { let c = c.to_le_bytes(); [c[2], c[1], c[0], c[3]] }));
                    fs::write(Path::new(&d).join(format!("folder-{n}-{light}.pam")), b).unwrap();
                }
            }
        }
    }
}
