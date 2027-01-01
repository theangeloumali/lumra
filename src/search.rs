//! The search window: a dark glass pill that grows into a result list, or a grid of all apps.
use crate::{
    app::{App, app},
    apps,
    cfg::Cfg,
    clips, dates,
    disk::{self, Job},
    find,
    gfx::*,
    glass::Glass,
    icons::{self, Icons},
    signs::{Sign, sign},
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
    sync::mpsc::{Sender, channel},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::*,
        System::{DataExchange::*, Memory::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Matrix3x2;

const FILES: u32 = WM_APP + 2;
const COLS: usize = 7;
const ROWS: usize = 11; // of a list
const PASTE: usize = 1; // a timer
const BUTTON: usize = usize::MAX; // the round one beside the empty pill
const TOP: f32 = 0.122; // of the height of the screen, measured on Apple's picture of macOS 27

#[derive(Clone, PartialEq, Debug)]
enum Do {
    Open(String),
    Copy(String),
    Clip(u32),
    Forget, // everything that was copied
}

#[derive(Clone, Debug)]
struct Hit {
    title: String,
    detail: String,
    icon: String,  // app or file icon
    glyph: &'static str, // or a symbol
    act: Do,
}

fn web_address(c: &Cfg) -> String {
    Some(c.s("search.web_address", "")).filter(|a| crate::sets::is_web(a)).unwrap_or_else(|| "https://www.google.com/search?q=".into())
}

pub struct Search {
    pub hwnd: HWND,
    glass: Glass,
    surf: RefCell<Option<Surface>>,
    icons: Icons,
    typed: RefCell<Vec<char>>,
    caret: Cell<usize>,
    hits: RefCell<Vec<Hit>>,
    files: RefCell<Vec<Hit>>,
    sel: Cell<usize>,
    grid: Cell<bool>,
    clips: Cell<bool>,   // the list shows what was copied lately
    scroll: Cell<usize>, // first visible row
    before: Cell<HWND>,  // the window that was in front
    waits: Cell<u32>,    // how often it was looked at since something should be pasted into it
    pub open: Cell<bool>,
    turn: Cell<u32>,
    ask: RefCell<Option<Sender<Job>>>,
    boxes: RefCell<Vec<(f32, f32, f32, f32, usize)>>,
}

impl Search {
    pub fn new(c: &crate::glass::Compose) -> Result<Rc<Self>> {
        let hwnd = create(w!("lumra search"), true)?;
        let s = Rc::new(Self {
            hwnd,
            glass: Glass::new(c).and_then(|g| g.liquid(crate::glass::Kind::Text))?,
            surf: Default::default(),
            icons: Icons::new(hwnd),
            typed: Default::default(),
            caret: Default::default(),
            hits: Default::default(),
            files: Default::default(),
            sel: Default::default(),
            grid: Default::default(),
            clips: Default::default(),
            before: Default::default(),
            waits: Default::default(),
            scroll: Default::default(),
            open: Default::default(),
            turn: Default::default(),
            ask: Default::default(),
            boxes: Default::default(),
        });
        attach(hwnd, s.clone());
        Ok(s)
    }

    pub fn toggle(&self, grid: bool) -> Result<()> {
        if self.open.get() {
            self.close();
            if self.grid.get() == grid {
                return Ok(()); // asked for the same thing again: just close it
            }
        }
        let a = app();
        a.menu().close();
        let front = unsafe { GetForegroundWindow() };
        if front != self.hwnd {
            self.before.set(front); // or it is the same as before, when the grid turns into the list
        }
        self.clips.set(false);
        self.typed.borrow_mut().clear();
        self.caret.set(0);
        self.files.borrow_mut().clear();
        self.grid.set(grid);
        self.scroll.set(0);
        let (w, h) = ((740.0 * a.scale) as i32, (600.0 * a.scale) as i32);
        let (x, y) = ((a.sw - w) / 2, (a.sh as f32 * TOP) as i32);
        *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, w, h)?);
        self.glass.place(x, y, w, h, 0.0)?;
        if grid {
            a.tint(&self.glass)?;
        } else {
            self.glass.set_tint(if a.sheer() { 26 } else { 250 }, 24, 24, 27)?; // the black on top does the rest
        }
        self.open.set(true);
        if !grid && a.cfg().b("search.files", true) {
            // Before anything is typed, so the names are there with the first letter.
            let (tx, rx) = channel();
            let (me, skip, to) = (tx.clone(), a.cfg().s("search.skip", ""), self.hwnd.0 as isize);
            std::thread::spawn(move || disk::worker(rx, me, skip, to, FILES));
            *self.ask.borrow_mut() = Some(tx);
        }
        self.update()?;
        self.glass.show(true);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            stack(&[self.hwnd, self.glass.hwnd]);
            let _ = SetForegroundWindow(self.hwnd);
        }
        Ok(())
    }

    /// Opens the box with what was copied lately, or closes it again.
    pub fn toggle_clips(&self) -> Result<()> {
        if self.open.get() && self.clips.get() {
            self.close();
            return Ok(());
        }
        if !self.open.get() || self.grid.get() {
            self.toggle(false)?;
        }
        self.show_clips(true);
        Ok(())
    }

    fn show_clips(&self, on: bool) {
        self.clips.set(on && clips::on());
        self.typed.borrow_mut().clear();
        self.caret.set(0);
        self.typed_changed();
    }

    pub fn close(&self) {
        if self.open.replace(false) {
            self.glass.show(false);
            unsafe {
                let _ = ShowWindow(self.hwnd, SW_HIDE);
            }
            // Give everything back while closed: pixels, icons and the names of all files.
            *self.surf.borrow_mut() = None;
            self.icons.clear();
            self.hits.borrow_mut().clear();
            *self.ask.borrow_mut() = None;
        }
    }

    fn text(&self) -> String {
        self.typed.borrow().iter().collect()
    }

    /// Finds everything again after the text changed.
    fn update(&self) -> Result<()> {
        let (a, q) = (app(), self.text());
        let c = a.cfg();
        let cat = a.catalog.borrow().clone();
        let mut hits = vec![];
        let hit = |t: &str, d: &str, icon: &str| Hit { title: t.into(), detail: d.into(), icon: icon.into(), glyph: "", act: Do::Open(icon.into()) };
        if self.clips.get() {
            hits = clips::find(&q).into_iter().map(|c| {
                let when = dates::ago(c.at.elapsed().as_secs() as i64);
                let detail = if c.app.is_empty() { when } else { format!("{}, {when}", c.app) };
                let icon = match &c.what { clips::What::Files(v) => v[0].display().to_string(), _ => c.icon };
                Hit { title: c.what.title(), detail, icon, glyph: "\u{E8C8}", act: Do::Clip(c.n) }
            }).collect();
            if !hits.is_empty() && q.is_empty() {
                hits.push(Hit { title: "Clear Clipboard History".into(), detail: String::new(), icon: String::new(), glyph: "\u{E74D}", act: Do::Forget });
            }
        } else if self.grid.get() {
            hits = cat.list.iter().filter(|e| q.trim().is_empty() || find::score(&e.name, &q) > 0).map(|e| hit(&e.name, "", &e.id)).collect();
        } else if !q.trim().is_empty() {
            if let Some(v) = find::calc(&q) {
                let v = find::pretty(v);
                hits.push(Hit { title: v.clone(), detail: "Press Enter to copy".into(), icon: String::new(), glyph: "\u{E8EF}", act: Do::Copy(v) });
            }
            // Apps kept in the dock win against equally good matches.
            let pins = crate::dock::pins().unwrap_or_default();
            let kept = |id: &str| pins.iter().any(|p| p.eq_ignore_ascii_case(id)) as u32 * 25;
            let mut found: Vec<(u32, Hit)> = cat
                .list
                .iter()
                .map(|e| match find::score(&e.name, &q) {
                    0 => (0, hit(&e.name, "App", &e.id)),
                    n => (n + kept(&e.id), hit(&e.name, "App", &e.id)),
                })
                .collect();
            found.extend(find::SETTINGS.iter().map(|s| {
                let h = Hit { title: s.0.into(), detail: "Settings".into(), icon: String::new(), glyph: "\u{E713}", act: Do::Open(s.1.into()) };
                (find::score(s.0, &q).saturating_sub(20), h)
            }));
            found.retain(|f| f.0 > 0);
            found.sort_by_key(|f| std::cmp::Reverse(f.0));
            // Weak letter-by-letter matches are only useful when there is nothing better.
            if found.first().is_some_and(|f| f.0 >= 300) {
                found.retain(|f| f.0 >= 300);
            }
            hits.extend(found.into_iter().take(5).map(|f| f.1));
            // No more than fit under the box, with the web at the end.
            let room = 10 - hits.len();
            hits.extend(self.files.borrow().iter().take(room).cloned());
            if c.b("search.web", true) {
                let url = web_address(&c) + &find::encode(q.trim());
                let ask = find::is_question(&q);
                let title = format!("{} \"{}\"", if ask { "Ask the web" } else { "Search the web for" }, q.trim());
                let web = Hit { title, detail: String::new(), icon: String::new(), glyph: "\u{E774}", act: Do::Open(url) };
                hits.insert(if ask { 0 } else { hits.len() }, web);
            }
        }
        *self.hits.borrow_mut() = hits;
        self.sel.set(0);
        self.render()
    }

    fn typed_changed(&self) {
        self.scroll.set(0);
        self.turn.set(self.turn.get().wrapping_add(1));
        let q = self.text();
        // What still fits stays until the answer comes, so the list does not jump with every letter.
        let low = q.to_lowercase();
        self.files.borrow_mut().retain(|f| low.trim().len() >= 2 && low.split_whitespace().all(|w| f.title.to_lowercase().contains(w)));
        if !self.clips.get() && q.trim().chars().count() >= 2 && let Some(ask) = &*self.ask.borrow() {
            let _ = ask.send(Job::Find(self.turn.get(), q));
        }
        let _ = self.update();
    }

    fn rows_visible(&self) -> usize {
        4
    }

    fn render(&self) -> Result<()> {
        let a = app();
        let s = a.scale;
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        let hits = self.hits.borrow();
        let grid = self.grid.get();
        // The apps follow light and dark mode. Search is dark glass in both, with the shape it has in macOS 27: 6 to 1.
        let light = a.light() && grid;
        let (full, bar) = (surf.w as f32, if grid { 58.0 } else { 86.0 } * s);
        let w = if grid { full } else { 540.0 * s };
        let row = 44.0 * s;
        let h = if grid {
            bar + self.rows_visible() as f32 * 118.0 * s + 14.0 * s
        } else if hits.is_empty() {
            bar
        } else {
            bar + hits.len().min(ROWS) as f32 * row + 14.0 * s
        };
        let left = (full - w) / 2.0;
        let radius = if !grid && h > bar { a.corner() * 1.6 } else if grid { a.corner() * 1.25 } else { bar / 2.0 };
        // A round button beside the empty pill, as on a Mac.
        let ball = 60.0 * s;
        let (bx, by) = (left + w + 14.0 * s, (bar - ball) / 2.0);
        let button = clips::on() && !grid && !self.clips.get() && self.typed.borrow().is_empty();
        let mut panes = vec![(rect(left, 0.0, left + w, h), radius)];
        if button {
            panes.push((rect(bx, by, bx + ball, by + ball), ball / 2.0));
        }
        self.glass.panes(&panes, false)?;
        let (mut boxes, mut pics) = (vec![], vec![]);
        surf.draw(|rt| unsafe {
            if button {
                rt.SetTransform(&Matrix3x2::translation(bx, by));
                night_glass(rt, ball, ball, ball / 2.0, 0.34 + 0.34 * a.clear())?;
                text(rt, &a.gfx.icon_font(20.0 * s)?, "\u{F0E3}", rect(0.0, 0.0, ball, ball), &brush(rt, App::ink_on(false, 0.8))?, Align::Center);
                boxes.push((bx, by, bx + ball, by + ball, BUTTON));
            }
            rt.SetTransform(&Matrix3x2::translation(left, 0.0));
            if grid {
                rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(0.0, 0.0, w, h), radiusX: radius, radiusY: radius }, &brush(rt, rgba(0.5, 0.5, 0.5, 0.012))?);
                panel_edge(rt, w, h, radius, light)?;
            } else {
                // A list needs a darker end than the empty pill, or white text on a white page could not be read.
                night_glass(rt, w, h, radius, if h > bar { 0.56 } else { 0.34 } + 0.34 * a.clear())?;
            }
            let tone = |k: f32| brush(rt, App::ink_on(light, k));
            let (ink, soft) = (tone(1.0)?, tone(0.5)?);
            let big = a.gfx.font(23.0 * s, 400)?;
            let sym = a.gfx.icon_font(20.0 * s)?;
            let lens = if grid { rect(16.0 * s, 0.0, 48.0 * s, bar) } else { rect(w - 66.0 * s, 0.0, w - 34.0 * s, bar) };
            if self.clips.get() {
                text(rt, &sym, "\u{F0E3}", lens, &soft, Align::Center);
            } else {
                sign(rt, Sign::Search, lens, 19.0 * s, &soft)?;
            }
            let (tx, end) = if grid { (56.0 * s, w - 20.0 * s) } else { (38.0 * s, w - 76.0 * s) };
            let area = rect(tx, 0.0, end, bar);
            let q = self.text();
            if q.is_empty() {
                let hint = if self.clips.get() { if hits.is_empty() { "Nothing copied yet" } else { "Clipboard" } } else if grid { "Applications" } else if a.cfg().b("search.web", true) { "Search or Ask" } else { "Search" };
                text(rt, &big, hint, area, &tone(if grid { 0.38 } else { 0.62 })?, Align::Left);
            }
            text(rt, &big, &q, area, &ink, Align::Left);
            let before: String = self.typed.borrow()[..self.caret.get()].iter().collect();
            let cx = (tx + text_width(&a.gfx, &big, &before)? - if q.is_empty() { if grid { 3.0 * s } else { 5.0 * s } } else { 0.0 }).min(end + 2.0 * s);
            // A bar beside or at the place where the next letter goes, `o` further out than the caret.
            let caret = |o: f32, wide: f32, c| Ok::<_, Error>(rt.FillRectangle(&rect(cx + o * s, bar / 2.0 - 14.0 * s, cx + (o + wide) * s, bar / 2.0 + 14.0 * s), &brush(rt, c)?));
            if grid {
                caret(0.0, 2.0, crate::hue::now(a.light()).accent)?;
                rt.FillRectangle(&rect(16.0 * s, bar - 1.0, w - 16.0 * s, bar), &tone(0.12)?);
            } else {
                // white, with a warm and a cold glow beside it
                for (o, k) in [(1.0, 0.34), (2.0, 0.20), (3.0, 0.11), (4.0, 0.05)] {
                    caret(-o, 1.0, rgba(1.0, 0.62, 0.30, k))?;
                    caret(0.8 + o, 1.0, rgba(0.35, 0.62, 1.0, k))?;
                }
                caret(0.0, 1.8, rgba(1.0, 1.0, 1.0, 1.0))?;
            }
            let hot = tone(if grid { 0.12 } else { 0.17 })?;
            if grid {
                let f = a.gfx.font(12.0 * s, 400)?;
                let (cw, ch, ic) = ((w - 28.0 * s) / COLS as f32, 118.0 * s, 62.0 * s);
                for (n, i) in hits.iter().enumerate().skip(self.scroll.get() * COLS).take(self.rows_visible() * COLS) {
                    let k = n - self.scroll.get() * COLS;
                    let (x, y) = (14.0 * s + (k % COLS) as f32 * cw, bar + 8.0 * s + (k / COLS) as f32 * ch);
                    if n == self.sel.get() {
                        rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(x + 3.0 * s, y, x + cw - 3.0 * s, y + ch - 4.0 * s), radiusX: 14.0 * s, radiusY: 14.0 * s }, &hot);
                    }
                    self.icons.want(&i.icon, ic as i32);
                    pics.push((&i.icon, left + x + (cw - ic) / 2.0, y + 11.0 * s, ic));
                    text(rt, &f, &shorten(&a.gfx, &f, &i.title, cw - 10.0 * s)?, rect(x + 4.0 * s, y + 80.0 * s, x + cw - 4.0 * s, y + 102.0 * s), &ink, Align::Center);
                    boxes.push((left + x, y, left + x + cw, y + ch, n));
                }
                return Ok(());
            }
            let (f, d) = (a.gfx.font(15.0 * s, 500)?, a.gfx.font(12.5 * s, 400)?);
            let ic = 28.0 * s;
            let from = if self.clips.get() { self.scroll.get() } else { 0 };
            for (n, i) in hits.iter().enumerate().skip(from).take(ROWS) {
                let y = bar + 7.0 * s + (n - from) as f32 * row;
                if n == self.sel.get() {
                    rt.FillRoundedRectangle(&D2D1_ROUNDED_RECT { rect: rect(12.0 * s, y, w - 12.0 * s, y + row), radiusX: 14.0 * s, radiusY: 14.0 * s }, &hot);
                }
                if i.icon.is_empty() {
                    text(rt, &sym, i.glyph, rect(22.0 * s, y, 54.0 * s, y + row), &ink, Align::Center);
                } else {
                    self.icons.want(&i.icon, ic as i32);
                    pics.push((&i.icon, left + 24.0 * s, y + (row - ic) / 2.0, ic));
                }
                let detail = shorten(&a.gfx, &d, &i.detail, w * 0.42)?;
                let dw = text_width(&a.gfx, &d, &detail)?;
                text(rt, &f, &shorten(&a.gfx, &f, &i.title, w - dw - 112.0 * s)?, rect(64.0 * s, y, w - 20.0 * s, y + row), &ink, Align::Left);
                text(rt, &d, &detail, rect(64.0 * s, y, w - 28.0 * s, y + row), &soft, Align::Right);
                boxes.push((left, y, left + w, y + row, n));
            }
            Ok(())
        })?;
        *self.boxes.borrow_mut() = boxes;
        let to = surf.canvas();
        pics.iter().for_each(|p| self.icons.paint(&to, p.0, p.1, p.2, p.3));
        surf.present((a.sw - surf.w) / 2, (a.sh as f32 * TOP) as i32, 255)
    }

    fn at(&self, l: LPARAM) -> Option<usize> {
        let (x, y) = (lo(l) as f32, hi(l) as f32);
        self.boxes.borrow().iter().find(|b| x >= b.0 && x < b.2 && y >= b.1 && y < b.3).map(|b| b.4)
    }

    fn step(&self, d: i32) {
        let n = self.hits.borrow().len() as i32;
        if n == 0 {
            return;
        }
        let i = self.sel.get() as i32 + d;
        // A list wraps around, a grid stops at its edges.
        self.sel.set(if self.grid.get() { i.clamp(0, n - 1) } else { i.rem_euclid(n) } as usize);
        let row = self.sel.get() / COLS;
        if self.grid.get() {
            self.scroll.set(self.scroll.get().clamp((row + 1).saturating_sub(self.rows_visible()), row));
        } else {
            let row = self.sel.get();
            self.scroll.set(self.scroll.get().clamp((row + 1).saturating_sub(ROWS), row));
        }
        let _ = self.render();
    }

    /// With `only` something copied goes back on the clipboard, and is not pasted.
    fn run(&self, n: usize, only: bool) {
        if n == BUTTON {
            return self.show_clips(true);
        }
        let Some(act) = self.hits.borrow().get(n).map(|h| h.act.clone()) else { return };
        match &act {
            Do::Forget => {
                clips::forget(None);
                return self.show_clips(true);
            }
            Do::Clip(n) => {
                let ok = clips::put(*n) && !only;
                let to = self.before.get();
                if ok && apps::is_app_window(to) {
                    self.waits.set(0);
                    unsafe {
                        let _ = SetForegroundWindow(to);
                        SetTimer(Some(self.hwnd), PASTE, 80, None);
                    }
                }
                return self.close();
            }
            _ => self.close(),
        }
        match act {
            Do::Clip(_) | Do::Forget => {}
            Do::Open(w) => apps::open(&w),
            Do::Copy(t) => copy(&t),
        }
    }

    /// Presses Ctrl+V for the user, but only in the window where they were, and not in a game.
    fn paste(&self) {
        let held = [VK_MENU, VK_SHIFT, VK_CONTROL, VK_LWIN, VK_RWIN, VK_RETURN].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0);
        let there = unsafe { GetForegroundWindow() } == self.before.get();
        if held || !there {
            self.waits.set(self.waits.get() + 1);
            if self.waits.get() < 12 {
                return; // the timer comes again
            }
        }
        let _ = unsafe { KillTimer(Some(self.hwnd), PASTE) };
        if held || !there || crate::full::on() {
            return;
        }
        let key = |k: VIRTUAL_KEY, f| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwFlags: f, ..Default::default() } } };
        let all = [key(VK_CONTROL, Default::default()), key(VK_V, Default::default()), key(VK_V, KEYEVENTF_KEYUP), key(VK_CONTROL, KEYEVENTF_KEYUP)];
        unsafe { SendInput(&all, size_of::<INPUT>() as i32) };
    }

    /// Forgets the chosen one of the things that were copied.
    fn forget(&self) {
        let i = self.sel.get();
        if let Some(Do::Clip(n)) = self.hits.borrow().get(i).map(|h| h.act.clone()) {
            clips::forget(Some(n));
        } else {
            return;
        }
        let top = self.scroll.get();
        let _ = self.update();
        let n = self.hits.borrow().len();
        self.sel.set(i.min(n.saturating_sub(1)));
        self.scroll.set(top.min(n.saturating_sub(ROWS)));
        let _ = self.render();
    }

    fn insert(&self, s: &str) {
        for c in s.chars().filter(|c| !c.is_control()) {
            if self.typed.borrow().len() < 200 {
                self.typed.borrow_mut().insert(self.caret.get(), c);
                self.caret.set(self.caret.get() + 1);
            }
        }
        self.typed_changed();
    }

    fn key(&self, k: VIRTUAL_KEY) -> bool {
        let ctrl = unsafe { GetKeyState(VK_CONTROL.0 as i32) } < 0;
        let (n, at) = (self.typed.borrow().len(), self.caret.get());
        let grid = self.grid.get();
        match k {
            VK_ESCAPE if n > 0 => {
                self.typed.borrow_mut().clear();
                self.caret.set(0);
                self.typed_changed();
            }
            VK_ESCAPE => self.close(),
            VK_RETURN => self.run(self.sel.get(), ctrl),
            VK_C if ctrl && self.clips.get() => self.run(self.sel.get(), true),
            VK_4 if ctrl && !grid && clips::on() => self.show_clips(!self.clips.get()),
            VK_RIGHT if n == 0 && !grid && !self.clips.get() && clips::on() => self.show_clips(true),
            VK_BACK if n == 0 && self.clips.get() => self.show_clips(false),
            VK_DELETE if at == n && self.clips.get() => self.forget(),
            VK_DOWN => self.step(if grid { COLS as i32 } else { 1 }),
            VK_UP => self.step(if grid { -(COLS as i32) } else { -1 }),
            VK_TAB => self.step(1),
            VK_LEFT if grid => self.step(-1),
            VK_RIGHT if grid => self.step(1),
            VK_LEFT | VK_RIGHT | VK_HOME | VK_END => {
                self.caret.set(match k {
                    VK_LEFT => at.saturating_sub(1),
                    VK_RIGHT => (at + 1).min(n),
                    VK_HOME => 0,
                    _ => n,
                });
                let _ = self.render();
            }
            VK_BACK if at > 0 => {
                let from = if ctrl { 0 } else { at - 1 };
                self.typed.borrow_mut().drain(from..at);
                self.caret.set(from);
                self.typed_changed();
            }
            VK_DELETE if at < n => {
                self.typed.borrow_mut().remove(at);
                self.typed_changed();
            }
            VK_V if ctrl => self.insert(&paste(400)),
            _ => return false,
        }
        true
    }

    pub fn describe(&self) -> String {
        let h = self.hits.borrow();
        // What was copied never goes to the disk, except in a test.
        let most = if self.clips.get() && std::env::var_os("LUMRA_CONFIG").is_none() { 0 } else { 12 };
        format!("open={} grid={} typed={:?} results={} clips={}\n", self.open.get(), self.grid.get(), self.text(), h.len(), self.clips.get())
            + &h.iter().take(most).map(|h| format!("{} | {} | {:?}", h.title, h.detail, h.act)).collect::<Vec<_>>().join("\n")
    }
}

/// Cuts text that is too wide and ends it with an ellipsis.
pub fn shorten(g: &Gfx, f: &windows::Win32::Graphics::DirectWrite::IDWriteTextFormat, s: &str, w: f32) -> Result<String> {
    if text_width(g, f, s)? <= w {
        return Ok(s.into());
    }
    let c: Vec<char> = s.chars().collect();
    let (mut lo, mut hi) = (0, c.len());
    while lo < hi {
        let mid = (lo + hi).div_ceil(2);
        if text_width(g, f, &(c[..mid].iter().collect::<String>() + "…"))? <= w { lo = mid } else { hi = mid - 1 }
    }
    Ok(c[..lo].iter().collect::<String>() + "…")
}

const UNICODE_TEXT: u32 = 13;

/// The text on the clipboard, up to this many letters.
pub fn paste(most: usize) -> String {
    unsafe {
        if OpenClipboard(None).is_err() {
            return String::new();
        }
        let mut out = String::new();
        if let Ok(h) = GetClipboardData(UNICODE_TEXT) {
            let g = HGLOBAL(h.0);
            let p = GlobalLock(g) as *const u16;
            if !p.is_null() {
                let max = GlobalSize(g) / 2;
                let b = std::slice::from_raw_parts(p, max.min(most));
                out = String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(b.len())]);
                let _ = GlobalUnlock(g);
            }
        }
        let _ = CloseClipboard();
        out
    }
}

pub fn copy(t: &str) {
    unsafe {
        let b = wide(t);
        if OpenClipboard(Some(app().main)).is_err() {
            return;
        }
        let _ = EmptyClipboard();
        if let Ok(g) = GlobalAlloc(GMEM_MOVEABLE, b.len() * 2) {
            let p = GlobalLock(g) as *mut u16;
            if !p.is_null() {
                std::ptr::copy_nonoverlapping(b.as_ptr(), p, b.len());
                let _ = GlobalUnlock(g);
                let _ = SetClipboardData(UNICODE_TEXT, Some(HANDLE(g.0)));
            }
        }
        let _ = CloseClipboard();
    }
}

impl Win for Search {
    fn msg(&self, _: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_ACTIVATE if w.0 & 0xffff == 0 => self.close(),
            WM_KEYDOWN => {
                if !self.key(VIRTUAL_KEY(w.0 as u16)) {
                    return None;
                }
            }
            WM_CHAR => {
                if let Some(c) = char::from_u32(w.0 as u32).filter(|c| !c.is_control()) {
                    self.insert(&c.to_string());
                }
            }
            WM_MOUSEMOVE => {
                if let Some(n) = self.at(l).filter(|n| *n != self.sel.get() && *n != BUTTON) {
                    self.sel.set(n);
                    let _ = self.render();
                }
            }
            WM_LBUTTONUP => {
                if let Some(n) = self.at(l) {
                    self.run(n, false);
                }
            }
            WM_MOUSEWHEEL if self.grid.get() => {
                let rows = self.hits.borrow().len().div_ceil(COLS);
                let max = rows.saturating_sub(self.rows_visible());
                let up = (w.0 >> 16) as i16 > 0;
                self.scroll.set(if up { self.scroll.get().saturating_sub(1) } else { (self.scroll.get() + 1).min(max) });
                let _ = self.render();
            }
            WM_MOUSEWHEEL if self.clips.get() => {
                let max = self.hits.borrow().len().saturating_sub(ROWS);
                let up = (w.0 >> 16) as i16 > 0;
                self.scroll.set(if up { self.scroll.get().saturating_sub(1) } else { (self.scroll.get() + 1).min(max) });
                let _ = self.render();
            }
            WM_TIMER if w.0 == PASTE => self.paste(),
            icons::LOADED => {
                self.icons.loaded(l);
                let _ = self.render();
            }
            FILES => {
                let (turn, found) = *unsafe { Box::from_raw(l.0 as *mut disk::Found) };
                if self.open.get() && !self.clips.get() && turn == self.turn.get() {
                    *self.files.borrow_mut() = found
                        .into_iter()
                        .map(|f| Hit { title: f.name, detail: f.path.rsplit_once('\\').map_or(String::new(), |d| d.0.into()), icon: f.path.clone(), glyph: "", act: Do::Open(f.path) })
                        .collect();
                    let keep = self.sel.get();
                    let _ = self.update();
                    self.sel.set(keep.min(self.hits.borrow().len().saturating_sub(1)));
                    let _ = self.render();
                }
            }
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

/// Reads a shortcut such as "alt+space" or "ctrl+shift+k".
pub fn hotkey(s: &str) -> Option<(HOT_KEY_MODIFIERS, u32)> {
    let mut mods = MOD_NOREPEAT;
    let mut key = None;
    for p in s.split('+').map(|p| p.trim().to_lowercase()) {
        match p.as_str() {
            "alt" => mods |= MOD_ALT,
            "ctrl" | "control" => mods |= MOD_CONTROL,
            "shift" => mods |= MOD_SHIFT,
            "win" => mods |= MOD_WIN,
            "space" => key = Some(VK_SPACE.0 as u32),
            "printscreen" => key = Some(VK_SNAPSHOT.0 as u32),
            "enter" => key = Some(VK_RETURN.0 as u32),
            "backspace" => key = Some(VK_BACK.0 as u32),
            "left" => key = Some(VK_LEFT.0 as u32),
            "right" => key = Some(VK_RIGHT.0 as u32),
            "up" => key = Some(VK_UP.0 as u32),
            "down" => key = Some(VK_DOWN.0 as u32),
            p if p.len() == 1 && p.as_bytes()[0].is_ascii_alphanumeric() => key = Some(p.to_uppercase().as_bytes()[0] as u32),
            p => key = Some(p.strip_prefix('f')?.parse::<u32>().ok().filter(|n| (1..=12).contains(n))? + 0x6F),
        }
    }
    key.filter(|k| mods != MOD_NOREPEAT || *k == VK_SNAPSHOT.0 as u32).map(|k| (mods, k))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn shortcuts() {
        assert_eq!(hotkey("alt+space"), Some((MOD_NOREPEAT | MOD_ALT, 0x20)));
        assert_eq!(hotkey("Ctrl + Shift + K"), Some((MOD_NOREPEAT | MOD_CONTROL | MOD_SHIFT, 0x4B)));
        assert_eq!(hotkey("win+f5"), Some((MOD_NOREPEAT | MOD_WIN, 0x74)));
        assert_eq!(hotkey("printscreen"), Some((MOD_NOREPEAT, 0x2C)));
        assert_eq!(hotkey("ctrl+win+alt+left"), Some((MOD_NOREPEAT | MOD_CONTROL | MOD_WIN | MOD_ALT, 0x25)));
        for bad in ["", "space", "alt", "alt+banana", "f13", "left", "enter"] {
            assert_eq!(hotkey(bad), None, "{bad}");
        }
    }
}
