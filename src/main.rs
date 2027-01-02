#![windows_subsystem = "windows"]
//! lumra: a light macOS-style menu bar, dock and search box for Windows 11.
mod activity;
mod app;
mod appbar;
mod apps;
mod ask;
mod badge;
mod banner;
mod bar;
mod behind;
mod card;
mod center;
mod cfg;
mod clips;
mod control;
mod corners;
mod dates;
mod deeds;
mod desk;
mod dock;
mod edge;
mod explorer;
mod extras;
mod field;
mod files;
mod disk;
mod find;
mod browse;
mod folder;
mod full;
mod game;
mod genie;
mod gfx;
mod glass;
mod hook;
mod hue;
mod hush;
mod icons;
mod info;
mod island;
mod lens;
mod curtain;
mod leave;
mod lock;
mod media;
mod menu;
mod month;
mod nets;
mod notes;
mod opener;
mod overview;
mod own;
mod pace;
mod page;
mod panes;
mod peek;
mod pics;
mod pinned;
mod places;
mod preview;
mod procs;
mod quiz;
mod radio;
mod reader;
mod screens;
mod search;
mod sets;
mod settings;
mod sheets;
mod side;
mod signs;
mod snap;
mod stack;
mod switcher;
mod sys;
mod tags;
mod taskbar;
mod tasks;
mod tiles;
mod trace;
mod tray;
mod update;
mod walls;
mod welcome;
mod widgets;
mod win;

use app::{App, app};
use std::{cell::Cell, rc::Rc};
use windows::{
    Win32::{
        Foundation::*,
        System::{Ole::OleInitialize, Threading::*},
        UI::{HiDpi::*, Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

const TICK: usize = 1;
const SETTLE: usize = 2;
const RESIZE: usize = 3;
const CLIP: usize = 4;
const CATALOG: u32 = WM_APP + 1;
pub const REFRESH: u32 = WM_APP + 3;
pub const RADIOS: u32 = WM_APP + 4;
pub const NOTES: u32 = WM_APP + 5;
pub const MEDIA: u32 = WM_APP + 6;
pub const SOUND: u32 = WM_APP + 7;
pub const TRAY: u32 = WM_APP + 40;
pub const COMMAND: u32 = WM_APP + 2; // sent by "lumra <command>"
pub const MAIN: PCWSTR = w!("lumra main");

/// Exit code that asks the guard for a fresh start.
const AGAIN: i32 = 3;
/// Exit code of a copy that found another one already running.
const ALREADY: i32 = 4;

pub fn restart() {
    if !screens::pass(9, 0) {
        unsafe { PostQuitMessage(AGAIN) }
    }
}

pub fn quit() {
    if !screens::pass(0, 0) {
        unsafe { PostQuitMessage(0) }
    }
}

pub fn toggle_search() {
    if screens::pass(6, 0) {
        return;
    }
    if let Some(s) = app().search.get() {
        let _ = s.toggle(false);
    }
}
pub fn show_clips() {
    if screens::pass(64, 0) {
        return;
    }
    if let Some(s) = app().search.get().filter(|_| clips::on()) {
        let _ = s.toggle_clips();
    }
}
pub fn show_apps() {
    if screens::pass(7, 0) {
        return;
    }
    if let Some(s) = app().search.get() {
        let _ = s.toggle(true);
    }
}

/// A Windows key was pressed on its own.
pub fn windows_key() {
    switcher::nudge(); // or Windows would not let us in front, because it did not give us that key
    if app().cfg().s("search.windows_key", "apps") == "search" { toggle_search() } else { show_apps() }
}

/// Registers the shortcuts from the settings. Another program may already own one of them.
fn bind_hotkeys(main: HWND) {
    let c = app().cfg();
    let mut note = String::new();
    let find = c.b("search.enabled", true);
    let own = [(1, "search.hotkey", "alt+space", find), (2, "search.apps_hotkey", "alt+a", find), (3, "lock.hotkey", "ctrl+alt+q", true), (4, "search.clipboard_hotkey", "alt+shift+v", clips::on())];
    let shots = snap::SHORTCUTS.map(|(n, key, normal, _)| (n, c.s(key, normal), true));
    let tiles = tiles::shortcuts(&c).into_iter().map(|(n, want)| (n, want, true));
    for (n, want, on) in own.map(|(n, key, normal, on)| (n, c.s(key, normal), on)).into_iter().chain(shots).chain(tiles) {
        if !on || want.trim().is_empty() {
            let _ = unsafe { UnregisterHotKey(Some(main), n) };
            continue;
        }
        let ok = unsafe {
            let _ = UnregisterHotKey(Some(main), n);
            search::hotkey(&want).is_some_and(|(m, k)| RegisterHotKey(Some(main), n, m, k).is_ok())
        };
        note += &format!("{want}: {}\n", if ok { "ready" } else { "not available, pick another one in config.toml" });
    }
    let _ = std::fs::write(cfg::dir().join("hotkey.txt"), note);
}

/// A game or video took over the whole screen, or gave it back.
fn fullscreen(on: bool) {
    let first = screens::first();
    if first {
        switcher::covered(on);
        desk::covered(on);
        corners::apply();
        if on {
            banner::clear();
            game::covered();
        }
    }
    let z = if on { HWND_BOTTOM } else { HWND_TOPMOST };
    if let Some(b) = app().bar.get() {
        unsafe {
            let _ = SetWindowPos(b.hwnd, Some(z), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
        }
    }
    if let Some(d) = app().dock.get() {
        d.cover(on);
    }
    lens::cover(on);
    if let Some(i) = app().island.get() {
        i.cover(on);
    }
    if first {
        widgets::cover(on);
        game::check();
    }
    if !on {
        unsafe { SetTimer(Some(app().main), SETTLE, 120, None) }; // what was left alone during a game
    }
}

/// What Windows sends with that question. Its own description names 32-bit numbers, but what arrives are 16-bit ones.
#[repr(C)]
struct MinRect {
    window: HWND,
    place: [i16; 4],
}

struct Main {
    hook: u32,
    explorer: u32,
    plugged: Cell<bool>,
    resized: Cell<bool>, // the screen has another size than we were made for
}

impl Main {
    /// Starts again when the screen has a new size, but not for a game: that may run at a size of its own, and gives the
    /// old one back. The changes come in any order, so only a size that stays counts.
    fn resized(&self, h: HWND, sure: bool) {
        let a = app();
        if !screens::first() {
            return;
        }
        let now = screens::main_size() != (a.sw, a.sh);
        if now && !full::on() {
            if sure {
                restart();
            } else {
                unsafe { SetTimer(Some(h), RESIZE, 800, None) };
            }
        }
        if self.resized.replace(now) && !now {
            relayout(); // Windows may have moved the bar and the dock
        }
    }

    fn copied(&self, h: HWND) {
        if !clips::heard(h) {
            unsafe { SetTimer(Some(h), CLIP, 60, None) };
        }
    }
}

fn refresh() {
    if let Some(b) = app().bar.get() {
        let _ = b.refresh();
    }
}
fn relayout() {
    if let Some(b) = app().bar.get() {
        let _ = b.layout();
    }
    extras::layout();
    island::layout();
    if let Some(d) = app().dock.get() {
        let _ = d.layout();
    }
    if screens::first() {
        widgets::layout();
    }
}

fn parts(c: &cfg::Cfg) -> [bool; 3] {
    let (bar, dock) = screens::parts(c);
    [bar, dock, screens::first() && c.b("search.enabled", true)]
}

fn parts_fit(c: &cfg::Cfg, made: [bool; 3]) -> bool {
    parts(c) == made
}

pub fn parts_fit_now() -> bool {
    let a = app();
    parts_fit(&a.cfg(), [a.bar.get().is_some(), a.dock.get().is_some(), a.search.get().is_some()])
}

fn look_at_panels() {
    let a = app();
    refresh();
    if let Some(d) = a.dock.get() {
        d.look_at_bin();
        d.look_behind();
        d.look_at_taskbar();
        if screens::lists_changed() | screens::by_screen() {
            let _ = d.reload();
        }
    }
    if let Some(c) = a.control.get() {
        c.refresh();
    }
    if let Some(c) = a.center.get() {
        c.refresh(false);
    }
}

/// Reads the settings file again and rebuilds everything that depends on it.
pub fn apply_settings() {
    let Ok(cfg) = cfg::Cfg::read() else { return };
    let a = app();
    *a.cfg.borrow_mut() = Rc::new(screens::fitted(cfg));
    if !parts_fit_now() {
        return if screens::first() { restart() } else { unsafe { PostQuitMessage(0) } };
    }
    a.gfx.use_font(&app().cfg().s("look.font", "Inter"));
    if !screens::first() {
        a.follow_glass();
        return relayout();
    }
    clips::apply(app().main);
    bind_hotkeys(app().main);
    switcher::apply();
    desk::apply();
    corners::apply();
    banner::apply();
    opener::apply();
    game::apply();
    app().follow_glass();
    relayout();
    own::tell_settings();
    screens::follow(true);
}

impl win::Win for Main {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        if !app::ready() {
            return None;
        }
        let a = app();
        let _t = trace::Span::new(match m {
            WM_TIMER if w.0 == TICK => "tick",
            WM_TIMER => "settle",
            _ => "other",
        });
        match m {
            WM_CLIPBOARDUPDATE => self.copied(h),
            WM_TIMER if w.0 == CLIP => {
                let _ = unsafe { KillTimer(Some(h), CLIP) };
                self.copied(h);
            }
            WM_TIMER if w.0 == tiles::LOOK => tiles::look(),
            // The dock is moving: look again as soon as it rests.
            WM_TIMER if a.dock.get().is_some_and(|d| d.moving()) => unsafe {
                SetTimer(Some(h), SETTLE, 120, None);
            },
            WM_TIMER if w.0 == TICK && !screens::first() => {
                a.note_active(unsafe { GetForegroundWindow() });
                full::check();
                if a.cfg().is_out_of_date() {
                    apply_settings();
                }
                look_at_panels();
            }
            WM_TIMER if w.0 == TICK => {
                a.note_active(unsafe { GetForegroundWindow() });
                switcher::check();
                desk::check();
                full::check();
                self.resized(h, false);
                if a.cfg().is_out_of_date() {
                    apply_settings();
                }
                game::check();
                if game::on() {
                    // Nothing of the desktop can be seen. Only what holds back the banners and the taskbar goes on.
                    banner::tick();
                    if taskbar::is_hidden_by_us() {
                        taskbar::keep_hidden();
                    }
                    return Some(LRESULT(1));
                }
                corners::raise();
                screens::follow(false);
                tray::check();
                if screens::first() {
                    update::tick(a.cfg().b("update.check", false));
                }
                look_at_panels();
                widgets::tick();
                clips::tidy();
                if let Some(i) = a.island.get() {
                    i.tick();
                }
                banner::tick();
                if taskbar::is_hidden_by_us() {
                    taskbar::keep_hidden();
                }
            }
            WM_TIMER if w.0 == RESIZE => {
                let _ = unsafe { KillTimer(Some(h), RESIZE) };
                self.resized(h, true);
            }
            WM_ENDSESSION if w.0 != 0 => {
                // Windows is shutting down
                banner::stop();
                taskbar::restore();
            }
            WM_TIMER if w.0 == SETTLE => {
                unsafe {
                    let _ = KillTimer(Some(h), SETTLE);
                }
                if let Some(d) = a.dock.get().filter(|_| !a.bar_busy()) {
                    d.raise();
                }
                // Store apps become active before their window is ready, so look again now.
                a.note_active(unsafe { GetForegroundWindow() });
                full::check();
                if screens::first() {
                    game::check();
                }
                if game::on() {
                    return Some(LRESULT(1)); // all of this is done when the game is over
                }
                let look = (a.light(), sys::transparency());
                let other = a.follow_glass();
                if a.look.replace(look) != look || other {
                    relayout(); // Windows switched between light and dark
                    if let Some(c) = a.control.get() {
                        c.refresh();
                    }
                    if let Some(c) = a.center.get() {
                        c.refresh(true);
                    }
                    if screens::first() {
                        banner::relook();
                    }
                }
                refresh();
                if let Some(d) = a.dock.get() {
                    let _ = d.reload();
                    if taskbar::is_hidden_by_us() {
                        taskbar::keep_hidden();
                    }
                    tray::check();
                }
                if screens::first() {
                    widgets::settle();
                }
            }
            CATALOG => {
                let c = unsafe { Box::from_raw(l.0 as *mut apps::Catalog) };
                pinned::read_again();
                *a.catalog.borrow_mut() = Rc::new(*c);
                refresh();
                if let Some(d) = a.dock.get() {
                    let _ = d.reload();
                }
            }
            REFRESH => {
                refresh();
                if let Some(d) = a.dock.get() {
                    d.menu_closed();
                }
            }
            RADIOS => {
                let r = unsafe { Box::from_raw(l.0 as *mut radio::Radios) };
                if let Some(c) = a.control.get() {
                    c.radios(w.0, *r);
                }
            }
            NOTES if w.0 == 1 => banner::heard(*unsafe { Box::from_raw(l.0 as *mut Option<notes::News>) }),
            NOTES if w.0 == 2 => banner::nudge(),
            NOTES if w.0 == 3 => banner::settled(*unsafe { Box::from_raw(l.0 as *mut [Option<std::time::SystemTime>; 3]) }),
            NOTES => {
                let v = unsafe { Box::from_raw(l.0 as *mut notes::Answer) };
                if let Some(c) = a.center.get() {
                    c.notes(*v);
                }
            }
            MEDIA => {
                let s = (w.0 == 1).then(|| unsafe { Box::from_raw(l.0 as *mut Option<media::Song>) });
                match (a.island.get(), s) {
                    (Some(i), Some(s)) => i.song(*s),
                    (Some(i), None) => i.media_changed(),
                    _ => {}
                }
            }
            SOUND => {
                if let Some(i) = a.island.get() {
                    i.volume_changed();
                }
                if !game::on() {
                    refresh();
                }
            }
            TRAY => if let Some(b) = a.bar.get() { b.extras.changed(b) },
            WM_COPYDATA if !screens::first() => badge::told(l),
            WM_COPYDATA => settings::heard(l),
            WM_HOTKEY if w.0 == 2 => show_apps(),
            WM_HOTKEY if w.0 == 3 => lock::lock(),
            WM_HOTKEY if w.0 == 4 => show_clips(),
            WM_HOTKEY if w.0 as i32 >= tiles::FIRST => tiles::pressed(w.0 as i32),
            tiles::ARRANGED => tiles::later(),
            WM_HOTKEY if w.0 > 4 => snap::pressed(w.0 as i32),
            WM_HOTKEY => toggle_search(),
            switcher::KEY => switcher::key(w, l),
            desk::CLICKED => desk::clicked(l),
            desk::MADE => desk::made(l),
            WM_POWERBROADCAST => {
                let now = sys::battery().plugged;
                if self.plugged.replace(now) && !now {
                    a.power_drops.set(a.power_drops.get() + 1);
                }
                if let Some(i) = a.island.get() {
                    i.power(sys::battery());
                }
                if a.follow_glass() {
                    relayout();
                }
                refresh();
            }
            WM_SETTINGCHANGE | WM_DISPLAYCHANGE | WM_THEMECHANGED => {
                self.resized(h, false);
                if let Some(b) = a.bar.get() {
                    b.pick_ink();
                }
                if screens::first() && m == WM_SETTINGCHANGE && w.0 == SPI_SETDESKWALLPAPER.0 as usize {
                    lock::follow();
                }
                unsafe { SetTimer(Some(h), SETTLE, 300, None) };
            }
            COMMAND => match w.0 {
                0 => unsafe { PostQuitMessage(0) },
                1 => {
                    use bar::Zone::*;
                    let z = [Logo, App, Go, Window, Battery, Volume, Net];
                    if let (Some(b), Some(z)) = (a.bar.get(), z.get(l.0 as usize)) {
                        let _ = b.click(*z);
                    }
                }
                2 => a.menu().close(),
                3 => if let Some(d) = a.dock.get() { d.pretend(l.0) },
                4 => if let Some(d) = a.dock.get() { let _ = d.context(l.0 as usize); },
                5 => if let Some(d) = a.dock.get() { let _ = std::fs::write(cfg::dir().join("dock.txt"), d.describe()); },
                30 => if let Some(b) = a.bar.get() { let _ = std::fs::write(cfg::dir().join("bar.txt"), b.describe()); },
                6 => toggle_search(),
                7 => show_apps(),
                17 => { let _ = std::fs::write(cfg::dir().join("switch.txt"), switcher::describe()); }
                18 => switcher::lose(),
                19 => if l.0 == 0 { lock::lock() } else { lock::try_out() },
                9 => restart(),
                10 => if let Some(d) = a.dock.get() { if l.0 >= 0 { d.scripted(l.0 as f32) } else { d.left_alone() } },
                11 => if let Some(d) = a.dock.get() { d.edge(l.0 != 0) },
                12 => dock::toggle_hiding(),
                13 => if let Some(b) = a.bar.get() { b.press(bar::Zone::Control); },
                20 => if let Some(b) = a.bar.get() { b.press(bar::Zone::Clock); },
                21 => {
                    let c = a.center.get().map_or("open=false\n".into(), |c| c.describe());
                    let _ = std::fs::write(cfg::dir().join("center.txt"), c + &a.bar.get().map_or(String::new(), |b| b.icon()));
                }
                14 => {
                    let c = a.control.get().map_or("open=false\n".into(), |c| c.describe());
                    let _ = std::fs::write(cfg::dir().join("control.txt"), c + &a.bar.get().map_or(String::new(), |b| b.icon()));
                }
                22 => { let _ = std::fs::write(cfg::dir().join("island.txt"), a.island.get().map_or("on=false\n".into(), |i| i.describe())); }
                23 => if let Some(i) = a.island.get() {
                    // For tests: as if the charger went in (100 and more) or out, with this much in the battery.
                    let n = l.0.clamp(0, 200) as u8;
                    i.power(sys::Battery { present: true, pct: n % 101, plugged: n > 100, charging: n > 100, left: if n > 100 { 0 } else { n as u32 * 2 } });
                },
                24 => if let Some(i) = a.island.get() {
                    if l.0 > 0 { i.start(l.0 as u32) } else { i.cancel() }
                },
                28 => overview::toggle(),
                29 => { let _ = std::fs::write(cfg::dir().join("overview.txt"), overview::describe()); }
                36 => { let _ = std::fs::write(cfg::dir().join("banner.txt"), banner::describe()); }
                26 => apps::activate(HWND(l.0 as *mut _)), // from the settings window and tests, like a click on its icon
                27 => apps::minimise_now(HWND(l.0 as *mut _)), // from the settings window
                25 => { let _ = std::fs::write(cfg::dir().join("genie.txt"), a.genie.get().map_or(String::new(), |g| g.describe())); }
                40 => { let _ = std::fs::write(cfg::dir().join("tray.txt"), a.bar.get().map_or(String::new(), |b| b.extras.describe(b.top(), b.bottom()))); }
                15 => { let _ = bar::ask(l.0 == 0); }
                16 => { let _ = std::fs::write(cfg::dir().join("ask.txt"), a.ask.get().map_or("open=false\n".into(), |q| q.describe())); }
                stack::FOLDERS => stack::changed(),
                badge::ASKED => badge::tell(),
                update::HEARD => {
                    update::heard();
                    refresh();
                }
                63 => { let _ = std::fs::write(cfg::dir().join("folder.txt"), a.dock.get().and_then(|d| d.stack.get()).map_or("open=false\n".into(), |s| s.describe())); }
                64 => show_clips(),
                65 => { let _ = std::fs::write(cfg::dir().join("clips.txt"), clips::describe()); }
                69 => { let _ = std::fs::write(cfg::dir().join("screens.txt"), screens::describe()); }
                70 => { let _ = std::fs::write(cfg::dir().join("tiles.txt"), tiles::describe()); }
                66 => { let _ = std::fs::write(cfg::dir().join("game.txt"), game::describe()); }
                67 => { let _ = std::fs::write(cfg::dir().join("quiz.txt"), quiz::describe()); }
                60 => widgets::edit(),
                61 => { let _ = std::fs::write(cfg::dir().join("widgets.txt"), widgets::describe()); }
                8 => if let Some(s) = a.search.get() { let _ = std::fs::write(cfg::dir().join("search.txt"), s.describe()); },
                _ => {}
            },
            _ if m == self.hook && w.0 & 0x7fff == HSHELL_GETMINRECT as usize => {
                // Windows asks where a window shrinks to, or comes from: its icon in the dock.
                let (Some(d), p) = (a.dock.get(), l.0 as *mut MinRect) else { return None };
                let Some(r) = (!p.is_null()).then(|| d.place_of(unsafe { (*p).window })).flatten() else { return None };
                let r = a.genie.get().map_or(r, |g| g.asked(unsafe { (*p).window }, r));
                unsafe { (*p).place = [r.left, r.top, r.right, r.bottom].map(|v| v.clamp(-32000, 32000) as i16) };
            }
            _ if m == self.hook && w.0 as u32 == HSHELL_REDRAW | HSHELL_HIGHBIT => {
                if a.dock.get().is_some_and(|d| d.called(HWND(l.0 as *mut _))) {
                    unsafe { SetTimer(Some(h), SETTLE, 120, None) };
                }
            }
            _ if m == self.hook => {
                // A window opened, closed or came to the front.
                if matches!(w.0 & 0x7fff, 4) {
                    a.note_active(HWND(l.0 as *mut _));
                }
                widgets::front();
                tiles::later();
                unsafe { SetTimer(Some(h), SETTLE, 120, None) };
            }
            _ if m == self.explorer => relayout(), // Explorer restarted
            _ => return None,
        }
        Some(LRESULT(1))
    }
}

/// Reads the app list in the background so the bar appears at once.
fn load_catalog(main: HWND) {
    let main = main.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = OleInitialize(None);
        if let Ok(c) = apps::Catalog::read() {
            let p = Box::into_raw(Box::new(c));
            if PostMessageW(Some(HWND(main as *mut _)), CATALOG, WPARAM(0), LPARAM(p as isize)).is_err() {
                drop(Box::from_raw(p));
            }
        }
    });
}

fn run() -> Result<i32> {
    let first = screens::first();
    unsafe {
        OleInitialize(None)?;
        trace::init();
        let compose = glass::Compose::new()?;
        let main = win::create(PCWSTR(screens::title(screens::number()).as_ptr()), false)?;
        let at = screens::here();
        let m = Rc::new(Main {
            hook: RegisterWindowMessageW(w!("SHELLHOOK")),
            explorer: RegisterWindowMessageW(w!("TaskbarCreated")),
            plugged: Cell::new(sys::battery().plugged),
            resized: Default::default(),
        });
        win::attach(main, m);
        let a = app::install(App {
            gfx: gfx::Gfx::new()?,
            compose,
            cfg: Rc::new(screens::fitted(cfg::Cfg::load())).into(),
            scale: screens::scale(),
            sw: at.right - at.left,
            sh: at.bottom - at.top,
            main,
            active: Default::default(),
            catalog: Default::default(),
            cpu: Default::default(),
            sliding: Default::default(),
            trying: Default::default(),
            look: Default::default(),
            power_drops: Cell::new(0),
            menu: Default::default(),
            bar: Default::default(),
            dock: Default::default(),
            search: Default::default(),
            control: Default::default(),
            center: Default::default(),
            ask: Default::default(),
            island: Default::default(),
            genie: Default::default(),
        });
        a.gfx.use_font(&a.cfg().s("look.font", "Inter"));
        a.follow_glass();
        let _ = a.menu.set(menu::Menu::new(&a.compose)?);
        a.note_active(GetForegroundWindow());
        let [bar, dock, search] = parts(&a.cfg());
        if bar {
            let _ = a.bar.set(bar::Bar::new()?);
        }
        if dock {
            let _ = a.dock.set(dock::Dock::new(&a.compose)?);
        }
        if dock && first {
            let _ = a.genie.set(genie::Genie::new()?);
        }
        if search {
            let _ = a.search.set(search::Search::new(&a.compose)?);
            // The journal of a drive only goes back so far. Once per start keeps the lists young, after everything else is ready.
            if a.cfg().b("search.files", true) {
                let skip = a.cfg().s("search.skip", "");
                std::thread::spawn(move || {
                    std::thread::sleep(std::time::Duration::from_secs(20));
                    disk::refresh(&skip, disk::Effort::Calm, drop);
                });
            }
        }
        a.look.set((a.light(), sys::transparency()));
        if !first {
            screens::end_with_the_main_copy(main);
            update::heard();
            relayout();
            let _ = RegisterShellHookWindow(main);
            load_catalog(main);
            full::start();
            screens::pass(badge::ASKED, 0);
            SetTimer(Some(main), TICK, 2000, None);
            let code = turn();
            release_edges(a);
            return Ok(code);
        }
        clips::apply(main);
        bind_hotkeys(main);
        relayout();
        let known = cfg::dir().join("started.txt").exists();
        let _ = std::fs::write(cfg::dir().join("started.txt"), "The time of this file is when the desktop was last ready, for tools/startup.ps1.\n");
        switcher::apply();
        desk::apply();
        corners::apply();
        tiles::start();
        let _ = RegisterShellHookWindow(main);
        load_catalog(main);
        lock::tidy();
        lock::follow();
        hush::restore(); // in case the last copy could not
        game::restore();
        banner::apply();
        opener::apply();
        full::start();
        welcome::greet(known);
        update::heard();
        SetTimer(Some(main), TICK, 2000, None);
        screens::follow(true);
        let code = turn();
        screens::stop();
        switcher::stop();
        desk::stop();
        game::stop();
        tray::switch(false, main, (0, 0), 0);
        banner::stop();
        release_edges(a);
        widgets::close();
        taskbar::restore();
        if code == 0 {
            own::close_all(); // they only make sense with the desktop
        }
        trace::save();
        Ok(code)
    }
}

fn turn() -> i32 {
    let mut msg = MSG::default();
    unsafe {
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            let _ = TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
    }
    msg.wParam.0 as i32
}

fn release_edges(a: &App) {
    for h in [a.bar.get().map(|b| b.hwnd), a.dock.get().map(|d| d.hwnd)].into_iter().flatten() {
        appbar::release(h);
    }
}

/// Watches the real program. After a crash it brings the Windows taskbar and Windows' own banners back, then starts it again,
/// and gives up after three crashes within a minute.
fn guard() -> Result<()> {
    let mut crashes: Vec<std::time::Instant> = vec![];
    loop {
        let run = std::env::current_exe().and_then(|e| std::process::Command::new(e).env("LUMRA_CHILD", "1").status());
        let code = run.map(|s| s.code());
        if matches!(code, Ok(Some(ALREADY))) {
            return Ok(()); // started twice: leave the running one and its hidden taskbar alone
        }
        taskbar::restore();
        hush::restore();
        game::restore();
        match code {
            Ok(Some(0)) => return Ok(()),
            Ok(Some(AGAIN)) => continue,
            _ => {}
        }
        crashes.retain(|t| t.elapsed().as_secs() < 60);
        crashes.push(std::time::Instant::now());
        if crashes.len() >= 3 {
            return Ok(());
        }
        std::thread::sleep(std::time::Duration::from_secs(1));
    }
}

fn main() -> Result<()> {
    unsafe {
        let _ = SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
        let args: Vec<String> = std::env::args().skip(1).collect();
        if args.first().is_some_and(|a| a == "restore") {
            taskbar::restore(); // works even when nothing is running
            hush::restore();
            game::restore();
            return Ok(());
        }
        if args.first().is_some_and(|a| a == "icons") {
            icons::serve(); // started by the running copy, see icons.rs
            return Ok(());
        }
        match args.first().map(|a| a.as_str()) {
            Some("lock-picture") => return lock::set(), // the same, see lock.rs
            Some("folder-ask") => return stack::choose(), // the same, see stack.rs
            Some("update-check") => return { update::ask(); Ok(()) }, // the same, see update.rs
            Some("lock-restore") => return lock::restore(),
            Some("folders-restore") => return Ok(opener::give_back()),
            Some("welcome") => return welcome::run(args.get(1).and_then(|p| p.parse().ok()).unwrap_or(0)),
            Some("activity") => return activity::run(args.get(1).and_then(|p| p.parse().ok()).unwrap_or(0)),
            Some("preview") => return preview::run(args.get(1).map(String::as_str)),
            Some("shot-list") => return Ok(snap::describe()),
            Some(snap::WORD) => return args.get(1).map_or(Ok(()), |k| snap::run(k)),
            Some(screens::WORD) => return if screens::settle_on(&args[1..]).is_some() { run().map(drop) } else { Ok(()) },
            Some("info") => return args.get(1).map_or(Ok(()), |p| info::run(p.as_ref())),
            Some("files") => return browse::run(args.get(1).map(|a| opener::folder_of(a))),
            Some("settings") => return settings::run(args.get(1).and_then(|p| p.parse().ok()).unwrap_or(0)),
            Some("/s" | "/S") => return curtain::run(), // Windows starts a screen saver like this
            _ => {}
        }
        if let Some(c) = args.first() {
            // Talk to the copy that is already running.
            let n = match c.as_str() {
                "quit" => 0,
                "menu" => 1,
                "close" => 2,
                "dock-hover" => 3,
                "dock-menu" => 4,
                "dock-list" => 5,
                "search" => 6,
                "apps" => 7,
                "search-list" => 8,
                "restart" => 9,
                "switch-list" => 17,
                "bar-list" => 30,
                "genie-list" => 25,
                "overview" => 28,
                "overview-list" => 29,
                "window" => 26,
                "switch-break" => 18,
                "dock-at" => 10,
                "dock-edge" => 11,
                "dock-hiding" => 12,
                "control" => 13,
                "control-list" => 14,
                "lock" | "lock-try" => 19,
                "ask" => 15, // before a restart, or with 1 before shutting down
                "ask-list" => 16,
                "notifications" => 20,
                "notifications-list" => 21,
                "banner-list" => 36,
                "island-list" => 22,
                "island-power" => 23,
                "widgets" => 60, // opens Edit Widgets
                "widgets-list" => 61,
                "folder-list" => 63,
                "clipboard" => 64, // what was copied lately
                "clipboard-list" => 65,
                "game-list" => 66,
                "tiles-list" => 70,
                "screens-list" => 69,
                "quiz-list" => 67,
                "timer" => 24, // with a number of seconds, 0 stops it
                "tray-list" => 40,
                "settings-list" | "welcome-list" | "activity-list" | "preview-list" | "files-list" => 0, // these go to the window itself, see below
                _ => return Ok(()),
            };
            if let Some(o) = own::ALL.iter().find(|o| c.strip_suffix("-list") == Some(o.word)) {
                let Some(h) = o.find() else { return Ok(()) };
                return PostMessageW(Some(h), COMMAND, WPARAM(0), LPARAM(0));
            }
            let arg = args.get(1).and_then(|a| a.parse().ok()).unwrap_or((c == "lock-try") as isize);
            let to = std::env::var("LUMRA_SCREEN").ok().and_then(|n| n.parse().ok()).unwrap_or(1);
            let Some(h) = screens::window(to) else { return Ok(()) };
            return PostMessageW(Some(h), COMMAND, WPARAM(n), LPARAM(arg));
        }
        if std::env::var_os("LUMRA_CHILD").is_none() {
            return guard();
        }
        let _one = CreateMutexW(None, false, w!("lumra-single"))?;
        if GetLastError() == ERROR_ALREADY_EXISTS {
            std::process::exit(ALREADY);
        }
        std::process::exit(run()?)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn lumra_starts_again_only_when_a_part_comes_or_goes() {
        let c = |t: &str| cfg::Cfg::parse(t);
        assert!(parts_fit(&c(""), [true; 3]) && parts_fit(&c("[dock]\nenabled = false\nsize = 50"), [true, false, true]));
        assert!(!parts_fit(&c("[dock]\nenabled = false"), [true; 3]) && !parts_fit(&c("[bar]\nenabled = true"), [false, true, true]) && !parts_fit(&c("[search]\nenabled = false"), [true; 3]));
    }
}
