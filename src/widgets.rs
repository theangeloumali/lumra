//! Widgets: glass cards that lie on the desktop, above the wallpaper and behind all windows. There are none until the user
//! adds one with Edit Widgets.
//!
//! Each is a window of its own and a piece of glass behind it. The picture is only kept by Windows, not here, and a new one
//! is made when something on it has changed. They stay at the bottom of the order of windows. "Show desktop" puts the desktop
//! itself in front of them, so for that time they lie above all windows, as Rainmeter does it.
mod faces;
mod gallery;
mod grid;
mod note;

use crate::{
    app::app,
    apps, cfg,
    gfx::*,
    glass::Glass,
    menu::{At, Item},
    own,
    pace::Pace,
    search, sys,
    win::*,
};
use faces::{Facts, PAST, Typing};
use gallery::Gallery;
use grid::{Card, Grid, Kind, Size, Square};
use note::Text;
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::Common::D2D_RECT_F, Direct2D::*, Dwm::*},
        System::SystemInformation::GetLocalTime,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

const STEP: u32 = WM_APP + 2; // the next screen refresh, see pace.rs
const SECOND: usize = 1; // timer: the second hand
const REST: usize = 2; // timer: nobody has typed for a moment
const GLIDE: f32 = 0.2; // seconds into its place

const CROSS: D2D_RECT_F = D2D_RECT_F { left: 0.0, top: 0.0, right: 21.0, bottom: 21.0 };

/// One widget on the desktop.
struct One {
    hwnd: HWND,
    glass: Glass,
    card: RefCell<Card>,
    square: Cell<Option<Square>>, // where it is shown. None: there is no room for it
    at: Cell<(i32, i32)>,         // its upper left corner on the screen, also on its way
    drawn: RefCell<Option<Facts>>,
    text: RefCell<(String, bool)>, // of a note, and whether we may write it
    beats: Cell<bool>,             // the second hand moves
}

impl One {
    fn new(card: Card) -> Result<Rc<Self>> {
        let hwnd = create(w!("lumra widget"), false)?;
        let text = if card.kind == Kind::Notes { note::load(&note::file(card.no)) } else { Default::default() };
        let one = Rc::new(Self {
            hwnd,
            glass: Glass::new(&app().compose)?,
            card: RefCell::new(card),
            square: Default::default(),
            at: Default::default(),
            drawn: Default::default(),
            text: RefCell::new(text),
            beats: Default::default(),
        });
        // Before they are first shown, so they never lie in front of a window. The glass goes below its picture.
        for h in [hwnd, one.glass.hwnd] {
            place(h, HWND_BOTTOM, Default::default());
            let stay = BOOL(1); // while Windows lets the user peek at the desktop
            let _ = unsafe { DwmSetWindowAttribute(h, DWMWA_EXCLUDED_FROM_PEEK, &stay as *const _ as *const _, 4) };
        }
        attach(hwnd, one.clone());
        Ok(one)
    }

    fn kind(&self) -> Kind {
        self.card.borrow().kind
    }
    fn size(&self) -> Size {
        self.card.borrow().size
    }
    fn go(&self, x: i32, y: i32) {
        if self.at.replace((x, y)) != (x, y) {
            let _ = unsafe { SetWindowPos(self.hwnd, None, x, y, 0, 0, SWP_NOSIZE | SWP_NOZORDER | SWP_NOACTIVATE) };
            let _ = self.glass.go(x, y);
        }
    }
    fn show(&self, on: bool) {
        let how = if on { SWP_SHOWWINDOW } else { SWP_HIDEWINDOW };
        for h in [self.glass.hwnd, self.hwnd] {
            place(h, HWND::default(), how | SWP_NOZORDER);
        }
    }
    /// Whether some of it can be seen. Asks which window is at nine places on it.
    fn seen(&self, g: &Grid) -> bool {
        let ((x, y), (w, h)) = (self.at.get(), g.pixels(self.size()));
        self.square.get().is_some() && (0..9).any(|i| unsafe { WindowFromPoint(POINT { x: x + w * (1 + i % 3 * 4) / 10, y: y + h * (1 + i / 3 * 4) / 10 }) } == self.hwnd)
    }
}

/// Changes the order of the windows, or shows or hides one.
fn place(h: HWND, after: HWND, more: SET_WINDOW_POS_FLAGS) {
    let _ = unsafe { SetWindowPos(h, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER | more) };
}

/// What a window means for the order.
#[derive(Clone, Copy, PartialEq, Debug)]
enum Is {
    Card,
    Desktop,
    Window,
    Above, // always on top, like the menu bar
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Order {
    Right,
    /// They belong right behind this window.
    Behind(usize),
    /// The desktop is in front of all windows, so they have to be above it with those that are always on top.
    Raised,
}

/// Where the widgets belong: behind every window that lies in front of the desktop, but in front of the desktop itself.
/// While they are edited, `first` puts them in front of everything, so the user sees what is there.
fn order(front_to_back: &[Is], first: bool) -> Order {
    let find = |what: Is| front_to_back.iter().position(|i| *i == what);
    let Some(top) = find(Is::Card) else { return Order::Right };
    let last = front_to_back.iter().rposition(|i| *i == Is::Card).unwrap_or(top);
    let desktop = find(Is::Desktop).unwrap_or(front_to_back.len());
    if first {
        return if last < desktop.min(find(Is::Window).unwrap_or(desktop)) { Order::Right } else { Order::Raised };
    }
    let window = front_to_back[..desktop].iter().rposition(|i| *i == Is::Window);
    match window {
        _ if last < desktop && window.is_none_or(|w| w < top) => Order::Right,
        Some(w) => Order::Behind(w),
        None => Order::Raised,
    }
}

/// A card that the mouse holds.
struct Drag {
    one: Rc<One>,
    down: (i32, i32), // where the mouse was then
    grab: (i32, i32), // from the corner of the card to the mouse
    live: bool,       // it has moved far enough to count
    to: Option<Square>,
}

/// On its way into its place.
struct Glide {
    one: Rc<One>,
    from: (i32, i32),
    to: (i32, i32),
    since: Instant,
}

struct Writing {
    one: Rc<One>,
    text: Text,
    up: f32,       // lines above the card
    select: bool,  // with the mouse
    before: HWND,  // had the keyboard
}

/// The outline of the place where a card would land. It also gets the ticks of the short way into it.
struct Outline {
    hwnd: HWND,
    pace: Pace,
}

#[derive(Default)]
struct Desk {
    cards: RefCell<Vec<Rc<One>>>,
    grid: Cell<Grid>,
    area: Cell<RECT>,
    covered: Cell<bool>, // by a full-screen app
    raised: Cell<bool>,  // with the desktop
    sorting: Cell<bool>, // we change the order ourselves
    drag: RefCell<Option<Drag>>,
    glides: RefCell<Vec<Glide>>,
    outline: OnceCell<Rc<Outline>>,
    writing: RefCell<Option<Writing>>,
    gallery: OnceCell<Rc<Gallery>>,
    cpu: sys::Cpu,
    load: Cell<u32>,
    past: RefCell<Vec<u8>>,
    beat: Cell<bool>,
}

thread_local! {
    static ME: OnceCell<Rc<Desk>> = const { OnceCell::new() };
    static STARTED: Cell<bool> = const { Cell::new(false) };
}

fn there_is() -> Option<Rc<Desk>> {
    ME.with(|m| m.get().cloned())
}
fn me() -> Rc<Desk> {
    ME.with(|m| m.get_or_init(Default::default).clone())
}

/// The part of the screen that the bar and the dock leave free.
fn free_area() -> RECT {
    let mut r = RECT::default();
    if unsafe { SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as *mut _), Default::default()) }.is_err() {
        r = RECT { left: 0, top: 0, right: app().sw, bottom: app().sh };
    }
    r
}

fn wanted() -> Vec<Card> {
    grid::read(&app().cfg().s("widgets.cards", ""))
}

/// Puts everything in its place, after the settings, the colours or the screen have changed.
pub fn layout() {
    // At the start they come a moment later, when the bar and the dock have taken their part of the screen.
    if STARTED.get() && (there_is().is_some() || !wanted().is_empty()) {
        me().set(wanted());
    }
}

fn started() -> bool {
    if !STARTED.replace(true) {
        layout();
    }
    there_is().is_some_and(|d| !d.cards.borrow().is_empty())
}

/// Every two seconds. Draws what has changed since.
pub fn tick() {
    if started() {
        me().tick();
    }
}

/// Windows were opened, closed or moved, or a setting of Windows has changed.
pub fn settle() {
    if started() {
        let d = me();
        if d.area.get() != free_area() {
            layout();
        } else {
            d.sort();
        }
    }
}

/// Another window came to the front. While the widgets lie above all windows, that cannot wait.
pub fn front() {
    if let Some(d) = there_is().filter(|d| d.raised.get()) {
        d.sort();
    }
}

/// A full-screen app covers everything, or is gone again.
pub fn cover(on: bool) {
    let Some(d) = there_is() else { return };
    d.covered.set(on);
    if on {
        if let Some(g) = d.gallery.get() {
            g.close();
        }
        d.sort();
    } else {
        d.tick();
    }
}

/// The glass got another strength, also while its slider still moves.
pub fn tint() {
    if let Some(d) = there_is() {
        d.cards.borrow().iter().for_each(|o| drop(app().tint(&o.glass)));
    }
}

/// Opens Edit Widgets, or closes it.
pub fn edit() {
    if crate::screens::pass(60, 0) {
        return;
    }
    started();
    let d = me();
    if d.gallery.get().is_none() {
        let Ok(g) = Gallery::new() else { return };
        let _ = d.gallery.set(g);
    }
    let Some(g) = d.gallery.get() else { return };
    if g.open.get() {
        return g.close();
    }
    d.done();
    if d.past.borrow().is_empty() {
        d.look(); // for its picture
    }
    if g.show(free_area()).is_ok() {
        edited();
    }
}

/// The program ends.
pub fn close() {
    if let Some(d) = there_is() {
        d.keep_note();
    }
}

/// For tests. Never what a note says.
pub fn describe() -> String {
    there_is().map_or("cards=0\n".into(), |d| d.describe())
}

// What the gallery needs.

/// The widgets come to the front with it and get a cross.
fn edited() {
    let d = me();
    d.draw_all();
    d.sort();
}
fn there(k: Kind, s: Size) -> bool {
    there_is().is_some_and(|d| d.cards.borrow().iter().any(|o| (o.kind(), o.size()) == (k, s)))
}
fn sample(k: Kind) -> Facts {
    if k == Kind::Notes { Facts::Note("Water the plants\nBook the train\nCall home".into()) } else { me().facts(k) }
}
/// False when there is no room.
fn add(kind: Kind, size: Size) -> bool {
    let d = me();
    let mut v = d.list();
    if v.len() == grid::MOST {
        return false;
    }
    let no = if kind == Kind::Notes { grid::free_note(&v) } else { 0 };
    v.push(Card { kind, size, at: None, no });
    if Grid::new(free_area(), app().scale).arrange(&v).last().is_none_or(Option::is_none) {
        return false;
    }
    d.set(v);
    d.keep();
    true
}
/// Takes the newest one of these away.
fn take_away(k: Kind, s: Size) {
    let d = me();
    let one = d.cards.borrow().iter().rfind(|o| (o.kind(), o.size()) == (k, s)).cloned();
    if let Some(o) = one {
        d.remove(&o);
    }
}

fn mouse(o: &One, l: LPARAM) -> (i32, i32) {
    let p = o.at.get();
    (p.0 + lo(l), p.1 + hi(l))
}
fn inside(r: &D2D_RECT_F, x: f32, y: f32) -> bool {
    x >= r.left && x < r.right && y >= r.top && y < r.bottom
}
fn down(k: VIRTUAL_KEY) -> bool {
    unsafe { GetKeyState(k.0 as i32) < 0 }
}

impl Desk {
    /// The widgets as they are shown. One without room keeps the place it had.
    fn list(&self) -> Vec<Card> {
        self.cards.borrow().iter().map(|o| Card { at: o.square.get().or(o.card.borrow().at), ..o.card.borrow().clone() }).collect()
    }

    /// Shows these widgets, and keeps the windows of those that were there before.
    fn set(&self, list: Vec<Card>) {
        self.let_go();
        self.glides.borrow_mut().clear(); // they are put into their places here
        self.area.set(free_area());
        self.grid.set(Grid::new(self.area.get(), app().scale));
        let to = self.grid.get().arrange(&list);
        let mut old = self.cards.take();
        let mut new = vec![];
        for (c, to) in list.into_iter().zip(to) {
            let same = |o: &Rc<One>| (o.kind(), o.card.borrow().no) == (c.kind, c.no);
            let i = old.iter().position(|o| same(o) && o.size() == c.size && o.card.borrow().at == c.at).or_else(|| old.iter().position(same));
            let one = match i {
                Some(i) => old.remove(i),
                None => match One::new(c.clone()) {
                    Ok(o) => o,
                    Err(_) => continue,
                },
            };
            *one.card.borrow_mut() = c;
            one.square.set(to);
            new.push(one);
        }
        *self.cards.borrow_mut() = new;
        if self.writing.borrow().as_ref().is_some_and(|w| old.iter().any(|o| Rc::ptr_eq(o, &w.one))) {
            self.done();
        }
        for o in old {
            destroy(o.hwnd); // the rest of it goes with the last hold on it
        }
        let all = self.cards.borrow().clone();
        for o in &all {
            let Some(at) = o.square.get() else {
                o.show(false);
                continue;
            };
            let (a, size) = (app(), o.size());
            let ((x, y), (w, h)) = (self.grid.get().corner(at, size), self.grid.get().pixels(size));
            o.at.set((x, y));
            let _ = a.tint(&o.glass).and_then(|_| o.glass.place(x, y, w, h, self.radius() * a.scale));
            self.draw(o, true);
            o.show(true);
        }
        self.sort();
    }

    fn radius(&self) -> f32 {
        app().corner() / app().scale * 1.2
    }

    /// Writes the places into the settings.
    fn keep(&self) {
        let list = self.list();
        for (o, c) in self.cards.borrow().iter().zip(&list) {
            o.card.borrow_mut().at = c.at;
        }
        self.write("cards", &format!("\"{}\"", grid::write(&list)));
    }

    fn write(&self, key: &str, value: &str) {
        let a = app();
        // When nobody else has changed the file, only we have to know about this.
        let only_us = cfg::stamp() == a.cfg().stamp;
        if cfg::set("widgets", key, value).is_ok() && only_us && let Ok(c) = cfg::Cfg::read() {
            *a.cfg.borrow_mut() = Rc::new(c);
        }
    }

    fn remove(&self, one: &Rc<One>) {
        let i = self.cards.borrow().iter().position(|o| Rc::ptr_eq(o, one));
        let mut v = self.list();
        if let Some(i) = i {
            v.remove(i);
            self.set(v);
            self.keep();
            self.gallery_changed();
        }
    }

    fn resize(&self, one: &Rc<One>, size: Size) {
        let mut v = self.list();
        let i = self.cards.borrow().iter().position(|o| Rc::ptr_eq(o, one));
        if let Some(c) = i.and_then(|i| v.get_mut(i)).filter(|c| c.size != size) {
            c.size = size;
            if self.has_room(&v) {
                self.set(v);
                self.keep();
                self.gallery_changed();
            }
        }
    }

    /// Whether as many of them can be shown as now.
    fn has_room(&self, v: &[Card]) -> bool {
        let shown = |v: &[Option<Square>]| v.iter().flatten().count();
        shown(&self.grid.get().arrange(v)) >= self.cards.borrow().iter().filter(|o| o.square.get().is_some()).count()
    }

    fn editing(&self) -> bool {
        self.gallery.get().is_some_and(|g| g.open.get())
    }
    fn gallery_changed(&self) {
        if let Some(g) = self.gallery.get() {
            let _ = g.render();
        }
    }

    fn seconds(&self) -> bool {
        app().cfg().b("widgets.seconds", false)
    }

    fn facts(&self, k: Kind) -> Facts {
        let t = unsafe { GetLocalTime() };
        match k {
            Kind::Clock => faces::time(&t, self.seconds(), &app().cfg().s("bar.clock_time", "h:mm tt")),
            Kind::Calendar | Kind::Date => Facts::Day(faces::Day::of(&t)),
            Kind::Batteries => Facts::Battery(sys::battery()),
            Kind::System => {
                let (memory, used, all) = sys::memory();
                Facts::System { cpu: self.load.get(), memory, used: format!("{used:.1} of {all:.0} GB used"), past: self.past.borrow().clone() }
            }
            Kind::Notes => Facts::Note(String::new()),
        }
    }

    /// Draws a widget when something on it has changed.
    fn draw(&self, o: &One, always: bool) {
        if o.square.get().is_none() {
            return;
        }
        let kind = o.kind();
        let f = if kind == Kind::Notes { Facts::Note(o.text.borrow().0.clone()) } else { self.facts(kind) };
        if !always && o.drawn.borrow().as_ref() == Some(&f) {
            return;
        }
        let (a, size, r) = (app(), o.size(), self.radius());
        let (w, h) = self.grid.get().pixels(size);
        let writing = self.writing.borrow();
        let typing = writing.as_ref().filter(|w| std::ptr::eq(&*w.one, o)).map(|w| Typing { text: &w.text, up: w.up });
        let (s, light, at) = (a.scale, a.light(), o.at.get());
        let done = Surface::new(&a.gfx, o.hwnd, w, h).and_then(|surf| {
            surf.draw(|rt| unsafe {
                // Windows only sends the mouse to pixels that are not fully clear.
                let all = D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, w as f32, h as f32), radiusX: r * s, radiusY: r * s };
                rt.FillRoundedRectangle(&all, &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?);
                faces::paint(&a.gfx, rt, s, light, size, r, &f, typing, kind)?;
                panel_edge(rt, w as f32, h as f32, r * s, light)?;
                if self.editing() {
                    faces::cross(rt, rect(CROSS.left * s, CROSS.top * s, CROSS.right * s, CROSS.bottom * s), light, false)?;
                }
                Ok(())
            })?;
            surf.present(at.0, at.1, 255)
        });
        if done.is_ok() {
            *o.drawn.borrow_mut() = Some(f);
        }
    }

    fn draw_all(&self) {
        let all = self.cards.borrow().clone();
        all.iter().for_each(|o| self.draw(o, true));
    }

    fn tick(&self) {
        if self.covered.get() {
            return;
        }
        if self.raised.get() || desktop(unsafe { GetForegroundWindow() }) {
            self.sort();
        }
        let all = self.cards.borrow().clone();
        // The processor and the memory only while somebody can see them, and every four seconds.
        self.beat.set(!self.beat.get());
        let look = self.beat.get() && all.iter().any(|o| o.kind() == Kind::System && o.seen(&self.grid.get()));
        if look {
            self.look();
        }
        for o in &all {
            match o.kind() {
                Kind::System if !look => {}
                Kind::Clock if self.seconds() => self.second(o),
                _ => self.draw(o, false),
            }
        }
    }

    /// How busy the processor was since the last look.
    fn look(&self) {
        self.load.set(self.cpu.read());
        let mut p = self.past.borrow_mut();
        if p.len() == PAST {
            p.remove(0);
        }
        p.push(self.load.get() as u8);
    }

    /// Lets the second hand go on, as long as somebody can see it.
    fn second(&self, o: &One) {
        let on = self.seconds() && !self.covered.get() && o.seen(&self.grid.get());
        o.beats.set(on);
        unsafe {
            if on {
                self.draw(o, false);
                SetTimer(Some(o.hwnd), SECOND, 1005 - GetLocalTime().wMilliseconds.min(999) as u32, None);
            } else {
                let _ = KillTimer(Some(o.hwnd), SECOND);
            }
        }
    }

    /// Every window that can be seen, from the front.
    fn windows(&self) -> Vec<(HWND, Is)> {
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
            true.into()
        }
        let mut all: Vec<HWND> = vec![];
        let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut all as *mut _ as isize)) };
        let mut ours: Vec<HWND> = self.cards.borrow().iter().flat_map(|o| [o.hwnd, o.glass.hwnd]).collect();
        ours.extend(self.outline.get().map(|o| o.hwnd));
        all.into_iter().filter_map(|h| Some((h, if ours.contains(&h) { unsafe { IsWindowVisible(h) }.as_bool().then_some(Is::Card)? } else { what(h)? }))).collect()
    }

    /// Puts the widgets where they belong in the order of windows, if they are not there.
    fn sort(&self) {
        let all = self.windows();
        let kinds: Vec<Is> = all.iter().map(|w| w.1).collect();
        let order = order(&kinds, self.editing());
        if order == Order::Right {
            // Above all windows only as long as there is none.
            let first = all.iter().position(|w| w.1 == Is::Card);
            return self.raised.set(self.raised.get() && first.is_some_and(|f| !kinds[..f].contains(&Is::Window)));
        }
        let after = match order {
            Order::Behind(w) => all[w].0,
            _ => HWND_TOPMOST,
        };
        let cards = self.cards.borrow().clone();
        let mut list: Vec<HWND> = cards.iter().map(|o| o.hwnd).collect();
        list.extend(cards.iter().map(|o| o.glass.hwnd));
        list.extend(self.outline.get().map(|o| o.hwnd));
        self.sorting.set(true);
        // Without the glass for this moment: it would keep a blurred copy of a picture that comes behind it.
        let shown: Vec<HWND> = cards.iter().filter(|o| o.square.get().is_some()).map(|o| o.glass.hwnd).collect();
        shown.iter().for_each(|h| place(*h, HWND::default(), SWP_NOZORDER | SWP_HIDEWINDOW));
        if after == HWND_TOPMOST {
            list.iter().rev().for_each(|h| place(*h, HWND_TOPMOST, Default::default()));
            // And then behind the others that are always on top, such as the menu bar and the dock.
            if let Some(last) = all.iter().take_while(|w| w.1 != Is::Desktop).filter(|w| w.1 == Is::Above).last() {
                list.iter().rev().for_each(|h| place(*h, last.0, Default::default()));
            }
        } else {
            list.iter().rev().for_each(|h| place(*h, HWND_NOTOPMOST, Default::default()));
            list.iter().rev().for_each(|h| place(*h, after, Default::default()));
        }
        shown.iter().for_each(|h| place(*h, HWND::default(), SWP_NOZORDER | SWP_SHOWWINDOW));
        self.sorting.set(false);
        self.raised.set(after == HWND_TOPMOST);
    }

    /// A card in the hand lies above the others, and the outline right below it.
    fn lift(&self, o: &One, outline: HWND) {
        let first = self.windows().into_iter().find(|w| w.1 == Is::Card).map_or(o.hwnd, |w| w.0);
        self.sorting.set(true);
        if first != o.hwnd {
            let above = unsafe { GetWindow(first, GW_HWNDPREV) }.unwrap_or(HWND_TOP);
            place(o.hwnd, above, Default::default());
        }
        place(o.glass.hwnd, o.hwnd, Default::default());
        place(outline, o.glass.hwnd, Default::default());
        self.sorting.set(false);
    }

    /// Shows where a card would land.
    fn point(&self, size: Size, to: Option<Square>) -> Result<()> {
        let Some(line) = self.outline.get() else { return Ok(()) };
        let Some(to) = to else {
            place(line.hwnd, HWND::default(), SWP_NOZORDER | SWP_HIDEWINDOW);
            return Ok(());
        };
        let (a, g) = (app(), self.grid.get());
        let ((x, y), (w, h)) = (g.corner(to, size), g.pixels(size));
        let (surf, s, r) = (Surface::new(&a.gfx, line.hwnd, w, h)?, a.scale, self.radius() * a.scale);
        surf.draw(|rt| unsafe {
            let i = 1.5 * s;
            let e = D2D1_ROUNDED_RECT { rect: rect(i, i, w as f32 - i, h as f32 - i), radiusX: r - i, radiusY: r - i };
            rt.FillRoundedRectangle(&e, &brush(rt, rgba(1.0, 1.0, 1.0, 0.16))?);
            rt.DrawRoundedRectangle(&e, &brush(rt, rgba(0.0, 0.0, 0.0, 0.22))?, 3.0 * s, None);
            rt.DrawRoundedRectangle(&e, &brush(rt, rgba(1.0, 1.0, 1.0, 0.75))?, 1.5 * s, None);
            Ok(())
        })?;
        surf.present(x, y, 255)?;
        place(line.hwnd, HWND::default(), SWP_NOZORDER | SWP_SHOWWINDOW);
        Ok(())
    }

    fn press(&self, o: &Rc<One>, l: LPARAM) {
        let (m, at) = (mouse(o, l), o.at.get());
        self.glides.borrow_mut().retain(|g| !Rc::ptr_eq(&g.one, o)); // caught on its way
        *self.drag.borrow_mut() = Some(Drag { one: o.clone(), down: m, grab: (m.0 - at.0, m.1 - at.1), live: false, to: o.square.get() });
        unsafe { SetCapture(o.hwnd) };
    }

    fn drag(&self, m: (i32, i32)) {
        let mut held = self.drag.borrow_mut();
        let Some(d) = held.as_mut() else { return };
        if !d.live {
            let far = (m.0 - d.down.0).abs().max((m.1 - d.down.1).abs());
            if (far as f32) < 4.0 * app().scale {
                return;
            }
            d.live = true;
            if self.outline.get().is_none() {
                let Ok(o) = Outline::new() else { return };
                let _ = self.outline.set(o);
            }
            if let Some(o) = self.outline.get() {
                self.lift(&d.one, o.hwnd);
            }
            let _ = self.point(d.one.size(), d.to);
        }
        let at = (m.0 - d.grab.0, m.1 - d.grab.1);
        d.one.go(at.0, at.1);
        let taken: Vec<(Square, Size)> = self.cards.borrow().iter().filter(|o| !Rc::ptr_eq(o, &d.one)).filter_map(|o| Some((o.square.get()?, o.size()))).collect();
        let to = self.grid.get().nearest(&taken, at, d.one.size());
        if to != d.to {
            d.to = to;
            let _ = self.point(d.one.size(), to);
        }
    }

    /// The button is up. True when this was a click and the card has not moved.
    fn land(&self) -> bool {
        let Some(d) = self.drag.borrow_mut().take() else { return false };
        if !d.live {
            self.home(&d.one);
            return true;
        }
        if let Some(to) = d.to {
            d.one.square.set(Some(to));
            self.keep();
        }
        self.home(&d.one);
        false
    }

    /// Lets go of a card that is held, which goes back.
    fn let_go(&self) {
        let held = self.drag.borrow_mut().take();
        if let Some(d) = held {
            if unsafe { GetCapture() } == d.one.hwnd {
                let _ = unsafe { ReleaseCapture() };
            }
            self.home(&d.one);
        }
    }

    /// Moves a card into its place, if it is not there.
    fn home(&self, o: &Rc<One>) {
        let (Some(at), Some(line)) = (o.square.get(), self.outline.get()) else { return };
        let to = self.grid.get().corner(at, o.size());
        if to != o.at.get() {
            self.glides.borrow_mut().push(Glide { one: o.clone(), from: o.at.get(), to, since: Instant::now() });
        }
        line.pace.set(true); // also to take the outline away
    }

    fn step(&self) {
        let Some(line) = self.outline.get() else { return };
        line.pace.done();
        let quick = !animations();
        self.glides.borrow_mut().retain(|g| {
            let k = if quick { 1.0 } else { (g.since.elapsed().as_secs_f32() / GLIDE).min(1.0) };
            let part = 1.0 - (1.0 - k).powi(3);
            let mix = |a: i32, b: i32| a + ((b - a) as f32 * part).round() as i32;
            g.one.go(mix(g.from.0, g.to.0), mix(g.from.1, g.to.1));
            k < 1.0
        });
        if self.glides.borrow().is_empty() {
            line.pace.set(false);
            if !self.drag.borrow().as_ref().is_some_and(|d| d.live) {
                let _ = self.point(Size::Small, None);
            }
        }
    }

    fn context(&self, o: &Rc<One>, (x, y): (i32, i32)) {
        self.done();
        let now = o.size();
        let act = |f: fn(&Desk, &Rc<One>)| {
            let o = Rc::downgrade(o);
            move || if let Some(o) = o.upgrade() { f(&me(), &o) }
        };
        let mut v = vec![];
        for (size, f) in [(Size::Small, act(|d, o| d.resize(o, Size::Small))), (Size::Medium, act(|d, o| d.resize(o, Size::Medium)))] {
            let mut list = self.list();
            if let Some(i) = self.cards.borrow().iter().position(|c| Rc::ptr_eq(c, o)) {
                list[i].size = size;
            }
            v.push(if self.has_room(&list) { Item::new(size.name(), f).check(size == now) } else { Item::info(size.name(), "no room") });
        }
        v.push(Item::line());
        match o.kind() {
            Kind::Clock => {
                let on = self.seconds();
                let turn = move || {
                    me().write("seconds", if on { "false" } else { "true" });
                    me().draw_all();
                    me().tick();
                };
                v.extend([Item::new("Second Hand", turn).check(on), Item::line()]);
            }
            Kind::Batteries => v.extend([Item::new("Battery Settings...", || apps::open("ms-settings:batterysaver")), Item::line()]),
            Kind::System => v.extend([Item::new("Activity Monitor...", || own::ACTIVITY.open(0)), Item::line()]),
            _ => {}
        }
        v.push(Item::new("Remove Widget", act(|d, o| d.remove(o))));
        v.push(Item::line());
        v.push(Item::new("Edit Widgets...", edit));
        let _ = app().menu().show(At::Below(x, y), v);
    }

    // Writing in a note.

    /// The place in the text for a point on the card, in pixels.
    fn letter(&self, w: &Writing, l: LPARAM) -> usize {
        let (a, size) = (app(), w.one.size());
        let b = faces::body(size);
        let to = |p: &windows::Win32::Graphics::DirectWrite::IDWriteTextLayout| faces::point(p, w.text.units(), lo(l) as f32 - b.left * a.scale, hi(l) as f32 - b.top * a.scale + w.up * faces::LINE * a.scale);
        faces::writing(&a.gfx, w.text.units(), size, a.scale).map_or(0, |p| to(&p))
    }

    /// A click on a note: from now on the keyboard writes in it.
    fn write_in(&self, o: &Rc<One>, l: LPARAM) {
        self.done();
        *o.text.borrow_mut() = note::load(&note::file(o.card.borrow().no)); // someone may have changed the file
        if !o.text.borrow().1 {
            return;
        }
        let mut w = Writing { one: o.clone(), text: Text::new(&o.text.borrow().0), up: 0.0, select: false, before: unsafe { GetForegroundWindow() } };
        let at = self.letter(&w, l);
        w.text.go(at, false);
        *self.writing.borrow_mut() = Some(w);
        let _ = unsafe { SetForegroundWindow(o.hwnd) };
        if unsafe { GetForegroundWindow() } == o.hwnd { self.draw(o, true) } else { self.done() }
    }

    fn writes(&self, o: &One) -> bool {
        self.writing.borrow().as_ref().is_some_and(|w| std::ptr::eq(&*w.one, o))
    }

    /// Ends the writing and keeps the text.
    fn done(&self) {
        self.keep_note();
        let w = self.writing.borrow_mut().take();
        if let Some(w) = w {
            let _ = unsafe { KillTimer(Some(w.one.hwnd), REST) };
            self.draw(&w.one, true);
        }
    }

    fn keep_note(&self) {
        if let Some(w) = self.writing.borrow().as_ref() {
            let (new, mut old) = (w.text.text(), w.one.text.borrow_mut());
            if old.0 != new && note::save(&note::file(w.one.card.borrow().no), &new).is_ok() {
                old.0 = new;
            }
        }
    }

    /// Changes the text or moves the caret, and shows it.
    fn typed(&self, change: impl FnOnce(&mut Writing)) {
        let mut writing = self.writing.borrow_mut();
        let Some(w) = writing.as_mut() else { return };
        change(w);
        let (a, one) = (app(), w.one.clone());
        if let Ok(p) = faces::writing(&a.gfx, w.text.units(), one.size(), a.scale) {
            w.up = faces::scroll(faces::caret(&p, w.text.at, a.scale).1, w.up, a.scale);
        }
        drop(writing);
        unsafe { SetTimer(Some(one.hwnd), REST, 1000, None) };
        self.draw(&one, true);
    }

    fn key(&self, k: VIRTUAL_KEY) -> bool {
        let (ctrl, shift) = (down(VK_CONTROL) && !down(VK_MENU), down(VK_SHIFT)); // both together are AltGr, which writes letters
        // To the line above or below, or to an end of this one.
        let line = |w: &mut Writing, up: f32, side: f32| {
            let s = app().scale;
            if let Ok(p) = faces::writing(&app().gfx, w.text.units(), w.one.size(), s) {
                let (x, y) = faces::caret(&p, w.text.at, s);
                let y = y + (0.5 + up) * faces::LINE * s;
                let to = if y < 0.0 { 0 } else { faces::point(&p, w.text.units(), x + side, y) };
                w.text.go(to, shift);
            }
        };
        match k {
            VK_ESCAPE => {
                let before = self.writing.borrow().as_ref().map(|w| w.before);
                self.done();
                if let Some(h) = before {
                    let _ = unsafe { SetForegroundWindow(h) };
                }
            }
            VK_LEFT | VK_RIGHT => self.typed(|w| w.text.step(k == VK_RIGHT, ctrl, shift)),
            VK_BACK | VK_DELETE => self.typed(|w| w.text.cut(k == VK_DELETE, ctrl)),
            VK_UP => self.typed(|w| line(w, -1.0, 0.0)),
            VK_DOWN => self.typed(|w| line(w, 1.0, 0.0)),
            VK_HOME | VK_END if ctrl => self.typed(|w| w.text.go(if k == VK_HOME { 0 } else { usize::MAX }, shift)),
            VK_HOME => self.typed(|w| line(w, 0.0, -1.0e5)),
            VK_END => self.typed(|w| line(w, 0.0, 1.0e5)),
            VK_A if ctrl => self.typed(|w| w.text.all()),
            VK_Z if ctrl => self.typed(|w| w.text.undo()),
            VK_V if ctrl => {
                let t = search::paste(8000);
                self.typed(|w| w.text.paste(&t));
            }
            VK_C | VK_X if ctrl => {
                let t = self.writing.borrow().as_ref().map(|w| w.text.picked()).unwrap_or_default();
                if !t.is_empty() {
                    search::copy(&t.replace('\n', "\r\n"));
                    if k == VK_X {
                        self.typed(|w| w.text.cut(true, false));
                    }
                }
            }
            _ => return false,
        }
        true
    }

    fn describe(&self) -> String {
        let (g, r) = (self.grid.get(), self.area.get());
        let kinds: Vec<Is> = self.windows().into_iter().map(|w| w.1).collect();
        let mut t = format!(
            "cards={} grid={}x{} area={},{},{},{} order={} raised={} covered={} editing={} writing={} drag={} gliding={}\n",
            self.cards.borrow().len(), g.cols, g.rows, r.left, r.top, r.right, r.bottom,
            format!("{:?}", order(&kinds, self.editing())).replace(['(', ')'], "-"), self.raised.get(), self.covered.get(), self.editing(),
            self.writing.borrow().as_ref().map_or("no".into(), |w| format!("{}/{}", w.text.at, w.text.units().len())),
            self.drag.borrow().as_ref().is_some_and(|d| d.live), self.glides.borrow().len()
        );
        for o in &*self.cards.borrow() {
            let (c, (x, y), (w, h)) = (o.card.borrow(), o.at.get(), g.pixels(o.size()));
            let at = o.square.get().map_or("none".into(), |q| format!("{},{}", q.0, q.1));
            t += &format!("card {:?} {:?} at={at} no={} seen={} beats={} | {x} {y} {} {}\n", c.kind, c.size, c.no, o.seen(&g), o.beats.get(), x + w, y + h);
        }
        t + &self.gallery.get().map_or(String::new(), |g| g.describe())
    }
}

/// Whether Windows itself may move things.
fn animations() -> bool {
    let mut a = ANIMATIONINFO { cbSize: size_of::<ANIMATIONINFO>() as u32, iMinAnimate: 1 };
    let _ = unsafe { SystemParametersInfoW(SPI_GETANIMATION, a.cbSize, Some(&mut a as *mut _ as *mut _), Default::default()) };
    a.iMinAnimate != 0
}

/// Explorer's window with the wallpaper and the icons.
fn desktop(h: HWND) -> bool {
    let mut b = [0u16; 16];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    matches!(String::from_utf16_lossy(&b[..n]).as_str(), "Progman" | "WorkerW")
}

/// None for a window that nobody can see.
fn what(h: HWND) -> Option<Is> {
    unsafe {
        let (mut hidden, mut r) = (0u32, RECT::default());
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || GetWindowRect(h, &mut r).is_err() || r.right - r.left < 2 || r.bottom - r.top < 2 {
            return None;
        }
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut hidden as *mut _ as *mut _, 4);
        if hidden != 0 {
            return None;
        }
        let top = GetWindowLongPtrW(h, GWL_EXSTYLE) as u32 & WS_EX_TOPMOST.0 != 0;
        Some(if desktop(h) { Is::Desktop } else if top { Is::Above } else { Is::Window })
    }
}

impl Outline {
    fn new() -> Result<Rc<Self>> {
        let hwnd = create(w!("lumra widget place"), false)?;
        let o = Rc::new(Self { hwnd, pace: Pace::new(hwnd, STEP) });
        attach(hwnd, o.clone());
        Ok(o)
    }
}

impl Win for Outline {
    fn msg(&self, _: HWND, m: u32, _: WPARAM, _: LPARAM) -> Option<LRESULT> {
        (m == STEP).then(|| {
            me().step();
            LRESULT(0)
        })
    }
}

impl Win for One {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let d = there_is()?;
        if m == WM_WINDOWPOSCHANGING {
            // Nobody else changes its place in the order, also not Windows when a note gets the keyboard.
            if !d.sorting.get() {
                unsafe { (*(l.0 as *mut WINDOWPOS)).flags |= SWP_NOZORDER };
            }
            return Some(LRESULT(0));
        }
        let me = d.cards.try_borrow().ok()?.iter().find(|o| o.hwnd == h).cloned()?;
        let s = app().scale;
        let (x, y) = (lo(l) as f32 / s, hi(l) as f32 / s);
        match m {
            WM_MOUSEACTIVATE => return Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                if d.writes(self) && y > faces::body(self.size()).top - 4.0 {
                    d.typed(|w| {
                        let to = d.letter(w, l);
                        w.text.go(to, down(VK_SHIFT));
                        w.select = true;
                    });
                    unsafe { SetCapture(h) };
                } else {
                    if !d.writes(self) {
                        d.done();
                    }
                    d.press(&me, l);
                }
            }
            WM_MOUSEMOVE => {
                let select = d.writing.borrow().as_ref().filter(|w| w.select && Rc::ptr_eq(&w.one, &me)).map(|w| (d.letter(w, l), w.text.at));
                match select {
                    Some((to, at)) if to != at => d.typed(|w| w.text.go(to, true)),
                    Some(_) => {}
                    None => d.drag(mouse(self, l)),
                }
            }
            WM_LBUTTONUP => {
                let click = d.land();
                if unsafe { GetCapture() } == h {
                    let _ = unsafe { ReleaseCapture() };
                }
                if click {
                    if d.editing() {
                        if inside(&CROSS, x, y) {
                            d.remove(&me);
                        }
                    } else if self.kind() == Kind::Notes && !d.writes(self) {
                        d.write_in(&me, l);
                    }
                }
            }
            WM_CAPTURECHANGED if HWND(l.0 as *mut _) != h => {
                if let Some(w) = d.writing.borrow_mut().as_mut() {
                    w.select = false;
                }
                d.let_go();
            }
            WM_RBUTTONUP => d.context(&me, mouse(self, l)),
            WM_KILLFOCUS if d.writes(self) => d.done(),
            WM_KEYDOWN if d.writes(self) => return d.key(VIRTUAL_KEY(w.0 as u16)).then_some(LRESULT(0)),
            WM_CHAR if d.writes(self) => match w.0 as u16 {
                13 => d.typed(|w| w.text.key(10)),
                u @ 32.. if u != 127 => d.typed(|w| w.text.key(u)),
                _ => {}
            },
            WM_MOUSEWHEEL if d.writes(self) => {
                let lines = |w: &Writing| faces::writing(&app().gfx, w.text.units(), self.size(), s).map_or(0.0, |p| faces::lines(&p));
                if let Some(t) = d.writing.borrow_mut().as_mut() {
                    t.up = (t.up - ((w.0 >> 16) as i16 as f32 / 120.0).round()).clamp(0.0, (lines(t) - 6.0).max(0.0));
                }
                d.draw(self, true);
            }
            WM_TIMER if w.0 == SECOND => d.second(self),
            WM_TIMER if w.0 == REST => {
                let _ = unsafe { KillTimer(Some(h), REST) };
                d.keep_note();
            }
            WM_ENDSESSION if w.0 != 0 => d.keep_note(),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{app::App, dates::Month, sys::Battery};
    use faces::Day;
    use windows::Win32::Graphics::{Direct2D::Common::*, Dxgi::Common::DXGI_FORMAT_B8G8R8A8_UNORM};
    use windows_numerics::Matrix3x2;

    #[test]
    fn they_lie_between_the_windows_and_the_desktop() {
        use Is::*;
        assert_eq!(order(&[Above, Window, Card, Card, Desktop], false), Order::Right);
        assert_eq!(order(&[Above, Card, Card, Desktop], false), Order::Right, "nothing is open");
        assert_eq!(order(&[Above, Window, Desktop], false), Order::Right, "there are none");
        assert_eq!(order(&[Above, Card, Window, Card, Window, Desktop], false), Order::Behind(4), "above a window");
        assert_eq!(order(&[Above, Desktop, Card, Card], false), Order::Raised, "show desktop");
        assert_eq!(order(&[Above, Desktop, Window, Card, Card], false), Order::Raised, "and a window that cannot be minimised");
        assert_eq!(order(&[Above, Card, Card, Desktop, Window], false), Order::Right, "that is where they stay then");
        assert_eq!(order(&[Above, Card, Card, Window, Desktop], false), Order::Behind(3), "a window opens");
        assert_eq!(order(&[Above, Window, Desktop, Card, Card, Window], false), Order::Behind(1), "with the desktop still in front of the others");
        assert_eq!(order(&[Window, Card, Card], false), Order::Right, "Explorer is not there");
        assert_eq!(order(&[Card, Window, Card], false), Order::Behind(1));
        // While they are edited
        assert_eq!(order(&[Above, Card, Card, Window, Desktop], true), Order::Right);
        assert_eq!(order(&[Above, Window, Card, Card, Desktop], true), Order::Raised);
        assert_eq!(order(&[Above, Card, Window, Card, Desktop], true), Order::Raised, "one that was just added");
        assert_eq!(order(&[Above, Desktop, Card], true), Order::Raised);
        assert_eq!(order(&[Above, Window, Desktop], true), Order::Right, "there are none");
    }

    fn day(year: i32, month: i32, day: i32) -> Facts {
        Facts::Day(Day { month: Month { year, month }, day })
    }
    fn clock(hour: u16, minute: u16, second: Option<u16>) -> Facts {
        Facts::Time { hour, minute, second, digits: format!("{hour}:{minute:02} am"), day: Day { month: Month { year: 2026, month: 12 }, day: 26 } }
    }
    fn battery(pct: u8, plugged: bool, left: u32) -> Facts {
        Facts::Battery(Battery { present: true, pct, plugged, charging: plugged && pct < 100, left })
    }
    fn facts(k: Kind) -> Facts {
        match k {
            Kind::Clock => clock(10, 9, None),
            Kind::Calendar | Kind::Date => day(2026, 12, 26),
            Kind::Batteries => battery(82, false, 185),
            Kind::System => Facts::System { cpu: 23, memory: 48, used: "15.2 of 32 GB used".into(), past: (0..60).map(|i| (22.0 + 15.0 * (i as f32 / 5.0).sin() + (i * 7 % 11) as f32) as u8).collect() },
            Kind::Notes => Facts::Note("Water the plants\nBook the train to the coast for the second week\nCall home".into()),
        }
    }

    /// With LUMRA_WIDGETS set, a picture is written there (PPM): all widgets in both sizes, more states of them, and the
    /// gallery, light and dark.
    #[test]
    fn every_state_can_be_drawn() {
        let g = Gfx::new().unwrap();
        g.use_font("Inter");
        let (s, r) = (1.25, 24.0);
        let (wide, high) = (2045, 2 * 1420);
        let mut writing = Text::new("Water the plants\nBook the train to the coast for the second week\nCall home");
        writing.go(6, false);
        writing.go(32, true);
        let mut long = Text::new(&(1..12).map(|i| format!("Line {i}")).collect::<Vec<_>>().join("\n"));
        long.go(1000, false);
        let more: Vec<(Kind, Size, Facts, Option<(&Text, f32)>)> = vec![
            (Kind::Clock, Size::Small, clock(5, 47, Some(20)), None),
            (Kind::Calendar, Size::Small, day(2026, 8, 31), None),
            (Kind::Calendar, Size::Medium, day(2027, 2, 1), None),
            (Kind::Batteries, Size::Small, battery(14, false, 32), None),
            (Kind::Batteries, Size::Small, battery(67, true, 0), None),
            (Kind::Notes, Size::Small, Facts::Note(String::new()), None),
            (Kind::Notes, Size::Medium, Facts::Note(String::new()), Some((&writing, 0.0))),
            (Kind::Notes, Size::Small, Facts::Note(String::new()), Some((&long, 5.0))),
        ];
        let stop = |p: f32, c: [f32; 3]| D2D1_GRADIENT_STOP { position: p, color: rgba(c[0], c[1], c[2], 1.0) };
        let pic = g
            .sprite(wide, high, |rt| unsafe {
                assert_eq!(rt.GetPixelFormat().format, DXGI_FORMAT_B8G8R8A8_UNORM);
                for (half, light) in [true, false].into_iter().enumerate() {
                    let top = (half as i32 * high / 2) as f32;
                    rt.SetTransform(&Matrix3x2::translation(0.0, top));
                    let c = if light { [stop(0.0, [0.86, 0.76, 0.52]), stop(0.5, [0.95, 0.91, 0.86]), stop(1.0, [0.66, 0.72, 0.86])] } else { [stop(0.0, [0.13, 0.07, 0.10]), stop(0.5, [0.31, 0.24, 0.40]), stop(1.0, [0.16, 0.24, 0.50])] };
                    rt.FillRectangle(&rect(0.0, 0.0, wide as f32, high as f32 / 2.0), &gradient(rt, &c, (0.0, 0.0), (wide as f32, high as f32 / 2.0))?);
                    let glass = if light { rgba(0.965, 0.965, 0.98, 0.485) } else { rgba(0.118, 0.118, 0.133, 0.485) }; // as App::tint with the usual setting
                    let card = |x: f32, y: f32, kind: Kind, size: Size, f: &Facts, typing: Option<Typing>, crossed: bool| -> Result<()> {
                        let (w, h) = ((size.width() * s).round(), (grid::SMALL * s).round());
                        rt.SetTransform(&Matrix3x2::translation(x, top + y));
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, w, h), radiusX: r * s, radiusY: r * s }, &brush(rt, glass)?);
                        faces::paint(&g, rt, s, light, size, r, f, typing, kind)?;
                        panel_edge(rt, w, h, r * s, light)?;
                        if crossed {
                            faces::cross(rt, rect(CROSS.left * s, CROSS.top * s, CROSS.right * s, CROSS.bottom * s), light, false)?;
                        }
                        Ok(())
                    };
                    for (i, kind) in grid::KINDS.into_iter().enumerate() {
                        let (x, y) = (20.0 + 675.0 * (i % 3) as f32, 20.0 + 225.0 * (i / 3) as f32);
                        card(x, y, kind, Size::Small, &facts(kind), None, false)?;
                        card(x + 225.0, y, kind, Size::Medium, &facts(kind), None, false)?;
                    }
                    let (mut x, mut y) = (20.0, 470.0);
                    for (i, (kind, size, f, t)) in more.iter().enumerate() {
                        if x + size.width() * s > wide as f32 {
                            (x, y) = (20.0, y + 225.0);
                        }
                        card(x, y, *kind, *size, f, t.map(|(text, up)| Typing { text, up }), i == 1)?;
                        x += size.width() * s + 20.0;
                    }
                    let shelf = gallery::Shelf::new((1536.0, 862.0));
                    rt.SetTransform(&Matrix3x2::translation(340.0, top + 915.0));
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, shelf.w * s, shelf.h * s), radiusX: 26.0 * s, radiusY: 26.0 * s }, &brush(rt, glass)?);
                    let there = |k: Kind, z: Size| matches!((k, z), (Kind::Clock, Size::Small) | (Kind::Notes, Size::Medium));
                    gallery::paint(&g, rt, s, light, 26.0, &shelf, Some(gallery::Zone::Add(Kind::Date, Size::Medium)), !light, facts, there)?;
                }
                Ok(())
            })
            .unwrap();
        assert!(pic.pixels().iter().filter(|p| **p >> 24 == 255).count() > (wide * high) as usize * 9 / 10);
        assert_ne!(App::ink_on(true, 1.0).r, App::ink_on(false, 1.0).r);
        if let Some(p) = std::env::var_os("LUMRA_WIDGETS") {
            let mut out = format!("P6 {} {} 255\n", pic.width() as i32 + 2, pic.height() as i32 + 2).into_bytes();
            out.extend(pic.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(p, out).unwrap();
        }
    }
}
