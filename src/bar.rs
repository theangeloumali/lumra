//! The menu bar at the top of the screen.
use crate::{
    app::app,
    appbar, apps,
    ask::{self, Question},
    center::Center,
    control::Control,
    extras::Extras,
    gfx::*,
    menu::{At, Item},
    signs::{Sign, draw_battery, sign},
    sys::{self, Net},
    taskbar,
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    collections::VecDeque,
    rc::Rc,
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::*, Dwm::*, Gdi::*},
        System::Power::SetSuspendState,
        UI::{Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Zone {
    Logo,
    App,
    Go,
    Window,
    Stats,
    /// The chevron next to the icons of other programs.
    More,
    Volume,
    Battery,
    Net,
    Search,
    Control,
    Clock,
}

impl Zone {
    fn has_menu(self) -> bool {
        !matches!(self, Zone::Search | Zone::Control | Zone::Clock | Zone::More)
    }
}

/// While the mouse is on its way into a list, a title that it crosses has to wait this long.
const PATIENCE: u32 = 250;
const WAIT: usize = 1;

pub struct Bar {
    pub hwnd: HWND,
    surf: RefCell<Option<Surface>>,
    zones: RefCell<Vec<(f32, f32, Zone)>>,
    opened: Cell<Option<Zone>>, // whose menu is showing
    way: RefCell<VecDeque<(Instant, i32, i32)>>, // of the mouse, in the last moment
    drawn: RefCell<String>,
    white: Cell<bool>,
    y: Cell<i32>,
    pub extras: Extras,
}

impl Bar {
    pub fn new() -> Result<Rc<Self>> {
        let b = Rc::new(Self {
            hwnd: create(w!("lumra bar"), false)?,
            surf: Default::default(),
            zones: Default::default(),
            opened: Cell::new(None),
            way: Default::default(),
            drawn: Default::default(),
            white: Cell::new(true),
            y: Cell::new(0),
            extras: Default::default(),
        });
        attach(b.hwnd, b.clone());
        Ok(b)
    }

    pub fn layout(&self) -> Result<()> {
        let a = app();
        let h = (a.cfg().n("bar.height", 28.0, 20.0, 60.0) * a.scale).round() as i32;
        if !a.trying.get() {
            self.y.set(appbar::reserve(self.hwnd, ABE_TOP, h).top); // moves every full window, so only once
        }
        *self.surf.borrow_mut() = Some(Surface::new(&a.gfx, self.hwnd, a.sw, h)?);
        self.pick_ink();
        self.drawn.borrow_mut().clear();
        self.refresh()?;
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOWNOACTIVATE);
        }
        Ok(())
    }

    /// White or black text, whichever is readable on the wallpaper behind the empty middle of the bar.
    pub fn pick_ink(&self) {
        let white = match app().cfg().s("bar.text", "auto").as_str() {
            "white" => true,
            "black" => false,
            _ => luma(app().sw * 2 / 5, self.y.get(), app().sw / 5, self.surf.borrow().as_ref().map_or(20, |s| s.h)) < 0.62,
        };
        self.white.set(white);
    }

    pub fn top(&self) -> i32 {
        self.y.get()
    }

    pub fn bottom(&self) -> i32 {
        self.y.get() + self.surf.borrow().as_ref().map_or(0, |s| s.h)
    }

    pub fn app_name(&self) -> String {
        let h = app().active.get();
        let alive = !h.is_invalid() && unsafe { IsWindow(Some(h)) }.as_bool();
        alive.then(|| app().entry(h)).flatten().map_or("Desktop".into(), |e| e.name)
    }

    pub fn refresh(&self) -> Result<()> {
        let a = app();
        let c = a.cfg();
        let name = self.app_name();
        let clock = sys::clock(&c.s("bar.clock_date", "ddd MMM d"), &c.s("bar.clock_time", "h:mm tt"));
        let (bat, net, vol) = (sys::battery(), sys::net(), sys::volume());
        let mut stats = vec![];
        if c.b("bar.show_ram", false) {
            stats.push(("RAM", format!("{}%", sys::memory().0)));
        }
        if c.b("bar.show_cpu", false) {
            stats.push(("CPU", format!("{}%", a.cpu.read())));
        }
        let marked = self.opened.get().filter(|_| a.bar_busy());
        let waves = vol.map(|(p, m)| if m || p == 0 { 0 } else if p < 34 { 1 } else if p < 67 { 2 } else { 3 });
        // Only redraw when something visible changed.
        let news = crate::update::waits().is_some();
        let key = format!("{news}|{name}|{clock}|{bat:?}|{net:?}|{waves:?}|{stats:?}|{marked:?}|{}|{}", self.white.get(), self.extras.key());
        if *self.drawn.borrow() == key {
            return Ok(());
        }
        let s = a.scale;
        let surf = self.surf.borrow();
        let Some(surf) = surf.as_ref() else { return Ok(()) };
        let (w, h) = (surf.w as f32, surf.h as f32);
        let mut zones = vec![];
        surf.draw(|rt| {
            let v = if self.white.get() { 1.0 } else { 0.0 };
            let ink = brush(rt, rgba(v, v, v, 0.96))?;
            let faint = brush(rt, rgba(v, v, v, 0.45))?;
            let pill = brush(rt, rgba(v, v, v, 0.18))?;
            let shade = brush(rt, rgba(0.0, 0.0, 0.0, if self.white.get() { 0.10 } else { 0.012 }))?;
            unsafe { rt.FillRectangle(&rect(0.0, 0.0, w, h), &shade) };
            let plain = a.gfx.font(13.0 * s, 500)?;
            let bold = a.gfx.font(13.0 * s, 700)?;
            let hot = |z: Zone, l: f32, r: f32| {
                if marked == Some(z) {
                    unsafe {
                        rt.FillRoundedRectangle(
                            &D2D1_ROUNDED_RECT { rect: rect(l, 3.0 * s, r, h - 3.0 * s), radiusX: 6.0 * s, radiusY: 6.0 * s },
                            &pill,
                        )
                    }
                }
            };
            // left side
            let mut x = 10.0 * s;
            for (z, t, f) in [(Zone::Logo, "\u{2318}", &bold), (Zone::App, name.as_str(), &bold), (Zone::Go, "Go", &plain), (Zone::Window, "Window", &plain)] {
                let tw = text_width(&a.gfx, f, t)?.min(260.0 * s);
                let r = x + tw + 18.0 * s;
                hot(z, x, r);
                text(rt, f, t, rect(x + 9.0 * s, 0.0, r - 9.0 * s, h), &ink, Align::Left);
                zones.push((x, r, z));
                if z == Zone::Logo && news {
                    // a newer version waits in this menu
                    let (d, c) = (2.7 * s, windows_numerics::Vector2 { X: r - 6.5 * s, Y: h / 2.0 - 5.5 * s });
                    unsafe { rt.FillEllipse(&D2D1_ELLIPSE { point: c, radiusX: d, radiusY: d }, &brush(rt, rgba(1.0, 0.58, 0.0, 1.0))?) };
                }
                x = r;
            }
            // right side, from the edge inwards
            let mut x = w - 8.0 * s;
            let tw = text_width(&a.gfx, &plain, &steady(&clock))?;
            let l = x - tw - 16.0 * s;
            hot(Zone::Clock, l, x);
            text(rt, &plain, &clock, rect(l + 8.0 * s, 0.0, x, h), &ink, Align::Left);
            zones.push((l, x, Zone::Clock));
            x = l;
            let mut symbol = |z: Zone, g: Sign, x: &mut f32, b: &ID2D1SolidColorBrush| {
                let l = *x - 32.0 * s;
                hot(z, l, *x);
                zones.push((l, *x, z));
                let r = rect(l, 0.0, *x, h);
                *x = l;
                sign(rt, g, r, 15.0 * s, b)
            };
            symbol(Zone::Control, Sign::Control, &mut x, &ink)?;
            if c.b("search.enabled", true) {
                symbol(Zone::Search, Sign::Search, &mut x, &ink)?;
            }
            match net {
                Net::Wifi => symbol(Zone::Net, Sign::Wifi, &mut x, &ink)?,
                Net::Wired => symbol(Zone::Net, Sign::Wired, &mut x, &ink)?,
                Net::Off => symbol(Zone::Net, Sign::WifiOff, &mut x, &faint)?,
            }
            if let Some(waves) = waves {
                symbol(Zone::Volume, Sign::Sound(waves), &mut x, &ink)?;
            }
            if bat.present {
                let pct = if c.b("bar.show_battery_percent", true) { format!("{}%", bat.pct) } else { String::new() };
                let tw = if pct.is_empty() { 0.0 } else { text_width(&a.gfx, &plain, &steady(&pct))? + 6.0 * s };
                let l = x - tw - 42.0 * s;
                hot(Zone::Battery, l, x);
                text(rt, &plain, &pct, rect(l + 8.0 * s, 0.0, x, h), &ink, Align::Left);
                draw_battery(rt, l + 8.0 * s + tw, h / 2.0, s, bat, &ink, self.white.get())?;
                zones.push((l, x, Zone::Battery));
                x = l;
            }
            if !stats.is_empty() {
                // Every number has room for two digits, and the third one of 100% still fits before the name. So nothing beside
                // it ever moves.
                let room = text_width(&a.gfx, &plain, &steady("10%"))?;
                let (near, far) = (9.0 * s, 16.0 * s);
                let names = stats.iter().map(|n| text_width(&a.gfx, &plain, n.0)).collect::<Result<Vec<_>>>()?;
                let l = x - names.iter().sum::<f32>() - (room + near) * names.len() as f32 - far * (names.len() - 1) as f32 - 18.0 * s;
                hot(Zone::Stats, l, x);
                let mut r = x - 9.0 * s;
                for ((name, n), w) in stats.iter().zip(&names) {
                    text(rt, &plain, n, rect(r - room - near, 0.0, r, h), &ink, Align::Right);
                    r -= room + near;
                    text(rt, &plain, name, rect(r - w, 0.0, r + 2.0 * s, h), &ink, Align::Left);
                    r -= w + far;
                }
                zones.push((l, x, Zone::Stats));
                x = l;
            }
            if let Some((l, r)) = self.extras.draw(rt, x, h, self.white.get(), marked == Some(Zone::More))? {
                zones.push((l, r, Zone::More));
            }
            Ok(())
        })?;
        surf.present(0, self.y.get(), 255)?;
        *self.zones.borrow_mut() = zones;
        *self.drawn.borrow_mut() = key;
        Ok(())
    }

    fn zone_at(&self, x: i32) -> Option<Zone> {
        self.zones.borrow().iter().find(|z| (x as f32) >= z.0 && (x as f32) < z.1).map(|z| z.2)
    }

    /// With one menu open, moving to another title opens that one, but not when the mouse only crosses it on its way into
    /// the open list. Those lists reach below the titles on their right.
    fn moved(&self, x: i32, y: i32) {
        let (m, mut way) = (app().menu(), self.way.borrow_mut());
        let _ = unsafe { KillTimer(Some(self.hwnd), WAIT) };
        if !m.open.get() {
            way.clear();
            return;
        }
        let y = y + self.y.get();
        while way.len() > 1 && way[0].0.elapsed() > Duration::from_millis(120) {
            way.pop_front();
        }
        let from = way.front().map(|w| (w.1, w.2));
        way.push_back((Instant::now(), x, y));
        drop(way);
        let Some(z) = self.other(x) else { return };
        if from.is_some_and(|f| m.wanted(f, (x, y))) {
            unsafe { SetTimer(Some(self.hwnd), WAIT, PATIENCE, None) };
        } else {
            let _ = self.click(z);
        }
    }

    /// The title at this place, if it has a list and another one is open.
    fn other(&self, x: i32) -> Option<Zone> {
        self.zone_at(x).filter(|z| app().menu().open.get() && self.opened.get() != Some(*z) && z.has_menu())
    }

    /// Where the Control Center icon and the clock are, for the tests.
    pub fn icon(&self) -> String {
        let h = self.surf.borrow().as_ref().map_or(0, |s| s.h);
        let one = |z: &(f32, f32, Zone)| format!("{} {} {} {} {}\n", if z.2 == Zone::Control { "Icon" } else { "Clock" }, z.0 as i32, self.y.get(), z.1 as i32, self.y.get() + h);
        self.zones.borrow().iter().filter(|z| matches!(z.2, Zone::Control | Zone::Clock)).map(one).collect()
    }

    /// Which list is open and where everything is, for the tests.
    pub fn describe(&self) -> String {
        let h = self.surf.borrow().as_ref().map_or(0, |s| s.h);
        let mut t = format!("open={:?}\nupdate={:?}\n", self.opened.get().filter(|_| app().menu().open.get()), crate::update::waits());
        for (l, r, z) in self.zones.borrow().iter() {
            t += &format!("{z:?} {} {} {} {}\n", *l as i32, self.y.get(), *r as i32, self.y.get() + h);
        }
        t + &app().menu().place()
    }

    /// A click on a title: opens what belongs to it, or closes it when it was open.
    pub fn press(&self, z: Zone) {
        let was = self.opened.get().filter(|_| app().bar_busy());
        close_all();
        if was != Some(z) {
            let _ = self.click(z);
        }
    }

    fn own_menu(&self, x: i32) -> Result<()> {
        close_all();
        app().menu().show(At::Below(x, self.bottom() + (4.0 * app().scale) as i32), own_items())?;
        self.opened.set(None);
        self.refresh()
    }

    pub fn click(&self, z: Zone) -> Result<()> {
        let a = app();
        let x = self.zones.borrow().iter().find(|i| i.2 == z).map_or(0.0, |i| i.0) as i32;
        let at = At::Below(x, self.y.get() + self.surf.borrow().as_ref().map_or(0, |s| s.h) + (4.0 * a.scale) as i32);
        let items = match z {
            Zone::Logo => logo_items(),
            Zone::App => app_items(&self.app_name()),
            Zone::Go => go_items(),
            Zone::Window => window_items(),
            Zone::Stats | Zone::Battery => power_items(),
            Zone::Net => vec![
                Item::info(match sys::net() { Net::Wifi => "Connected by Wi-Fi", Net::Wired => "Connected by cable or USB", Net::Off => "Not connected" }, ""),
                Item::line(),
                Item::new("Network Settings...", || apps::open("ms-settings:network")),
            ],
            Zone::Volume => volume_items(),
            Zone::More => self.extras.menu(),
            Zone::Search => {
                crate::toggle_search();
                return Ok(());
            }
            Zone::Control => {
                let c = match a.control.get() {
                    Some(c) => c,
                    None => {
                        let c = Control::new(&a.compose)?;
                        a.control.get_or_init(|| c)
                    }
                };
                let At::Below(_, y) = at else { return Ok(()) };
                c.show(a.sw, y)?;
                self.opened.set(Some(z));
                return self.refresh();
            }
            Zone::Clock => {
                let c = match a.center.get() {
                    Some(c) => c,
                    None => {
                        let c = Center::new(&a.compose)?;
                        a.center.get_or_init(|| c)
                    }
                };
                let At::Below(_, y) = at else { return Ok(()) };
                c.show(y)?;
                self.opened.set(Some(z));
                return self.refresh();
            }
        };
        a.menu().show(at, items)?;
        self.opened.set(Some(z));
        self.refresh()
    }
}

/// The same text with the widest digit everywhere: how much room it needs whatever the numbers are.
fn steady(t: &str) -> String {
    t.chars().map(|c| if c.is_ascii_digit() { '0' } else { c }).collect()
}

pub fn close_all() {
    app().menu().close();
    if let Some(c) = app().control.get() {
        c.close();
    }
    if let Some(c) = app().center.get() {
        c.close();
    }
}

/// Average brightness (0 to 1) of a part of the screen.
fn luma(x: i32, y: i32, w: i32, h: i32) -> f32 {
    let o = crate::screens::here();
    let (x, y) = (x + o.left, y + o.top);
    unsafe {
        let scr = GetDC(None);
        let dc = CreateCompatibleDC(Some(scr));
        let bmp = CreateCompatibleBitmap(scr, 8, 1);
        let old = SelectObject(dc, bmp.into());
        SetStretchBltMode(dc, HALFTONE);
        let _ = StretchBlt(dc, 0, 0, 8, 1, Some(scr), x, y, w, h, SRCCOPY);
        let mut sum = 0.0;
        for i in 0..8 {
            let c = GetPixel(dc, i, 0).0;
            sum += 0.299 * (c & 255) as f32 + 0.587 * ((c >> 8) & 255) as f32 + 0.114 * ((c >> 16) & 255) as f32;
        }
        SelectObject(dc, old);
        let _ = DeleteObject(bmp.into());
        let _ = DeleteDC(dc);
        ReleaseDC(None, scr);
        sum / 8.0 / 255.0
    }
}

pub fn win_combo(key: u8) -> Result<()> {
    let k = |vk: u16, up: bool| INPUT {
        r#type: INPUT_KEYBOARD,
        Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: VIRTUAL_KEY(vk), dwFlags: if up { KEYEVENTF_KEYUP } else { KEYBD_EVENT_FLAGS(0) }, ..Default::default() } },
    };
    let seq = [k(VK_LWIN.0, false), k(key as u16, false), k(key as u16, true), k(VK_LWIN.0, true)];
    unsafe { SendInput(&seq, size_of::<INPUT>() as i32) };
    Ok(())
}

/// Asks before the PC restarts or shuts down.
pub fn ask(restart: bool) -> Result<()> {
    let (glyph, what, yes, args) = if restart { ("\u{E72C}", "restart", "Restart", "/r /t 0") } else { ("\u{E7E8}", "shut down", "Shut Down", "/s /t 0") };
    ask::show(Question {
        glyph,
        title: format!("Are you sure you want to {what} your computer now?"),
        text: "All open apps will be closed. Save your work first.".into(),
        yes: yes.into(),
        act: Rc::new(move || shutdown(args)),
        careful: false,
    })
}

fn shutdown(args: &str) {
    // A copy with its own settings folder is a test: it only writes down what it would have done.
    if std::env::var_os("LUMRA_CONFIG").is_some() {
        let _ = std::fs::write(crate::cfg::dir().join("shutdown.txt"), args);
        return;
    }
    unsafe {
        ShellExecuteW(None, w!("open"), w!("shutdown.exe"), PCWSTR(wide(args).as_ptr()), None, SW_HIDE);
    }
}

fn logo_items() -> Vec<Item> {
    vec![
        Item::new("About This PC", || apps::open("ms-settings:about")),
        Item::new("What's New in Lumra...", || crate::own::WELCOME.open(crate::welcome::NEW)),
        Item::new(&crate::update::waits().map_or("Software Update...".into(), |v| format!("Update to Lumra {v}...")), || crate::settings::open(crate::settings::LUMRA)),
        Item::line(),
        Item::new("System Settings...", || apps::open("ms-settings:")),
        Item::new("App Store...", || apps::open("ms-windows-store:")),
        Item::new(crate::dock::hiding_label(), crate::dock::toggle_hiding),
        Item::new("Desktop Settings...", || crate::settings::open(0)),
        Item::new("Edit Widgets...", crate::widgets::edit),
        Item::line(),
        Item::new("Activity Monitor...", || crate::own::ACTIVITY.open(0)),
        Item::new("Task Manager", || apps::run("taskmgr.exe", "")),
        // The Windows taskbar still holds the tray icons of other programs.
        taskbar_item(),
        Item::line(),
        Item::new("Lock Screen", crate::lock::lock),
        Item::new("Sleep", || unsafe { let _ = SetSuspendState(false, false, false); }),
        Item::new("Restart...", || { let _ = ask(true); }),
        Item::new("Shut Down...", || { let _ = ask(false); }),
        Item::line(),
        Item::new("Restart Lumra", crate::restart),
        Item::new("Quit Lumra", crate::quit),
    ]
}

pub fn taskbar_item() -> Item {
    Item::new(if taskbar::is_hidden_by_us() { "Show Windows Taskbar" } else { "Hide Windows Taskbar" }, taskbar::toggle)
}

fn own_items() -> Vec<Item> {
    vec![
        Item::new("Menu Bar Settings...", || crate::settings::open(crate::settings::BAR)),
        Item::new("Desktop Settings...", || crate::settings::open(0)),
        Item::new("Wallpaper...", || crate::settings::open(crate::settings::WALLPAPER)),
        Item::new("Edit Widgets...", crate::widgets::edit),
        Item::line(),
        Item::new(crate::dock::hiding_label(), crate::dock::toggle_hiding),
        taskbar_item(),
        Item::line(),
        Item::new("Open Settings File", crate::settings::open_file),
        Item::new("Restart Lumra", crate::restart),
        Item::new("Quit Lumra", crate::quit),
    ]
}

fn app_items(name: &str) -> Vec<Item> {
    let h = app().active.get();
    vec![
        Item::new(&format!("Hide {name}"), move || apps::minimise(h)),
        Item::new("Hide Others", move || {
            let mine = app().entry(h).map(|e| e.id);
            for o in apps::windows() {
                if app().entry(o).map(|e| e.id) != mine {
                    apps::show(o, SW_SHOWMINNOACTIVE);
                }
            }
        }),
        Item::line(),
        Item::new(&format!("Close {name}"), move || apps::close(h)).detail("Alt+F4"),
    ]
}

fn go_items() -> Vec<Item> {
    let mut v = vec![];
    for (n, p) in [("Home", "shell:Profile"), ("Desktop", "shell:Desktop"), ("Documents", "shell:Personal"), ("Downloads", "shell:Downloads"), ("Pictures", "shell:My Pictures")] {
        v.push(Item::new(n, move || apps::open(p)));
    }
    v.push(Item::line());
    v.push(Item::new("Applications", || apps::open("shell:AppsFolder")));
    v.push(Item::new("This PC", || apps::open("shell:MyComputerFolder")));
    v.push(Item::new("Recycle Bin", || apps::open("shell:RecycleBinFolder")));
    v
}

fn window_items() -> Vec<Item> {
    let h = app().active.get();
    let half = move |left: Option<bool>| move || tile(h, left);
    vec![
        Item::new("Minimize", move || apps::minimise(h)),
        Item::new("Zoom", move || apps::show(h, if unsafe { IsZoomed(h) }.as_bool() { SW_RESTORE } else { SW_MAXIMIZE })),
        Item::line(),
        Item::new("Fill", half(None)),
        Item::new("Left Half", half(Some(true))),
        Item::new("Right Half", half(Some(false))),
    ]
}

/// Fits a window into the free area, half of it or all of it.
fn tile(h: HWND, left: Option<bool>) {
    unsafe {
        let (mut wa, mut outer, mut seen) = (RECT::default(), RECT::default(), RECT::default());
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut wa as *mut _ as *mut _), Default::default());
        let _ = ShowWindow(h, SW_RESTORE);
        let _ = GetWindowRect(h, &mut outer);
        let _ = DwmGetWindowAttribute(h, DWMWA_EXTENDED_FRAME_BOUNDS, &mut seen as *mut _ as *mut _, size_of::<RECT>() as u32);
        let mid = (wa.left + wa.right) / 2;
        match left {
            Some(true) => wa.right = mid,
            Some(false) => wa.left = mid,
            None => {}
        }
        // Windows adds invisible borders around most windows; undo them so edges line up.
        let (l, t, r, b) = (seen.left - outer.left, seen.top - outer.top, outer.right - seen.right, outer.bottom - seen.bottom);
        let _ = SetWindowPos(h, None, wa.left - l, wa.top - t, wa.right - wa.left + l + r, wa.bottom - wa.top + t + b, SWP_NOZORDER | SWP_NOACTIVATE | SWP_ASYNCWINDOWPOS);
    }
}

fn power_items() -> Vec<Item> {
    let (b, (p, used, total)) = (sys::battery(), sys::memory());
    let mut v = vec![];
    if b.present {
        v.push(Item::info("Battery", &format!("{}%", b.pct)));
        v.push(Item::info("Power source", if b.plugged { "Charger" } else { "Battery" }));
        v.push(Item::info("Charger dropouts since start", &app().power_drops.get().to_string()));
        v.push(Item::line());
    }
    v.push(Item::info("Memory in use", &format!("{used:.1} of {total:.0} GB ({p}%)")));
    v.push(Item::line());
    v.push(Item::new("Battery Settings...", || apps::open("ms-settings:batterysaver")));
    v
}

fn volume_items() -> Vec<Item> {
    let (p, m) = sys::volume().unwrap_or_default();
    let mut v = vec![Item::info("Sound", &format!("{p}%")), Item::new("Mute", sys::toggle_mute).check(m), Item::line()];
    for n in [100, 75, 50, 25] {
        v.push(Item::new(&format!("{n}%"), move || sys::change_volume(n - sys::volume().map_or(0, |v| v.0 as i32))));
    }
    v.push(Item::line());
    v.push(Item::new("Sound Settings...", || apps::open("ms-settings:sound")));
    v
}

impl Win for Bar {
    fn msg(&self, _: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if self.extras.heard(self, m, w, l) {
            return Some(LRESULT(0));
        }
        match m {
            WM_MOUSEMOVE => self.moved(lo(l), hi(l)),
            WM_TIMER if w.0 == WAIT => unsafe {
                let _ = KillTimer(Some(self.hwnd), WAIT);
                let mut p = POINT::default();
                // It stayed on that title after all.
                if GetCursorPos(&mut p).is_ok() && WindowFromPoint(p) == self.hwnd
                    && let Some(z) = self.other(p.x - crate::screens::here().left)
                {
                    let _ = self.click(z);
                }
            },
            // Or the click would bring the bar to the front, which closes the calendar, and then open that again.
            WM_MOUSEACTIVATE => return Some(LRESULT(MA_NOACTIVATE as isize)),
            WM_LBUTTONDOWN | WM_LBUTTONDBLCLK => {
                let z = self.zone_at(lo(l));
                if let Some(z) = z {
                    self.press(z);
                } else {
                    close_all();
                }
            }
            WM_RBUTTONUP => {
                let _ = self.own_menu(lo(l));
            }
            WM_MOUSEWHEEL => {
                sys::change_volume(if (w.0 >> 16) as i16 > 0 { 4 } else { -4 });
                let _ = self.refresh();
            }
            appbar::NOTIFY => match w.0 as u32 {
                ABN_FULLSCREENAPP => crate::full::said(l.0 != 0),
                ABN_POSCHANGED => {
                    let hh = self.surf.borrow().as_ref().map_or(0, |s| s.h);
                    self.y.set(appbar::reserve(self.hwnd, ABE_TOP, hh).top);
                }
                _ => {}
            },
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbers_keep_their_place() {
        let g = crate::gfx::Gfx::new().unwrap();
        let f = g.font(13.0, 500).unwrap();
        let wide = |t: &str| text_width(&g, &f, t).unwrap();
        for n in 0..=100 {
            assert!(wide(&format!("{n}%")) <= wide(&steady("10%")) + 9.0, "{n}% does not fit");
        }
        assert_eq!(steady("Sun Dec 27  2:41 AM"), "Sun Dec 00  0:00 AM");
    }
}
