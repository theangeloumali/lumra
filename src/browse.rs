//! Files: a light window for files, for those who like the look. File Explorer stays as it is.
use crate::{
    app::app,
    apps, cfg,
    deeds::{self, Clip, Done, Plan, Thing, Undo, What},
    explorer::{self, Drops, Goal, How, More},
    field::{Did, Field},
    files::*,
    folder::*,
    icons, info,
    menu::{At, Item as Entry},
    own::{self, FILES, Frame, Inside},
    panes::{MOST_TABS, SMALL},
    pace::Pace,
    peek::Peek,
    pics::{Pics, is_image, large_wishes, wishes},
    settings,
    tags::{self, Tag, Tags},
    win::*,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    ffi::OsString,
    path::{Path, PathBuf},
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

/// "Open in Preview" in the menu, for pictures and PDFs. It needs "lumra preview <file>".
const PREVIEW: bool = true;

const LIST: u32 = WM_APP + 21; // the reader has something
const CHANGED: u32 = WM_APP + 22; // something happened in the folder
const IMAGE: u32 = WM_APP + 23;
const DRIVES: u32 = WM_APP + 24;
const TICK: u32 = WM_APP + 25; // the folder is scrolling
const DONE: u32 = WM_APP + 26; // what was asked for was done, or not
const AHEAD: u32 = WM_APP + 27;
const AHEAD_CHANGED: u32 = WM_APP + 28;
// timers
const NOTE: usize = 1;
const AGAIN: usize = 2;
const SEARCH: usize = 3;
const BAND: usize = 4;
const DRAW: usize = 5;
const STICKS: usize = 6;
const AHEAD_AGAIN: usize = 7;

/// What the mouse holds down.
#[derive(Clone, Default)]
struct Press {
    at: (f32, f32),
    item: Option<OsString>, // it was chosen already, so only the end of a click makes it the only one
    grab: bool, // on a file, which can be dragged away
    band: bool,
    thumb: Option<f32>, // where the folder was scrolled to
}

/// What happens when the folder has been read.
#[derive(Default)]
struct Then {
    choose: Vec<OsString>,
    scroll: Option<f32>,
    rename: bool, // a new folder wants a name
}

struct Browse {
    frame: Frame,
    view: RefCell<View>,
    pics: Pics,
    reader: Reader,
    watch: RefCell<Option<Watch>>,
    ahead: Reader,
    ahead_watch: RefCell<Option<Watch>>,
    drives: RefCell<Vec<Drive>>,
    last: Cell<Option<Zone>>,
    then: RefCell<Option<Then>>,
    undo: RefCell<Vec<Undo>>,
    work: Cell<u32>,    // how much Windows is still doing for us
    backs: Cell<u32>,   // how often Ctrl+Z was pressed meanwhile
    backing: Cell<bool>, // the last thing was to take something back
    closing: Cell<bool>, // the window is closed as soon as that is done
    clip: Cell<u32>,    // the number of the clipboard since we cut something
    due: Cell<bool>,    // new pictures will be drawn soon
    asked: Cell<bool>,     // the reader is at work
    stale: Cell<bool>,     // something happened since it began, or while nobody could see it
    read: Cell<Instant>,
    looked: Cell<Option<Instant>>, // at the drives
    press: RefCell<Option<Press>>,
    mouse: Cell<isize>,
    goal: Cell<f32>, // where the scrolling goes
    pace: Pace,
    typed: RefCell<(String, Option<Instant>)>,
    peek: OnceCell<Rc<Peek>>, // Quick Look
    dragged: RefCell<Vec<Thing>>, // on their way out of this window
    more: RefCell<Option<Rc<More>>>, // Windows' own menu, while it is open
}

/// How the last window looked, for the next one.
struct Past {
    mode: Mode,
    sort: Sort,
    size: (f32, f32),
}

impl Past {
    fn read(t: &str) -> Self {
        let c = cfg::Cfg::parse(t);
        let of = |k: &str| c.s(k, "").to_lowercase();
        let by = [By::Name, By::Date, By::Size, By::Kind].into_iter().find(|b| format!("{b:?}").to_lowercase() == of("window.sort")).unwrap_or_default();
        Self {
            mode: Mode::named(&of("window.view")).unwrap_or_default(),
            sort: Sort { by, down: c.b("window.down", false) },
            size: (c.n("window.width", W, LEAST.0, 4000.0), c.n("window.height", H, LEAST.1, 3000.0)),
        }
    }
    fn write(&self) -> String {
        format!("[window]\nview = \"{:?}\"\nsort = \"{:?}\"\ndown = {}\nwidth = {:.0}\nheight = {:.0}\n", self.mode, self.sort.by, self.sort.down, self.size.0, self.size.1)
    }
}

fn past_file() -> PathBuf {
    cfg::dir().join("files-view.txt")
}
fn added_file() -> PathBuf {
    cfg::dir().join("files-sidebar.txt")
}
/// The folders that the user put into the sidebar.
fn added() -> std::io::Result<Vec<PathBuf>> {
    Ok(cfg::text_if_there(&added_file())?.unwrap_or_default().lines().filter(|l| !l.trim().is_empty()).map(Into::into).collect())
}

fn start_place() -> Place {
    let name = app().cfg().s("files.start", "home");
    let all = usual();
    let found = all.iter().find(|u| u.0.eq_ignore_ascii_case(&name)).or(all.first());
    Place::Dir(found.map_or_else(|| "C:\\".into(), |u| u.2.clone()))
}

fn down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k.0 as i32) < 0 }
}

impl Inside for Browse {
    fn frame(&self) -> &Frame {
        &self.frame
    }

    fn render(&self) -> Result<()> {
        let a = app();
        let opened = {
            let mut v = self.view.borrow_mut();
            let opened = v.follow_choice();
            v.reveal();
            let way = v.way();
            if way.len() != v.crumbs.len() || way.iter().zip(&v.crumbs).any(|(w, c)| w.1 != c.to || w.0 != c.name) {
                v.crumbs = measure(&a.gfx, way);
            }
            opened
        };
        if let Some(p) = opened {
            self.read_ahead(p, false);
        }
        let v = self.view.borrow();
        if v.next.is_none() {
            *self.ahead_watch.borrow_mut() = None;
        }
        let n = v.picture_size(a.scale);
        // What one sees comes first, then the page before and the one after it.
        let (seen, near) = (v.seen(), v.near());
        let around = seen.clone().chain(seen.end..near.end).chain(near.start..seen.start);
        let mut all: Vec<_> = around.filter_map(|i| v.items.get(i)).flat_map(|i| wishes(v.base(), i, n)).collect();
        if let Some((i, n)) = v.large(a.scale) {
            all.splice(0..0, large_wishes(v.base(), i, n).into_iter().rev());
        }
        let small = (SMALL * a.scale).ceil() as i32;
        for p in v.before.iter().chain(&v.next) {
            all.extend(p.items[p.seen(v.page())].iter().flat_map(|i| wishes(Some(&p.place), i, small)));
        }
        self.pics.near(all);
        self.frame.surf().draw(|rt| paint(&Look { g: &a.gfx, rt, s: a.scale, light: a.light(), active: self.frame.active.get(), solid: self.frame.solid.get(), now: now() }, &v, &self.pics))?;
        drop(v);
        self.frame.present()
    }

    fn grip(&self, x: f32, y: f32) -> bool {
        y < 52.0 && self.view.borrow().zone_at(x, y).is_none()
    }

    fn settings(&self) {
        let now = Prefs::of(&app().cfg());
        let was = std::mem::replace(&mut self.view.borrow_mut().prefs, now.clone());
        self.sidebar();
        if matches!(self.view.borrow().place, Some(Place::Tag(_))) {
            self.read(true);
        }
        if was.icon != now.icon {
            self.pics.clear();
        }
        if was.hidden != now.hidden {
            self.read_all_again();
        }
        self.view.borrow_mut().hold();
        let _ = self.show();
    }

    fn front(&self) {
        if app().cfg().is_out_of_date() {
            own::read_settings(self);
        }
        let _ = self.render();
        // A stick is not watched, and a folder may have changed while the window was minimised.
        let folder = self.view.borrow().find.is_empty();
        if self.stale.get() || folder && self.watch.borrow().is_none() && self.read.get().elapsed() > Duration::from_secs(2) {
            self.again();
        }
        self.look_at_clip();
        if self.looked.get().is_none_or(|t| t.elapsed() > Duration::from_secs(20)) {
            self.look_at_drives();
        }
    }

    fn resized(&self) {
        let mut v = self.view.borrow_mut();
        // The one in the first line stays there when the number of columns changes.
        let first = v.seen().start;
        let into = v.scroll - v.reach_top(first);
        let was = v.grid().cols;
        v.size = self.frame.size();
        if was != v.grid().cols {
            v.scroll = v.reach_top(first) + into;
        }
        v.hold();
        self.goal.set(v.scroll);
    }
}

impl Browse {
    fn hwnd(&self) -> HWND {
        self.frame.hwnd
    }

    fn timer(&self, id: usize, ms: u32) {
        unsafe { SetTimer(Some(self.hwnd()), id, ms, None) };
    }

    fn show(&self) -> Result<()> {
        app().tint(&self.frame.glass)?;
        self.render()
    }

    /// Says something at the bottom for a moment.
    fn say(&self, t: &str) {
        self.view.borrow_mut().note = Some(t.into());
        self.timer(NOTE, 2500 + 45 * t.chars().count() as u32);
        let _ = self.render();
    }

    fn spot(&self) -> Option<Spot> {
        let v = self.view.borrow();
        Some(Spot { place: v.place.clone()?, scroll: v.scroll, chosen: v.chosen.names() })
    }

    /// Goes to another place and remembers this one.
    fn go(&self, to: Place) {
        let now = self.spot();
        if let Some(n) = now.filter(|n| n.place != to) {
            self.view.borrow_mut().history.leave(n);
        }
        self.enter(to, vec![], None);
    }

    fn back(&self, forward: bool) {
        let Some(now) = self.spot() else { return };
        let next = self.view.borrow_mut().history.step(now, forward);
        if let Some(s) = next {
            self.enter(s.place, s.chosen, Some(s.scroll));
        }
    }

    /// To the folder around this one, where this one is chosen.
    fn up(&self) {
        let parents = self.view.borrow().before.len();
        if parents > 0 {
            return self.out_to(parents - 1);
        }
        let Some(now) = self.spot() else { return };
        if let Some(up) = now.place.up() {
            let one = now.place.dir().and_then(Path::file_name).map(Into::into);
            self.view.borrow_mut().history.leave(now);
            self.enter(up, one.into_iter().collect(), None);
        }
    }

    fn enter(&self, to: Place, choose: Vec<OsString>, scroll: Option<f32>) {
        {
            let mut v = self.view.borrow_mut();
            (v.items, v.done, v.trouble, v.scroll) = (vec![], false, None, 0.0);
            v.chosen.clear();
            v.only_this_folder();
            v.find = Default::default();
            (v.finding, v.edit, v.band, v.free) = (false, None, None, None);
            v.place = Some(to);
        }
        self.arrive();
        *self.then.borrow_mut() = Some(Then { choose, scroll, rename: false });
        self.read(false);
        self.free();
        let _ = self.render();
    }

    fn arrive(&self) {
        let name = {
            let mut v = self.view.borrow_mut();
            v.can = (v.history.can(false), v.history.can(true));
            v.hold();
            self.goal.set(v.scroll);
            v.place.as_ref().map_or(String::new(), Place::name)
        };
        let _ = unsafe { SetWindowTextW(self.hwnd(), &HSTRING::from(name)) };
        self.close_peek();
        self.pace.set(false);
        *self.press.borrow_mut() = None;
        *self.watch.borrow_mut() = None;
        *self.then.borrow_mut() = None;
    }

    fn read_ahead(&self, p: PathBuf, quiet: bool) {
        let v = self.view.borrow();
        self.ahead.ask(Ask { place: Place::Dir(p), find: String::new(), hidden: v.prefs.hidden, sort: v.sort, quiet });
    }

    fn read_all_again(&self) {
        self.read(true);
        let next = self.view.borrow().next.as_ref().map(|n| n.place.clone());
        if let Some(p) = next {
            self.read_ahead(p, true);
        }
    }

    fn arrived_ahead(&self, l: List) {
        if l.turn != self.ahead.now() {
            return;
        }
        if let Some(n) = &mut self.view.borrow_mut().next {
            (n.items, n.done, n.trouble) = (l.items, l.done, l.trouble);
        }
        if l.done {
            *self.ahead_watch.borrow_mut() = l.watch;
        }
        let _ = self.render();
    }

    fn show_again(&self) {
        self.arrive();
        self.read_all_again();
        self.free();
        let _ = self.render();
    }

    fn into_next(&self, choose_first: bool) {
        {
            let v = &mut *self.view.borrow_mut();
            if !v.advance() {
                return;
            }
            if choose_first {
                v.chosen.click(&v.items, 0, false, false);
            }
        }
        self.show_again();
    }

    fn out_to(&self, k: usize) {
        if self.view.borrow_mut().retreat(k) {
            self.show_again();
        }
    }

    fn pressed_zone(&self, x: f32, y: f32) -> Option<Zone> {
        let z = self.view.borrow().zone_at(x, y);
        let Some(Zone::Pane(k, i)) = z else { return z };
        if k < self.view.borrow().before.len() { self.out_to(k) } else { self.into_next(false) }
        Some(i.map_or(Zone::Blank, Zone::Item))
    }

    fn new_tab(&self, to: Place) {
        self.renamed(false);
        let room = self.view.borrow_mut().add_tab();
        if room { self.enter(to, vec![], None) } else { self.say(&format!("Not more than {MOST_TABS} tabs.")) }
    }

    fn turn_to_tab(&self, i: usize) {
        self.renamed(false);
        self.view.borrow_mut().turn_to_tab(i);
        self.show_again();
    }

    fn next_tab(&self, back: bool) {
        let (now, n) = (self.view.borrow().tab, self.view.borrow().tabs.len());
        if n > 1 {
            self.turn_to_tab((now + if back { n - 1 } else { 1 }) % n);
        }
    }

    fn close_tab(self: &Rc<Self>, i: usize) {
        self.renamed(false);
        let closed = self.view.borrow_mut().close_tab(i);
        if closed { self.show_again() } else { self.run(Zone::Close) }
    }

    fn open_beside(&self, p: PathBuf) {
        let tabs = self.view.borrow().prefs.tabs;
        if tabs { self.new_tab(Place::Dir(p)) } else { window(Some(&p)) }
    }

    fn prefer(&self, key: &str, on: bool) {
        match cfg::set("files", key, if on { "true" } else { "false" }) {
            Ok(()) => own::read_settings(self),
            Err(_) => self.say("The settings file cannot be written right now."),
        }
    }

    /// Reads the folder, or searches in it. `quiet` leaves what is shown until all is there.
    fn read(&self, quiet: bool) {
        let v = self.view.borrow();
        let Some(place) = v.place.clone() else { return };
        self.asked.set(true);
        self.stale.set(false);
        self.read.set(Instant::now());
        self.reader.ask(Ask { place, find: v.find.text(), hidden: v.prefs.hidden, sort: v.sort, quiet });
    }

    /// Something happened in the folder. A large one that changes all the time is not read all the time.
    fn again(&self) {
        if self.asked.get() || unsafe { IsIconic(self.hwnd()) }.as_bool() {
            self.stale.set(true);
            return;
        }
        let rest = Duration::from_millis(200 + self.view.borrow().items.len() as u64 / 10);
        match rest.checked_sub(self.read.get().elapsed()) {
            Some(d) if !d.is_zero() => self.timer(AGAIN, d.as_millis() as u32 + 1),
            _ => self.read(true),
        }
    }

    fn arrived(&self, l: List) {
        if l.turn != self.reader.now() {
            return;
        }
        {
            let mut v = self.view.borrow_mut();
            let old = std::mem::replace(&mut v.items, l.items);
            (v.done, v.trouble) = (l.done, l.trouble);
            if l.done {
                let v = &mut *v;
                v.chosen.keep(&old, &v.items);
                if v.edit.as_ref().is_some_and(|e| e.tag.is_none() && !v.items.iter().any(|i| i.rel == e.rel)) {
                    v.edit = None;
                }
            }
            v.hold();
        }
        if l.done {
            self.asked.set(false);
            *self.watch.borrow_mut() = l.watch;
            self.choose_then();
            if self.stale.get() {
                self.again();
            }
        }
        let v = self.view.borrow();
        self.goal.set(self.goal.get().clamp(0.0, v.end()));
        drop(v);
        let _ = self.render();
    }

    fn choose_then(&self) {
        let Some(t) = self.then.borrow_mut().take() else { return };
        let mut v = self.view.borrow_mut();
        let all: std::collections::HashSet<&OsString> = v.items.iter().map(|i| &i.rel).collect();
        let here: Vec<OsString> = t.choose.into_iter().filter(|n| all.contains(n)).collect();
        if t.rename && here.len() == 1 && v.edit.is_none() {
            v.edit = Some(Edit { field: Field::name(&here[0].to_string_lossy(), true), rel: here[0].clone(), tag: None });
        }
        if !here.is_empty() {
            v.chosen.only(here);
        }
        if let Some(s) = t.scroll {
            v.scroll = s.clamp(0.0, v.end());
        } else if let Some(i) = v.chosen.at(&v.items) {
            v.scroll = v.reach(i);
        }
        self.goal.set(v.scroll);
    }

    /// Draws new pictures of files, several at once when they come fast.
    fn soon(&self) {
        if !self.due.replace(true) {
            self.timer(DRAW, 30);
        }
    }

    /// Looks at the drives beside the window. One in the network can take long.
    fn look_at_drives(&self) {
        self.looked.set(Some(Instant::now()));
        let to = self.hwnd().0 as isize;
        std::thread::spawn(move || {
            if tags::follow().unwrap_or(false) {
                own::tell_settings();
            }
            let all = Box::into_raw(Box::new(drives()));
            if unsafe { PostMessageW(Some(HWND(to as *mut _)), DRIVES, WPARAM(0), LPARAM(all as isize)) }.is_err() {
                drop(unsafe { Box::from_raw(all) });
            }
        });
    }

    fn sidebar(&self) {
        let cloud = known(&FOLDERID_SkyDrive);
        let mut v = self.view.borrow_mut();
        if let Ok(t) = Tags::shown(&app().cfg()) {
            v.tags = t;
        }
        v.side = sidebar(&v.usual, &added().unwrap_or_default(), cloud.as_deref(), &self.drives.borrow(), &v.tags.used(), &v.prefs.not_in_sidebar);
        v.hover = None;
        v.hold();
        drop(v);
        self.free();
    }

    /// The free space of the drive one is on.
    fn free(&self) {
        let mut v = self.view.borrow_mut();
        let root = v.dir().and_then(|d| d.ancestors().last()).map(Path::to_path_buf);
        v.free = root.and_then(|r| self.drives.borrow().iter().find(|d| same(&d.root, &r))?.free);
    }

    fn set_mode(&self, m: Mode) {
        let mut v = self.view.borrow_mut();
        if v.mode == m {
            return;
        }
        let first = v.chosen.at(&v.items).unwrap_or(v.seen().start);
        v.only_this_folder();
        v.revealed_for = Default::default();
        v.mode = m;
        v.scroll = 0.0;
        v.scroll = v.reach(first);
        self.goal.set(v.scroll);
        drop(v);
        self.pics.clear();
        self.keep_look();
        let _ = self.render();
    }

    fn set_sort(&self, by: By) {
        {
            let mut v = self.view.borrow_mut();
            // Dates and sizes are more useful from the top.
            v.sort = if v.sort.by == by { Sort { by, down: !v.sort.down } } else { Sort { by, down: matches!(by, By::Date | By::Size) } };
            let v = &mut *v;
            arrange(&mut v.items, v.sort);
            for p in v.before.iter_mut().chain(&mut v.next) {
                arrange(&mut p.items, v.sort);
            }
        }
        if self.asked.get() {
            self.read(true); // what is still on its way would come in the old order
        }
        self.keep_look();
        let _ = self.render();
    }

    fn toggle_hidden(&self) {
        let on = !self.view.borrow().prefs.hidden;
        self.prefer("hidden", on);
        self.say(if on { "Hidden files are shown." } else { "Hidden files are not shown." });
    }

    fn toggle_path_bar(&self) {
        let on = !self.view.borrow().prefs.path_bar;
        self.prefer("path_bar", on);
    }

    fn toggle_preview(&self) {
        let on = !self.view.borrow().prefs.preview;
        self.prefer("preview", on);
    }

    fn keep_look(&self) {
        let v = self.view.borrow();
        let _ = std::fs::write(past_file(), Past { mode: v.mode, sort: v.sort, size: v.size }.write());
    }

    /// Scrolls there on a short, soft way.
    fn scroll_to(&self, y: f32) {
        self.goal.set(y.clamp(0.0, self.view.borrow().end()));
        self.pace.set(true);
    }

    fn tick(&self) {
        let (now, goal) = (self.view.borrow().scroll, self.goal.get());
        let next = now + (goal - now) * 0.38;
        let there = (goal - next).abs() < 0.6;
        self.view.borrow_mut().scroll = if there { goal } else { next };
        if there {
            self.pace.set(false);
        }
        let _ = self.render();
        self.pace.done();
    }

    fn see(&self, i: usize) {
        let y = self.view.borrow().reach(i);
        self.pace.set(false);
        self.goal.set(y);
        self.view.borrow_mut().scroll = y;
        let _ = self.render();
    }

    /// Opens what is chosen: one folder here, more in windows of their own, everything else with its program.
    fn open(&self) {
        let (place, picked) = {
            let v = self.view.borrow();
            let Some(p) = v.place.clone() else { return };
            (p, v.chosen.of(&v.items).cloned().collect::<Vec<_>>())
        };
        let Some(dir) = place.base() else {
            for i in picked.iter().take(10) {
                let id = i.rel.to_string_lossy();
                if !deeds::only_told(&format!("Open {id}")) {
                    apps::open(&id);
                }
            }
            return;
        };
        if picked.len() > 20 {
            return self.say("Not more than 20 at once.");
        }
        let (dirs, files): (Vec<_>, Vec<_>) = picked.iter().partition(|i| i.dir);
        match &dirs[..] {
            [_] if files.is_empty() && self.view.borrow().next.is_some() => return self.into_next(true),
            [one] if files.is_empty() => return self.go(Place::Dir(dir.join(&one.rel))),
            all => all.iter().for_each(|d| self.open_beside(dir.join(&d.rel))),
        }
        if !files.is_empty() {
            deeds::open(files.iter().map(|f| dir.join(&f.rel)).collect());
        }
    }

    fn go_side(&self, i: usize) {
        let l = self.view.borrow().side.get(i).cloned();
        match l {
            Some(Line { to: Some(p), .. }) => self.go(p),
            Some(_) if !deeds::only_told("Open the Recycle Bin") => apps::open("shell:RecycleBinFolder"),
            _ => {}
        }
    }

    /// What is chosen, as it was when it was read. The plan compares it with what is there when it is carried out.
    fn picked(&self) -> Vec<Thing> {
        let v = self.view.borrow();
        let Some(dir) = v.base() else { return vec![] };
        v.chosen.of(&v.items).map(|i| Thing { path: dir.join(&i.rel), dir: i.dir, born: i.born }).collect()
    }

    fn dir(&self) -> Option<PathBuf> {
        self.view.borrow().dir().map(Into::into)
    }

    /// Everything that changes files begins here.
    fn act(&self, plan: impl FnOnce() -> Plan + Send + 'static, cut: bool) {
        self.work.set(self.work.get() + 1);
        self.backing.set(false);
        deeds::start(self.hwnd(), DONE, plan, cut);
    }

    fn act_on_picked(&self, what: What) {
        let things = self.picked();
        if !things.is_empty() {
            self.act(move || Plan { what, things }, false);
        }
    }

    fn done(&self, d: Done) {
        self.work.set(self.work.get().saturating_sub(1));
        if self.closing.get() {
            if self.work.get() == 0 {
                unsafe { PostQuitMessage(0) };
            }
            return;
        }
        if d.cut && deeds::clip_number() == self.clip.get() {
            deeds::drop_clip(self.hwnd());
        }
        self.look_at_clip();
        if d.undo.is_none() && !self.backing.get() {
            self.backs.set(0); // it did not work, and Ctrl+Z was not meant for what came before it
        }
        if let Some(u) = d.undo {
            let mut all = self.undo.borrow_mut();
            all.push(u);
            if all.len() > 10 {
                all.remove(0);
            }
        }
        if let Some(dir) = self.dir() {
            let here = d.made.iter().filter(|p| p.parent().is_some_and(|p| same(p, &dir))).filter_map(|p| p.file_name()).map(Into::into).collect();
            *self.then.borrow_mut() = Some(Then { choose: here, scroll: Some(self.view.borrow().scroll).filter(|_| d.made.is_empty()), rename: d.folder });
        }
        self.read(true);
        self.look_at_drives();
        if let Some(t) = d.trouble {
            self.say(&t);
        }
        if self.work.get() == 0 && self.backs.get() > 0 {
            self.backs.set(self.backs.get() - 1);
            self.take_back();
        }
    }

    fn new_folder(&self) {
        if let Some(d) = self.dir() {
            self.act(move || Plan { what: What::Folder(d), things: vec![] }, false);
        }
    }

    fn copy(&self, cut: bool) {
        let paths: Vec<PathBuf> = self.picked().into_iter().map(|t| t.path).collect();
        if paths.is_empty() {
            return;
        }
        self.view.borrow_mut().cut = if cut { paths.iter().cloned().collect() } else { Default::default() };
        self.clip.set(deeds::put(self.hwnd(), &Clip { paths, cut }));
        let _ = self.render();
    }

    fn paste(&self) {
        self.look_at_clip();
        let (Some(dir), Some(c)) = (self.dir(), deeds::take(self.hwnd())) else { return };
        self.clip.set(deeds::clip_number());
        let what = if c.cut { What::Move(dir) } else { What::Copy(dir) };
        self.act(move || Plan { what, things: deeds::things(c.paths) }, c.cut);
    }

    /// Something else is on the clipboard, so what was cut here stays where it is.
    fn look_at_clip(&self) {
        let cut = !self.view.borrow().cut.is_empty();
        if cut && deeds::clip_number() != self.clip.get() {
            self.view.borrow_mut().cut.clear();
            let _ = self.render();
        }
    }

    /// Ctrl+Z means what was done last. That is on the list only when Windows is done with it, so this waits for it.
    /// Otherwise it would take back something from before.
    fn take_back(&self) {
        if self.work.get() > 0 {
            return self.backs.set(self.backs.get() + 1);
        }
        let last = self.undo.borrow_mut().pop();
        match last {
            Some(u) => {
                self.act(move || u.plan, false);
                self.backing.set(true);
            }
            None => self.say("There is nothing to undo."),
        }
    }

    /// Writes the name of the one that is chosen anew.
    fn rename(&self) {
        {
            let mut v = self.view.borrow_mut();
            let one = v.chosen.of(&v.items).next().filter(|_| v.chosen.len() == 1).map(|i| (i.rel.clone(), i.name(), i.dir));
            let (Some((rel, name, dir)), Some(_)) = (one, v.base()) else { return };
            v.edit = Some(Edit { field: Field::name(&name, dir), rel, tag: None });
            v.finding = false;
        }
        let at = self.view.borrow().chosen.at(&self.view.borrow().items);
        match at {
            Some(i) => self.see(i),
            None => drop(self.render()),
        }
    }

    /// Ends the writing of a name. A name that Windows does not take can be corrected, unless one went on to something else.
    fn renamed(&self, stay: bool) {
        let Some(e) = self.view.borrow().edit.clone() else { return };
        if let Some(t) = e.tag {
            self.view.borrow_mut().edit = None;
            return match t.rename(&e.field.text()) {
                Ok(()) => own::tell_settings(),
                Err(_) => self.say("The settings cannot be changed right now."),
            };
        }
        let (old, new) = (Path::new(&e.rel).file_name().unwrap_or_default().to_os_string(), e.field.text());
        let good = deeds::good_name(&new);
        if let (Err(t), true) = (&good, stay) {
            return self.say(t);
        }
        let thing = {
            let mut v = self.view.borrow_mut();
            v.edit = None;
            v.items.iter().find(|i| i.rel == e.rel).zip(v.base()).map(|(i, d)| Thing { path: d.join(&i.rel), dir: i.dir, born: i.born })
        };
        match (good, thing) {
            (Ok(n), Some(t)) if n != old => self.act(move || Plan { what: What::Rename(n), things: vec![t] }, false),
            (Err(t), _) => self.say(t),
            _ => {}
        }
        let _ = self.render();
    }

    /// Puts a folder into the sidebar, or takes it out again.
    fn favourite(&self, p: &Path, on: bool) {
        let Ok(mut all) = added() else { return self.say("The list of folders cannot be read right now") };
        all.retain(|a| !same(a, p));
        if on && !self.view.borrow().usual.iter().any(|u| same(&u.2, p)) {
            all.push(p.into());
        }
        let _ = std::fs::write(added_file(), all.iter().map(|p| format!("{}\n", p.display())).collect::<String>());
        self.sidebar();
        let _ = self.render();
    }

    fn name_tag(&self, tag: Tag) {
        {
            let mut v = self.view.borrow_mut();
            v.edit = Some(Edit { field: Field::name(&tag.name(), true), rel: OsString::new(), tag: Some(tag) });
            v.finding = false;
        }
        let _ = self.render();
    }

    fn tag_menu(self: &Rc<Self>) {
        let was: Vec<PathBuf> = self.picked().into_iter().map(|t| t.path).collect();
        let v = self.view.borrow();
        let one = |t: &Tag| {
            let (me, was, t) = (self.clone(), was.clone(), *t);
            let on = v.tags.all_have(&was, t);
            let turn = move || match tags::turn(&was, t) {
                Ok(()) => own::tell_settings(),
                Err(_) => me.say("The list of tags cannot be changed right now."),
            };
            Entry::new(&t.name(), turn).check(on).dot(t.colour())
        };
        let mut m: Vec<Entry> = v.prefs.offered.iter().map(one).collect();
        m.push(Entry::line());
        m.push(Entry::new("Choose Tags...", || settings::open(settings::FILES)));
        drop(v);
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        let _ = app().menu().show(At::Below(p.x, p.y), m);
    }

    fn info(&self) {
        let picked = self.picked();
        if picked.len() > 10 {
            return self.say("Not more than 10 at once.");
        }
        picked.iter().for_each(|t| info::open(&t.path));
        if let Some(d) = self.dir().filter(|_| picked.is_empty()) {
            info::open(&d);
        }
    }

    /// The menu of the right button.
    fn menu(self: &Rc<Self>, z: Option<Zone>, at: At) {
        // The folder can change while the menu is open, and with it what is chosen. Then nothing is done.
        let was = Rc::new(self.picked());
        let e = |label: &str, key: &str, f: fn(&Rc<Self>)| {
            let (me, was) = (self.clone(), was.clone());
            Entry::new(label, move || if me.picked() == *was { f(&me) } else { me.say("What you chose has changed, so nothing was done.") }).detail(key)
        };
        let v = self.view.borrow();
        let mut m = vec![];
        match z {
            Some(Zone::Side(i)) => {
                let Some(line) = v.side.get(i).cloned() else { return };
                let me = self.clone();
                if let Some(Place::Dir(p)) = &line.to {
                    let (tab, other) = (p.clone(), p.clone());
                    if v.prefs.tabs {
                        let me = self.clone();
                        m.push(Entry::new("Open in New Tab", move || me.new_tab(Place::Dir(tab.clone()))));
                    }
                    m.push(Entry::new("Open in New Window", move || window(Some(&other))));
                    m.push(Entry::line());
                }
                if let Some(t) = line.tag() {
                    m.push(Entry::new("Rename Tag...", move || me.name_tag(t)));
                    m.push(Entry::new("Choose Tags...", || settings::open(settings::FILES)));
                    drop(v);
                    let _ = app().menu().show(at, m);
                    return;
                }
                let hidden = crate::game::turned(v.prefs.not_in_sidebar.clone(), &line.key());
                match line.to {
                    Some(Place::Dir(p)) if line.own => m.push(Entry::new("Remove from Sidebar", move || me.favourite(&p, false))),
                    _ => m.push(Entry::new("Hide from Sidebar", move || {
                        if cfg::set("files", "sidebar_hide", &cfg::written(&hidden)).is_ok() {
                            own::read_settings(&*me);
                        }
                    })),
                }
                m.push(Entry::new("Choose What Is Here...", || settings::open(settings::FILES)));
            }
            Some(Zone::Item(_)) if v.base().is_none() => m.push(e("Open", "Enter", |me| me.open())),
            Some(Zone::Item(_)) => {
                let one = v.chosen.of(&v.items).next().filter(|_| v.chosen.len() == 1);
                m.push(e("Open", "Enter", |me| me.open()));
                m.push(e("Quick Look", "Space", |me| me.peek()));
                m.push(e("Get Info", "Ctrl+I", |me| me.info()));
                m.push(e("Tags...", "", |me| me.tag_menu()));
                if PREVIEW && one.is_some_and(|i| is_image(i) || i.ending() == "pdf") {
                    m.push(e("Open in Preview", "", |me| if let Some(t) = me.picked().first() { preview(&t.path) }));
                }
                if one.is_some_and(|i| i.dir) {
                    if v.prefs.tabs {
                        m.push(e("Open in New Tab", "", |me| if let Some(t) = me.picked().first() { me.new_tab(Place::Dir(t.path.clone())) }));
                    }
                    m.push(e("Open in New Window", "", |me| if let Some(t) = me.picked().first() { window(Some(&t.path)) }));
                    m.push(e("Add to Sidebar", "", |me| if let Some(t) = me.picked().first() { me.favourite(&t.path, true) }));
                }
                m.push(Entry::line());
                m.push(e("Move to Trash", "Del", |me| me.act_on_picked(What::Bin)));
                m.push(Entry::line());
                if one.is_some() {
                    m.push(e("Rename", "F2", |me| me.rename()));
                }
                m.push(e("Duplicate", "Ctrl+D", |me| me.duplicate()));
                m.push(e("Cut", "Ctrl+X", |me| me.copy(true)));
                m.push(e("Copy", "Ctrl+C", |me| me.copy(false)));
                m.push(e("Copy as Path", "", |me| {
                    let all: Vec<String> = me.picked().iter().map(|t| t.path.display().to_string()).collect();
                    deeds::text_clip(me.hwnd(), &all.join("\r\n"));
                }));
                m.push(Entry::line());
                if one.is_some() {
                    m.push(e("Show in File Explorer", "", |me| if let Some(t) = me.picked().first() { deeds::reveal(&t.path) }));
                    m.push(e("Properties", "", |me| if let Some(t) = me.picked().first() { deeds::properties(me.hwnd(), &t.path) }));
                }
                m.push(e("More...", "", |me| me.more()));
            }
            Some(Zone::Blank) if v.dir().is_some() => {
                m.push(e("New Folder", "Ctrl+Shift+N", |me| me.new_folder()));
                m.push(e("Get Info", "Ctrl+I", |me| me.info()));
                if deeds::has_clip() {
                    m.push(e("Paste", "Ctrl+V", |me| me.paste()));
                }
                if let Some(u) = self.undo.borrow().last().filter(|_| self.work.get() == 0) {
                    m.push(e(&format!("Undo {}", u.name), "Ctrl+Z", |me| me.take_back()));
                }
                m.push(Entry::line());
                m.push(e("Show Hidden Files", "Ctrl+H", |me| me.toggle_hidden()).check(v.prefs.hidden));
                m.push(e("Show Preview", "Ctrl+Shift+P", |me| me.toggle_preview()).check(v.prefs.preview));
                m.push(e("Show Path Bar", "", |me| me.toggle_path_bar()).check(v.prefs.path_bar));
                m.push(Entry::new("Files Settings...", || settings::open(settings::FILES)));
                m.push(Entry::line());
                m.push(e("Open in File Explorer", "", |me| if let Some(d) = me.dir() { deeds::in_explorer(&d) }));
                m.push(e("Properties", "", |me| if let Some(d) = me.dir() { deeds::properties(me.hwnd(), &d) }));
            }
            _ => return,
        }
        drop(v);
        let _ = app().menu().show(at, m);
    }

    /// Windows' own menu, with what other programs add to it. What we do ourselves stays with us, above all deleting.
    fn more(&self) {
        let was = self.picked();
        let Ok(m) = More::new(was.iter().map(|t| t.path.clone()).collect()) else { return self.say("Windows has no menu for this.") };
        let m = Rc::new(m);
        let mut p = POINT::default();
        let _ = unsafe { (GetCursorPos(&mut p), SetForegroundWindow(self.hwnd())) };
        *self.more.borrow_mut() = Some(m.clone());
        let r = m.choose(self.hwnd(), p.x, p.y, down(VK_SHIFT));
        *self.more.borrow_mut() = None;
        let Some((n, word)) = r else { return };
        if self.picked() != was {
            return self.say("What you chose has changed, so nothing was done.");
        }
        match word.as_str() {
            "delete" => self.act_on_picked(What::Bin),
            "cut" | "copy" => self.copy(word == "cut"),
            "rename" => self.rename(),
            _ => m.run(self.hwnd(), (n, &word), p.x, p.y),
        }
    }

    /// Lets the user drag what is chosen out of the window, or to another place in it.
    fn drag_out(&self) {
        *self.press.borrow_mut() = None;
        self.view.borrow_mut().pressed = None;
        let _ = unsafe { ReleaseCapture() };
        let things = self.picked();
        let paths: Vec<PathBuf> = things.iter().map(|t| t.path.clone()).collect();
        if paths.is_empty() || !deeds::may_drag(&paths) {
            return;
        }
        self.close_peek();
        *self.dragged.borrow_mut() = things;
        let _ = explorer::drag(self.hwnd(), &paths);
        self.dragged.borrow_mut().clear();
        let _ = self.render();
    }

    /// Files were let go here.
    fn take_in(&self, files: Vec<PathBuf>, to: Goal, how: How) {
        let what = match (to, how) {
            (Goal::Sidebar, _) => {
                let dirs: Vec<_> = files.iter().filter(|f| f.is_dir()).collect();
                if dirs.is_empty() {
                    self.say("Only folders can be kept in the sidebar.");
                }
                return dirs.into_iter().for_each(|d| self.favourite(d, true));
            }
            (Goal::Bin, _) => What::Bin,
            (Goal::Dir(d), How::Copy) => What::Copy(d),
            (Goal::Dir(d), _) => What::Move(d),
        };
        // Our own ones must still be what they were when the user took them.
        let ours = self.dragged.borrow().clone();
        let ours = Some(ours).filter(|o| o.len() == files.len() && o.iter().all(|t| files.contains(&t.path)));
        // Programs for archives delete their files as soon as we say that we are done with them.
        let wait = files.iter().any(|f| inside_by_any_name(f, &std::env::temp_dir()));
        let before = self.work.get();
        self.act(move || Plan { what, things: ours.unwrap_or_else(|| deeds::things(files)) }, false);
        let mut m = MSG::default();
        while wait && self.work.get() > before {
            unsafe {
                if !GetMessageW(&mut m, None, 0, 0).as_bool() {
                    return PostQuitMessage(0);
                }
                let _ = TranslateMessage(&m);
                DispatchMessageW(&m);
            }
        }
    }

    fn duplicate(&self) {
        if let Some(d) = self.dir() {
            // Something that was found lies in a folder of its own, and its copy belongs there.
            let mut all = self.picked();
            let to = all.first().and_then(|t| t.path.parent()).map_or(d, Into::into);
            all.retain(|t| t.path.parent().is_some_and(|p| same(p, &to)));
            self.act(move || Plan { what: What::Copy(to), things: all }, false);
        }
    }

    /// Where on the screen the lower left corner of a button is.
    fn below(&self, z: Zone) -> At {
        let (s, p) = (app().scale, self.frame.corner());
        let r = self.view.borrow().place_of(z).unwrap_or_default();
        At::Below(p.0 + (r.left * s) as i32, p.1 + ((r.bottom + 6.0) * s) as i32)
    }

    fn sort_menu(self: &Rc<Self>) -> Vec<Entry> {
        let now = self.view.borrow().sort;
        let one = |(by, name): (By, &str)| {
            let me = self.clone();
            Entry::new(name, move || me.set_sort(by)).check(now.by == by).detail(if now.by != by { "" } else if now.down { "Down" } else { "Up" })
        };
        By::ALL.into_iter().map(one).collect()
    }

    /// A press on one of the parts that are no files.
    fn run(self: &Rc<Self>, z: Zone) {
        match z {
            Zone::Close => unsafe { let _ = PostMessageW(Some(self.hwnd()), WM_CLOSE, WPARAM(0), LPARAM(0)); },
            Zone::Mini => own::minimise(&**self),
            Zone::Zoom => self.frame.zoom(),
            Zone::Back => self.back(false),
            Zone::Forward => self.back(true),
            Zone::Mode(m) => self.set_mode(m),
            Zone::Sort => drop(app().menu().show(self.below(z), self.sort_menu())),
            Zone::Clear => self.search(false),
            Zone::Side(i) => self.go_side(i),
            Zone::Head(by) => self.set_sort(by),
            Zone::Crumb(i) => {
                let c = self.view.borrow().crumbs.get(i).cloned();
                if let Some(c) = c.filter(|c| c.dir) {
                    self.go(c.to);
                }
            }
            Zone::Tab(i) => self.turn_to_tab(i),
            Zone::TabClose(i) => self.close_tab(i),
            Zone::NewTab => self.new_tab(start_place()),
            Zone::Find | Zone::Item(_) | Zone::Pane(..) | Zone::Blank | Zone::Thumb => {}
        }
    }

    /// Goes into the search, or ends it.
    fn search(&self, on: bool) {
        let had = !self.view.borrow().find.is_empty();
        {
            let mut v = self.view.borrow_mut();
            v.finding = on;
            v.edit = None;
            if on {
                v.find.all();
            } else {
                v.find = Default::default();
            }
        }
        if had && !on {
            self.find_now();
        }
        let _ = self.render();
    }

    /// Asks again, with the words that are there now.
    fn find_now(&self) {
        let _ = unsafe { KillTimer(Some(self.hwnd()), SEARCH) };
        {
            let mut v = self.view.borrow_mut();
            (v.items, v.done, v.trouble, v.scroll) = (vec![], false, None, 0.0);
            v.chosen.clear();
            v.only_this_folder();
        }
        self.pace.set(false);
        self.goal.set(0.0);
        *self.watch.borrow_mut() = None;
        self.read(false);
        let _ = self.render();
    }

    /// The text of the search is another one.
    fn searched(&self) {
        self.timer(SEARCH, 180); // not for each letter of a fast typist
        let _ = self.render();
    }

    /// The next letter belongs to the ones before it.
    fn typing(&self) -> bool {
        self.typed.borrow().1.is_some_and(|t| t.elapsed() < Duration::from_millis(1000))
    }

    /// Letters typed one after the other lead to the name that begins with them.
    fn jump(&self, c: char) {
        if !self.typing() {
            if c == ' ' {
                return;
            }
            self.typed.borrow_mut().0.clear();
        }
        let mut t = self.typed.borrow_mut();
        t.0.push(c);
        t.1 = Some(Instant::now());
        let to = {
            let v = self.view.borrow();
            jump(&v.items, &t.0, v.chosen.at(&v.items))
        };
        if let Some(i) = to {
            self.pick(i, false);
        }
    }

    fn pick(&self, i: usize, shift: bool) {
        {
            let v = &mut *self.view.borrow_mut();
            v.chosen.click(&v.items, i, false, shift);
        }
        self.see(i);
        self.peek_on();
    }

    /// Quick Look on or off.
    fn peek(&self) {
        if self.peek.get().is_some_and(|p| p.open.get()) {
            return self.close_peek();
        }
        if self.peek.get().is_none() {
            let Ok(p) = Peek::new(self.hwnd()) else { return };
            let _ = self.peek.set(p);
        }
        self.look();
    }

    /// While it is open, it shows what is chosen.
    fn peek_on(&self) {
        if self.peek.get().is_some_and(|p| p.open.get()) {
            self.look();
        }
    }

    fn look(&self) {
        let one = {
            let v = self.view.borrow();
            v.chosen.at(&v.items).and_then(|i| v.items.get(i)).filter(|i| v.chosen.has(i)).or_else(|| v.chosen.of(&v.items).next()).cloned()
        };
        match (one, self.peek.get()) {
            (Some(i), Some(p)) => {
                let base = self.view.borrow().base().map(Path::to_path_buf);
                let _ = p.show(base.as_deref(), &i);
            }
            _ => self.close_peek(),
        }
    }

    fn close_peek(&self) {
        if let Some(p) = self.peek.get() {
            p.close();
        }
    }

    fn arrow(&self, dx: i32, dy: i32, shift: bool) {
        let to = self.view.borrow().step(dx, dy);
        if let Some(i) = to {
            self.pick(i, shift);
        }
    }

    fn page(&self) -> i32 {
        let v = self.view.borrow();
        let r = v.seen();
        ((r.len() / v.grid().cols) as i32 - 2).max(1)
    }

    fn sideways(&self, right: bool, shift: bool) {
        let (mode, parents) = (self.view.borrow().mode, self.view.borrow().before.len());
        match mode {
            Mode::Columns if right => self.into_next(true),
            Mode::Columns if parents > 0 => self.out_to(parents - 1),
            Mode::Icons | Mode::Gallery => self.arrow(if right { 1 } else { -1 }, 0, shift),
            _ => {}
        }
    }

    /// A key that is held down moves on or writes on, but it does not open or change files again and again.
    fn repeats(&self, k: VIRTUAL_KEY) -> bool {
        let v = self.view.borrow();
        v.finding || v.edit.is_some() || matches!(k, VK_LEFT | VK_RIGHT | VK_UP | VK_DOWN | VK_PRIOR | VK_NEXT)
    }

    fn key(self: &Rc<Self>, k: VIRTUAL_KEY) -> bool {
        let (ctrl, shift, alt) = (down(VK_CONTROL), down(VK_SHIFT), down(VK_MENU));
        if self.view.borrow().edit.is_some() {
            return !alt && self.key_in_name(k, ctrl, shift);
        }
        if self.view.borrow().finding && self.key_in_search(k, ctrl, shift) {
            return true;
        }
        match k {
            VK_LEFT if alt => self.back(false),
            VK_RIGHT if alt => self.back(true),
            VK_UP if alt || ctrl => self.up(),
            _ if alt => return false,
            VK_BACK => self.back(false),
            VK_RETURN => self.open(),
            VK_DOWN if ctrl => self.open(),
            VK_LEFT | VK_RIGHT => self.sideways(k == VK_RIGHT, shift),
            VK_TAB if ctrl => self.next_tab(shift),
            VK_UP => self.arrow(0, -1, shift),
            VK_DOWN => self.arrow(0, 1, shift),
            VK_PRIOR => self.arrow(0, -self.page(), shift),
            VK_NEXT => self.arrow(0, self.page(), shift),
            VK_HOME | VK_END => {
                let n = self.view.borrow().items.len();
                if n > 0 {
                    self.pick(if k == VK_HOME { 0 } else { n - 1 }, shift);
                }
            }
            VK_SPACE if !ctrl && !self.typing() => self.peek(),
            VK_ESCAPE if self.peek.get().is_some_and(|p| p.open.get()) => self.close_peek(),
            VK_ESCAPE => {
                let find = !self.view.borrow().find.is_empty();
                if find {
                    self.search(false);
                } else {
                    self.view.borrow_mut().chosen.clear();
                    let _ = self.render();
                }
            }
            VK_F5 => self.read(true),
            VK_A if ctrl => {
                {
                    let v = &mut *self.view.borrow_mut();
                    v.chosen.all(&v.items);
                }
                let _ = self.render();
            }
            VK_F2 => self.rename(),
            VK_DELETE if !shift => self.act_on_picked(What::Bin),
            VK_DELETE => self.say("Nothing is deleted for good here. Without Shift it goes to the Recycle Bin."),
            VK_N if ctrl && shift => self.new_folder(),
            VK_C if ctrl => self.copy(false),
            VK_X if ctrl => self.copy(true),
            VK_V if ctrl => self.paste(),
            VK_D if ctrl => self.duplicate(),
            VK_Z if ctrl => self.take_back(),
            VK_APPS => {
                let (z, at) = self.menu_place();
                self.menu(Some(z), at);
            }
            VK_F if ctrl => self.search(true),
            VK_H if ctrl => self.toggle_hidden(),
            VK_I if ctrl => self.info(),
            VK_N if ctrl && !shift => window(self.view.borrow().dir()),
            VK_W if ctrl => {
                let tab = self.view.borrow().tab;
                self.close_tab(tab);
            }
            VK_T if ctrl => {
                let tabs = self.view.borrow().prefs.tabs;
                if tabs { self.new_tab(start_place()) } else { window(start_place().dir()) }
            }
            VK_P if ctrl && shift => self.toggle_preview(),
            VK_1 if ctrl => self.set_mode(Mode::Icons),
            VK_2 if ctrl => self.set_mode(Mode::List),
            VK_3 if ctrl => self.set_mode(Mode::Columns),
            VK_4 if ctrl => self.set_mode(Mode::Gallery),
            _ => return false,
        }
        true
    }

    /// Where the menu opens when it is asked for with a key: at what is chosen.
    fn menu_place(&self) -> (Zone, At) {
        let v = self.view.borrow();
        let z = v.chosen.at(&v.items).filter(|_| v.chosen.len() > 0).map_or(Zone::Blank, Zone::Item);
        let (s, p, r) = (app().scale, self.frame.corner(), v.place_of(z).unwrap_or_default());
        (z, At::Below(p.0 + ((r.left + 60.0) * s) as i32, p.1 + ((r.top + 30.0).max(60.0) * s) as i32))
    }

    /// While a name is written, no key does anything to files.
    fn key_in_name(&self, k: VIRTUAL_KEY, ctrl: bool, shift: bool) -> bool {
        match k {
            VK_ESCAPE => self.view.borrow_mut().edit = None,
            VK_RETURN | VK_TAB => return { self.renamed(true); true },
            _ => {
                let mut v = self.view.borrow_mut();
                let Some(e) = &mut v.edit else { return true };
                match k {
                    VK_C | VK_X if ctrl => {
                        deeds::text_clip(self.hwnd(), &e.field.cut_out());
                        if k == VK_X {
                            e.field.put("");
                        }
                    }
                    VK_V if ctrl => e.field.put(&deeds::clip_text(self.hwnd()).unwrap_or_default()),
                    _ => drop(e.field.key(k, ctrl, shift)),
                }
            }
        }
        let _ = self.render();
        true
    }

    fn key_in_search(&self, k: VIRTUAL_KEY, ctrl: bool, shift: bool) -> bool {
        match k {
            VK_ESCAPE => self.search(false),
            VK_W | VK_F | VK_N | VK_H | VK_T | VK_P | VK_TAB | VK_1 | VK_2 | VK_3 | VK_4 if ctrl => return false,
            VK_RETURN | VK_DOWN | VK_TAB => {
                self.view.borrow_mut().finding = false;
                let none = self.view.borrow().chosen.len() == 0;
                if k == VK_DOWN && none { self.arrow(0, 1, false) } else { drop(self.render()) }
            }
            VK_V if ctrl => {
                if let Some(t) = deeds::clip_text(self.hwnd()) {
                    self.view.borrow_mut().find.put(t.trim());
                    self.searched();
                }
            }
            _ => {
                let did = self.view.borrow_mut().find.key(k, ctrl, shift);
                match did {
                    Did::Changed => self.searched(),
                    Did::Moved => drop(self.render()),
                    Did::Nothing => return false,
                }
            }
        }
        true
    }

    fn char(&self, unit: u16) {
        let (finding, naming) = (self.view.borrow().finding, self.view.borrow().edit.is_some());
        if naming {
            if self.view.borrow_mut().edit.as_mut().is_some_and(|e| e.field.typed(unit)) {
                let _ = self.render();
            }
        } else if finding {
            if self.view.borrow_mut().find.typed(unit) {
                self.searched();
            }
        } else if let Some(c) = char::from_u32(unit as u32).filter(|c| !c.is_control()) {
            self.jump(c);
        }
    }

    fn press(self: &Rc<Self>, x: f32, y: f32) {
        let (ctrl, shift) = (down(VK_CONTROL), down(VK_SHIFT));
        let name = edit_text(&app().gfx, &self.view.borrow()).filter(|r| x >= r.left - 4.0 && x < r.right + 4.0 && y >= r.top && y < r.bottom);
        if let Some(r) = name {
            {
                let mut v = self.view.borrow_mut();
                if let Some(e) = &mut v.edit {
                    let to = spot(&app().gfx, 12.0, &e.field, r, x);
                    e.field.go(to, shift);
                }
            }
            let _ = self.render();
            return;
        }
        self.renamed(false);
        let z = self.pressed_zone(x, y);
        self.last.set(z);
        if self.view.borrow().finding && z != Some(Zone::Find) {
            self.view.borrow_mut().finding = false;
        }
        let mut p = Press { at: (x, y), ..Default::default() };
        {
            let v = &mut *self.view.borrow_mut();
            v.pressed = z;
            match z {
                Some(Zone::Item(i)) => {
                    let blank = v.mode == Mode::List && !v.on_item(i, x, y);
                    if v.items.get(i).is_some_and(|it| v.chosen.has(it)) && !ctrl && !shift {
                        p.item = v.items.get(i).map(|i| i.rel.clone());
                    } else {
                        v.chosen.click(&v.items, i, ctrl, shift);
                    }
                    (p.band, p.grab) = (blank, !blank);
                }
                Some(Zone::Blank) => {
                    if !ctrl && !shift {
                        v.chosen.clear();
                    }
                    p.band = v.mode != Mode::Gallery;
                }
                Some(Zone::Thumb) => p.thumb = Some(v.scroll),
                Some(Zone::Find) => {
                    let to = spot(&app().gfx, 12.5, &v.find, search_text(v), x);
                    v.finding = true;
                    v.find.go(to, shift);
                }
                _ => {}
            }
        }
        *self.press.borrow_mut() = Some(p);
        unsafe { SetCapture(self.hwnd()) };
        let _ = self.render();
    }

    /// The mouse moves with its button held down.
    fn drag(&self, x: f32, y: f32) {
        let Some(p) = self.press.borrow().clone() else { return };
        if let Some(from) = p.thumb {
            let mut v = self.view.borrow_mut();
            let by = if v.mode == Mode::Gallery { x - p.at.0 } else { y - p.at.1 };
            v.scroll = (from + v.drag_bar(by)).clamp(0.0, v.end());
            self.pace.set(false);
            self.goal.set(v.scroll);
            drop(v);
            let _ = self.render();
            return;
        }
        let far = (x - p.at.0).abs().max((y - p.at.1).abs()) >= 5.0;
        if p.grab && far {
            return self.drag_out();
        }
        if !p.band || self.view.borrow().band.is_none() && !far {
            return;
        }
        {
            let v = &mut *self.view.borrow_mut();
            let a = v.area();
            // Beyond the edge the folder scrolls on.
            let over = (y - a.bottom).max(0.0) + (y - a.top).min(0.0);
            if over != 0.0 {
                v.scroll = (v.scroll + over.clamp(-40.0, 40.0) * 0.5).clamp(0.0, v.end());
                self.goal.set(v.scroll);
                self.timer(BAND, 30);
            } else {
                let _ = unsafe { KillTimer(Some(self.hwnd()), BAND) };
            }
            let to = v.inner(x.clamp(a.left, a.right), y.clamp(a.top, a.bottom));
            if v.band.is_none() {
                let more = down(VK_CONTROL) || down(VK_SHIFT);
                v.band = Some(Band { from: v.inner(p.at.0, p.at.1), to, before: more.then(|| v.chosen.clone()) });
            }
            if let Some(b) = &mut v.band {
                b.to = to;
            }
            let inside = v.banded();
            let before = v.band.as_ref().and_then(|b| b.before.clone());
            v.chosen.band(&v.items, &inside, before.as_ref());
        }
        let _ = self.render();
    }

    fn release(self: &Rc<Self>, x: f32, y: f32) {
        let Some(p) = self.press.borrow_mut().take() else { return };
        let _ = unsafe { (ReleaseCapture(), KillTimer(Some(self.hwnd()), BAND)) };
        let z = {
            let v = &mut *self.view.borrow_mut();
            let pressed = v.pressed.take();
            if v.band.take().is_none() {
                if let Some(i) = p.item.filter(|_| pressed == v.zone_at(x, y)).and_then(|n| v.items.iter().position(|i| i.rel == n)) {
                    v.chosen.click(&v.items, i, false, false);
                }
            }
            pressed.filter(|z| v.zone_at(x, y) == Some(*z))
        };
        let _ = self.render();
        if let Some(z) = z {
            self.run(z);
        }
    }

    fn wheel(&self, x: f32, by: f32) {
        if down(VK_SHIFT) {
            return self.wheel_across(-by);
        }
        let beside = {
            let v = &mut *self.view.borrow_mut();
            if x < SIDE {
                v.side_scroll = (v.side_scroll - by * 60.0).clamp(0.0, v.side_end());
            }
            x < SIDE || v.roll_pane(x, -by * 72.0)
        };
        if beside { drop(self.render()) } else { self.scroll_to(self.goal.get() - by * 96.0) }
    }

    fn wheel_across(&self, by: f32) {
        let mode = self.view.borrow().mode;
        match mode {
            Mode::Columns => {
                self.view.borrow_mut().push_across(by * 72.0);
                let _ = self.render();
            }
            Mode::Gallery => self.scroll_to(self.goal.get() + by * 96.0),
            _ => {}
        }
    }

    fn middle(self: &Rc<Self>, x: f32, y: f32) {
        let folder = {
            let v = self.view.borrow();
            let z = v.zone_at(x, y);
            if let Some(Zone::Tab(i) | Zone::TabClose(i)) = z {
                drop(v);
                return self.close_tab(i);
            }
            match z {
                Some(Zone::Item(i)) => v.items.get(i).filter(|i| i.dir).and_then(|i| Some(v.base()?.join(&i.rel))),
                Some(Zone::Pane(k, Some(i))) => v.pane(k).and_then(|p| p.items.get(i).filter(|i| i.dir).map(|i| p.place.join(&i.rel))),
                Some(Zone::Side(i)) => v.side.get(i).and_then(|l| l.to.as_ref()?.dir()).map(Into::into),
                Some(Zone::Crumb(i)) => v.crumbs.get(i).filter(|c| c.dir).and_then(|c| c.to.dir()).map(Into::into),
                _ => None,
            }
        };
        if let Some(p) = folder {
            self.open_beside(p);
        }
    }

    /// What is shown and where everything is on the screen, for the tests. Names only when it is a test, with files of its own.
    fn describe(&self) -> String {
        let test = std::env::var_os("LUMRA_CONFIG").is_some();
        let (s, p, v) = (app().scale, self.frame.corner(), self.view.borrow());
        let name = |i: usize| if test { v.items[i].name() } else { String::new() };
        let (n, bytes) = self.pics.size();
        let mut t = format!(
            "place={} items={} done={} trouble={:?} chosen={} view={:?} sort={:?} down={} hidden={} find={} edit={} tab={}/{} columns={} preview={} note={} scroll={:.0} end={:.0} pictures={n} picture_bytes={bytes} active={}\n",
            v.place.as_ref().filter(|_| test).map_or(String::new(), Place::name),
            v.items.len(), v.done, v.trouble, v.chosen.len(), v.mode, v.sort.by, v.sort.down, v.prefs.hidden,
            if test { v.find.text() } else { v.find.len().to_string() },
            v.edit.is_some(),
            v.tab + 1, v.tabs.len().max(1), v.before.len() + 1, v.has_panel(),
            v.note.as_ref().filter(|_| test).map_or("", |n| n),
            v.scroll, v.end(), self.frame.active.get()
        );
        let mut line = |what: String, r: windows::Win32::Graphics::Direct2D::Common::D2D_RECT_F| {
            let at = |v: f32| (v * s) as i32;
            t += &format!("{what} | {} {} {} {}\n", p.0 + at(r.left), p.1 + at(r.top), p.0 + at(r.right), p.1 + at(r.bottom));
        };
        v.buttons().into_iter().for_each(|(z, r)| line(format!("{z:?}"), r));
        for i in 0..v.side.len() {
            if let Some(r) = v.place_of(Zone::Side(i)).filter(|_| v.side[i].sign.is_some()) {
                line(format!("Side({i}) {}", if test && !v.side[i].own { &v.side[i].name } else { "" }), r);
            }
        }
        for (k, p) in (0..v.before.len() + 2).filter_map(|k| Some((k, v.pane(k)?))) {
            for i in p.seen(v.page()) {
                if let Some(r) = v.place_of(Zone::Pane(k, Some(i))) {
                    line(format!("Pane({k},{i}) {}", if test { p.items[i].name() } else { String::new() }), r);
                }
            }
        }
        for i in v.seen() {
            if let Some(r) = v.place_of(Zone::Item(i)) {
                line(format!("Item({i}) {} {}", if v.chosen.has(&v.items[i]) { "chosen" } else { "-" }, name(i)), r);
            }
        }
        t
    }
}

/// The side of the window that files are dragged to.
struct Hand(Rc<Browse>);

impl Drops for Hand {
    fn over(&self, _: &[PathBuf], x: i32, y: i32) -> Option<Goal> {
        let me = &self.0;
        let (s, p) = (app().scale, me.frame.corner());
        let (x, y) = ((x - p.0) as f32 / s, (y - p.1) as f32 / s);
        let (goal, draw) = {
            let mut v = me.view.borrow_mut();
            // Near its edge the folder scrolls on.
            let (a, was) = (v.area(), v.scroll);
            if v.mode != Mode::Gallery && x > a.left && x < a.right && y > a.top && y < a.bottom {
                let by = if y < a.top + 24.0 { -9.0 } else if y > a.bottom - 24.0 { 9.0 } else { 0.0 };
                v.scroll = (v.scroll + by).clamp(0.0, v.end());
                me.goal.set(v.scroll);
            }
            let (g, z) = v.goal(x, y).unzip();
            let marked = std::mem::replace(&mut v.drop, z);
            (g, marked != z || was != v.scroll)
        };
        if draw {
            let _ = me.render();
        }
        goal
    }

    fn left(&self) {
        let was = self.0.view.borrow_mut().drop.take();
        if was.is_some() {
            let _ = self.0.render();
        }
    }

    fn dropped(&self, files: Vec<PathBuf>, to: Goal, how: How, ask: Option<(i32, i32, bool)>) {
        let Some((x, y, move_too)) = ask.filter(|_| matches!(to, Goal::Dir(_))) else { return self.0.take_in(files, to, how) };
        let one = |label: &str, how: How| {
            let (me, files, to) = (self.0.clone(), files.clone(), to.clone());
            Entry::new(label, move || me.take_in(files.clone(), to.clone(), how))
        };
        let mut m = vec![one("Copy Here", How::Copy), Entry::line(), Entry::new("Cancel", || ())];
        if move_too {
            m.insert(0, one("Move Here", How::Move));
        }
        let _ = app().menu().show(At::Below(x, y), m);
    }
}

/// Another window of Files.
fn window(dir: Option<&Path>) {
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if let Ok(e) = std::env::current_exe() {
        let _ = std::process::Command::new(e).arg(FILES.word).args(dir).spawn();
    }
}

/// Opens a picture or a PDF in our own Preview.
fn preview(p: &Path) {
    if deeds::only_told(&format!("Preview {p:?}")) {
        return;
    }
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if let Ok(e) = std::env::current_exe() {
        let _ = std::process::Command::new(e).arg("preview").arg(p).spawn();
    }
}

struct Shell(Rc<Browse>);

impl Win for Shell {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let me = &self.0;
        unsafe {
            if m == WM_ACTIVATE && w.0 & 0xffff == 0 || m == WM_SIZE && w.0 as u32 == SIZE_MINIMIZED {
                me.close_peek();
            }
            if let Some(r) = own::msg(&**me, h, m, w, l) {
                if m == WM_SIZE && w.0 as u32 != SIZE_MINIMIZED && me.stale.get() {
                    me.again();
                }
                return r;
            }
            if let WM_INITMENUPOPUP | WM_DRAWITEM | WM_MEASUREITEM | WM_MENUCHAR = m {
                let more = me.more.borrow().clone();
                return more.and_then(|o| o.msg(m, w, l));
            }
            let s = app().scale;
            let at = |l: LPARAM| (lo(l) as f32 / s, hi(l) as f32 / s);
            match m {
                LIST => me.arrived(*Box::from_raw(l.0 as *mut List)),
                CHANGED => me.again(),
                AHEAD => me.arrived_ahead(*Box::from_raw(l.0 as *mut List)),
                AHEAD_CHANGED => me.timer(AHEAD_AGAIN, 200),
                IMAGE => {
                    me.pics.image(l);
                    me.soon();
                }
                icons::LOADED => {
                    me.pics.icon(l);
                    me.soon();
                }
                DONE => me.done(*Box::from_raw(l.0 as *mut Done)),
                DRIVES => {
                    *me.drives.borrow_mut() = *Box::from_raw(l.0 as *mut Vec<Drive>);
                    me.sidebar();
                    let _ = me.render();
                }
                TICK => me.tick(),
                WM_TIMER => {
                    let _ = KillTimer(Some(h), w.0);
                    match w.0 {
                        NOTE => {
                            me.view.borrow_mut().note = None;
                            let _ = me.render();
                        }
                        AGAIN => me.again(),
                        AHEAD_AGAIN => {
                            let next = me.view.borrow().next.as_ref().map(|n| n.place.clone());
                            if let Some(p) = next {
                                me.read_ahead(p, true);
                            }
                        }
                        STICKS => me.look_at_drives(),
                        DRAW => {
                            me.due.set(false);
                            let _ = me.render();
                        }
                        SEARCH => me.find_now(),
                        BAND => {
                            let (x, y) = at(LPARAM(me.mouse.get()));
                            me.drag(x, y);
                        }
                        _ => {}
                    }
                }
                WM_MOUSEMOVE if me.mouse.replace(l.0) == l.0 => {}
                WM_MOUSEMOVE => {
                    let (x, y) = at(l);
                    if me.press.borrow().is_some() {
                        me.drag(x, y);
                        return Some(LRESULT(0));
                    }
                    // A file under the mouse looks no different, so it needs no new picture.
                    let z = me.view.borrow().zone_at(x, y).filter(|z| !matches!(z, Zone::Item(_) | Zone::Pane(..) | Zone::Blank));
                    let was = std::mem::replace(&mut me.view.borrow_mut().hover, z);
                    if was != z {
                        let _ = me.render();
                        let _ = TrackMouseEvent(&mut TRACKMOUSEEVENT { cbSize: size_of::<TRACKMOUSEEVENT>() as u32, dwFlags: TME_LEAVE, hwndTrack: h, dwHoverTime: 0 });
                    }
                }
                WM_MOUSELEAVE => {
                    if me.view.borrow_mut().hover.take().is_some() {
                        let _ = me.render();
                    }
                }
                WM_LBUTTONDOWN => {
                    let (x, y) = at(l);
                    me.press(x, y);
                }
                WM_LBUTTONDBLCLK => {
                    let (x, y) = at(l);
                    let z = if me.view.borrow().mode == Mode::Columns { me.last.get() } else { me.view.borrow().zone_at(x, y) };
                    if let (Some(Zone::Item(_)), false, false) = (z, down(VK_CONTROL), down(VK_SHIFT)) {
                        me.open();
                    } else {
                        me.press(x, y);
                    }
                }
                WM_LBUTTONUP => {
                    let (x, y) = at(l);
                    me.release(x, y);
                }
                WM_RBUTTONDOWN => {
                    me.renamed(false);
                    let (x, y) = at(l);
                    let z = me.pressed_zone(x, y);
                    me.last.set(z);
                    {
                        let v = &mut *me.view.borrow_mut();
                        match z {
                            Some(Zone::Item(i)) if !v.items.get(i).is_some_and(|it| v.chosen.has(it)) => v.chosen.click(&v.items, i, false, false),
                            Some(Zone::Blank) => v.chosen.clear(),
                            _ => {}
                        }
                    }
                    let _ = me.render();
                }
                WM_RBUTTONUP => {
                    let ((x, y), p) = (at(l), me.frame.corner());
                    // The menu is for what is chosen, so the mouse must still be on it.
                    let z = {
                        let v = me.view.borrow();
                        let z = if v.mode == Mode::Columns { me.last.get() } else { v.zone_at(x, y) };
                        z.filter(|z| !matches!(z, Zone::Item(i) if !v.items.get(*i).is_some_and(|it| v.chosen.has(it))))
                    };
                    me.menu(z, At::Below(p.0 + lo(l), p.1 + hi(l)));
                }
                WM_CAPTURECHANGED => {
                    if me.press.borrow_mut().take().is_some() {
                        let mut v = me.view.borrow_mut();
                        (v.band, v.pressed) = (None, None);
                        drop(v);
                        let _ = me.render();
                    }
                }
                WM_MBUTTONUP => {
                    let (x, y) = at(l);
                    me.middle(x, y);
                }
                WM_MOUSEHWHEEL => me.wheel_across((w.0 >> 16) as i16 as f32 / 120.0),
                WM_XBUTTONUP => {
                    me.back(w.0 >> 16 == 2);
                    return Some(LRESULT(1));
                }
                WM_MOUSEWHEEL => me.wheel((lo(l) - me.frame.corner().0) as f32 / s, (w.0 >> 16) as i16 as f32 / 120.0),
                WM_KEYDOWN if l.0 >> 30 & 1 == 1 && !me.repeats(VIRTUAL_KEY(w.0 as u16)) => {}
                WM_KEYDOWN => return me.key(VIRTUAL_KEY(w.0 as u16)).then_some(LRESULT(0)),
                WM_SYSKEYDOWN => return me.key(VIRTUAL_KEY(w.0 as u16)).then_some(LRESULT(0)),
                WM_CHAR => me.char(w.0 as u16),
                WM_DEVICECHANGE => {
                    me.timer(STICKS, 700); // a stick came or went, which Windows says several times
                    return None;
                }
                WM_SETTINGCHANGE | WM_THEMECHANGED => {
                    let _ = me.show(); // light or dark
                    return None;
                }
                WM_CLOSE => {
                    me.keep_look();
                    if me.work.get() == 0 {
                        PostQuitMessage(0);
                    } else {
                        // Files are still being copied. The program stays without a window until that is done.
                        me.closing.set(true);
                        me.frame.glass.show(false);
                        let _ = ShowWindow(h, SW_HIDE);
                    }
                }
                crate::COMMAND if w.0 == 0 => drop(std::fs::write(cfg::dir().join("files-list.txt"), me.describe())),
                crate::COMMAND => {}
                _ => return None,
            }
        }
        Some(LRESULT(0))
    }
}

/// The whole program behind "lumra files [folder]". A file is shown in its folder.
pub fn run(what: Option<PathBuf>) -> Result<()> {
    let past = Past::read(&std::fs::read_to_string(past_file()).unwrap_or_default());
    let s = unsafe { windows::Win32::UI::HiDpi::GetDpiForSystem() } as f32 / 96.0;
    let room = |i| unsafe { GetSystemMetrics(i) } as f32 / s;
    let size = (past.size.0.min(room(SM_CXSCREEN) - 40.0).max(LEAST.0), past.size.1.min(room(SM_CYSCREEN) - 120.0).max(LEAST.1));
    let frame = Frame::new(&FILES, size.0, size.1, Some(LEAST))?;
    let h = frame.hwnd;
    let c = app().cfg();
    let mode = Mode::named(&c.s("files.view", "last")).unwrap_or(past.mode);
    let me = Rc::new(Browse {
        view: RefCell::new(View { size: frame.size(), mode, sort: past.sort, prefs: Prefs::of(&c), usual: usual(), ..Default::default() }),
        pics: Pics::new(h, IMAGE),
        reader: Reader::new(h, LIST, CHANGED),
        watch: Default::default(),
        ahead: Reader::new(h, AHEAD, AHEAD_CHANGED),
        ahead_watch: Default::default(),
        drives: Default::default(),
        last: Default::default(),
        then: Default::default(),
        undo: Default::default(),
        work: Default::default(),
        backs: Default::default(),
        backing: Default::default(),
        closing: Default::default(),
        clip: Default::default(),
        due: Default::default(),
        asked: Default::default(),
        stale: Default::default(),
        read: Cell::new(Instant::now()),
        looked: Default::default(),
        press: Default::default(),
        mouse: Cell::new(-1),
        goal: Default::default(),
        pace: Pace::new(h, TICK),
        typed: Default::default(),
        peek: Default::default(),
        dragged: Default::default(),
        more: Default::default(),
        frame,
    });
    app().tint(&me.frame.glass)?;
    me.sidebar();
    let Some(what) = what.and_then(|w| std::path::absolute(w).ok()).or_else(|| start_place().dir().map(Into::into)) else { return Ok(()) };
    if what.is_file() {
        me.enter(Place::Dir(what.parent().unwrap_or(&what).into()), what.file_name().map(Into::into).into_iter().collect(), None);
    } else {
        me.enter(Place::Dir(what), vec![], None);
    }
    me.look_at_drives();
    attach(h, Rc::new(Shell(me.clone())));
    let _ = explorer::accept(h, Rc::new(Hand(me.clone())));
    me.frame.run();
    let _ = unsafe { windows::Win32::System::Ole::RevokeDragDrop(h) };
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sidebar_that_cannot_be_read_is_not_an_empty_one() {
        cfg::tests::with_folder("browse::tests::a_sidebar_that_cannot_be_read_is_not_an_empty_one", || {
            assert!(added().unwrap().is_empty());
            std::fs::write(added_file(), cfg::tests::utf16("C:\\caf\u{e9}\n\nC:\\one\n")).unwrap();
            assert_eq!(added().unwrap(), [Path::new("C:\\caf\u{e9}"), Path::new("C:\\one")]);
            let _held = cfg::tests::locked(&added_file());
            assert!(added().is_err());
        });
    }

    #[test]
    fn the_look_is_remembered() {
        let p = Past { mode: Mode::List, sort: Sort { by: By::Size, down: true }, size: (900.0, 500.0) };
        let q = Past::read(&p.write());
        assert_eq!((q.mode, q.sort, q.size), (p.mode, p.sort, p.size));
        let n = Past::read("");
        assert_eq!((n.mode, n.sort, n.size), (Mode::Icons, Sort::default(), (W, H)));
        for m in Mode::ALL {
            assert_eq!(Past::read(&Past { mode: m.0, ..Past::read("") }.write()).mode, m.0);
        }
        assert_eq!(Past::read("[window]\nwidth = 3\nheight = \"x\"\nview = \"?\"").size, (LEAST.0, H));
    }
}
