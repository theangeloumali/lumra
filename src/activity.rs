//! Activity Monitor: which programs are running, how busy they are and how much memory they take. A window of its own, see
//! own.rs. It looks every two seconds, and not at all while it is minimised.
use crate::{
    app::{App, app},
    cfg,
    gfx::*,
    icons::{self, Icons},
    own::{self, ACTIVITY, CORNER, Frame, Inside},
    procs::{self, About, Group, Load, Ram, Sampler},
    signs::{Sign, To, path, sign},
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    cmp::Ordering,
    collections::{HashMap, HashSet, VecDeque},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Direct2D::{Common::*, *},
        UI::{Controls::WM_MOUSELEAVE, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Vector2;

const W: f32 = 740.0;
const H: f32 = 560.0;
const BAR: f32 = 52.0;
const HEAD: f32 = 24.0; // the titles of the columns
const LINE: f32 = 22.0;
const FOOT: f32 = 100.0;
const LINES: usize = 17;
const TOP: f32 = BAR + HEAD + 2.0;
const SIDE: f32 = 16.0;
const COLUMN: f32 = 94.0;
const PAST: usize = 60; // looks that the picture at the bottom remembers
const TICK: usize = 1;
const NAMED: u32 = WM_APP + 21;

#[derive(Clone, Copy, PartialEq, Debug)]
enum By {
    Name,
    Cpu,
    Time,
    Memory,
    Threads,
    Count,
}
use By::*;

struct Page {
    name: &'static str,
    columns: &'static [(By, &'static str)], // after the name, from left to right
    first: By,
}
const PAGES: [Page; 2] = [
    Page { name: "CPU", columns: &[(Cpu, "% CPU"), (Time, "CPU Time"), (Threads, "Threads"), (Count, "Processes")], first: Cpu },
    Page { name: "Memory", columns: &[(Memory, "Memory"), (Threads, "Threads"), (Count, "Processes")], first: Memory },
];

#[derive(Clone, Copy, PartialEq, Debug)]
enum Zone {
    Close,
    Mini,
    Stop,
    Page(usize),
    Find,
    Head(By),
    /// A line, counted from the first one in the list.
    Line(usize),
    Quit,
    Force,
    Cancel,
}

/// The question before a program is stopped.
#[derive(Clone, Default)]
struct Ask {
    group: Group,
    name: String,
    windows: bool, // it can be asked to close
    failed: bool,  // Windows did not let us end it
}

/// Everything that the picture shows.
struct View {
    page: usize,
    sort: [(By, bool); 2], // and whether the largest is on top
    all: Vec<Group>,
    names: HashMap<String, About>,
    find: String,
    first: usize,
    picked: Option<String>, // the key of a program
    ask: Option<Ask>,
    hover: Option<Zone>,
    pressed: Option<Zone>,
    past: VecDeque<(Load, f32)>, // the processor, and the part of the memory in use
    memory: Ram,
}

impl Default for View {
    fn default() -> Self {
        Self {
            page: 0,
            sort: [0, 1].map(|i| (PAGES[i].first, true)),
            all: vec![],
            names: HashMap::new(),
            find: String::new(),
            first: 0,
            picked: None,
            ask: None,
            hover: None,
            pressed: None,
            past: VecDeque::new(),
            memory: Default::default(),
        }
    }
}

impl View {
    fn name<'a>(&'a self, g: &'a Group) -> &'a str {
        self.names.get(&g.key).map_or_else(|| g.file.strip_suffix(".exe").unwrap_or(&g.file), |a| &a.name)
    }

    /// The programs that match what was typed, in the order of the chosen column.
    fn list(&self) -> Vec<&Group> {
        let find = self.find.to_lowercase();
        let mut v: Vec<&Group> = self.all.iter().filter(|g| find.is_empty() || g.key.contains(&find) || self.name(g).to_lowercase().contains(&find)).collect();
        let (by, down) = self.sort[self.page];
        let names = |a: &Group, b: &Group| self.name(a).to_lowercase().cmp(&self.name(b).to_lowercase()).then_with(|| a.key.cmp(&b.key));
        v.sort_by(|a, b| {
            let o = match by {
                Name => Ordering::Equal,
                Cpu => a.cpu.total_cmp(&b.cpu),
                Time => a.time.cmp(&b.time),
                Memory => a.memory.cmp(&b.memory),
                Threads => a.threads.cmp(&b.threads),
                Count => a.pids.len().cmp(&b.pids.len()),
            };
            // Names go from A to Z, also among equal numbers.
            if by == Name { if down { names(b, a) } else { names(a, b) } } else { (if down { o.reverse() } else { o }).then_with(|| names(a, b)) }
        });
        v
    }

    fn picked(&self) -> Option<&Group> {
        self.all.iter().find(|g| Some(&g.key) == self.picked.as_ref())
    }

    fn end(&self) -> usize {
        self.list().len().saturating_sub(LINES)
    }

    fn zones(&self) -> Vec<(Zone, D2D_RECT_F)> {
        let mut v = vec![(Zone::Close, rect(13.0, 13.0, 31.0, 31.0)), (Zone::Mini, rect(33.0, 13.0, 51.0, 31.0))];
        if let Some(a) = &self.ask {
            let p = panel();
            let (l, r, b) = (p.left + 18.0, p.right - 18.0, p.bottom - 18.0);
            if a.failed {
                v.push((Zone::Cancel, rect(l, b - 30.0, r, b)));
                return v;
            }
            let n = if a.windows { 3.0 } else { 2.0 };
            let w = (r - l - 8.0 * (n - 1.0)) / n;
            let at = |i: f32| rect(l + (w + 8.0) * i, b - 30.0, l + (w + 8.0) * i + w, b);
            v.push((Zone::Cancel, at(0.0)));
            v.push((Zone::Force, at(1.0)));
            if a.windows {
                v.push((Zone::Quit, at(2.0)));
            }
            return v;
        }
        v.push((Zone::Stop, rect(236.0, 11.0, 270.0, 41.0)));
        v.extend((0..PAGES.len()).map(|i| (Zone::Page(i), rect(TABS + 82.0 * i as f32, 13.0, TABS + 82.0 * (i + 1) as f32, 39.0))));
        v.push((Zone::Find, rect(W - SIDE - 176.0, 11.0, W - SIDE, 41.0)));
        v.push((Zone::Head(Name), rect(SIDE - 6.0, BAR, column(self.page, 0).0, BAR + HEAD)));
        v.extend(PAGES[self.page].columns.iter().enumerate().map(|(i, c)| {
            let (l, r) = column(self.page, i);
            (Zone::Head(c.0), rect(l, BAR, r, BAR + HEAD))
        }));
        let n = self.list().len();
        v.extend((self.first..n.min(self.first + LINES)).map(|i| {
            let y = TOP + LINE * (i - self.first) as f32;
            (Zone::Line(i), rect(8.0, y, W - 8.0, y + LINE))
        }));
        v
    }

    fn zone_at(&self, x: f32, y: f32) -> Option<Zone> {
        self.zones().into_iter().find(|(_, r)| x >= r.left && x < r.right && y >= r.top && y < r.bottom).map(|z| z.0)
    }
}

const TABS: f32 = W / 2.0 - 82.0;

/// The question lies over the list.
fn panel() -> D2D_RECT_F {
    rect(W / 2.0 - 190.0, 150.0, W / 2.0 + 190.0, 338.0)
}

/// Where a column begins and ends.
fn column(page: usize, i: usize) -> (f32, f32) {
    let r = W - SIDE - COLUMN * (PAGES[page].columns.len() - 1 - i) as f32;
    (r - COLUMN, r)
}

fn bytes(b: u64) -> String {
    let b = b as f64;
    if b >= 1073741824.0 {
        format!("{:.2} GB", b / 1073741824.0)
    } else if b >= 1048576.0 {
        format!("{:.1} MB", b / 1048576.0)
    } else {
        format!("{:.0} KB", b / 1024.0)
    }
}

/// Time of the processor, as 1:02:03.45.
fn clock(t: u64) -> String {
    let c = t / 100_000; // hundredths of a second
    let (h, m, s) = (c / 360_000, c / 6000 % 60, c / 100 % 60);
    if h > 0 { format!("{h}:{m:02}:{s:02}.{:02}", c % 100) } else { format!("{m}:{s:02}.{:02}", c % 100) }
}

/// A count with a comma after the thousands.
fn count(n: u32) -> String {
    let t = n.to_string();
    if t.len() > 3 { format!("{},{}", &t[..t.len() - 3], &t[t.len() - 3..]) } else { t }
}

fn cell(g: &Group, by: By) -> String {
    match by {
        Name => String::new(),
        Cpu => format!("{:.1}", g.cpu),
        Time => clock(g.time),
        Memory => bytes(g.memory),
        Threads => count(g.threads),
        Count => count(g.pids.len() as u32),
    }
}

const BLUE: [f32; 3] = [0.0, 0.48, 1.0];
const RED: [f32; 3] = [1.0, 0.27, 0.23];

/// Draws all but the icons.
fn paint(g: &Gfx, rt: &ID2D1RenderTarget, s: f32, light: bool, active: bool, solid: bool, v: &View) -> Result<()> {
    let big = |r: D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
    let round = |r: D2D_RECT_F, k: f32| D2D1_ROUNDED_RECT { rect: big(r), radiusX: k * s, radiusY: k * s };
    let hot = |z: Zone| v.hover == Some(z) || v.pressed == Some(z);
    let zones = v.zones();
    unsafe {
        let tone = |a: f32| brush(rt, App::ink_on(light, a));
        let (ink, soft, line, off, warm) = (tone(1.0)?, tone(0.55)?, tone(0.09)?, tone(0.16)?, tone(0.07)?);
        let hue = crate::hue::now(light);
        let (select, select_ink, accent, accent_ink) = (brush(rt, hue.select)?, brush(rt, hue.select_ink)?, brush(rt, hue.accent)?, brush(rt, hue.accent_ink)?);
        let font = |n: f32, w: i32| g.font_cut(n * s, w);
        let (name, small) = (font(12.0, 400)?, font(11.0, 400)?);
        // the bar at the top is glass, the rest is solid
        let all = rect(0.0, 0.0, W, H);
        let part = |t: f32, b: f32, c: D2D1_COLOR_F| -> Result<()> {
            rt.PushAxisAlignedClip(&big(rect(0.0, t, W, b)), D2D1_ANTIALIAS_MODE_ALIASED);
            let b = brush(rt, c);
            if let Ok(b) = &b {
                rt.FillRoundedRectangle(&round(all, CORNER), b);
            }
            rt.PopAxisAlignedClip();
            b.map(|_| ())
        };
        let thick = if solid { 1.0 } else { 0.55 };
        part(0.0, BAR, if light { rgba(0.94, 0.94, 0.96, thick) } else { rgba(0.17, 0.17, 0.19, thick) })?;
        part(BAR, H, if light { rgba(1.0, 1.0, 1.0, 1.0) } else { rgba(0.118, 0.118, 0.128, 1.0) })?;
        part(H - FOOT, H, tone(0.035)?.GetColor())?;
        rt.FillRectangle(&big(rect(0.0, BAR - 0.4, W, BAR + 0.4)), &line);
        rt.FillRectangle(&big(rect(SIDE, BAR + HEAD, W - SIDE, BAR + HEAD + 0.8)), &line);
        rt.FillRectangle(&big(rect(0.0, H - FOOT - 0.4, W, H - FOOT + 0.4)), &line);
        panel_edge(rt, W * s, H * s, CORNER * s, light)?;
        own::lights(rt, s, light, active, matches!(v.hover, Some(Zone::Close | Zone::Mini)), false)?;
        text(rt, &font(13.0, 700)?, ACTIVITY.name, big(rect(84.0, 9.0, 232.0, 27.0)), &ink, Align::Left);
        let list = v.list();
        let under = if v.find.is_empty() { "All Programs".into() } else { format!("{} found", list.len()) };
        text(rt, &small, &under, big(rect(84.0, 26.0, 232.0, 41.0)), &soft, Align::Left);
        // stop
        let pick = v.picked();
        if let Some((_, r)) = zones.iter().find(|z| z.0 == Zone::Stop) {
            rt.FillRoundedRectangle(&round(*r, 15.0), if pick.is_some() && hot(Zone::Stop) { &off } else { &warm });
            sign(rt, Sign::Cross, big(*r), 13.0 * s, if pick.is_some() { &ink } else { &off })?;
        }
        // the two pages, as one capsule
        rt.FillRoundedRectangle(&round(rect(TABS - 3.0, 10.0, TABS + 82.0 * PAGES.len() as f32 + 3.0, 42.0), 16.0), &warm);
        for (i, p) in PAGES.iter().enumerate() {
            let r = rect(TABS + 82.0 * i as f32, 13.0, TABS + 82.0 * (i + 1) as f32, 39.0);
            if i == v.page {
                rt.FillRoundedRectangle(&round(r, 13.0), &brush(rt, if light { rgba(1.0, 1.0, 1.0, 0.95) } else { rgba(1.0, 1.0, 1.0, 0.20) })?);
            } else if hot(Zone::Page(i)) {
                rt.FillRoundedRectangle(&round(r, 13.0), &warm);
            }
            text(rt, &font(12.0, if i == v.page { 600 } else { 500 })?, p.name, big(r), &ink, Align::Center);
        }
        // search
        let f = rect(W - SIDE - 176.0, 11.0, W - SIDE, 41.0);
        rt.FillRoundedRectangle(&round(f, 15.0), &warm);
        sign(rt, Sign::Search, big(rect(f.left + 8.0, f.top, f.left + 26.0, f.bottom)), 12.0 * s, &soft)?;
        let at = big(rect(f.left + 30.0, f.top, f.right - 12.0, f.bottom));
        if v.find.is_empty() {
            text(rt, &name, "Search", at, &soft, Align::Left);
        } else {
            // The end of a long text is what one is typing, so that is the part to see.
            let w = text_width(g, &name, &v.find)?;
            let long = w > at.right - at.left;
            text(rt, &name, &v.find, at, &ink, if long { Align::Right } else { Align::Left });
            let x = if long { at.right } else { at.left + w } + 1.0;
            rt.FillRectangle(&rect(x, (f.top + 8.0) * s, x + 1.2 * s, (f.bottom - 8.0) * s), &accent);
        }
        // the titles of the columns
        let (by, down) = v.sort[v.page];
        let head = |b: By, t: &str, r: D2D_RECT_F, a: Align| -> Result<()> {
            if hot(Zone::Head(b)) {
                rt.FillRoundedRectangle(&round(rect(r.left - 6.0, r.top + 3.0, r.right + 6.0, r.bottom - 2.0), 5.0), &warm);
            }
            text(rt, &font(11.0, if b == by { 600 } else { 500 })?, t, big(rect(r.left, r.top, r.right, r.bottom)), if b == by { &ink } else { &soft }, a);
            Ok(())
        };
        let arrow = |x: f32| {
            let (y, d) = (BAR + HEAD / 2.0, if down { 1.0 } else { -1.0 });
            let p = |dx: f32, dy: f32| Vector2 { X: (x + dx) * s, Y: (y + dy * d) * s };
            rt.DrawLine(p(-3.0, -1.5), p(0.0, 1.5), &soft, 1.2 * s, None);
            rt.DrawLine(p(0.0, 1.5), p(3.0, -1.5), &soft, 1.2 * s, None);
        };
        head(Name, "Program", rect(SIDE + 2.0, BAR, column(v.page, 0).0, BAR + HEAD), Align::Left)?;
        if by == Name {
            arrow(SIDE + 2.0 + text_width(g, &font(11.0, 600)?, "Program")? / s + 8.0);
        }
        for (i, (b, t)) in PAGES[v.page].columns.iter().enumerate() {
            let (l, r) = column(v.page, i);
            head(*b, t, rect(l + 12.0, BAR, r - 2.0, BAR + HEAD), Align::Right)?;
            if *b == by {
                arrow(r - 2.0 - text_width(g, &font(11.0, 600)?, t)? / s - 8.0);
            }
        }
        // the programs
        let numbers = font(12.0, 400)?;
        for i in 0..LINES {
            let y = TOP + LINE * i as f32;
            let r = rect(8.0, y, W - 8.0, y + LINE);
            let g = list.get(v.first + i);
            let here = g.is_some_and(|g| Some(&g.key) == v.picked.as_ref());
            if here {
                rt.FillRoundedRectangle(&round(r, 6.0), if active { &select } else { &off });
            } else if i % 2 == 1 {
                rt.FillRoundedRectangle(&round(r, 6.0), &brush(rt, App::ink_on(light, 0.045))?);
            }
            let Some(g) = g else { continue };
            let ink = if here && active { &select_ink } else { &ink };
            text(rt, &name, v.name(g), big(rect(SIDE + 24.0, y, column(v.page, 0).0 + 14.0, y + LINE)), ink, Align::Left);
            for (n, (b, _)) in PAGES[v.page].columns.iter().enumerate() {
                let (l, r) = column(v.page, n);
                text(rt, &numbers, &cell(g, *b), big(rect(l, y, r - 2.0, y + LINE)), ink, Align::Right);
            }
        }
        if list.is_empty() {
            let t = if v.all.is_empty() { "Looking..." } else { "Nothing found" };
            text(rt, &font(13.0, 500)?, t, big(rect(0.0, TOP + 120.0, W, TOP + 150.0)), &soft, Align::Center);
        }
        if list.len() > LINES {
            let (n, high) = (list.len() as f32, LINE * LINES as f32 - 8.0);
            let (a, b) = (v.first as f32 / n, (v.first + LINES) as f32 / n);
            rt.FillRoundedRectangle(&round(rect(W - 6.5, TOP + 4.0 + high * a, W - 3.0, TOP + 4.0 + high * b), 1.75), &off);
        }
        foot(g, rt, s, light, v)?;
        if let Some(a) = &v.ask {
            rt.FillRoundedRectangle(&round(all, CORNER), &brush(rt, rgba(0.0, 0.0, 0.0, if light { 0.18 } else { 0.40 }))?);
            let p = panel();
            for (o, k) in [(9.0, 0.03), (5.0, 0.05), (2.0, 0.07)] {
                rt.FillRoundedRectangle(&round(rect(p.left - o, p.top - o + 4.0, p.right + o, p.bottom + o + 4.0), 18.0 + o), &brush(rt, rgba(0.0, 0.0, 0.0, k))?);
            }
            rt.FillRoundedRectangle(&round(p, 18.0), &brush(rt, if light { rgba(0.97, 0.97, 0.98, 1.0) } else { rgba(0.20, 0.20, 0.215, 1.0) })?);
            rt.DrawRoundedRectangle(&round(rect(p.left + 0.4, p.top + 0.4, p.right - 0.4, p.bottom - 0.4), 17.6), &line, 0.8 * s, None);
            let (title, note) = question(a);
            let inner = |t: f32, b: f32| big(rect(p.left + 22.0, p.top + t, p.right - 22.0, p.top + b));
            let bold = font(14.0, 700)?;
            let lines = line_count(g, &bold, &title, (p.right - p.left - 44.0) * s).min(2) as f32;
            paragraph(rt, &bold, &title, inner(20.0, 20.0 + 19.0 * lines), 19.0 * s, &ink);
            paragraph(rt, &font(12.0, 400)?, &note, inner(28.0 + 19.0 * lines, 134.0), 16.0 * s, &soft);
            for (z, r) in &zones {
                let (label, main) = match z {
                    Zone::Cancel => (if a.failed { "OK" } else { "Cancel" }, a.failed),
                    Zone::Force => ("Force Quit", false),
                    Zone::Quit => ("Quit", true),
                    _ => continue,
                };
                rt.FillRoundedRectangle(&round(*r, 15.0), if main { &accent } else if hot(*z) { &off } else { &warm });
                if main && hot(*z) {
                    rt.FillRoundedRectangle(&round(*r, 15.0), &brush(rt, rgba(0.0, 0.0, 0.0, 0.12))?);
                }
                text(rt, &font(13.0, 500)?, label, big(*r), if main { &accent_ink } else { &ink }, Align::Center);
            }
        }
    }
    Ok(())
}

fn question(a: &Ask) -> (String, String) {
    if a.failed {
        return (format!("“{}” is still running.", a.name), "Windows did not allow it to be stopped. Programs of the system and of an administrator are protected.".into());
    }
    let n = a.group.pids.len();
    let force = if n == 1 { "Force Quit ends it at once. What is not saved in it is lost.".into() } else { format!("Force Quit ends all {n} of its processes at once. What is not saved in it is lost.") };
    let title = format!("Are you sure you want to quit “{}”?", a.name);
    (title, if a.windows { format!("Quit closes its windows, and it can still ask you to save. {force}") } else { format!("It has no window that could be closed. {force}") })
}

/// The numbers for the whole PC, and a picture of the last two minutes.
fn foot(g: &Gfx, rt: &ID2D1RenderTarget, s: f32, light: bool, v: &View) -> Result<()> {
    let big = |r: D2D_RECT_F| rect(r.left * s, r.top * s, r.right * s, r.bottom * s);
    let (t, third) = (H - FOOT, (W - 2.0 * SIDE - 32.0) / 3.0);
    let col = |i: f32| SIDE + (third + 16.0) * i;
    let ink = brush(rt, App::ink_on(light, 1.0))?;
    let soft = brush(rt, App::ink_on(light, 0.55))?;
    let line = brush(rt, App::ink_on(light, 0.09))?;
    let (plain, bold) = (g.font_cut(11.0 * s, 400)?, g.font_cut(11.0 * s, 600)?);
    let say = |c: f32, i: usize, label: &str, value: &str, colour: Option<[f32; 3]>| -> Result<()> {
        let y = t + 12.0 + 19.0 * i as f32;
        let r = big(rect(col(c), y, col(c) + third, y + 19.0));
        text(rt, &plain, label, r, &soft, Align::Left);
        let own = colour.map(|c| brush(rt, rgba(c[0], c[1], c[2], 1.0))).transpose()?;
        text(rt, &bold, value, r, own.as_ref().unwrap_or(&ink), Align::Right);
        if i > 0 {
            unsafe { rt.FillRectangle(&big(rect(col(c), y - 0.3, col(c) + third, y + 0.3)), &line) };
        }
        Ok(())
    };
    let (load, m) = (v.past.back().map(|p| p.0).unwrap_or_default(), v.memory);
    let percent = |p: f32| format!("{p:.1}%");
    if v.page == 0 {
        say(0.0, 0, "System", &percent(load.system), Some(RED))?;
        say(0.0, 1, "User", &percent(load.user), Some(BLUE))?;
        say(0.0, 2, "Idle", &percent((100.0 - load.system - load.user).max(0.0)), None)?;
        say(2.0, 0, "Threads", &count(m.threads), None)?;
        say(2.0, 1, "Processes", &count(m.processes), None)?;
        say(2.0, 2, "Programs", &count(v.all.len() as u32), None)?;
    } else {
        say(0.0, 0, "Physical Memory", &bytes(m.all), None)?;
        say(0.0, 1, "Memory Used", &bytes(m.all.saturating_sub(m.free)), None)?;
        say(0.0, 2, "Available", &bytes(m.free), None)?;
        say(2.0, 0, "Cached Files", &bytes(m.cached), None)?;
        say(2.0, 1, "Asked For", &bytes(m.promised), None)?;
        say(2.0, 2, "Processes", &count(m.processes), None)?;
    }
    // the picture
    let b = rect(col(1.0), t + 14.0, col(1.0) + third, H - 14.0);
    let title = if v.page == 0 { "CPU LOAD" } else { "MEMORY USED" };
    text(rt, &g.font_cut(9.5 * s, 600)?, title, big(rect(b.left, b.top - 2.0, b.right, b.top + 11.0)), &soft, Align::Center);
    let b = rect(b.left, b.top + 14.0, b.right, b.bottom);
    let shape = D2D1_ROUNDED_RECT { rect: big(b), radiusX: 5.0 * s, radiusY: 5.0 * s };
    unsafe { rt.FillRoundedRectangle(&shape, &brush(rt, App::ink_on(light, 0.045))?) };
    let used = v.past.back().map_or(0.0, |p| p.1);
    let mood = if used < 75.0 { [0.20, 0.78, 0.35] } else if used < 90.0 { [1.0, 0.74, 0.18] } else { RED };
    // Two areas for the processor: everything in blue, and what Windows itself needs in red in front of it.
    let areas: Vec<([f32; 3], Box<dyn Fn(&(Load, f32)) -> f32>)> =
        if v.page == 0 { vec![(BLUE, Box::new(|p| p.0.system + p.0.user)), (RED, Box::new(|p| p.0.system))] } else { vec![(mood, Box::new(|p| p.1))] };
    let (wide, high) = (b.right - b.left, b.bottom - b.top);
    let x = |i: usize| b.right - wide * (v.past.len() - 1 - i) as f32 / (PAST - 1) as f32;
    let y = |p: f32| b.bottom - 1.0 - (high - 3.0) * (p / 100.0).clamp(0.0, 1.0);
    if v.past.len() > 1 {
        for (c, of) in &areas {
            let top: Vec<To> = v.past.iter().enumerate().map(|(i, p)| To::Line(x(i), y(of(p)))).collect();
            let map = |x: f32, y: f32| Vector2 { X: x * s, Y: y * s };
            let mut whole = vec![];
            whole.extend(v.past.iter().enumerate().map(|(i, p)| To::Line(x(i), y(of(p)))));
            whole.push(To::Line(b.right, b.bottom - 1.0));
            unsafe {
                rt.FillGeometry(&path(rt, (x(0), b.bottom - 1.0), &whole, true, map)?, &brush(rt, rgba(c[0], c[1], c[2], 0.28))?, None);
                rt.DrawGeometry(&path(rt, (x(0), y(of(&v.past[0]))), &top[1..], false, map)?, &brush(rt, rgba(c[0], c[1], c[2], 1.0))?, 1.3 * s, None);
            }
        }
    }
    unsafe { rt.DrawRoundedRectangle(&shape, &line, 0.8 * s, None) };
    Ok(())
}

struct Monitor {
    frame: Frame,
    view: RefCell<View>,
    icons: Icons,
    sampler: RefCell<Sampler>,
    asked: RefCell<HashSet<String>>, // programs whose names are being looked up
    mouse: Cell<isize>,
}

impl Inside for Monitor {
    fn frame(&self) -> &Frame {
        &self.frame
    }

    fn render(&self) -> Result<()> {
        let a = app();
        let (s, v) = (a.scale, self.view.borrow());
        self.frame.surf().draw(|rt| paint(&a.gfx, rt, s, a.light(), self.frame.active.get(), self.frame.solid.get(), &v))?;
        if v.ask.is_none() {
            let (surf, n) = (self.frame.surf(), 16.0 * s);
            let to = surf.canvas();
            for (i, g) in v.list().iter().skip(v.first).take(LINES).enumerate() {
                let Some(p) = v.names.get(&g.key).map(|a| &a.path).filter(|p| !p.is_empty()) else { continue };
                self.icons.want(p, n.ceil() as i32);
                self.icons.ready(&to, p, SIDE * s, ((TOP + LINE * i as f32 + 3.0) * s).round(), n);
            }
        }
        self.frame.present()
    }

    fn grip(&self, x: f32, y: f32) -> bool {
        y < BAR && self.view.borrow().zone_at(x, y).is_none()
    }
}

impl Monitor {
    fn show(&self) -> Result<()> {
        app().tint(&self.frame.glass)?;
        self.render()
    }

    /// Looks which programs are running now.
    fn look(&self) {
        let all = self.sampler.borrow_mut().look();
        let load = self.sampler.borrow().load;
        let memory = procs::memory();
        {
            let mut v = self.view.borrow_mut();
            v.all = all;
            v.memory = memory;
            let used = 100.0 * (memory.all.saturating_sub(memory.free)) as f32 / memory.all.max(1) as f32;
            v.past.push_back((load, used));
            if v.past.len() > PAST {
                v.past.pop_front();
            }
            v.first = v.first.min(v.end());
            if v.picked().is_none() {
                v.picked = None;
            }
        }
        self.find_names();
        let _ = self.render();
    }

    /// Reads the names of programs seen for the first time. That opens their files, so it happens beside the window.
    fn find_names(&self) {
        let (v, mut asked) = (self.view.borrow(), self.asked.borrow_mut());
        let new: Vec<(String, String, Vec<u32>)> = v.all.iter().filter(|g| asked.insert(g.key.clone())).map(|g| (g.key.clone(), g.file.clone(), g.pids.clone())).collect();
        if new.is_empty() {
            return;
        }
        let to = self.frame.hwnd.0 as isize;
        std::thread::spawn(move || {
            for some in new.chunks(40) {
                let r: Vec<(String, About)> = some.iter().map(|(key, file, pids)| (key.clone(), procs::about(file, pids))).collect();
                let r = Box::into_raw(Box::new(r));
                if unsafe { PostMessageW(Some(HWND(to as *mut _)), NAMED, WPARAM(0), LPARAM(r as isize)) }.is_err() {
                    drop(unsafe { Box::from_raw(r) });
                    return;
                }
            }
        });
    }

    fn turn(&self, page: usize) {
        if page < PAGES.len() {
            let mut v = self.view.borrow_mut();
            (v.page, v.first) = (page, 0);
            drop(v);
            let _ = self.render();
        }
    }

    fn scroll(&self, by: i32) {
        let mut v = self.view.borrow_mut();
        let to = (v.first as i32 + by).clamp(0, v.end() as i32) as usize;
        if v.first != to {
            v.first = to;
            drop(v);
            let _ = self.render();
        }
    }

    /// Chooses the line that is this much further down.
    fn step(&self, by: i32) {
        let mut v = self.view.borrow_mut();
        let keys: Vec<String> = v.list().iter().map(|g| g.key.clone()).collect();
        if keys.is_empty() {
            return;
        }
        let now = keys.iter().position(|k| Some(k) == v.picked.as_ref());
        let to = now.map_or(if by > 0 { 0 } else { keys.len() as i32 - 1 }, |n| n as i32 + by).clamp(0, keys.len() as i32 - 1) as usize;
        v.picked = Some(keys[to].clone());
        v.first = v.first.clamp((to + 1).saturating_sub(LINES), to);
        drop(v);
        let _ = self.render();
    }

    fn typed(&self, change: impl FnOnce(&mut String)) {
        let mut v = self.view.borrow_mut();
        change(&mut v.find);
        v.first = 0;
        drop(v);
        let _ = self.render();
    }

    /// Asks before the chosen program is stopped.
    fn ask(&self) {
        let mut v = self.view.borrow_mut();
        let Some(g) = v.picked().cloned() else { return };
        let name = v.name(&g).to_string();
        let failed = procs::needed(&g);
        v.ask = Some(Ask { windows: !procs::windows(&g).is_empty(), group: g, name, failed });
        v.hover = None;
        drop(v);
        let _ = self.render();
    }

    fn run(&self, z: Zone) {
        match z {
            Zone::Close => unsafe { PostQuitMessage(0) },
            Zone::Mini => own::minimise(self),
            Zone::Stop => self.ask(),
            Zone::Page(i) => self.turn(i),
            Zone::Find => {}
            Zone::Head(b) => {
                let mut v = self.view.borrow_mut();
                let p = v.page;
                v.sort[p] = if v.sort[p].0 == b { (b, !v.sort[p].1) } else { (b, b != Name) };
                v.first = 0;
                drop(v);
                let _ = self.render();
            }
            Zone::Line(_) => {} // chosen when the button goes down
            Zone::Cancel | Zone::Quit | Zone::Force => {
                let Some(a) = self.view.borrow_mut().ask.take() else { return };
                match z {
                    Zone::Quit => procs::quit(&a.group),
                    Zone::Force => {
                        if procs::force(&a.group).1 > 0 {
                            self.view.borrow_mut().ask = Some(Ask { failed: true, ..a });
                        }
                    }
                    _ => {}
                }
                self.look();
            }
        }
    }

    fn key(&self, k: VIRTUAL_KEY) -> bool {
        let down = |k: VIRTUAL_KEY| unsafe { GetKeyState(k.0 as i32) } < 0;
        let ask = self.view.borrow().ask.as_ref().map(|a| (a.windows, a.failed));
        match (k, ask) {
            (VK_W, _) if down(VK_CONTROL) => unsafe { PostQuitMessage(0) },
            (VK_ESCAPE, Some(_)) => self.run(Zone::Cancel),
            (VK_RETURN, Some((_, true))) => self.run(Zone::Cancel),
            (VK_RETURN, Some((true, _))) => self.run(Zone::Quit),
            (_, Some(_)) => {}
            (VK_ESCAPE, _) => self.typed(|t| t.clear()),
            (VK_BACK, _) => self.typed(|t| { t.pop(); }),
            (VK_DELETE, _) => self.ask(),
            (VK_UP, _) => self.step(-1),
            (VK_DOWN, _) => self.step(1),
            (VK_PRIOR, _) => self.step(1 - LINES as i32),
            (VK_NEXT, _) => self.step(LINES as i32 - 1),
            (VK_TAB, _) => self.turn((self.view.borrow().page + 1) % PAGES.len()),
            _ => return false,
        }
        true
    }

    /// What is shown and where everything is on the screen, for the tests. No names of programs.
    fn describe(&self) -> String {
        let (s, p, v) = (app().scale, self.frame.corner(), self.view.borrow());
        let list = v.list();
        let (by, down) = v.sort[v.page];
        let rising = |f: &dyn Fn(&Group, &Group) -> bool| list.windows(2).all(|w| f(w[0], w[1]));
        let sorted = match by {
            Cpu => rising(&|a, b| if down { a.cpu >= b.cpu } else { a.cpu <= b.cpu }),
            Memory => rising(&|a, b| if down { a.memory >= b.memory } else { a.memory <= b.memory }),
            _ => true,
        };
        let at = list.iter().position(|g| Some(&g.key) == v.picked.as_ref());
        let named = v.names.values().filter(|n| !n.path.is_empty()).count();
        let cpu: f32 = v.all.iter().map(|g| g.cpu).sum();
        let mut t = format!(
            "page={} by={by:?} down={down} sorted={sorted} shown={} all={} first={} picked={at:?} find={} named={named} cpu={cpu:.1} looks={} ask={:?} active={}\n",
            PAGES[v.page].name,
            list.len(),
            v.all.len(),
            v.first,
            v.find,
            v.past.len(),
            v.ask.as_ref().map(|a| (a.windows, a.failed, a.group.pids.len())),
            self.frame.active.get()
        );
        for (z, r) in v.zones() {
            let at = |v: f32| (v * s) as i32;
            t += &format!("{z:?} | {} {} {} {}\n", p.0 + at(r.left), p.1 + at(r.top), p.0 + at(r.right), p.1 + at(r.bottom));
        }
        t
    }
}

struct Shell(Rc<Monitor>);

impl Win for Shell {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        let me = &self.0;
        unsafe {
            if m == WM_SIZE {
                // Nothing to look at, nothing to do.
                if w.0 as u32 == SIZE_MINIMIZED {
                    let _ = KillTimer(Some(h), TICK);
                } else {
                    SetTimer(Some(h), TICK, 300, None);
                }
            }
            if let Some(r) = own::msg(&**me, h, m, w, l) {
                return r;
            }
            let s = app().scale;
            let zone = |l: LPARAM| me.view.borrow().zone_at(lo(l) as f32 / s, hi(l) as f32 / s);
            match m {
                WM_TIMER => {
                    SetTimer(Some(h), TICK, 2000, None);
                    me.look();
                }
                NAMED => {
                    me.view.borrow_mut().names.extend(*Box::from_raw(l.0 as *mut Vec<(String, About)>));
                    let _ = me.render();
                }
                icons::LOADED => {
                    me.icons.loaded(l);
                    let _ = me.render();
                }
                WM_MOUSEMOVE if me.mouse.replace(l.0) == l.0 => {}
                WM_MOUSEMOVE => {
                    // A line under the mouse looks no different, so it needs no new picture.
                    let z = zone(l).filter(|z| !matches!(z, Zone::Line(_)));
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
                WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                    let z = zone(l);
                    let mut v = me.view.borrow_mut();
                    v.pressed = z;
                    if let Some(Zone::Line(i)) = z {
                        v.picked = v.list().get(i).map(|g| g.key.clone());
                    }
                    drop(v);
                    let _ = me.render();
                }
                WM_LBUTTONUP => {
                    let z = me.view.borrow_mut().pressed.take();
                    if let Some(z) = z.filter(|z| zone(l) == Some(*z)) {
                        me.run(z);
                    }
                }
                WM_MOUSEWHEEL if me.view.borrow().ask.is_none() => me.scroll(if (w.0 >> 16) as i16 > 0 { -3 } else { 3 }),
                WM_KEYDOWN => return me.key(VIRTUAL_KEY(w.0 as u16)).then_some(LRESULT(0)),
                WM_CHAR => {
                    if let Some(c) = char::from_u32(w.0 as u32).filter(|c| !c.is_control() && me.view.borrow().ask.is_none()) {
                        me.typed(|t| if t.chars().count() < 60 { t.push(c) });
                    }
                }
                WM_SETTINGCHANGE | WM_THEMECHANGED => {
                    me.icons.clear();
                    let _ = me.show(); // light or dark
                    return None;
                }
                WM_CLOSE => PostQuitMessage(0),
                crate::COMMAND if w.0 == 0 => drop(std::fs::write(cfg::dir().join("activity.txt"), me.describe())),
                crate::COMMAND => {}
                _ => return None,
            }
        }
        Some(LRESULT(0))
    }
}

/// The whole program behind "lumra activity".
pub fn run(page: usize) -> Result<()> {
    if ACTIVITY.already(page) {
        return Ok(());
    }
    let frame = Frame::new(&ACTIVITY, W, H, None)?;
    let me = Rc::new(Monitor {
        icons: Icons::new(frame.hwnd),
        frame,
        view: RefCell::new(View { page: page.min(PAGES.len() - 1), ..Default::default() }),
        sampler: Default::default(),
        asked: Default::default(),
        mouse: Cell::new(-1),
    });
    app().tint(&me.frame.glass)?;
    me.look();
    attach(me.frame.hwnd, Rc::new(Shell(me.clone())));
    unsafe { SetTimer(Some(me.frame.hwnd), TICK, 500, None) }; // the first look has nothing to compare with
    me.frame.run();
    std::process::exit(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn some() -> View {
        let g = |key: &str, n: u32, mb: u64, cpu: f32, time: u64, threads| Group { key: key.to_lowercase(), file: key.into(), pids: (0..n).collect(), memory: mb << 20, cpu, time, threads };
        let mut v = View {
            all: vec![g("browser.exe", 14, 2210, 6.4, 98_765_432_100, 412), g("Editor.exe", 1, 340, 0.4, 1_234_567_890, 28), g("System", 1, 0, 1.2, 9_000_000_000, 260), g("notes.exe", 1, 41, 0.0, 12_000_000, 6), g("music.exe", 3, 512, 0.4, 700_000_000, 61)],
            memory: Ram { all: 32 << 30, free: 17 << 30, cached: 9 << 30, promised: 21 << 30, processes: 231, threads: 3456 },
            ..Default::default()
        };
        v.names.insert("notes.exe".into(), About { name: "A Notebook".into(), path: "C:\\notes.exe".into() });
        v.past = (0..40).map(|i| (Load { system: 4.0 + (i % 7) as f32, user: 12.0 + 9.0 * (i as f32 / 4.0).sin() }, 46.0 + i as f32 / 10.0)).collect();
        v
    }

    fn keys(v: &View) -> Vec<&str> {
        v.list().iter().map(|g| g.key.as_str()).collect()
    }

    #[test]
    fn columns_sort_and_search_finds() {
        let mut v = some();
        assert_eq!(keys(&v), ["browser.exe", "system", "editor.exe", "music.exe", "notes.exe"], "equal ones by name");
        v.page = 1;
        assert_eq!(keys(&v)[..2], ["browser.exe", "music.exe"]);
        v.sort[1] = (Memory, false);
        assert_eq!(keys(&v)[0], "system");
        v.sort[1] = (Name, false);
        assert_eq!(keys(&v)[0], "notes.exe", "sorted by the name that is shown");
        v.find = "NOTE".into();
        assert_eq!(keys(&v), ["notes.exe"]);
        v.find = "zzz".into();
        assert!(keys(&v).is_empty() && v.end() == 0);
    }

    #[test]
    fn numbers_read_well() {
        assert_eq!((bytes(512 << 10), bytes(3 << 20), bytes(3 << 29)), ("512 KB".into(), "3.0 MB".into(), "1.50 GB".into()));
        assert_eq!((clock(0), clock(754_500_000), clock(37_230_000_000)), ("0:00.00".into(), "1:15.45".into(), "1:02:03.00".into()));
        assert_eq!((count(7), count(3456), count(12345)), ("7".into(), "3,456".into(), "12,345".into()));
    }

    #[test]
    fn places_do_not_overlap() {
        let mut v = some();
        v.all = (0..60).map(|i| Group { key: format!("{i}.exe"), file: format!("{i}.exe"), ..Default::default() }).collect();
        v.first = v.end();
        assert_eq!(v.first, 60 - LINES);
        let ask = |windows, failed| Some(Ask { windows, failed, ..Default::default() });
        for (page, a) in [(0, None), (1, None), (0, ask(true, false)), (0, ask(false, false)), (0, ask(false, true))] {
            (v.page, v.ask) = (page, a);
            let z = v.zones();
            for (i, (a, r)) in z.iter().enumerate() {
                assert!(r.left >= 0.0 && r.right <= W && r.top >= 0.0 && r.bottom <= H - if matches!(a, Zone::Line(_)) { FOOT } else { 0.0 }, "{a:?}");
                assert_eq!(v.zone_at((r.left + r.right) / 2.0, (r.top + r.bottom) / 2.0), Some(*a));
                for (b, q) in &z[i + 1..] {
                    assert!(r.right <= q.left || q.right <= r.left || r.bottom <= q.top || q.bottom <= r.top, "{a:?} {b:?}");
                }
            }
            assert_eq!(z.iter().any(|z| z.0 == Zone::Quit), v.ask.as_ref().is_some_and(|a| a.windows && !a.failed));
        }
    }

    /// With LUMRA_ACTIVITY set, a picture of the window is written there (PPM): each page and the question, light and dark.
    #[test]
    fn every_state_can_be_drawn() {
        let g = Gfx::new().unwrap();
        g.use_font("Inter");
        let mut states = vec![some(), some(), some()];
        states[0].picked = Some("editor.exe".into());
        states[0].hover = Some(Zone::Head(Time));
        states[1].page = 1;
        states[1].find = "e".into();
        states[2].ask = Some(Ask { group: some().all[0].clone(), name: "A Browser".into(), windows: true, failed: false });
        let s = 1.25;
        let (w, h) = ((W * s) as i32 + 16, (H * s) as i32 + 16);
        let pic = g
            .sprite(w * 3, h * 2, |rt| unsafe {
                for (row, light) in [true, false].into_iter().enumerate() {
                    for (i, v) in states.iter().enumerate() {
                        let (x, y) = ((i as i32 * w) as f32, (row as i32 * h) as f32);
                        rt.SetTransform(&windows_numerics::Matrix3x2::translation(x, y));
                        rt.FillRectangle(&rect(0.0, 0.0, w as f32, h as f32), &brush(rt, if light { rgba(0.55, 0.62, 0.72, 1.0) } else { rgba(0.10, 0.12, 0.20, 1.0) })?);
                        rt.SetTransform(&windows_numerics::Matrix3x2::translation(x + 8.0, y + 8.0));
                        paint(&g, rt, s, light, true, false, v)?;
                    }
                }
                Ok(())
            })
            .unwrap();
        assert!(pic.pixels().iter().any(|p| *p != 0));
        if let Some(p) = std::env::var_os("LUMRA_ACTIVITY") {
            let mut out = format!("P6 {} {} 255\n", pic.width() as i32 + 2, pic.height() as i32 + 2).into_bytes();
            out.extend(pic.pixels().iter().flat_map(|p| [(p >> 16) as u8, (p >> 8) as u8, *p as u8]));
            std::fs::write(p, out).unwrap();
        }
    }
}
