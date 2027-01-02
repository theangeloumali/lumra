use crate::{
    files::*,
    folder::*,
    gfx::*,
    pics::{Drawing, Pics, large_wishes},
    signs::{Sign, sign},
};
use std::{
    ffi::OsString,
    ops::Range,
    path::{Path, PathBuf},
};
use windows::{
    Win32::Graphics::Direct2D::{Common::*, *},
    core::*,
};

pub const SMALL: f32 = 18.0;
pub const THUMB: f32 = 56.0;
pub const STRIP: f32 = THUMB + 36.0;
pub const COLUMN: f32 = 220.0;
pub const PANEL: f32 = 236.0;
pub const MOST_TABS: usize = 10;
const TABS: f32 = 32.0;
const ADD: f32 = 34.0;
const MARGIN: f32 = 18.0;

#[derive(Default)]
pub struct Pane {
    pub place: PathBuf,
    pub items: Vec<Item>,
    pub scroll: f32,
    pub open: Option<OsString>,
    pub done: bool,
    pub trouble: Option<Trouble>,
}

impl Pane {
    fn grid(&self) -> Grid {
        Grid::rows_of(self.items.len(), COLUMN)
    }

    pub fn row(&self, area: D2D_RECT_F, i: usize) -> D2D_RECT_F {
        moved(self.grid().cell(i), area.left, area.top - self.scroll)
    }

    pub fn seen(&self, high: f32) -> Range<usize> {
        self.grid().between(self.scroll, self.scroll + high)
    }

    fn roll(&mut self, by: f32, high: f32) {
        self.scroll = (self.scroll + by).clamp(0.0, (self.grid().long() - high).max(0.0));
    }
}

#[derive(Default)]
pub struct Tab {
    pub place: Option<Place>,
    items: Vec<Item>,
    done: bool,
    trouble: Option<Trouble>,
    chosen: Chosen,
    scroll: f32,
    mode: Mode,
    find: crate::field::Field,
    before: Vec<Pane>,
    next: Option<Pane>,
    across: f32,
    history: History,
}

impl View {
    pub fn room(&self) -> D2D_RECT_F {
        let top = BAR + if self.tabs.len() > 1 { TABS } else { 0.0 };
        rect(SIDE, top, self.size.0 - if self.has_panel() { PANEL } else { 0.0 }, self.size.1 - FOOT)
    }

    pub fn has_panel(&self) -> bool {
        self.prefs.preview && self.mode != Mode::Gallery
    }

    pub fn panel(&self) -> D2D_RECT_F {
        let r = self.room();
        rect(self.size.0 - PANEL, r.top, self.size.0, r.bottom)
    }

    pub fn tab_place(&self, i: usize) -> Option<&Place> {
        if i == self.tab { self.place.as_ref() } else { self.tabs.get(i)?.place.as_ref() }
    }

    fn swap_with_tab(&mut self, i: usize) {
        use std::mem::swap;
        let Some(t) = self.tabs.get_mut(i) else { return };
        swap(&mut self.place, &mut t.place);
        swap(&mut self.items, &mut t.items);
        swap(&mut self.done, &mut t.done);
        swap(&mut self.trouble, &mut t.trouble);
        swap(&mut self.chosen, &mut t.chosen);
        swap(&mut self.scroll, &mut t.scroll);
        swap(&mut self.mode, &mut t.mode);
        swap(&mut self.find, &mut t.find);
        swap(&mut self.before, &mut t.before);
        swap(&mut self.next, &mut t.next);
        swap(&mut self.across, &mut t.across);
        swap(&mut self.history, &mut t.history);
    }

    pub fn turn_to_tab(&mut self, i: usize) {
        if i >= self.tabs.len() || i == self.tab {
            return;
        }
        self.swap_with_tab(self.tab);
        self.tab = i;
        self.swap_with_tab(i);
        (self.finding, self.edit, self.band, self.drop, self.hover, self.pressed) = (false, None, None, None, None, None);
    }

    pub fn add_tab(&mut self) -> bool {
        if self.tabs.len() >= MOST_TABS {
            return false;
        }
        self.tabs.resize_with(self.tabs.len().max(1), Tab::default);
        self.tabs.insert(self.tab + 1, Tab { mode: self.mode, ..Default::default() });
        self.turn_to_tab(self.tab + 1);
        true
    }

    pub fn close_tab(&mut self, i: usize) -> bool {
        if self.tabs.len() < 2 || i >= self.tabs.len() {
            return false;
        }
        if i == self.tab {
            self.turn_to_tab(if i + 1 < self.tabs.len() { i + 1 } else { i - 1 });
        }
        self.tabs.remove(i);
        self.tab -= usize::from(self.tab > i);
        true
    }

    pub fn tab_boxes(&self) -> Vec<(Zone, D2D_RECT_F)> {
        let n = self.tabs.len();
        if n < 2 {
            return vec![];
        }
        let (l, r) = (SIDE + 8.0, self.size.0 - ADD - 4.0);
        let wide = (r - l) / n as f32;
        let mut v: Vec<_> = (0..n).map(|i| (Zone::TabClose(i), rect(l + wide * i as f32 + 5.0, BAR + 7.0, l + wide * i as f32 + 23.0, BAR + 25.0))).collect();
        v.extend((0..n).map(|i| (Zone::Tab(i), rect(l + wide * i as f32, BAR + 2.0, l + wide * (i + 1) as f32, BAR + TABS - 2.0))));
        v.push((Zone::NewTab, rect(r + 2.0, BAR + 3.0, r + ADD - 4.0, BAR + TABS - 3.0)));
        v
    }

    pub fn pane_area(&self, k: usize) -> D2D_RECT_F {
        let (r, l) = (self.room(), SIDE + COLUMN * k as f32 - self.across);
        rect(l, r.top, l + COLUMN, r.bottom)
    }

    pub fn pane(&self, k: usize) -> Option<&Pane> {
        if k == self.before.len() + 1 { self.next.as_ref() } else { self.before.get(k) }
    }

    fn pane_mut(&mut self, k: usize) -> Option<&mut Pane> {
        if k == self.before.len() + 1 { self.next.as_mut() } else { self.before.get_mut(k) }
    }

    pub fn beside_area(&self, x: f32, y: f32) -> Option<Zone> {
        if self.mode == Mode::Gallery {
            let shown = self.subject()?;
            return hit(&self.stage(), x, y).then(|| self.items.iter().position(|i| i.rel == shown.rel)).flatten().map(Zone::Item);
        }
        let k = ((x - SIDE + self.across) / COLUMN).floor().max(0.0) as usize;
        let (p, a) = (self.pane(k).filter(|_| self.mode == Mode::Columns)?, self.pane_area(k));
        Some(Zone::Pane(k, p.grid().at(x - a.left, y - a.top + p.scroll)))
    }

    pub fn advance(&mut self) -> bool {
        let Some(next) = self.next.take() else { return false };
        let Some(place) = self.dir().map(Path::to_path_buf) else { return false };
        let open = self.chosen.names().into_iter().next();
        let left = self.exchange(next);
        self.before.push(Pane { place, open, ..left });
        true
    }

    fn exchange(&mut self, with: Pane) -> Pane {
        let place = self.dir().unwrap_or(Path::new("")).to_path_buf();
        let left = Pane { place, items: std::mem::replace(&mut self.items, with.items), scroll: self.scroll, open: None, done: self.done, trouble: self.trouble.take() };
        (self.place, self.scroll, self.done, self.trouble) = (Some(Place::Dir(with.place)), with.scroll, with.done, with.trouble);
        self.chosen.only(with.open.into_iter().collect());
        (self.edit, self.band) = (None, None);
        left
    }

    pub fn retreat(&mut self, k: usize) -> bool {
        if k >= self.before.len() {
            return false;
        }
        let mut rest = self.before.split_off(k).into_iter();
        let Some(to) = rest.next() else { return false };
        let left = self.exchange(to);
        self.next = Some(Pane { open: None, ..rest.next().unwrap_or(left) });
        true
    }

    pub fn only_this_folder(&mut self) {
        self.before.clear();
        (self.next, self.across) = (None, 0.0);
    }

    pub fn follow_choice(&mut self) -> Option<PathBuf> {
        let folder = (self.mode == Mode::Columns && self.chosen.len() == 1).then(|| self.subject()).flatten().filter(|i| i.dir);
        let Some(want) = folder.and_then(|i| Some(self.dir()?.join(&i.rel))) else {
            self.next = None;
            return None;
        };
        if self.next.as_ref().is_some_and(|n| same(&n.place, &want)) {
            return None;
        }
        self.next = Some(Pane { place: want.clone(), ..Default::default() });
        Some(want)
    }

    fn shows_file_column(&self) -> bool {
        self.mode == Mode::Columns && !self.has_panel() && self.chosen.len() == 1 && self.subject().is_some_and(|i| !i.dir)
    }

    fn farthest(&self) -> f32 {
        let r = self.room();
        let columns = self.before.len() + 1 + usize::from(self.next.is_some() || self.shows_file_column());
        (COLUMN * columns as f32 - (r.right - r.left)).max(0.0)
    }

    pub fn reveal(&mut self) {
        let r = self.room();
        let now = (self.before.len(), self.next.is_some() || self.shows_file_column(), (r.right - r.left) as i32);
        if self.mode == Mode::Columns && self.revealed_for != now {
            self.revealed_for = now;
            let here = COLUMN * self.before.len() as f32;
            self.across = self.across.max(self.farthest()).min(here);
        }
    }

    pub fn push_across(&mut self, by: f32) {
        self.across = (self.across + by).clamp(0.0, self.farthest().max(self.across));
    }

    pub fn roll_pane(&mut self, x: f32, by: f32) -> bool {
        let Some(Zone::Pane(k, _)) = self.beside_area(x, self.room().top + 1.0).filter(|_| x < self.room().right && !hit(&self.area(), x, self.room().top + 1.0)) else { return false };
        let high = self.page();
        if let Some(p) = self.pane_mut(k) {
            p.roll(by, high);
        }
        true
    }

    pub fn subject(&self) -> Option<&Item> {
        let at = self.chosen.at(&self.items).and_then(|i| self.items.get(i)).filter(|i| self.chosen.has(i));
        at.or_else(|| self.chosen.of(&self.items).next()).or_else(|| self.items.first().filter(|_| self.mode == Mode::Gallery))
    }

    pub fn stage(&self) -> D2D_RECT_F {
        let r = self.room();
        rect(r.left + PAD, r.top + 12.0, r.right - PAD, r.bottom - STRIP - 56.0)
    }

    pub fn caption(&self) -> D2D_RECT_F {
        let r = self.stage();
        rect(r.left, r.bottom + 9.0, r.right, r.bottom + 27.0)
    }

    pub fn large(&self, s: f32) -> Option<(&Item, i32)> {
        let n = match self.mode {
            Mode::Gallery => {
                let r = self.stage();
                let side = (r.right - r.left).max(r.bottom - r.top) * s;
                ((side / 256.0).ceil() * 256.0).clamp(256.0, 1536.0) as i32
            }
            _ if self.has_panel() || self.shows_file_column() => ((PANEL - 2.0 * MARGIN) * s).ceil() as i32,
            _ => return None,
        };
        Some((self.subject()?, n))
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Mark {
    None,
    Path,
    Chosen,
    Goal,
}

struct Rows<'a> {
    area: D2D_RECT_F,
    dir: Option<&'a Path>,
    items: &'a [Item],
    scroll: f32,
}

fn rows(l: &Look, v: &View, pics: &Pics, r: &Rows, mark: &dyn Fn(usize) -> Mark) -> Result<()> {
    let (rt, s, a) = (l.rt, l.s, r.area);
    let (ink, soft, (select, select_ink), quiet, goal) = (l.tone(1.0)?, l.tone(0.45)?, l.selected()?, l.tone(0.13)?, l.accent(0.35)?);
    let f = l.g.font_cut(12.5 * s, 400)?;
    let (n, grid) = ((SMALL * s).ceil() as i32, Grid::rows_of(r.items.len(), COLUMN));
    for i in grid.between(r.scroll, r.scroll + a.bottom - a.top) {
        let (it, c, m) = (&r.items[i], moved(grid.cell(i), a.left, a.top - r.scroll), mark(i));
        let back = match m {
            Mark::None => None,
            Mark::Goal => Some(&goal),
            Mark::Chosen if l.active => Some(&select),
            Mark::Chosen | Mark::Path => Some(&quiet),
        };
        if let Some(b) = back {
            unsafe { rt.FillRoundedRectangle(&l.round(c, 6.0), b) };
        }
        let (x, y) = (((c.left + 5.0) * s).round(), ((c.top + c.bottom) / 2.0 * s - n as f32 / 2.0).round());
        picture(l, v, pics, r.dir, it, rect(x, y, x + n as f32, y + n as f32), n)?;
        let lit = m == Mark::Chosen && l.active;
        if !v.edit.as_ref().is_some_and(|e| m == Mark::Chosen && e.rel == it.rel) {
            let (tags, right) = (v.tags_of(r.dir, it), c.right - if it.dir { 18.0 } else { 6.0 });
            text(rt, &f, &it.name(), l.big(rect(c.left + 29.0, c.top, right - dots_width(tags.len()), c.bottom)), if lit { &select_ink } else { &ink }, Align::Left);
            dots(l, tags, right, (c.top + c.bottom) / 2.0)?;
        }
        if it.dir {
            let y = (c.top + c.bottom) / 2.0;
            sign(rt, Sign::Chevron(true), l.big(rect(c.right - 15.0, y - 5.0, c.right - 5.0, y + 5.0)), 7.5 * s, if lit { &select_ink } else { &soft })?;
        }
    }
    Ok(())
}

pub fn columns_of(l: &Look, v: &View, pics: &Pics) -> Result<()> {
    let (rt, room, line) = (l.rt, v.room(), l.tone(0.09)?);
    for k in 0..v.before.len() + 2 {
        let area = v.pane_area(k);
        if area.right <= room.left || area.left >= room.right {
            continue;
        }
        if k == v.before.len() {
            let mark = |i: usize| match v.items.get(i) {
                _ if v.drop == Some(Zone::Item(i)) => Mark::Goal,
                Some(it) if v.chosen.has(it) => Mark::Chosen,
                _ => Mark::None,
            };
            rows(l, v, pics, &Rows { area, dir: v.base(), items: &v.items, scroll: v.scroll }, &mark)?;
        } else if let Some(p) = v.pane(k) {
            let mark = |i: usize| match &p.open {
                _ if v.drop == Some(Zone::Pane(k, Some(i))) => Mark::Goal,
                Some(open) if p.items[i].rel == *open => Mark::Path,
                _ => Mark::None,
            };
            rows(l, v, pics, &Rows { area, dir: Some(&p.place), items: &p.items, scroll: p.scroll }, &mark)?;
            let word = if p.trouble.is_some() { "Cannot be opened" } else { "Empty" };
            if p.done && p.items.is_empty() {
                text(rt, &l.g.font(12.0 * l.s, 400)?, word, l.big(rect(area.left, area.top + 20.0, area.right, area.top + 44.0)), &l.tone(0.45)?, Align::Center);
            }
            if v.drop == Some(Zone::Pane(k, None)) {
                unsafe { rt.DrawRoundedRectangle(&l.round(rect(area.left + 3.0, area.top + 3.0, area.right - 3.0, area.bottom - 3.0), 9.0), &l.accent(0.9)?, 2.4 * l.s, None) };
            }
        } else if v.shows_file_column() {
            details(l, v, pics, area)?;
            continue;
        } else {
            continue;
        }
        unsafe { rt.FillRectangle(&l.big(rect(area.right - 0.4, area.top, area.right + 0.4, area.bottom)), &line) };
    }
    edit_box(l, v)
}

fn large_picture(l: &Look, v: &View, pics: &Pics, r: D2D_RECT_F) -> Result<()> {
    let Some((it, n)) = v.large(l.s) else { return Ok(()) };
    let b = l.big(r);
    if let Some((p, true)) = pics.get(&large_wishes(v.base(), it, n)) {
        let (k, r) = (6.0 * l.s, b);
        let r = p.draw(l.rt, r, k, 1.0)?;
        unsafe { l.rt.DrawRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(r.left + 0.5, r.top + 0.5, r.right - 0.5, r.bottom - 0.5), radiusX: k, radiusY: k }, &l.tone(0.15)?, 1.0, None) };
        return Ok(());
    }
    let n = n.min(256);
    let side = (n as f32).min(b.right - b.left).min(b.bottom - b.top).round();
    let (x, y) = (((b.left + b.right - side) / 2.0).round(), ((b.top + b.bottom - side) / 2.0).round());
    picture(l, v, pics, v.base(), it, rect(x, y, x + side, y + side), n)
}

fn facts(it: &Item, now: u64) -> Vec<(&'static str, String)> {
    let mut v = vec![("Kind", it.kind.to_string())];
    if !it.dir && it.title.is_none() {
        v.push(("Size", size_text(it.size)));
    }
    v.extend([("Created", it.born), ("Changed", it.date)].into_iter().filter(|d| d.1 > 0).map(|(name, at)| (name, date_text(at, now))));
    if it.away() {
        v.push(("Where", "Only in the cloud".into()));
    }
    v
}

pub fn details(l: &Look, v: &View, pics: &Pics, r: D2D_RECT_F) -> Result<()> {
    let (rt, s, g) = (l.rt, l.s, l.g);
    let (ink, soft) = (l.tone(1.0)?, l.tone(0.5)?);
    unsafe { rt.FillRectangle(&l.big(rect(r.left - 0.4, r.top, r.left + 0.4, r.bottom)), &l.tone(0.09)?) };
    let side = (r.right - r.left - 2.0 * MARGIN).min((r.bottom - r.top) * 0.5);
    let stage = rect(r.left + MARGIN, r.top + MARGIN, r.right - MARGIN, r.top + MARGIN + side);
    let (name, lines) = match v.subject() {
        Some(it) => {
            large_picture(l, v, pics, stage)?;
            let n = v.chosen.len();
            if n > 1 {
                (format!("{} selected", count_text(n)), vec![])
            } else {
                let tags: Vec<String> = v.tags_of(v.base(), it).iter().map(|t| t.name()).collect();
                let tags = (!tags.is_empty()).then(|| ("Tags", tags.join(", ")));
                (it.name(), facts(it, l.now).into_iter().chain(tags).collect())
            }
        }
        None => {
            let n = (128.0 * s).ceil() as i32;
            if let Some(p) = pics.own(g, Drawing::Folder, n) {
                p.draw(rt, l.big(stage), 0.0, 1.0)?;
            }
            (v.place.as_ref().map_or(String::new(), Place::name), vec![("Inside", count_text(v.items.len()))])
        }
    };
    let bold = g.font_cut(13.5 * s, 600)?;
    let (left, right, top) = (r.left + MARGIN, r.right - MARGIN, stage.bottom + 14.0);
    let high = 18.0 * line_count(g, &bold, &name, (right - left) * s).clamp(1, 3) as f32;
    paragraph(rt, &bold, &name, l.big(rect(left, top, right, top + high)), 18.0 * s, &ink);
    let small = g.font_cut(11.5 * s, 400)?;
    for (i, (what, value)) in lines.iter().enumerate() {
        let y = top + high + 10.0 + 21.0 * i as f32;
        text(rt, &small, what, l.big(rect(left, y, left + 54.0, y + 20.0)), &soft, Align::Left);
        text(rt, &small, value, l.big(rect(left + 54.0, y, right, y + 20.0)), &ink, Align::Right);
    }
    Ok(())
}

pub fn gallery_of(l: &Look, v: &View, pics: &Pics) -> Result<()> {
    let (rt, s, g, a) = (l.rt, l.s, l.g, v.area());
    large_picture(l, v, pics, v.stage())?;
    if let Some(it) = v.subject() {
        let c = v.caption();
        if v.edit.is_none() {
            text(rt, &g.font_cut(13.5 * s, 600)?, &it.name(), l.big(c), &l.tone(1.0)?, Align::Center);
        }
        let about: Vec<String> = facts(it, l.now).into_iter().filter(|f| f.0 != "Created").map(|f| f.1).collect();
        text(rt, &g.font(11.5 * s, 400)?, &about.join("  ·  "), l.big(rect(c.left, c.bottom, c.right, c.bottom + 18.0)), &l.tone(0.5)?, Align::Center);
    }
    unsafe { rt.FillRectangle(&l.big(rect(a.left, a.top - 0.4, a.right, a.top + 0.4)), &l.tone(0.09)?) };
    let (n, chosen, goal, soft) = (v.picture_size(s), l.selected()?.0, l.accent(0.35)?, l.tone(0.07)?);
    let shown = v.subject().map(|i| &i.rel);
    for i in v.seen() {
        let (it, c) = (&v.items[i], v.out(v.grid().cell(i)));
        let back = match () {
            _ if v.drop == Some(Zone::Item(i)) => Some(&goal),
            _ if v.chosen.has(it) => Some(&chosen),
            _ if shown == Some(&it.rel) => Some(&soft),
            _ => None,
        };
        if let Some(b) = back {
            unsafe { rt.FillRoundedRectangle(&l.round(rect(c.left + 3.0, c.top + 1.0, c.right - 3.0, c.bottom - 1.0), 9.0), b) };
        }
        let (x, y) = (((c.left + c.right) / 2.0 * s - n as f32 / 2.0).round(), ((c.top + c.bottom) / 2.0 * s - n as f32 / 2.0).round());
        picture(l, v, pics, v.base(), it, rect(x, y, x + n as f32, y + n as f32), n)?;
    }
    edit_box(l, v)
}

pub fn tab_bar(l: &Look, v: &View) -> Result<()> {
    let (rt, s) = (l.rt, l.s);
    let hot = |z: Zone| v.hover == Some(z) || v.pressed == Some(z);
    let (ink, soft) = (l.tone(1.0)?, l.tone(0.55)?);
    for (z, r) in v.tab_boxes() {
        match z {
            Zone::Tab(i) => {
                let (here, over) = (i == v.tab, hot(z) || hot(Zone::TabClose(i)));
                let back = if v.drop == Some(z) { Some(l.accent(0.35)?) } else if here { Some(l.tone(0.10)?) } else if over { Some(l.tone(0.05)?) } else { None };
                if let Some(b) = back {
                    unsafe { rt.FillRoundedRectangle(&l.round(rect(r.left + 2.0, r.top, r.right - 2.0, r.bottom), 9.0), &b) };
                }
                let name = v.tab_place(i).map_or(String::new(), Place::name);
                let f = l.g.font_cut(12.0 * s, if here { 600 } else { 400 })?;
                text(rt, &f, &name, l.big(rect(r.left + 24.0, r.top, r.right - 10.0, r.bottom)), if here { &ink } else { &soft }, Align::Center);
                if over || here {
                    let c = rect(r.left + 5.0, r.top + 5.0, r.left + 23.0, r.top + 23.0);
                    if hot(Zone::TabClose(i)) {
                        unsafe { rt.FillRoundedRectangle(&l.round(c, 6.0), &l.tone(0.12)?) };
                    }
                    sign(rt, Sign::Cross, l.big(c), 8.0 * s, &soft)?;
                }
            }
            Zone::NewTab => {
                if hot(z) {
                    unsafe { rt.FillRoundedRectangle(&l.round(r, 8.0), &l.tone(0.07)?) };
                }
                sign(rt, Sign::Plus, l.big(r), 11.0 * s, &soft)?;
            }
            _ => {}
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::folder::tests::{many, some};

    fn centre(r: D2D_RECT_F) -> (f32, f32) {
        ((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0)
    }

    fn columns() -> View {
        let mut v = some();
        v.mode = Mode::Columns;
        v.chosen.click(&v.items, 3, false, false);
        let want = v.follow_choice().unwrap();
        assert_eq!(want, Path::new("C:\\Users\\Me\\Holiday plans"));
        if let Some(n) = &mut v.next {
            (n.items, n.done) = (many(40).items, true);
        }
        v.reveal();
        v
    }

    #[test]
    fn a_chosen_folder_opens_beside_it_and_a_file_does_not() {
        let mut v = columns();
        assert!(v.follow_choice().is_none(), "the same folder is not read again");
        assert!(v.pane(1).is_some() && v.pane(0).is_none());
        v.chosen.click(&v.items, 4, false, false);
        assert!(v.follow_choice().is_none() && v.next.is_none() && v.shows_file_column());
        v.mode = Mode::List;
        v.chosen.click(&v.items, 3, false, false);
        assert!(v.follow_choice().is_none() && v.next.is_none(), "only in columns");
    }

    #[test]
    fn going_into_a_column_and_back_keeps_the_way() {
        let mut v = columns();
        let first = v.items.clone().iter().map(|i| i.rel.clone()).collect::<Vec<_>>();
        assert!(v.advance());
        assert_eq!((v.before.len(), v.items.len(), v.chosen.len()), (1, 40, 0));
        assert_eq!(v.dir(), Some(Path::new("C:\\Users\\Me\\Holiday plans")));
        assert_eq!(v.before[0].open, Some("Holiday plans".into()));
        assert!(v.retreat(0));
        assert_eq!(v.items.iter().map(|i| i.rel.clone()).collect::<Vec<_>>(), first);
        assert_eq!((v.dir(), v.chosen.names()), (Some(Path::new("C:\\Users\\Me")), vec!["Holiday plans".into()]));
        assert_eq!(v.next.as_ref().map(|n| n.items.len()), Some(40), "the folder stays open beside it");
        assert!(!v.retreat(0) && v.advance());
    }

    #[test]
    fn the_mouse_finds_every_column() {
        let mut v = columns();
        let at = |v: &View, z: Zone| {
            let (x, y) = centre(v.place_of(z).unwrap());
            v.zone_at(x, y)
        };
        for z in [Zone::Item(3), Zone::Pane(1, Some(0)), Zone::Pane(1, Some(7))] {
            assert_eq!(at(&v, z), Some(z));
        }
        v.advance();
        for z in [Zone::Item(5), Zone::Pane(0, Some(3))] {
            assert_eq!(at(&v, z), Some(z));
        }
        let (x, y) = centre(v.place_of(Zone::Pane(0, Some(3))).unwrap());
        assert_eq!(v.goal(x, y), Some((crate::explorer::Goal::Dir("C:\\Users\\Me\\Holiday plans".into()), Zone::Pane(0, Some(3)))));
        let (x, y) = centre(v.place_of(Zone::Pane(0, Some(6))).unwrap());
        assert_eq!(v.goal(x, y), Some((crate::explorer::Goal::Dir("C:\\Users\\Me".into()), Zone::Pane(0, None))), "a file takes nothing, its folder does");
    }

    #[test]
    fn the_column_one_is_in_can_always_be_seen() {
        let mut v = columns();
        v.size = LEAST;
        for deep in 1..8 {
            v.chosen.clear();
            v.next = Some(Pane { place: format!("C:\\{deep}").into(), items: many(5).items, done: true, ..Default::default() });
            v.advance();
            v.reveal();
            let (a, r) = (v.area(), v.room());
            assert!(a.left >= r.left && a.right <= r.right, "{deep}: {a:?} {r:?}");
        }
        v.push_across(-5000.0);
        assert_eq!(v.across, 0.0);
        v.retreat(0);
        v.reveal();
        assert_eq!(v.area().left, SIDE);
    }

    #[test]
    fn tabs_keep_what_was_in_them() {
        let mut v = some();
        v.chosen.click(&v.items, 2, false, false);
        v.scroll = 12.0;
        assert!(v.add_tab());
        assert_eq!((v.tabs.len(), v.tab, v.items.len(), v.chosen.len(), v.scroll), (2, 1, 0, 0, 0.0));
        v.place = Some(Place::Dir("D:\\x".into()));
        (v.items, v.mode) = (many(3).items, Mode::Gallery);
        assert_eq!([0, 1].map(|i| v.tab_place(i).unwrap().name()), ["Me", "x"]);
        v.turn_to_tab(0);
        assert_eq!((v.tab, v.items.len(), v.chosen.len(), v.scroll, v.mode), (0, 16, 1, 12.0, Mode::Icons));
        v.turn_to_tab(1);
        assert_eq!((v.items.len(), v.mode), (3, Mode::Gallery));
        assert!(v.close_tab(1) && v.tabs.len() == 1 && v.items.len() == 16);
        assert!(!v.close_tab(0), "the last one is the window");
    }

    #[test]
    fn closing_a_tab_before_this_one_changes_nothing_here() {
        let mut v = some();
        v.add_tab();
        v.add_tab();
        v.place = Some(Place::Dir("D:\\third".into()));
        assert!(v.close_tab(0));
        assert_eq!((v.tab, v.tabs.len(), v.tab_place(1).unwrap().name()), (1, 2, "third".into()));
        while v.add_tab() {}
        assert_eq!(v.tabs.len(), MOST_TABS);
    }

    #[test]
    fn the_gallery_goes_from_left_to_right() {
        let mut v = many(10_000);
        v.mode = Mode::Gallery;
        assert!(v.seen().start == 0 && v.seen().len() < 20);
        assert_eq!(v.subject().unwrap().name(), "file 0.txt");
        assert_eq!(v.chosen.len(), 0, "showing a file does not choose it");
        v.chosen.click(&v.items, 5000, false, false);
        v.scroll = v.reach(5000);
        assert!(v.seen().contains(&5000) && v.subject().unwrap().name() == "file 5000.txt");
        let (x, y) = centre(v.place_of(Zone::Item(5000)).unwrap());
        assert_eq!(v.zone_at(x, y), Some(Zone::Item(5000)));
        assert_eq!((v.step(1, 0), v.step(0, 1)), (Some(5001), Some(5000)));
        let (x, y) = centre(v.stage());
        assert_eq!(v.zone_at(x, y), Some(Zone::Item(5000)), "the large picture is the file");
        v.scroll = v.end();
        assert_eq!(v.seen().end, 10_000);
        let (t, a) = (v.thumb().unwrap(), v.area());
        assert!(t.right <= a.right && t.bottom <= a.bottom && t.top >= a.top);
    }

    #[test]
    fn a_pdf_shows_its_first_page_only_when_it_is_large() {
        let (pdf, photo) = (crate::files::tests::item("a.pdf", 5, 5), crate::files::tests::item("a.jpg", 5, 5));
        let dir = Some(Path::new("C:\\"));
        assert_eq!([crate::pics::wishes(dir, &pdf, 18).len(), crate::pics::wishes(dir, &pdf, 200).len()], [1, 2]);
        let all = large_wishes(dir, &photo, 1024);
        assert_eq!(all.iter().map(|w| w.key.n).collect::<Vec<_>>(), [1024, 256, 256]);
    }
}
