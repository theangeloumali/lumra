//! What a Files window shows: where everything is, what lies under the mouse and how it looks. The window that brings it to
//! life is in browse.rs.
use crate::{
    app::App,
    cfg::Cfg,
    explorer::Goal,
    field::Field,
    files::{self, *},
    gfx::*,
    own::{self, CORNER},
    panes::{self, Pane, Tab},
    pics::{self, Drawing, Pics},
    signs::{Sign, sign},
    tags::{self, Tag, Tags},
};
use std::{
    collections::HashSet,
    ffi::OsString,
    ops::Range,
    path::{Path, PathBuf},
};
use windows::{
    Win32::{
        Graphics::{
            Direct2D::{Common::*, *},
            DirectWrite::*,
        },
        UI::Shell::*,
    },
    core::*,
};
use windows_numerics::Vector2;

pub const W: f32 = 940.0;
pub const H: f32 = 600.0;
/// The smallest window.
pub const LEAST: (f32, f32) = (680.0, 380.0);
pub const SIDE: f32 = 190.0;
pub const BAR: f32 = 52.0;
const HEAD: f32 = 26.0; // the titles of the columns
pub const FOOT: f32 = 28.0;
pub const ROW: f32 = 24.0;
const LABEL: f32 = 15.0; // from one line of a name to the next
pub const PAD: f32 = 14.0;
const EDGE: f32 = 5.0; // here the mouse changes the size of the window

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum Mode {
    #[default]
    Icons,
    List,
    Columns,
    Gallery,
}

impl Mode {
    pub const ALL: [(Mode, &str, Sign); 4] =
        [(Mode::Icons, "Icons", Sign::Grid), (Mode::List, "List", Sign::Lines), (Mode::Columns, "Columns", Sign::Columns), (Mode::Gallery, "Gallery", Sign::Gallery)];

    pub fn named(name: &str) -> Option<Mode> {
        Self::ALL.iter().find(|m| m.1.eq_ignore_ascii_case(name)).map(|m| m.0)
    }
}

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Zone {
    Close,
    Mini,
    Zoom,
    Back,
    Forward,
    Mode(Mode),
    Sort,
    Find,
    Clear, // empties the search
    Side(usize),
    Head(By),
    Item(usize),
    Blank, // a free place in the folder
    Thumb, // of the scroll bar
    Crumb(usize),
    Tab(usize),
    TabClose(usize),
    NewTab,
    Pane(usize, Option<usize>),
}

pub const SIDEBAR_LINES: [(&str, &str); 11] = [
    ("home", "Home"), ("desktop", "Desktop"), ("documents", "Documents"), ("downloads", "Downloads"), ("pictures", "Pictures"), ("music", "Music"), ("videos", "Videos"),
    ("applications", "Applications"), ("onedrive", "OneDrive"), ("drives", "Drives"), ("trash", "Trash"),
];

#[derive(Clone, PartialEq, Debug)]
pub struct Prefs {
    pub offered: Vec<Tag>,
    pub icon: f32,
    pub path_bar: bool,
    pub preview: bool,
    pub tabs: bool,
    pub hidden: bool,
    pub not_in_sidebar: Vec<String>,
}

impl Prefs {
    pub fn of(c: &Cfg) -> Self {
        Self {
            offered: tags::offered(c),
            icon: c.n("files.icon_size", 64.0, 32.0, 160.0),
            path_bar: c.b("files.path_bar", true),
            preview: c.b("files.preview", false),
            tabs: c.b("files.tabs", true),
            hidden: c.b("files.hidden", false),
            not_in_sidebar: crate::game::names(&c.s("files.sidebar_hide", "")),
        }
    }
}

impl Default for Prefs {
    fn default() -> Self {
        Self::of(&Cfg::default())
    }
}

/// A line of the sidebar.
#[derive(Clone, PartialEq, Debug)]
pub struct Line {
    pub name: String,
    pub sign: Option<Sign>, // none: a title
    pub to: Option<Place>,  // none: the bin
    pub free: Option<u64>,
    pub own: bool, // the user put it there
}

/// The folders everybody has, in the order of the sidebar.
pub fn usual() -> Vec<(&'static str, Sign, PathBuf)> {
    let all = [
        ("Home", Sign::Home, &FOLDERID_Profile), ("Desktop", Sign::Dock, &FOLDERID_Desktop), ("Documents", Sign::Page, &FOLDERID_Documents), ("Downloads", Sign::Down, &FOLDERID_Downloads),
        ("Pictures", Sign::Picture, &FOLDERID_Pictures), ("Music", Sign::Note, &FOLDERID_Music), ("Videos", Sign::Film, &FOLDERID_Videos),
    ];
    all.into_iter().filter_map(|(n, s, id)| Some((n, s, files::known(id)?))).collect()
}

impl Line {
    pub fn tag(&self) -> Option<Tag> {
        if let Some(Place::Tag(t)) = self.to { Some(t) } else { None }
    }

    pub fn key(&self) -> String {
        if self.sign == Some(Sign::Drive) { "drives".into() } else { self.name.to_lowercase() }
    }
}

/// The whole sidebar.
pub fn sidebar(usual: &[(&str, Sign, PathBuf)], added: &[PathBuf], cloud: Option<&Path>, drives: &[Drive], tags: &[Tag], hide: &[String]) -> Vec<Line> {
    let title = |name: &str| Line { name: name.into(), sign: None, to: None, free: None, own: false };
    let line = |name: &str, sign: Sign, to: Place| Line { name: name.into(), sign: Some(sign), to: Some(to), free: None, own: false };
    let mut v = vec![title("Favourites")];
    v.extend(usual.iter().map(|(n, s, p)| line(n, *s, Place::Dir(p.clone()))));
    v.push(line("Applications", Sign::Apps, Place::Apps));
    v.extend(added.iter().map(|p| Place::Dir(p.clone())).map(|p| Line { own: true, ..line(&p.name(), Sign::Folder, p) }));
    v.push(title("Locations"));
    v.extend(cloud.map(|p| line("OneDrive", Sign::Cloud, Place::Dir(p.into()))));
    v.extend(drives.iter().map(|d| Line { free: d.free, ..line(&d.name, Sign::Drive, Place::Dir(d.root.clone())) }));
    v.push(Line { to: None, ..line("Trash", Sign::Bin, Place::Apps) });
    v.push(title("Tags"));
    v.extend(tags.iter().map(|t| line(&t.name(), Sign::Apps, Place::Tag(*t))));
    v.retain(|l| l.sign.is_none() || l.own || l.tag().is_some() || !hide.contains(&l.key()));
    let empty: Vec<bool> = (0..v.len()).map(|i| v[i].sign.is_none() && v.get(i + 1).is_none_or(|next| next.sign.is_none())).collect();
    let mut empty = empty.into_iter();
    v.retain(|_| !empty.next().unwrap_or(false));
    v
}

/// A name that is being changed.
#[derive(Clone, Debug)]
pub struct Edit {
    pub rel: OsString,
    pub field: Field,
    pub tag: Option<Tag>,
}

/// A box drawn with the mouse, in the measures of the folder.
#[derive(Clone, Debug)]
pub struct Band {
    pub from: (f32, f32),
    pub to: (f32, f32),
    pub before: Option<Chosen>, // with Ctrl or Shift, this stays
}

/// A step on the way to the folder, shown at the bottom.
#[derive(Clone, PartialEq, Debug)]
pub struct Crumb {
    pub name: String,
    pub to: Place,
    pub dir: bool,
    pub w: f32,
}

#[derive(Default)]
pub struct View {
    pub size: (f32, f32),
    pub place: Option<Place>, // none: nothing was opened yet
    pub items: Vec<Item>,
    pub done: bool, // all of it was read
    pub trouble: Option<Trouble>,
    pub free: Option<u64>,
    pub chosen: Chosen,
    pub cut: HashSet<PathBuf>, // on their way to somewhere else
    pub mode: Mode,
    pub sort: Sort,
    pub prefs: Prefs,
    pub history: History,
    pub tabs: Vec<Tab>,
    pub tab: usize,
    pub before: Vec<Pane>,
    pub next: Option<Pane>,
    pub across: f32,
    pub revealed_for: (usize, bool, i32),
    pub scroll: f32,
    pub side: Vec<Line>,
    pub tags: Tags,
    pub side_scroll: f32,
    pub usual: Vec<(&'static str, Sign, PathBuf)>,
    pub crumbs: Vec<Crumb>,
    pub find: Field,
    pub finding: bool, // keys go to the search
    pub edit: Option<Edit>,
    pub band: Option<Band>,
    pub drop: Option<Zone>, // what is dragged would go there
    pub can: (bool, bool),  // back and forward
    pub hover: Option<Zone>,
    pub pressed: Option<Zone>,
    pub note: Option<String>,
}

/// Equal boxes in lines and columns, measured from the top of the folder.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Grid {
    left: f32,
    top: f32,
    pub cols: usize,
    w: f32,
    h: f32,
    n: usize,
    flat: bool,
}

impl Grid {
    pub fn cell(&self, i: usize) -> D2D_RECT_F {
        let (x, y) = (self.left + self.w * (i % self.cols) as f32, self.top + self.h * (i / self.cols) as f32);
        rect(x, y, x + self.w, y + self.h)
    }
    pub fn at(&self, x: f32, y: f32) -> Option<usize> {
        let (c, r) = (((x - self.left) / self.w).floor(), ((y - self.top) / self.h).floor());
        (c >= 0.0 && r >= 0.0 && (c as usize) < self.cols).then(|| r as usize * self.cols + c as usize).filter(|i| *i < self.n)
    }
    fn rows(&self) -> usize {
        self.n.div_ceil(self.cols)
    }
    pub fn long(&self) -> f32 {
        if self.flat { 2.0 * self.left + self.w * self.n as f32 } else { 2.0 * self.top + self.h * self.rows() as f32 }
    }
    fn span(&self, i: usize) -> (f32, f32) {
        let c = self.cell(i);
        if self.flat { (c.left, c.right) } else { (c.top, c.bottom) }
    }
    pub fn rows_of(n: usize, wide: f32) -> Self {
        Grid { left: 6.0, top: 4.0, cols: 1, w: wide - 12.0, h: ROW, n, flat: false }
    }
    /// All in the lines between these two heights.
    pub fn between(&self, from: f32, to: f32) -> Range<usize> {
        if self.flat {
            let at = |x: f32| ((x - self.left) / self.w).max(0.0) as usize;
            return at(from).min(self.n)..(at(to) + 1).min(self.n);
        }
        let line = |y: f32| ((y - self.top) / self.h).max(0.0) as usize;
        (line(from) * self.cols).min(self.n)..((line(to) + 1) * self.cols).min(self.n)
    }
}

pub fn hit(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}
fn meet(a: &D2D_RECT_F, b: &D2D_RECT_F) -> bool {
    a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom
}
pub fn moved(r: D2D_RECT_F, x: f32, y: f32) -> D2D_RECT_F {
    rect(r.left + x, r.top + y, r.right + x, r.bottom + y)
}

impl View {
    pub fn dir(&self) -> Option<&Path> {
        self.place.as_ref().and_then(Place::dir)
    }

    /// The part of the window where the files are.
    pub fn area(&self) -> D2D_RECT_F {
        let r = self.room();
        match self.mode {
            Mode::Icons => r,
            Mode::List => rect(r.left, r.top + HEAD, r.right, r.bottom),
            Mode::Columns => self.pane_area(self.before.len()),
            Mode::Gallery => rect(r.left, r.bottom - panes::STRIP, r.right, r.bottom),
        }
    }

    pub fn page(&self) -> f32 {
        let a = self.area();
        if self.mode == Mode::Gallery { a.right - a.left } else { a.bottom - a.top }
    }

    pub fn out(&self, r: D2D_RECT_F) -> D2D_RECT_F {
        let a = self.area();
        if self.mode == Mode::Gallery { moved(r, a.left - self.scroll, a.top) } else { moved(r, a.left, a.top - self.scroll) }
    }

    pub fn picture_size(&self, s: f32) -> i32 {
        let size = match self.mode {
            Mode::List | Mode::Columns => panes::SMALL,
            Mode::Icons => self.prefs.icon,
            Mode::Gallery => panes::THUMB,
        };
        (size * s).ceil() as i32
    }

    pub fn grid(&self) -> Grid {
        let a = self.area();
        let w = a.right - a.left;
        let n = self.items.len();
        match self.mode {
            Mode::List => Grid { left: 8.0, top: 4.0, cols: 1, w: w - 24.0, h: ROW, n, flat: false },
            Mode::Columns => Grid::rows_of(n, w),
            Mode::Gallery => Grid { left: PAD, top: 8.0, cols: n.max(1), w: panes::THUMB + 20.0, h: panes::THUMB + 16.0, n, flat: true },
            Mode::Icons => {
                let room = w - 2.0 * PAD;
                let (wide, high) = (self.prefs.icon + 48.0, self.prefs.icon + 54.0);
                let cols = ((room / wide) as usize).max(1);
                Grid { left: PAD, top: 8.0, cols, w: room / cols as f32, h: high, n, flat: false }
            }
        }
    }

    /// A place in the window, measured from the top of the folder.
    pub fn inner(&self, x: f32, y: f32) -> (f32, f32) {
        let a = self.area();
        if self.mode == Mode::Gallery { (x - a.left + self.scroll, y - a.top) } else { (x - a.left, y - a.top + self.scroll) }
    }

    pub fn end(&self) -> f32 {
        (self.grid().long() - self.page()).max(0.0)
    }

    pub fn side_end(&self) -> f32 {
        (self.side_lines().last().map_or(0.0, |l| l.1.bottom) + self.side_scroll + 10.0 - self.size.1).max(0.0)
    }

    /// Where the sidebar's lines are. Some can lie outside of the window.
    fn side_lines(&self) -> Vec<(usize, D2D_RECT_F)> {
        let mut y = BAR - self.side_scroll;
        let one = |(i, l): (usize, &Line)| {
            y += if l.sign.is_none() && i > 0 { 10.0 } else { 0.0 };
            let h = if l.sign.is_none() { 24.0 } else { 28.0 };
            y += h;
            (i, rect(10.0, y - h, SIDE - 10.0, y))
        };
        self.side.iter().enumerate().map(one).collect()
    }

    /// The columns of the list, with their left and right end.
    pub fn columns(&self) -> Vec<(By, f32, f32)> {
        let a = self.area();
        let (l, r) = (a.left + 14.0, a.right - 20.0);
        let fits = |from: f32, wide: f32| if r - l > from { wide } else { 0.0 };
        let (kind, date, size) = (fits(600.0, 150.0), fits(360.0, 150.0), fits(200.0, 82.0));
        let mut v = vec![(By::Name, l, r - kind - date - size), (By::Date, r - kind - date - size, r - kind - size), (By::Size, r - kind - size, r - kind)];
        v.retain(|c| c.2 > c.1);
        if kind > 0.0 {
            v.push((By::Kind, r - kind, r));
        }
        v
    }

    fn search_box(&self) -> D2D_RECT_F {
        let r = self.size.0 - PAD;
        let wide = self.finding || !self.find.is_empty() || self.size.0 - SIDE > 640.0;
        rect(r - if wide { 176.0 } else { 34.0 }, 11.0, r, 41.0)
    }

    /// What can be pressed, without the files and the sidebar.
    pub fn buttons(&self) -> Vec<(Zone, D2D_RECT_F)> {
        let mut v = vec![(Zone::Close, rect(13.0, 13.0, 32.0, 31.0)), (Zone::Mini, rect(32.0, 13.0, 52.0, 31.0)), (Zone::Zoom, rect(52.0, 13.0, 71.0, 31.0))];
        v.push((Zone::Back, rect(SIDE + PAD, 11.0, SIDE + PAD + 32.0, 41.0)));
        v.push((Zone::Forward, rect(SIDE + PAD + 32.0, 11.0, SIDE + PAD + 64.0, 41.0)));
        let find = self.search_box();
        if !self.find.is_empty() {
            v.push((Zone::Clear, rect(find.right - 28.0, 11.0, find.right, 41.0)));
        }
        v.push((Zone::Find, find));
        let r = find.left - 8.0;
        v.push((Zone::Sort, rect(r - 34.0, 11.0, r, 41.0)));
        let l = r - 34.0 - 8.0 - 34.0 * Mode::ALL.len() as f32;
        v.extend(Mode::ALL.iter().enumerate().map(|(i, m)| (Zone::Mode(m.0), rect(l + 34.0 * i as f32, 11.0, l + 34.0 * (i + 1) as f32, 41.0))));
        if self.mode == Mode::List {
            let top = self.room().top;
            v.extend(self.columns().into_iter().map(|(b, l, r)| (Zone::Head(b), rect(l, top, r, top + HEAD))));
        }
        v.extend(self.tab_boxes());
        v.extend(self.crumb_boxes().into_iter().map(|(i, r)| (Zone::Crumb(i), r)));
        let reachable = |r: &D2D_RECT_F| r.left - 4.0 >= SIDE && r.right < self.room().right;
        v.extend(self.thumb().filter(reachable).map(|r| (Zone::Thumb, rect(r.left - 4.0, r.top, r.right + 1.0, r.bottom))));
        v
    }

    /// The way to the folder. When there is no room, its beginning is left out.
    fn crumb_boxes(&self) -> Vec<(usize, D2D_RECT_F)> {
        if !self.prefs.path_bar {
            return vec![];
        }
        let (l, r) = (SIDE + PAD - 4.0, self.size.0 - 250.0);
        let wide = |c: &Crumb| c.w + 26.0;
        let step = 12.0;
        let mut from = self.crumbs.len();
        let mut room = r - l + step;
        while from > 0 && room - wide(&self.crumbs[from - 1]) - step >= 0.0 {
            from -= 1;
            room -= wide(&self.crumbs[from]) + step;
        }
        let from = from.min(self.crumbs.len().saturating_sub(1)); // the last one is always there, cut if it must be
        let mut x = l;
        let one = |(i, c): (usize, &Crumb)| {
            let b = rect(x, self.size.1 - FOOT + 3.0, (x + wide(c)).min(r), self.size.1 - 3.0);
            x = b.right + step;
            (i, b)
        };
        self.crumbs.iter().enumerate().skip(from).map(one).collect()
    }

    /// The scroll bar, when there is more than fits.
    pub fn thumb(&self) -> Option<D2D_RECT_F> {
        let (a, end) = (self.area(), self.end());
        let flat = self.mode == Mode::Gallery;
        let (t, h) = (if flat { a.left } else { a.top } + 4.0, self.page() - 8.0);
        let len = (h * h / (h + end)).max(30.0).min(h);
        let y = t + (h - len) * (self.scroll / end).clamp(0.0, 1.0);
        (end > 0.5).then(|| if flat { rect(y, a.bottom - 9.0, y + len, a.bottom - 2.0) } else { rect(a.right - EDGE - 8.0, y, a.right - EDGE - 1.0, y + len) })
    }

    /// How far the folder scrolls when the bar is moved by `d`.
    pub fn drag_bar(&self, d: f32) -> f32 {
        let free = self.page() - 8.0 - self.thumb().map_or(0.0, |t| (t.right - t.left).max(t.bottom - t.top));
        if free > 0.0 { d * self.end() / free } else { 0.0 }
    }

    /// The parts of an item that belong to it, in the measures of the folder: its picture and its name.
    pub fn parts(&self, i: usize) -> [D2D_RECT_F; 2] {
        let c = self.grid().cell(i);
        match self.mode {
            Mode::List => {
                let n = self.columns()[0];
                let l = n.1 - self.area().left;
                [rect(l, c.top, l + 24.0, c.bottom), rect(l + 24.0, c.top, n.2 - self.area().left, c.bottom)]
            }
            Mode::Columns => [rect(c.left, c.top, c.left + 26.0, c.bottom), rect(c.left + 26.0, c.top, c.right, c.bottom)],
            Mode::Gallery => [c, rect(c.left, c.bottom, c.left, c.bottom)],
            Mode::Icons => {
                let (x, y) = ((c.left + c.right) / 2.0, c.top + 3.0);
                let half = self.prefs.icon / 2.0 + 6.0;
                [rect(x - half, y, x + half, y + 2.0 * half), rect(c.left + 3.0, y + 2.0 * half + 2.0, c.right - 3.0, y + 2.0 * half + 4.0 + 2.0 * LABEL)]
            }
        }
    }

    /// Whether this place is on the picture or the name, and not only in the line of an item.
    pub fn on_item(&self, i: usize, x: f32, y: f32) -> bool {
        let (x, y) = self.inner(x, y);
        self.parts(i).iter().any(|r| hit(r, x, y))
    }

    pub fn zone_at(&self, x: f32, y: f32) -> Option<Zone> {
        if let Some(z) = self.buttons().iter().find(|(_, r)| hit(r, x, y)) {
            return Some(z.0);
        }
        if x < SIDE {
            return self.side_lines().iter().find(|(i, r)| y >= BAR && hit(r, x, y) && self.side[*i].sign.is_some()).map(|l| Zone::Side(l.0));
        }
        if !hit(&self.room(), x, y) {
            return None;
        }
        if !hit(&self.area(), x, y) {
            return self.beside_area(x, y);
        }
        let (ix, iy) = self.inner(x, y);
        let i = self.grid().at(ix, iy).filter(|i| self.mode != Mode::Icons || self.on_item(*i, x, y));
        Some(i.map_or(Zone::Blank, Zone::Item))
    }

    /// Whether this is between two favourites, where another one can be put.
    pub fn in_favourites(&self, x: f32, y: f32) -> bool {
        let lines = self.side_lines();
        let end = lines.iter().find(|(i, _)| *i > 0 && self.side[*i].sign.is_none()).or(lines.last()).map_or(0.0, |l| l.1.bottom);
        x < SIDE && y >= BAR && y < end && !lines.iter().any(|(i, r)| self.side[*i].sign.is_some() && y >= r.top + 6.0 && y < r.bottom - 6.0)
    }

    /// Where files would go that are let go here, and what is marked for it.
    pub fn goal(&self, x: f32, y: f32) -> Option<(Goal, Zone)> {
        if self.in_favourites(x, y) {
            return Some((Goal::Sidebar, Zone::Side(0)));
        }
        let z = self.zone_at(x, y)?;
        let to = |p: &Place| p.dir().map(|d| Goal::Dir(d.into()));
        let here = || self.place.as_ref().filter(|_| self.trouble.is_none()).and_then(to).map(|g| (g, Zone::Blank));
        match z {
            Zone::Side(i) => Some((self.side[i].to.as_ref().map_or(Some(Goal::Bin), to)?, z)),
            Zone::Crumb(i) => Some((self.crumbs.get(i).filter(|c| c.dir).and_then(|c| to(&c.to))?, z)),
            Zone::Item(i) if self.items[i].dir && self.on_item(i, x, y) => Some((Goal::Dir(self.base()?.join(&self.items[i].rel)), z)),
            Zone::Item(_) | Zone::Blank => here(),
            Zone::Tab(i) => Some((to(self.tab_place(i)?)?, z)),
            Zone::Pane(k, i) => {
                let p = self.pane(k)?;
                let folder = i.and_then(|i| p.items.get(i)).filter(|i| i.dir);
                Some((Goal::Dir(folder.map_or(p.place.clone(), |i| p.place.join(&i.rel))), if folder.is_some() { z } else { Zone::Pane(k, None) }))
            }
            _ => None,
        }
    }

    pub fn place_of(&self, z: Zone) -> Option<D2D_RECT_F> {
        match z {
            Zone::Item(i) => (i < self.items.len()).then(|| self.out(self.grid().cell(i))),
            Zone::Pane(k, None) => self.pane(k).map(|_| self.pane_area(k)),
            Zone::Pane(k, Some(i)) => self.pane(k).filter(|p| i < p.items.len()).map(|p| p.row(self.pane_area(k), i)),
            Zone::Side(i) => self.side_lines().into_iter().find(|l| l.0 == i).map(|l| l.1),
            Zone::Blank => Some(self.area()),
            _ => self.buttons().into_iter().find(|b| b.0 == z).map(|b| b.1),
        }
    }

    /// The items one can see now.
    pub fn seen(&self) -> Range<usize> {
        self.grid().between(self.scroll, self.scroll + self.page())
    }

    /// These and one more page in both directions: what is worth having pictures of.
    pub fn near(&self) -> Range<usize> {
        let (g, page) = (self.grid(), self.page());
        g.between(self.scroll - page, self.scroll + 2.0 * page)
    }

    /// What lies in the box that is drawn with the mouse.
    pub fn banded(&self) -> Vec<usize> {
        let Some(b) = &self.band else { return vec![] };
        let r = band_box(b);
        self.grid().between(r.top, r.bottom).filter(|i| self.parts(*i).iter().any(|p| meet(p, &r)) || self.mode == Mode::List && meet(&self.grid().cell(*i), &r)).collect()
    }

    /// How far to scroll so that this one can be seen.
    pub fn reach(&self, i: usize) -> f32 {
        let ((from, to), page) = (self.grid().span(i), self.page());
        self.scroll.max(to + 4.0 - page).min(from - 4.0).clamp(0.0, self.end())
    }

    /// The scrolling with which the line of this one is the first.
    pub fn reach_top(&self, i: usize) -> f32 {
        self.grid().span(i).0
    }

    /// The one that an arrow key leads to.
    pub fn step(&self, dx: i32, dy: i32) -> Option<usize> {
        let (n, cols) = (self.items.len() as i32, self.grid().cols as i32);
        if n == 0 {
            return None;
        }
        let Some(at) = self.chosen.at(&self.items).map(|i| i as i32) else { return Some(if dx + dy > 0 { 0 } else { n as usize - 1 }) };
        if self.mode == Mode::Gallery {
            return Some((at + dx).clamp(0, n - 1) as usize);
        }
        let to = at + dx + dy * cols;
        // Down from the line before the last leads to the last one, also when there is nothing right below.
        let last = if dy > 0 && at / cols < (n - 1) / cols { n - 1 } else { at };
        Some(if to < 0 { if dy < 0 && dy != -1 { 0 } else { at } } else if to >= n { last } else { to } as usize)
    }

    pub fn base(&self) -> Option<&Path> {
        self.place.as_ref().and_then(Place::base)
    }

    pub fn tags_of(&self, dir: Option<&Path>, it: &Item) -> &[Tag] {
        dir.filter(|_| !self.tags.is_empty()).map_or(&[], |d| self.tags.of(&d.join(&it.rel)))
    }

    pub fn title(&self) -> String {
        let name = self.place.as_ref().map_or(String::new(), Place::name);
        if self.find.is_empty() { name } else { format!("Searching “{name}”") }
    }

    /// The numbers at the bottom.
    pub fn status(&self) -> String {
        let n = self.items.len();
        let picked = self.chosen.len();
        if !self.done && n == 0 {
            return if self.find.is_empty() { "Loading...".into() } else { "Searching...".into() };
        }
        let mut s = count_text(n);
        if picked > 0 {
            s = format!("{} of {s} selected", count_text(picked).split(' ').next().unwrap_or(""));
            let mut files = self.chosen.of(&self.items).peekable();
            if files.peek().is_some() && self.chosen.of(&self.items).all(|i| !i.dir && i.title.is_none()) {
                s += &format!(", {}", size_text(files.map(|i| i.size).sum()));
            }
            return s;
        }
        if !self.done {
            s += "...";
        } else if let Some(f) = self.free {
            s += &format!(", {} available", room_text(f));
        }
        s
    }

    /// The way that the bottom shows: to the folder, or to the thing that was found.
    pub fn way(&self) -> Vec<(String, Place, bool)> {
        let Some(place) = &self.place else { return vec![] };
        let Some(dir) = place.dir() else { return vec![(place.name(), place.clone(), true)] };
        let one = || (!self.find.is_empty() && self.chosen.len() == 1).then(|| self.chosen.of(&self.items).next()).flatten();
        let (path, is_dir) = one().map_or((dir.to_path_buf(), true), |i| (dir.join(&i.rel), i.dir));
        // From the user's own folder on, the way there says nothing new.
        let home = self.usual.first().filter(|h| inside(&path, &h.2) || same(&path, &h.2)).map(|h| &h.2);
        let mut v: Vec<_> = path.ancestors().map(|p| Place::Dir(p.into())).take_while(|p| home.is_none_or(|h| p.dir().is_some_and(|p| same(p, h) || inside(p, h)))).map(|p| (p.name(), p, true)).collect();
        if let (Some(_), Some(l)) = (home, v.last_mut()) {
            l.0 = "Home".into();
        }
        v[0].2 = is_dir;
        v.reverse();
        v
    }

    /// Puts the scrolling back where there is something.
    pub fn hold(&mut self) {
        self.scroll = self.scroll.clamp(0.0, self.end());
        self.side_scroll = self.side_scroll.clamp(0.0, self.side_end());
    }
}

pub fn band_box(b: &Band) -> D2D_RECT_F {
    rect(b.from.0.min(b.to.0), b.from.1.min(b.to.1), b.from.0.max(b.to.0), b.from.1.max(b.to.1))
}

/// How wide the way at the bottom is, which only the font knows.
pub fn measure(g: &Gfx, way: Vec<(String, Place, bool)>) -> Vec<Crumb> {
    let Ok(f) = g.font(11.0, 400) else { return vec![] };
    way.into_iter().map(|(name, to, dir)| Crumb { w: text_width(g, &f, &name).unwrap_or(0.0).ceil() + 1.0, name, to, dir }).collect()
}


/// All that is needed to draw one picture of the window.
pub struct Look<'a> {
    pub g: &'a Gfx,
    pub rt: &'a ID2D1RenderTarget,
    pub s: f32,
    pub light: bool,
    pub active: bool,
    pub solid: bool,
    pub now: u64,
}

impl Look<'_> {
    pub fn big(&self, r: D2D_RECT_F) -> D2D_RECT_F {
        let s = self.s;
        rect(r.left * s, r.top * s, r.right * s, r.bottom * s)
    }
    pub fn round(&self, r: D2D_RECT_F, k: f32) -> D2D1_ROUNDED_RECT {
        D2D1_ROUNDED_RECT { rect: self.big(r), radiusX: k * self.s, radiusY: k * self.s }
    }
    pub fn tone(&self, a: f32) -> Result<ID2D1SolidColorBrush> {
        brush(self.rt, App::ink_on(self.light, a))
    }
    pub fn accent(&self, a: f32) -> Result<ID2D1SolidColorBrush> {
        brush(self.rt, crate::hue::faded(crate::hue::now(self.light).accent, a))
    }
    pub fn selected(&self) -> Result<(ID2D1SolidColorBrush, ID2D1SolidColorBrush)> {
        let hue = crate::hue::now(self.light);
        Ok((brush(self.rt, hue.select)?, brush(self.rt, hue.select_ink)?))
    }
    fn page(&self) -> D2D1_COLOR_F {
        if self.light { rgba(1.0, 1.0, 1.0, 1.0) } else { rgba(0.118, 0.118, 0.128, 1.0) }
    }
    pub fn clip(&self, r: D2D_RECT_F, f: impl FnOnce() -> Result<()>) -> Result<()> {
        unsafe { self.rt.PushAxisAlignedClip(&self.big(r), D2D1_ANTIALIAS_MODE_ALIASED) };
        let r = f();
        unsafe { self.rt.PopAxisAlignedClip() };
        r
    }

    /// A line of text that can be edited. `r` is what the text may take.
    pub fn field(&self, f: &IDWriteTextFormat, t: &Field, r: D2D_RECT_F, focus: bool) -> Result<()> {
        let r = self.big(r);
        let (rt, s, light) = (self.rt, self.s, self.light);
        let wide = |i: usize| text_width(self.g, f, &t.until(i));
        let left = r.left - shift(wide(t.caret())?, wide(t.len())?, r.right - r.left);
        let (a, b) = t.marked();
        let (y, e) = ((r.top + r.bottom) / 2.0, 8.0 * s);
        unsafe {
            rt.PushAxisAlignedClip(&rect(r.left - 1.0, r.top, r.right + 2.0 * s, r.bottom), D2D1_ANTIALIAS_MODE_ALIASED);
            if focus && a != b {
                rt.FillRectangle(&rect(left + wide(a)?, y - e, left + wide(b)?, y + e), &brush(rt, crate::hue::now(light).marked(light))?);
            }
            text(rt, f, &t.text(), rect(left, r.top, r.left + 4000.0, r.bottom), &self.tone(1.0)?, Align::Left);
            if focus && a == b {
                let x = (left + wide(t.caret())?).round();
                rt.FillRectangle(&rect(x, y - e, x + (1.2 * s).max(1.0), y + e), &self.accent(1.0)?);
            }
            rt.PopAxisAlignedClip();
        }
        Ok(())
    }

    /// A name under a picture, in one or two lines. Gives back how wide it is.
    pub fn label(&self, f: &IDWriteTextFormat, s: &str, r: D2D_RECT_F) -> Result<(IDWriteTextLayout, D2D_RECT_F)> {
        let t: Vec<u16> = s.encode_utf16().collect();
        let b = self.big(r);
        unsafe {
            f.SetParagraphAlignment(DWRITE_PARAGRAPH_ALIGNMENT_NEAR)?;
            f.SetTextAlignment(DWRITE_TEXT_ALIGNMENT_CENTER)?;
            f.SetWordWrapping(DWRITE_WORD_WRAPPING_WRAP)?;
            f.SetLineSpacing(DWRITE_LINE_SPACING_METHOD_UNIFORM, LABEL * self.s, LABEL * self.s * 0.8)?;
            let l = self.g.dw.CreateTextLayout(&t, f, b.right - b.left, 2.0 * LABEL * self.s)?;
            let mut m = DWRITE_TEXT_METRICS::default();
            l.GetMetrics(&mut m)?;
            let lines = m.lineCount.clamp(1, 2) as f32;
            Ok((l, rect(b.left + m.left, b.top, b.left + m.left + m.width, b.top + lines * LABEL * self.s)))
        }
    }

    fn button(&self, v: &View, z: Zone, r: D2D_RECT_F, s: Sign, size: f32, on: bool, lit: bool) -> Result<()> {
        let hot = v.hover == Some(z) || v.pressed == Some(z);
        if lit {
            let c = if self.light { rgba(1.0, 1.0, 1.0, 0.95) } else { rgba(1.0, 1.0, 1.0, 0.20) };
            unsafe { self.rt.FillRoundedRectangle(&self.round(inner(r, 2.0), 13.0), &brush(self.rt, c)?) };
        } else if hot && on {
            unsafe { self.rt.FillRoundedRectangle(&self.round(inner(r, 2.0), 13.0), &self.tone(0.07)?) };
        }
        sign(self.rt, s, self.big(r), size * self.s, &self.tone(if on { 0.85 } else { 0.25 })?)
    }
}

/// How far a long line is moved to the left, so that the caret can be seen.
fn shift(caret: f32, all: f32, room: f32) -> f32 {
    if all <= room { 0.0 } else { (caret - room * 0.7).clamp(0.0, all - room) }
}

fn inner(r: D2D_RECT_F, d: f32) -> D2D_RECT_F {
    rect(r.left + d, r.top + d, r.right - d, r.bottom - d)
}

/// Where the text of the search is.
pub fn search_text(v: &View) -> D2D_RECT_F {
    let b = v.search_box();
    rect(b.left + 30.0, b.top, b.right - 28.0, b.bottom)
}

/// Where the name that is being changed is written.
pub fn edit_text(g: &Gfx, v: &View) -> Option<D2D_RECT_F> {
    let e = v.edit.as_ref()?;
    if e.tag.is_some() {
        let i = v.side.iter().position(|l| l.tag() == e.tag)?;
        let r = v.place_of(Zone::Side(i))?;
        return Some(rect(r.left + 34.0, r.top + 4.0, r.right - 8.0, r.bottom - 4.0));
    }
    let i = v.items.iter().position(|i| i.rel == e.rel)?;
    let n = if v.mode == Mode::Gallery { v.caption() } else { v.out(v.parts(i)[1]) };
    let w = text_width(g, &g.font(12.0, 400).ok()?, &e.field.text()).ok()? + 4.0;
    Some(match v.mode {
        Mode::List | Mode::Columns => rect(n.left + 4.0, n.top + 3.0, (n.left + 4.0 + w.max(60.0)).min(n.right - 6.0), n.bottom - 3.0),
        Mode::Icons | Mode::Gallery => {
            let (x, half) = ((n.left + n.right) / 2.0, (w / 2.0).clamp(24.0, (n.right - n.left) / 2.0 - 2.0));
            rect(x - half, n.top - 1.0, x + half, n.top + LABEL + 2.0)
        }
    })
}

/// The place in the text that is nearest to `x`.
pub fn spot(g: &Gfx, size: f32, t: &Field, r: D2D_RECT_F, x: f32) -> usize {
    let Ok(f) = g.font(size, 400) else { return 0 };
    let wide = |i: usize| text_width(g, &f, &t.until(i)).unwrap_or(0.0);
    let x = x - r.left + shift(wide(t.caret()), wide(t.len()), r.right - r.left);
    (0..=t.len()).min_by(|a, b| (wide(*a) - x).abs().total_cmp(&(wide(*b) - x).abs())).unwrap_or(0)
}

pub fn paint(l: &Look, v: &View, pics: &Pics) -> Result<()> {
    let (rt, s, g) = (l.rt, l.s, l.g);
    let (w, h) = v.size;
    let hot = |z: Zone| v.hover == Some(z) || v.pressed == Some(z);
    unsafe {
        let (ink, soft, line, warm) = (l.tone(1.0)?, l.tone(0.55)?, l.tone(0.09)?, l.tone(0.07)?);
        let thick = if l.solid { 1.0 } else { 0.45 };
        let part = |r: D2D_RECT_F, c: D2D1_COLOR_F| l.clip(r, || Ok(rt.FillRoundedRectangle(&l.round(rect(0.0, 0.0, w, h), CORNER), &brush(rt, c)?)));
        part(rect(0.0, 0.0, SIDE, h), if l.light { rgba(0.93, 0.93, 0.95, thick) } else { rgba(0.16, 0.16, 0.18, thick) })?;
        part(rect(SIDE, 0.0, w, h), l.page())?;
        rt.FillRectangle(&l.big(rect(SIDE - 0.4, 0.0, SIDE + 0.4, h)), &line);
        l.clip(v.room(), || files_of(l, v, pics))?;
        if v.mode == Mode::List {
            heads(l, v)?;
        }
        panes::tab_bar(l, v)?;
        if v.has_panel() {
            l.clip(v.panel(), || panes::details(l, v, pics, v.panel()))?;
        }
        panel_edge(rt, w * s, h * s, CORNER * s, l.light)?;
        own::lights(rt, s, l.light, l.active, matches!(v.hover, Some(Zone::Close | Zone::Mini | Zone::Zoom)), true)?;
        side(l, v)?;
        // the bar
        let buttons = v.buttons();
        let at = |z: Zone| buttons.iter().find(|b| b.0 == z).map_or(rect(0.0, 0.0, 0.0, 0.0), |b| b.1);
        let (back, fore) = (at(Zone::Back), at(Zone::Forward));
        rt.FillRoundedRectangle(&l.round(rect(back.left, back.top, fore.right, back.bottom), 15.0), &warm);
        l.button(v, Zone::Back, back, Sign::Chevron(false), 13.0, v.can.0, false)?;
        l.button(v, Zone::Forward, fore, Sign::Chevron(true), 13.0, v.can.1, false)?;
        let (first, last) = (at(Zone::Mode(Mode::ALL[0].0)), at(Zone::Mode(Mode::ALL[Mode::ALL.len() - 1].0)));
        rt.FillRoundedRectangle(&l.round(rect(first.left, first.top, last.right, last.bottom), 15.0), &warm);
        for (m, _, sg) in Mode::ALL {
            l.button(v, Zone::Mode(m), at(Zone::Mode(m)), sg, 14.0, true, v.mode == m)?;
        }
        rt.FillRoundedRectangle(&l.round(at(Zone::Sort), 15.0), &warm);
        l.button(v, Zone::Sort, at(Zone::Sort), Sign::Sort, 14.0, true, false)?;
        text(rt, &g.font_cut(15.0 * s, 700)?, &v.title(), l.big(rect(fore.right + 12.0, 10.0, first.left - 10.0, 42.0)), &ink, Align::Left);
        let find = at(Zone::Find);
        rt.FillRoundedRectangle(&l.round(find, 15.0), &warm);
        if v.finding {
            rt.DrawRoundedRectangle(&l.round(find, 15.0), &l.accent(0.75)?, 1.6 * s, None);
        }
        let slim = find.right - find.left < 40.0;
        sign(rt, Sign::Search, l.big(if slim { find } else { rect(find.left + 8.0, find.top, find.left + 26.0, find.bottom) }), 12.5 * s, if slim { &ink } else { &soft })?;
        if !slim {
            let f = g.font(12.5 * s, 400)?;
            if v.find.is_empty() && !v.finding {
                text(rt, &f, "Search", l.big(search_text(v)), &soft, Align::Left);
            } else {
                l.field(&f, &v.find, search_text(v), v.finding)?;
            }
        }
        if !v.find.is_empty() {
            let c = at(Zone::Clear);
            let (x, y) = ((c.left + c.right) / 2.0 - 1.0, (c.top + c.bottom) / 2.0);
            rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: x * s, Y: y * s }, radiusX: 7.0 * s, radiusY: 7.0 * s }, &l.tone(if hot(Zone::Clear) { 0.6 } else { 0.4 })?);
            sign(rt, Sign::Cross, l.big(rect(x - 7.0, y - 7.0, x + 7.0, y + 7.0)), 7.5 * s, &brush(rt, l.page())?)?;
        }
        foot(l, v, pics)?;
        if let Some(t) = &v.note {
            let f = g.font_cut(12.5 * s, 500)?;
            let (a, n) = (v.room(), text_width(g, &f, t)? / s + 30.0);
            let (x, half) = ((a.left + a.right) / 2.0, (n / 2.0).min((a.right - a.left) / 2.0 - 16.0));
            let r = rect(x - half, a.bottom - 46.0, x + half, a.bottom - 14.0);
            for (d, k) in [(4.0, 0.04), (2.5, 0.06), (1.0, 0.09)] {
                rt.FillRoundedRectangle(&l.round(rect(r.left - d, r.top - d + 2.0, r.right + d, r.bottom + d + 2.0), 16.0 + d), &brush(rt, rgba(0.0, 0.0, 0.0, k))?);
            }
            rt.FillRoundedRectangle(&l.round(r, 16.0), &brush(rt, if l.light { rgba(0.17, 0.17, 0.19, 0.97) } else { rgba(0.27, 0.27, 0.30, 0.98) })?);
            text(rt, &f, t, l.big(rect(r.left + 14.0, r.top, r.right - 14.0, r.bottom)), &brush(rt, rgba(1.0, 1.0, 1.0, 0.95))?, Align::Center);
        }
    }
    Ok(())
}

fn side(l: &Look, v: &View) -> Result<()> {
    let (rt, s) = (l.rt, l.s);
    let (ink, soft, accent, on_accent) = (l.tone(1.0)?, l.tone(0.5)?, l.accent(1.0)?, brush(l.rt, crate::hue::now(l.light).accent_ink)?);
    let (name, title, free) = (l.g.font_cut(13.0 * s, 400)?, l.g.font(11.0 * s, 600)?, l.g.font(10.5 * s, 400)?);
    let here = v.side.iter().position(|e| e.sign.is_some() && e.to.is_some() && match (&e.to, &v.place) {
        (Some(Place::Dir(a)), Some(Place::Dir(b))) => same(a, b),
        (a, b) => a == b,
    });
    l.clip(rect(0.0, BAR, SIDE, v.size.1 - 4.0), || {
        for (i, r) in v.side_lines() {
            let e = &v.side[i];
            if r.bottom < BAR || r.top > v.size.1 {
                continue;
            }
            let Some(sg) = e.sign else {
                text(rt, &title, &e.name, l.big(rect(r.left + 8.0, r.top, r.right, r.bottom)), if v.drop == Some(Zone::Side(i)) { &accent } else { &soft }, Align::Left);
                continue;
            };
            let (z, b) = (Zone::Side(i), l.round(r, 8.0));
            unsafe {
                if v.drop == Some(z) {
                    rt.FillRoundedRectangle(&b, &accent);
                } else if here == Some(i) {
                    rt.FillRoundedRectangle(&b, &l.tone(if l.light { 0.10 } else { 0.14 })?);
                } else if v.hover == Some(z) || v.pressed == Some(z) {
                    rt.FillRoundedRectangle(&b, &l.tone(0.05)?);
                }
            }
            let (a, b) = if v.drop == Some(z) { (&on_accent, &on_accent) } else { (if l.active { &accent } else { &soft }, &ink) };
            match e.tag() {
                Some(t) => dot(l, r.left + 16.0, (r.top + r.bottom) / 2.0, 5.5, t)?,
                None => sign(rt, sg, l.big(rect(r.left + 6.0, r.top, r.left + 26.0, r.bottom)), 14.5 * s, a)?,
            }
            let room = e.free.map(room_text).unwrap_or_default();
            let used = if room.is_empty() { 0.0 } else { text_width(l.g, &free, &room)? / s + 6.0 };
            text(rt, &name, &e.name, l.big(rect(r.left + 33.0, r.top, r.right - 8.0 - used, r.bottom)), b, Align::Left);
            text(rt, &free, &room, l.big(rect(r.left + 33.0, r.top + 1.0, r.right - 8.0, r.bottom + 1.0)), if v.drop == Some(z) { &on_accent } else { &soft }, Align::Right);
        }
        if v.edit.as_ref().is_some_and(|e| e.tag.is_some()) { edit_box(l, v) } else { Ok(()) }
    })
}

pub fn dot(l: &Look, x: f32, y: f32, radius: f32, t: Tag) -> Result<()> {
    let (s, c) = (l.s, t.colour());
    let round = D2D1_ELLIPSE { point: Vector2 { X: x * s, Y: y * s }, radiusX: radius * s, radiusY: radius * s };
    unsafe {
        l.rt.FillEllipse(&round, &brush(l.rt, c)?);
        l.rt.DrawEllipse(&round, &brush(l.rt, rgba(0.0, 0.0, 0.0, 0.16))?, 0.8 * s, None);
    }
    Ok(())
}

pub fn dots_width(n: usize) -> f32 {
    if n == 0 { 0.0 } else { 15.0 + 5.0 * (n - 1) as f32 }
}

pub fn dots(l: &Look, tags: &[Tag], right: f32, y: f32) -> Result<()> {
    for (i, t) in tags.iter().enumerate() {
        dot(l, right - dots_width(tags.len()) + 7.5 + 5.0 * i as f32, y, 4.5, *t)?;
    }
    Ok(())
}

fn heads(l: &Look, v: &View) -> Result<()> {
    let (rt, s) = (l.rt, l.s);
    let (ink, soft, top) = (l.tone(1.0)?, l.tone(0.55)?, v.room().top);
    for (i, (b, x, r)) in v.columns().into_iter().enumerate() {
        let on = v.sort.by == b;
        let t = By::ALL.iter().find(|a| a.0 == b).map_or("", |a| a.1);
        let f = l.g.font_cut(11.0 * s, if on { 600 } else { 500 })?;
        let z = Zone::Head(b);
        unsafe {
            if v.hover == Some(z) || v.pressed == Some(z) {
                rt.FillRoundedRectangle(&l.round(rect(x - 4.0, top + 3.0, r - 4.0, top + HEAD - 3.0), 5.0), &l.tone(0.05)?);
            }
            if i > 0 {
                rt.FillRectangle(&l.big(rect(x - 0.4, top + 6.0, x + 0.4, top + HEAD - 6.0)), &l.tone(0.10)?);
            }
            let end = b == By::Size;
            let (from, to) = (x + if i > 0 { 8.0 } else { 4.0 }, r - if end { 10.0 } else { 18.0 });
            text(rt, &f, t, l.big(rect(from, top, to, top + HEAD)), if on { &ink } else { &soft }, if end { Align::Right } else { Align::Left });
            if on {
                let n = text_width(l.g, &f, t)? / s;
                let (x, y, d) = (if end { to - n - 9.0 } else { from + n + 9.0 }, top + HEAD / 2.0, if v.sort.down { 1.0 } else { -1.0 });
                let p = |dx: f32, dy: f32| Vector2 { X: (x + dx) * s, Y: (y + dy * d) * s };
                rt.DrawLine(p(-3.0, -1.5), p(0.0, 1.5), &soft, 1.2 * s, None);
                rt.DrawLine(p(0.0, 1.5), p(3.0, -1.5), &soft, 1.2 * s, None);
            }
        }
    }
    unsafe { rt.FillRectangle(&l.big(rect(SIDE + PAD, top + HEAD - 0.8, v.room().right - PAD, top + HEAD)), &l.tone(0.09)?) };
    Ok(())
}

fn foot(l: &Look, v: &View, pics: &Pics) -> Result<()> {
    let (rt, s, g) = (l.rt, l.s, l.g);
    let (w, h) = v.size;
    let (ink, soft) = (l.tone(0.8)?, l.tone(0.55)?);
    let small = g.font_cut(11.0 * s, 400)?;
    unsafe { rt.FillRectangle(&l.big(rect(SIDE, h - FOOT - 0.4, w, h - FOOT + 0.4)), &l.tone(0.09)?) };
    let boxes = v.crumb_boxes();
    for (n, (i, r)) in boxes.iter().enumerate() {
        let c = &v.crumbs[*i];
        let (z, y) = (Zone::Crumb(*i), (r.top + r.bottom) / 2.0);
        unsafe {
            if v.drop == Some(z) {
                rt.FillRoundedRectangle(&l.round(*r, 6.0), &l.accent(0.35)?);
            } else if v.hover == Some(z) || v.pressed == Some(z) {
                rt.FillRoundedRectangle(&l.round(*r, 6.0), &l.tone(0.07)?);
            }
        }
        let p = l.big(rect(r.left + 4.0, y - 7.0, r.left + 18.0, y + 7.0));
        match &c.to {
            Place::Apps => sign(rt, Sign::Apps, p, 11.0 * s, &soft)?,
            Place::Tag(t) => dot(l, r.left + 11.0, y, 4.5, *t)?,
            Place::Dir(d) if d.parent().is_none() => sign(rt, Sign::Drive, p, 12.0 * s, &soft)?,
            _ => drop(pics.own(g, if c.dir { Drawing::Folder } else { Drawing::Page }, (14.0 * s).ceil() as i32).map(|o| o.draw(rt, p, 0.0, 1.0)).transpose()?),
        }
        text(rt, &small, &c.name, l.big(rect(r.left + 21.0, r.top, r.right - 3.0, r.bottom)), if n + 1 == boxes.len() { &ink } else { &soft }, Align::Left);
        if n + 1 < boxes.len() {
            sign(rt, Sign::Chevron(true), l.big(rect(r.right + 1.0, y - 5.0, r.right + 11.0, y + 5.0)), 7.0 * s, &l.tone(0.35)?)?;
        }
    }
    text(rt, &small, &v.status(), l.big(rect(w - 244.0, h - FOOT, w - 20.0, h - 0.5)), &soft, Align::Right);
    Ok(())
}

/// What is said in the middle when there are no files to show.
fn empty(v: &View) -> Option<(&'static str, &'static str)> {
    match v.trouble {
        Some(Trouble::Denied) => return Some(("You cannot open this folder", "Windows does not let this account in.")),
        Some(Trouble::Gone) => return Some(("This folder is not there any more", "It was moved, renamed or deleted, or its drive was taken out.")),
        Some(Trouble::Other) => return Some(("This folder cannot be read", "The drive did not answer.")),
        None => {}
    }
    (v.done && v.items.is_empty()).then_some(if v.find.is_empty() { ("This folder is empty", "") } else { ("Nothing was found", "Hidden files and the content of files are not searched.") })
}

fn files_of(l: &Look, v: &View, pics: &Pics) -> Result<()> {
    let (rt, s, g) = (l.rt, l.s, l.g);
    let a = if v.mode == Mode::Gallery { v.room() } else { v.area() };
    if let Some((t, u)) = empty(v) {
        let (x, y) = ((a.left + a.right) / 2.0, (a.top + a.bottom) / 2.0 - 6.0);
        sign(rt, if v.trouble == Some(Trouble::Denied) { Sign::Lock } else if v.find.is_empty() { Sign::Folder } else { Sign::Search }, l.big(rect(x - 20.0, y - 56.0, x + 20.0, y - 16.0)), 34.0 * s, &brush(rt, if l.light { rgba(0.79, 0.79, 0.80, 1.0) } else { rgba(0.32, 0.32, 0.34, 1.0) })?)?;
        text(rt, &g.font(15.0 * s, 600)?, t, l.big(rect(a.left, y - 6.0, a.right, y + 16.0)), &l.tone(0.6)?, Align::Center);
        text(rt, &g.font(12.0 * s, 400)?, u, l.big(rect(a.left, y + 16.0, a.right, y + 34.0)), &l.tone(0.45)?, Align::Center);
    }
    match v.mode {
        Mode::Icons => icons_of(l, v, pics)?,
        Mode::List => l.clip(a, || list_of(l, v, pics))?,
        Mode::Columns => panes::columns_of(l, v, pics)?,
        Mode::Gallery => panes::gallery_of(l, v, pics)?,
    }
    unsafe {
        if let Some(b) = &v.band {
            let r = v.out(band_box(b));
            rt.FillRectangle(&l.big(r), &l.accent(0.14)?);
            rt.DrawRectangle(&l.big(r), &l.accent(0.55)?, 1.0, None);
        }
        if v.drop == Some(Zone::Blank) {
            rt.DrawRoundedRectangle(&l.round(inner(a, 3.0), 9.0), &l.accent(0.9)?, 2.4 * s, None);
        }
        if let Some(t) = v.thumb() {
            let busy = v.hover == Some(Zone::Thumb) || v.pressed == Some(Zone::Thumb);
            rt.FillRoundedRectangle(&l.round(t, 3.5), &l.tone(if busy { 0.45 } else { 0.22 })?);
        }
    }
    Ok(())
}

/// The picture of an item, from the best that is there.
pub fn picture(l: &Look, v: &View, pics: &Pics, dir: Option<&Path>, it: &Item, r: D2D_RECT_F, n: i32) -> Result<()> {
    let (alpha, small) = (if is_faint(v, dir, it) { 0.45 } else { 1.0 }, n as f32 <= (panes::SMALL * l.s).ceil());
    if it.dir {
        if let Some(p) = pics.own(l.g, Drawing::Folder, n) {
            let r = p.draw(l.rt, r, 0.0, alpha)?;
            let path = dir.map(|d| d.join(&it.rel));
            if let Some(u) = path.filter(|_| !small).and_then(|p| v.usual.iter().find(|u| same(&u.2, &p))) {
                pics::mark(l.rt, u.1, r)?;
            }
        }
    } else if let Some((p, image)) = pics.get(&pics::wishes(dir, it, n)) {
        let k = if small { 2.0 * l.s } else { 3.0 * l.s };
        let r = p.draw(l.rt, r, if image { k } else { 0.0 }, alpha)?;
        if image {
            unsafe { l.rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), radiusX: k, radiusY: k }, &l.tone(0.18)?, 1.0, None) };
        }
    } else if let Some(p) = pics.own(l.g, Drawing::Page, n) {
        let r = p.draw(l.rt, r, 0.0, alpha)?;
        pics::ending(l.g, l.rt, &it.ending(), r)?;
    }
    if it.away() && !small {
        let c = rect(r.right - 17.0 * l.s, r.bottom - 17.0 * l.s, r.right - 1.0 * l.s, r.bottom - 1.0 * l.s);
        unsafe { l.rt.FillEllipse(&D2D1_ELLIPSE { point: Vector2 { X: (c.left + c.right) / 2.0, Y: (c.top + c.bottom) / 2.0 }, radiusX: 9.0 * l.s, radiusY: 9.0 * l.s }, &brush(l.rt, l.page())?) };
        sign(l.rt, Sign::Cloud, c, 12.0 * l.s, &l.accent(1.0)?)?;
    }
    Ok(())
}

fn is_faint(v: &View, dir: Option<&Path>, it: &Item) -> bool {
    it.hidden() || !v.cut.is_empty() && dir.is_some_and(|d| v.cut.contains(&d.join(&it.rel)))
}

fn icons_of(l: &Look, v: &View, pics: &Pics) -> Result<()> {
    let (rt, s, g) = (l.rt, l.s, l.g);
    let (ink, (select, select_ink)) = (l.tone(1.0)?, l.selected()?);
    let f = g.font_cut(12.0 * s, 400)?;
    let (n, off) = (v.picture_size(s), l.tone(0.14)?);
    for i in v.seen() {
        let it = &v.items[i];
        let [p, t] = v.parts(i).map(|r| v.out(r));
        let (on, over, edit) = (v.chosen.has(it), v.drop == Some(Zone::Item(i)), v.edit.as_ref().is_some_and(|e| e.rel == it.rel));
        if on || over {
            unsafe { rt.FillRoundedRectangle(&l.round(p, 9.0), &if over { l.accent(0.35)? } else { l.tone(if l.light { 0.09 } else { 0.14 })? }) };
        }
        // On whole pixels, or it would be blurred.
        let (x, y) = (((p.left + p.right) / 2.0 * s - n as f32 / 2.0).round(), ((p.top + 6.0) * s).round());
        picture(l, v, pics, v.base(), it, rect(x, y, x + n as f32, y + n as f32), n)?;
        if edit {
            continue;
        }
        let (lay, used) = l.label(&f, &it.name(), t)?;
        let lit = (on && l.active) || over;
        unsafe {
            if on || over {
                let b = rect(used.left - 5.0 * s, used.top - 0.5 * s, used.right + 5.0 * s, used.bottom + 1.5 * s);
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: b, radiusX: 5.0 * s, radiusY: 5.0 * s }, if lit { &select } else { &off });
            }
            rt.DrawTextLayout(Vector2 { X: t.left * s, Y: t.top * s }, &lay, if lit { &select_ink } else { &ink }, D2D1_DRAW_TEXT_OPTIONS_CLIP | D2D1_DRAW_TEXT_OPTIONS_ENABLE_COLOR_FONT);
        }
        let tags = v.tags_of(v.base(), it);
        let beside = used.left / s - 4.0;
        if beside - dots_width(tags.len()) >= t.left - 3.0 {
            dots(l, tags, beside, t.top + LABEL / 2.0)?;
        } else {
            dots(l, tags, p.right, p.bottom - 7.0)?;
        }
    }
    edit_box(l, v)
}

fn list_of(l: &Look, v: &View, pics: &Pics) -> Result<()> {
    let (rt, s, g, a) = (l.rt, l.s, l.g, v.area());
    let (ink, soft, (_, select_ink)) = (l.tone(1.0)?, l.tone(0.55)?, l.selected()?);
    let select_soft = brush(rt, crate::hue::faded(crate::hue::now(l.light).select_ink, 0.75))?;
    let (f, small) = (g.font_cut(12.5 * s, 400)?, g.font_cut(12.0 * s, 400)?);
    let (n, grid, seen) = (v.picture_size(s), v.grid(), v.seen());
    let row = |i: usize| v.out(grid.cell(i));
    let on = |i: usize| v.items.get(i).is_some_and(|it| v.chosen.has(it));
    // Every other line is a little darker, also where there are no files any more.
    let first = (v.scroll / ROW) as usize;
    let stripe = l.tone(if l.light { 0.035 } else { 0.045 })?;
    for i in (first..first + ((a.bottom - a.top) / ROW) as usize + 2).filter(|i| i % 2 == 1) {
        unsafe { rt.FillRoundedRectangle(&l.round(row(i), 6.0), &stripe) };
    }
    // Lines chosen one below the other are one block.
    let mut i = seen.start;
    while i < seen.end {
        let end = (i..seen.end).find(|k| !on(*k)).unwrap_or(seen.end);
        if end > i {
            let (t, b) = (row(i), row(end - 1));
            unsafe { rt.FillRoundedRectangle(&l.round(rect(t.left, t.top, t.right, b.bottom), 6.0), &if l.active { l.selected()?.0 } else { l.tone(0.14)? }) };
        }
        i = end + 1;
    }
    let columns = v.columns();
    for i in seen {
        let (it, r) = (&v.items[i], row(i));
        if v.drop == Some(Zone::Item(i)) {
            unsafe { rt.FillRoundedRectangle(&l.round(r, 6.0), &l.accent(0.35)?) };
        }
        let lit = on(i) && l.active;
        let (main, other) = if lit { (&select_ink, &select_soft) } else { (&ink, &soft) };
        let (x, y) = (((columns[0].1 + 2.0) * s).round(), ((r.top + r.bottom) / 2.0 * s - n as f32 / 2.0).round());
        picture(l, v, pics, v.base(), it, rect(x, y, x + n as f32, y + n as f32), n)?;
        for (by, from, to) in &columns {
            let part = |d: f32, e: f32| l.big(rect(from + d, r.top, to - e, r.bottom));
            match by {
                By::Name if v.edit.as_ref().is_some_and(|e| e.rel == it.rel) => {}
                By::Name => {
                    let tags = v.tags_of(v.base(), it);
                    text(rt, &f, &it.name(), part(27.0, 8.0 + dots_width(tags.len())), main, Align::Left);
                    dots(l, tags, to - 8.0, (r.top + r.bottom) / 2.0)?;
                }
                By::Date => text(rt, &small, &date_text(it.date, l.now), part(8.0, 4.0), other, Align::Left),
                By::Size => text(rt, &small, &if it.dir || it.title.is_some() { "--".into() } else { size_text(it.size) }, part(4.0, 10.0), other, Align::Right),
                By::Kind => text(rt, &small, &it.kind, part(8.0, 6.0), other, Align::Left),
            }
        }
    }
    edit_box(l, v)
}

pub fn edit_box(l: &Look, v: &View) -> Result<()> {
    let (Some(e), Some(r)) = (&v.edit, edit_text(l.g, v)) else { return Ok(()) };
    let b = l.round(rect(r.left - 4.0, r.top - 1.5, r.right + 4.0, r.bottom + 1.5), 4.0);
    unsafe {
        l.rt.FillRoundedRectangle(&b, &brush(l.rt, if l.light { rgba(1.0, 1.0, 1.0, 1.0) } else { rgba(0.07, 0.07, 0.08, 1.0) })?);
        l.rt.DrawRoundedRectangle(&b, &l.accent(1.0)?, 1.8 * l.s, None);
    }
    l.field(&l.g.font(12.0 * l.s, 400)?, &e.field, r, true)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::{files::tests::item, pics::Pic};
    use windows::Win32::Foundation::HWND;

    const NOW: u64 = 134_112_000_000_000_000;

    pub fn some() -> View {
        let ago = |hours: u64| NOW - hours * 36_000_000_000;
        let mut items: Vec<Item> = [
            ("Documents\\", 0, 3), ("Downloads\\", 0, 20), ("Pictures\\", 0, 90), ("Holiday plans\\", 0, 400), ("Garden.jpg", 3_400_000, 5), ("Lake in the morning.png", 9_123_000, 26), ("Budget.xlsx", 48_100, 1),
            ("Letter to the landlord about the broken heating.docx", 24_000, 700), ("notes.txt", 812, 2), ("Presentation.pdf", 2_210_000, 60), ("archive.zip", 1_420_000_000, 2000), ("song.mp3", 6_100_000, 3000), ("README", 0, 9000), ("tall.jpg", 700_000, 31),
        ]
        .map(|(n, s, h)| item(n, s, ago(h)))
        .into();
        items.push(Item { attr: 2, ..item("hidden.ini", 100, ago(9)) });
        items.push(Item { attr: 0x400000, ..item("in the cloud.jpg", 2_100_000, ago(12)) });
        let home = PathBuf::from("C:\\Users\\Me");
        let u = |n: &'static str, s: Sign| (n, s, home.join(n));
        let mut usual = vec![("Home", Sign::Home, home.clone())];
        usual.extend([u("Desktop", Sign::Dock), u("Documents", Sign::Page), u("Downloads", Sign::Down), u("Pictures", Sign::Picture), u("Music", Sign::Note), u("Videos", Sign::Film)]);
        let drives = [Drive { root: "C:\\".into(), name: "System (C:)".into(), free: Some(182 << 30) }, Drive { root: "D:\\".into(), name: "A long name for a disk (D:)".into(), free: Some(1400 << 30) }];
        let mut v = View { size: (W, H), done: true, usual, free: Some(182 << 30), can: (true, false), ..Default::default() };
        v.side = sidebar(&v.usual, &["D:\\Projects".into()], Some(Path::new("C:\\Users\\Me\\OneDrive")), &drives, &[], &[]);
        v.place = Some(Place::Dir(home));
        v.items = items;
        v
    }

    pub fn many(n: usize) -> View {
        let mut v = some();
        v.items = (0..n).map(|i| item(&format!("file {i}.txt"), i as u64, NOW)).collect();
        v
    }

    #[test]
    fn places_do_not_overlap() {
        for (mode, tabs, preview) in Mode::ALL.iter().flat_map(|m| [(m.0, 0, false), (m.0, 3, true), (m.0, panes::MOST_TABS, false)]) {
            for (size, find) in [((W, H), ""), (LEAST, ""), (LEAST, "x"), ((1900.0, 1000.0), "x")] {
                let mut v = many(500);
                v.tabs.resize_with(tabs, Default::default);
                v.prefs.preview = preview;
                (v.mode, v.size) = (mode, size);
                v.find.put(find);
                v.crumbs = ["Home", "one", "two", "three", "four", "five", "six"].map(|n| Crumb { name: n.into(), to: Place::Apps, dir: true, w: 60.0 }).into();
                let z = v.buttons();
                for (i, (a, r)) in z.iter().enumerate() {
                    assert!(r.left >= 0.0 && r.right <= size.0 && r.top >= 0.0 && r.bottom <= size.1 && r.right > r.left, "{a:?} {r:?} {size:?}");
                    assert_eq!(v.zone_at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0).is_some(), true);
                    for (b, q) in &z[i + 1..] {
                        let inside = (*a, *b) == (Zone::Clear, Zone::Find) || matches!((a, b), (Zone::TabClose(i), Zone::Tab(k)) if i == k);
                        assert!(inside || !meet(r, q), "{a:?} {b:?} {mode:?} {size:?}");
                    }
                }
            }
        }
    }

    #[test]
    fn only_what_is_seen_is_drawn() {
        let mut v = many(20_000);
        for mode in [Mode::Icons, Mode::List] {
            v.mode = mode;
            v.scroll = 0.0;
            assert!(v.seen().start == 0 && v.seen().len() < 60, "{:?}", v.seen());
            v.scroll = v.end();
            assert_eq!(v.seen().end, 20_000);
            assert!(v.near().len() < 150 && v.near().start > 19_000);
            let last = v.place_of(Zone::Item(19_999)).unwrap();
            assert!(last.bottom <= v.area().bottom, "the last one can be seen as a whole");
            let t = v.thumb().unwrap();
            assert!(t.bottom <= v.area().bottom && t.top > v.area().top && t.right <= W - EDGE);
            // Pulled all the way, the bar leads to the end.
            let free = v.area().bottom - v.area().top - 8.0 - (t.bottom - t.top);
            assert!((v.drag_bar(free) - v.end()).abs() < 1.0);
        }
        v.items.truncate(3);
        v.hold();
        assert_eq!((v.scroll, v.thumb()), (0.0, None));
    }

    #[test]
    fn the_mouse_finds_files() {
        let mut v = many(500);
        for (mode, scroll) in [(Mode::Icons, 0.0), (Mode::Icons, 777.0), (Mode::List, 0.0), (Mode::List, 777.0)] {
            (v.mode, v.scroll) = (mode, scroll);
            for i in v.seen() {
                let [p, n] = v.parts(i).map(|r| moved(r, v.area().left, v.area().top - scroll));
                for r in [p, n] {
                    let (x, y) = ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
                    if hit(&v.area(), x, y) {
                        assert_eq!((v.zone_at(x, y), v.on_item(i, x, y)), (Some(Zone::Item(i)), true));
                    }
                }
            }
        }
        // Between two pictures there is nothing, and in the list each line belongs to its file.
        (v.mode, v.scroll) = (Mode::Icons, 0.0);
        let c = v.place_of(Zone::Item(0)).unwrap();
        assert_eq!(v.zone_at(c.left + 1.0, c.top + 20.0), Some(Zone::Blank));
        v.mode = Mode::List;
        let c = v.place_of(Zone::Item(3)).unwrap();
        assert_eq!((v.zone_at(c.right - 20.0, c.top + 9.0), v.on_item(3, c.right - 20.0, c.top + 9.0)), (Some(Zone::Item(3)), false));
        v.items.truncate(2);
        assert_eq!(v.zone_at(400.0, 400.0), Some(Zone::Blank));
        assert_eq!(v.zone_at(100.0, BAR + 24.0 + 14.0), Some(Zone::Side(1)));
    }

    #[test]
    fn files_can_be_let_go_in_many_places() {
        let mut v = some();
        v.crumbs = vec![Crumb { name: "C".into(), to: Place::Dir("C:\\".into()), dir: true, w: 40.0 }];
        let mid = |r: D2D_RECT_F| ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0);
        let at = |v: &View, z: Zone| { let (x, y) = mid(v.place_of(z).unwrap()); v.goal(x, y) };
        let dir = |p: &str| Goal::Dir(p.into());
        assert_eq!(at(&v, Zone::Side(3)), Some((dir("C:\\Users\\Me\\Documents"), Zone::Side(3))));
        assert_eq!(at(&v, Zone::Side(8)), None, "Applications is no folder");
        let bin = v.side.len() - 1;
        assert_eq!(at(&v, Zone::Side(bin)), Some((Goal::Bin, Zone::Side(bin))));
        assert_eq!(at(&v, Zone::Crumb(0)), Some((dir("C:\\"), Zone::Crumb(0))));
        let r = v.place_of(Zone::Side(3)).unwrap();
        assert_eq!(v.goal(60.0, r.top + 1.0), Some((Goal::Sidebar, Zone::Side(0))), "between two lines");
        assert_eq!(v.goal(60.0, v.place_of(Zone::Side(bin)).unwrap().top + 1.0), Some((Goal::Bin, Zone::Side(bin))));
        let icon = |v: &View, i: usize| { let r = v.place_of(Zone::Item(i)).unwrap(); v.goal((r.left + r.right) / 2.0, r.top + 40.0) };
        assert_eq!(icon(&v, 3), Some((dir("C:\\Users\\Me\\Holiday plans"), Zone::Item(3))));
        assert_eq!(icon(&v, 4), Some((dir("C:\\Users\\Me"), Zone::Blank)), "a file takes nothing, but the folder it is in does");
        assert_eq!((v.goal(400.0, 5.0), at(&v, Zone::Sort)), (None, None));
        v.trouble = Some(Trouble::Gone);
        v.items.clear();
        assert_eq!(v.goal(500.0, 300.0), None);
    }

    #[test]
    fn a_box_holds_what_it_touches() {
        let mut v = many(500);
        let all = |v: &View| Band { from: (0.0, 0.0), to: (v.size.0, 200.0), before: None };
        v.band = Some(all(&v));
        let cols = v.grid().cols;
        assert_eq!(v.banded(), (0..2 * cols).collect::<Vec<_>>());
        v.band = Some(Band { from: (5.0, 180.0), to: (1.0, 150.0), before: None });
        assert_eq!(v.banded(), Vec::<usize>::new(), "beside the first column");
        v.mode = Mode::List;
        v.band = Some(Band { from: (300.0, 30.0), to: (310.0, 60.0), before: None });
        assert_eq!(v.banded(), [1, 2]);
    }

    #[test]
    fn arrow_keys_go_through_the_lines() {
        let mut v = many(10);
        v.size.0 = SIDE + 4.0 * (v.prefs.icon + 48.0) + 2.0 * PAD;
        assert_eq!(v.grid().cols, 4);
        assert_eq!((v.step(1, 0), v.step(0, -1)), (Some(0), Some(9)), "nothing is chosen yet");
        let mut from = |i: usize, dx, dy| { let v = &mut v; v.chosen.click(&v.items, i, false, false); v.step(dx, dy).unwrap() };
        assert_eq!([from(0, 1, 0), from(3, 1, 0), from(0, -1, 0), from(9, 1, 0)], [1, 4, 0, 9]);
        assert_eq!([from(1, 0, 1), from(7, 0, 1), from(9, 0, 1), from(2, 0, -1), from(6, 0, -1)], [5, 9, 9, 2, 2]);
        assert_eq!([from(6, 0, -5), from(1, 0, 5)], [0, 9], "a whole page ends at the ends");
        v.items.clear();
        assert_eq!(v.step(0, 1), None);
    }

    #[test]
    fn the_way_begins_at_home() {
        let mut v = some();
        let names = |v: &View| v.way().into_iter().map(|w| w.0).collect::<Vec<_>>();
        assert_eq!(names(&v), ["Home"]);
        v.place = Some(Place::Dir("C:\\Users\\Me\\a\\b".into()));
        assert_eq!(names(&v), ["Home", "a", "b"]);
        v.place = Some(Place::Dir("D:\\x\\y".into()));
        assert_eq!(names(&v), ["D:\\", "x", "y"]);
        v.find.put("n");
        v.items = vec![item("in\\n.txt", 1, 1)];
        v.items[0].rel = "in\\n.txt".into();
        v.chosen.all(&v.items);
        assert_eq!((names(&v), v.way()[4].2), (["D:\\", "x", "y", "in", "n.txt"].map(String::from).to_vec(), false));
        v.place = Some(Place::Apps);
        assert_eq!(names(&v), ["Applications"]);
    }

    #[test]
    fn the_numbers_at_the_bottom() {
        let mut v = some();
        assert_eq!(v.status(), "16 items, 182 GB available");
        v.chosen.click(&v.items, 4, false, false);
        v.chosen.click(&v.items, 8, true, false);
        assert_eq!(v.status(), "2 of 16 items selected, 3.2 MB");
        v.chosen.click(&v.items, 0, true, false);
        assert_eq!(v.status(), "3 of 16 items selected", "how much is in a folder is not known");
        v.chosen.clear();
        (v.done, v.items) = (false, vec![]);
        assert_eq!(v.status(), "Loading...");
    }

    #[test]
    fn the_caret_stays_in_a_long_text() {
        assert_eq!((shift(50.0, 80.0, 100.0), shift(300.0, 300.0, 100.0), shift(0.0, 300.0, 100.0)), (0.0, 200.0, 0.0));
        let g = Gfx::new().unwrap();
        let mut f = Field::default();
        f.put("some text");
        let r = rect(100.0, 0.0, 300.0, 20.0);
        assert_eq!((spot(&g, 12.0, &f, r, 0.0), spot(&g, 12.0, &f, r, 299.0)), (0, 9));
        assert!((1..9).contains(&spot(&g, 12.0, &f, r, 125.0)));
    }

    /// With LUMRA_FILES set, a picture of each state is written there (PPM), light on the left and dark on the right.
    #[test]
    fn every_state_can_be_drawn() {
        let g = Gfx::new().unwrap();
        g.use_font("Inter");
        let pics = Pics::new(HWND::default(), 0);
        let mut states: Vec<View> = (0..12).map(|_| some()).collect();
        let s = 1.25;
        for m in [Mode::Icons, Mode::List, Mode::Gallery] {
            for (i, wide, high) in [(4, 1.0, 0.66), (5, 1.0, 0.56), (13, 0.5, 1.0)] {
                let n = View { mode: m, ..Default::default() }.picture_size(s);
                let size = |k: f32| (n as f32 * k) as u32;
                let hills = Pic::made(size(wide), size(high), |x, y| if y > 0.55 + 0.1 * (x * 7.0).sin() { [0.25, 0.5 - 0.2 * y, 0.3] } else { [0.45 + 0.4 * y, 0.7, 0.95] });
                pics.put(&pics::wishes(states[0].dir(), &states[0].items[i], n)[0], hills);
            }
        }
        // pictures, some of them chosen
        states[0].chosen.click(&some().items, 4, false, false);
        states[0].chosen.click(&some().items, 7, true, false);
        states[0].hover = Some(Zone::Forward);
        // the list
        states[1].mode = Mode::List;
        states[1].sort = Sort { by: By::Date, down: true };
        [1, 2, 3, 6].into_iter().for_each(|i| states[1].chosen.click(&some().items, i, true, false));
        // a search
        states[2].mode = Mode::List;
        states[2].find.put("e");
        states[2].finding = true;
        states[2].chosen.click(&some().items, 5, false, false);
        // a new name, in both views
        states[3].edit = Some(Edit { rel: "notes.txt".into(), field: Field::name("notes.txt", false), tag: None });
        states[3].chosen.click(&some().items, 8, false, false);
        states[3].note = Some("A name cannot end with a dot.".into());
        states[4].mode = Mode::List;
        states[4].edit = Some(Edit { rel: "Garden.jpg".into(), field: Field::name("Garden.jpg", false), tag: None });
        states[4].drop = Some(Zone::Side(3));
        // dragged over a folder, with a box and a long list
        states[5].items = many(3000).items;
        states[5].scroll = 1500.0;
        states[5].place = Some(Place::Dir("D:\\Projects\\A folder with a rather long name\\Another one\\And one more\\Deep\\files".into()));
        states[5].size = LEAST;
        states[5].band = Some(Band { from: (180.0, 1590.0), to: (420.0, 1810.0), before: None });
        let v = &mut states[5];
        let inside = v.banded();
        v.chosen.band(&v.items, &inside, None);
        // nothing there, and no way in
        states[6].items.clear();
        states[7].items.clear();
        states[7].trouble = Some(Trouble::Denied);
        states[7].drop = Some(Zone::Blank);
        let hills = |w: u32, h: u32| Pic::made(w, h, |x, y| if y > 0.55 + 0.1 * (x * 7.0).sin() { [0.25, 0.5 - 0.2 * y, 0.3] } else { [0.45 + 0.4 * y, 0.7, 0.95] });
        for v in &mut states[8..10] {
            v.mode = Mode::Columns;
            v.chosen.click(&some().items, 2, false, false);
            v.follow_choice();
            if let Some(n) = &mut v.next {
                (n.items, n.done) = (some().items, true);
            }
        }
        states[9].advance();
        states[9].chosen.click(&some().items, 4, false, false);
        for v in &mut states[9..12] {
            v.add_tab();
            v.place = Some(Place::Dir("D:\\Projects\\Website".into()));
            v.turn_to_tab(0);
        }
        states[10].mode = Mode::Gallery;
        states[10].chosen.click(&some().items, 5, false, false);
        states[11].mode = Mode::List;
        states[11].prefs.preview = true;
        states[11].chosen.click(&some().items, 13, false, false);
        for v in &mut states[9..12] {
            v.reveal();
            let (it, n) = v.large(s).unwrap();
            let (wide, high) = if it.name() == "tall.jpg" { (n / 2, n) } else { (n, n * 6 / 10) };
            pics.put(&pics::large_wishes(v.dir(), it, n)[0], hills(wide as u32, high as u32));
        }
        let (w, h) = ((W * s) as i32 + 16, (H * s) as i32 + 16);
        let in_home = |n: &str| format!("C:\\Users\\Me\\{n}");
        let tagged = crate::tags::tests::tagged(&[(&in_home("Garden.jpg"), &[0]), (&in_home("Downloads"), &[3, 4]), (&in_home("Budget.xlsx"), &[1, 2, 5]), (&in_home("Letter to the landlord about the broken heating.docx"), &[6])]);
        for v in &mut states[..2] {
            v.side = sidebar(&v.usual, &[], None, &[], &tagged.used(), &[]);
            v.tags = tagged.clone();
        }
        let all = states.len() as i32;
        let pic = g
            .sprite(w * 2, h * all, |rt| unsafe {
                for (row, v) in states.iter_mut().enumerate() {
                    v.crumbs = measure(&g, v.way());
                    for (i, light) in [true, false].into_iter().enumerate() {
                        let (x, y) = ((i as i32 * w) as f32, (row as i32 * h) as f32);
                        rt.SetTransform(&windows_numerics::Matrix3x2::translation(x, y));
                        rt.FillRectangle(&rect(0.0, 0.0, w as f32, h as f32), &brush(rt, if light { rgba(0.55, 0.62, 0.72, 1.0) } else { rgba(0.10, 0.12, 0.20, 1.0) })?);
                        rt.SetTransform(&windows_numerics::Matrix3x2::translation(x + 8.0, y + 8.0));
                        paint(&Look { g: &g, rt, s, light, active: row != 2, solid: false, now: NOW }, v, &pics)?;
                    }
                }
                Ok(())
            })
            .unwrap();
        assert!(pic.pixels().iter().any(|p| *p != 0));
        if let Some(p) = std::env::var_os("LUMRA_FILES") {
            let mut out = format!("P6 {} {} 255\n", pic.width() as i32 + 2, pic.height() as i32 + 2).into_bytes();
            out.extend(pic.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(p, out).unwrap();
        }
    }
}
