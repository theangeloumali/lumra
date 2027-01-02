//! What our own windows have in common. Each is a program of its own ("lumra settings"): closed it costs nothing, and
//! for the dock and Alt+Tab it is an app like any other.
use crate::{
    app::{self, App},
    apps,
    cfg::Cfg,
    deeds,
    gfx::*,
    glass::{Compose, Glass},
    menu::Menu,
    win::*,
};
use std::{
    cell::{Cell, Ref, RefCell},
    path::Path,
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Direct2D::*, Gdi::*},
        System::Ole::OleInitialize,
        UI::{HiDpi::GetDpiForSystem, WindowsAndMessaging::*},
    },
    core::*,
};
use windows_numerics::Vector2;

pub struct Own {
    pub id: &'static str, // how the dock and the list of apps know it
    pub name: &'static str,
    pub word: &'static str, // starts it: lumra settings
    pub many: bool,         // a window for each file, with its name as the title, and not one that is opened once
}

pub const SETTINGS: Own = Own { id: "lumra:settings", name: "Desktop Settings", word: "settings", many: false };
pub const ACTIVITY: Own = Own { id: "lumra:activity", name: "Activity Monitor", word: "activity", many: false };
pub const PREVIEW: Own = Own { id: "lumra:preview", name: "Preview", word: "preview", many: true };
pub const FILES: Own = Own { id: "lumra:files", name: "Files", word: "files", many: true };
pub const WELCOME: Own = Own { id: "lumra:welcome", name: "Welcome to Lumra", word: "welcome", many: false };
pub const ALL: [&Own; 5] = [&SETTINGS, &ACTIVITY, &PREVIEW, &FILES, &WELCOME];

/// Says on each of our windows which one of ALL it is, counted from 1, because the title can be the name of a file.
const MARK: PCWSTR = w!("lumra own");

pub fn by_id(id: &str) -> Option<&'static Own> {
    ALL.into_iter().find(|o| o.id == id)
}

/// Our own windows of any kind, the one in front first.
fn windows() -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        if of(h).is_some() {
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
        }
        true.into()
    }
    let mut v: Vec<HWND> = vec![];
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize)) };
    v
}

impl Own {
    pub fn windows(&self) -> impl Iterator<Item = HWND> {
        let id = self.id;
        windows().into_iter().filter(move |h| of(*h).is_some_and(|o| o.id == id))
    }

    /// Its window, or the one in front if it has several.
    pub fn find(&self) -> Option<HWND> {
        self.windows().next()
    }

    /// Opens the window, or brings it to the front. `what` is for the window: a page of the settings. One that is made for
    /// a file asks which one.
    pub fn open(&self, what: usize) {
        if !self.many && self.already(what) {
            return;
        }
        let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
        if let Ok(e) = std::env::current_exe() {
            let what = (!self.many).then(|| what.to_string());
            let _ = std::process::Command::new(e).arg(self.word).args(what).spawn();
        }
    }

    /// Brings the window to the front if it is open.
    pub fn already(&self, what: usize) -> bool {
        let Some(h) = self.find() else { return false };
        let _ = unsafe { PostMessageW(Some(h), crate::COMMAND, WPARAM(1), LPARAM(what as isize)) };
        front(h);
        true
    }
}

/// Brings one of our windows to the front.
pub fn front(h: HWND) {
    if !hand(26, h) {
        apps::activate(h);
    }
}

pub fn preview(p: &Path) {
    if deeds::only_told(&format!("Preview {p:?}")) {
        return;
    }
    let _ = unsafe { AllowSetForegroundWindow(ASFW_ANY) };
    if let Ok(e) = std::env::current_exe() {
        let _ = std::process::Command::new(e).arg(PREVIEW.word).arg(p).spawn();
    }
}

/// Lets the desktop bring a window of ours to the front (26) or minimise it (27), because the dock and its animation are there.
fn hand(what: usize, h: HWND) -> bool {
    unsafe {
        let _ = AllowSetForegroundWindow(ASFW_ANY);
        FindWindowW(w!("LumraWindow"), crate::MAIN).is_ok_and(|m| PostMessageW(Some(m), crate::COMMAND, WPARAM(what), LPARAM(h.0 as isize)).is_ok())
    }
}

/// Which of our own windows this is. They want to be asked before they are minimised.
pub fn of(h: HWND) -> Option<&'static Own> {
    let n = unsafe { GetPropW(h, MARK) }.0 as usize;
    ALL.get(n.checked_sub(1)?).copied()
}

const SETTINGS_CHANGED: usize = 2;

pub fn tell_settings() {
    for h in windows() {
        let _ = unsafe { PostMessageW(Some(h), crate::COMMAND, WPARAM(SETTINGS_CHANGED), LPARAM(0)) };
    }
}

pub fn read_settings(me: &dyn Inside) {
    let Ok(c) = Cfg::read() else { return };
    let a = app::app();
    *a.cfg.borrow_mut() = Rc::new(c);
    a.gfx.use_font(&a.cfg().s("look.font", "Inter"));
    me.settings();
}

/// Closes them, when the desktop is quit.
pub fn close_all() {
    for h in windows() {
        let _ = unsafe { PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)) };
    }
}

/// The shared state with only what a window of its own needs.
pub fn install(gfx: Gfx, compose: Compose, scale: f32, main: HWND) -> &'static App {
    let (sw, sh) = unsafe { (GetSystemMetrics(SM_CXSCREEN), GetSystemMetrics(SM_CYSCREEN)) };
    let a = app::install(App {
        gfx,
        compose,
        cfg: RefCell::new(Rc::new(Cfg::load())),
        scale,
        sw,
        sh,
        main,
        active: Default::default(),
        catalog: Default::default(),
        cpu: Default::default(),
        sliding: Default::default(),
        trying: Default::default(),
        look: Default::default(),
        power_drops: Default::default(),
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
    a
}

/// The corners of a window.
pub const CORNER: f32 = 22.0;

/// The window itself: a picture with glass behind it, which is a window of its own.
pub struct Frame {
    pub hwnd: HWND,
    pub glass: Glass,
    surf: RefCell<Surface>,
    pub active: Cell<bool>,
    pub solid: Cell<bool>, // drawn without glass, on its way into the dock and back
    size: Cell<(i32, i32)>, // in pixels
    least: Option<(f32, f32)>, // None: always the same size
    before: Cell<Option<RECT>>, // where it was before it filled the screen
    away: Cell<bool>, // minimised
}

/// What the frame has to know from the window in it.
pub trait Inside {
    fn frame(&self) -> &Frame;
    fn render(&self) -> Result<()>;
    /// Whether the window can be moved by this place.
    fn grip(&self, x: f32, y: f32) -> bool;
    /// It came to the front.
    fn front(&self) {
        let _ = self.render();
    }
    /// It has another size, and is drawn next.
    fn resized(&self) {}
    fn settings(&self) {
        let _ = app::app().tint(&self.frame().glass).and_then(|()| self.render());
    }
}

/// How close to the edge the mouse can change the size.
const EDGE: f32 = 5.0;

/// Which edge or corner of a window with this size lies here. A corner is as long as it is round, or it would hardly be
/// possible to hit it: what is outside of the curve does not belong to the window.
fn edge(x: f32, y: f32, w: f32, h: f32) -> Option<u32> {
    let (l, r, t, b) = (x < CORNER, x >= w - CORNER, y < CORNER, y >= h - CORNER);
    if (l || r) && (t || b) {
        let (dx, dy) = (if l { CORNER - x } else { x - w + CORNER }, if t { CORNER - y } else { y - h + CORNER });
        return (dx.hypot(dy) > CORNER - EDGE).then_some(match (l, t) {
            (true, true) => HTTOPLEFT,
            (false, true) => HTTOPRIGHT,
            (true, false) => HTBOTTOMLEFT,
            _ => HTBOTTOMRIGHT,
        });
    }
    Some(match () {
        _ if x < EDGE => HTLEFT,
        _ if x >= w - EDGE => HTRIGHT,
        _ if y < EDGE => HTTOP,
        _ if y >= h - EDGE => HTBOTTOM,
        _ => return None,
    })
}

impl Frame {
    /// Prepares the program and makes its window, which is not shown yet. With `least`, the size can be changed.
    pub fn new(o: &Own, w: f32, h: f32, least: Option<(f32, f32)>) -> Result<Self> {
        unsafe {
            OleInitialize(None)?;
            let compose = Compose::new()?;
            let gfx = Gfx::new()?;
            let scale = GetDpiForSystem() as f32 / 96.0;
            let glass = Glass::new(&compose)?;
            let _ = SetWindowPos(glass.hwnd, Some(HWND_NOTOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
            let (w, h) = ((w * scale).ceil() as i32, (h * scale).ceil() as i32);
            let (x, y) = ((GetSystemMetrics(SM_CXSCREEN) - w) / 2, ((GetSystemMetrics(SM_CYSCREEN) - h) as f32 * 0.42) as i32);
            // The glass owns the window, so the two always stay together, the window in front.
            let hwnd = create_app(PCWSTR(wide(o.name).as_ptr()), glass.hwnd, x, y)?;
            let n = ALL.iter().position(|a| a.id == o.id).map_or(0, |i| i + 1);
            SetPropW(hwnd, MARK, Some(HANDLE(n as *mut _)))?;
            let a = install(gfx, compose, scale, hwnd);
            let _ = a.menu.set(Menu::new(&a.compose)?);
            glass.place(x, y, w, h, CORNER * scale)?;
            let surf = RefCell::new(Surface::new(&a.gfx, hwnd, w, h)?);
            Ok(Self { hwnd, glass, surf, active: Cell::new(true), solid: Default::default(), size: Cell::new((w, h)), least, before: Default::default(), away: Default::default() })
        }
    }

    pub fn corner(&self) -> (i32, i32) {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        (r.left, r.top)
    }

    pub fn surf(&self) -> Ref<'_, Surface> {
        self.surf.borrow()
    }

    pub fn present(&self) -> Result<()> {
        let (x, y) = self.corner();
        self.surf().present(x, y, 255)
    }

    /// The size before scaling.
    pub fn size(&self) -> (f32, f32) {
        let (s, (w, h)) = (app::app().scale, self.size.get());
        (w as f32 / s, h as f32 / s)
    }

    /// The green button: fills the free part of the screen, or goes back.
    pub fn zoom(&self) {
        if self.least.is_none() {
            return;
        }
        let (mut now, room) = (RECT::default(), self.room());
        let _ = unsafe { GetWindowRect(self.hwnd, &mut now) };
        // One that was moved or got another size by hand since then does not go back, it fills the screen again.
        let r = match self.before.take() {
            Some(r) if now == room => r,
            _ => {
                self.before.set(Some(now));
                room
            }
        };
        let _ = unsafe { SetWindowPos(self.hwnd, None, r.left, r.top, r.right - r.left, r.bottom - r.top, SWP_NOZORDER | SWP_NOACTIVATE) };
    }

    /// The part of the screen that the bar and the dock leave free.
    pub fn room(&self) -> RECT {
        let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
        let _ = unsafe { GetMonitorInfoW(MonitorFromWindow(self.hwnd, MONITOR_DEFAULTTONEAREST), &mut m) };
        m.rcWork
    }

    /// Takes over the size that the window has now. True when it is another one.
    fn fit(&self) -> bool {
        let mut r = RECT::default();
        let _ = unsafe { GetWindowRect(self.hwnd, &mut r) };
        let (w, h) = (r.right - r.left, r.bottom - r.top);
        if w < 1 || h < 1 || (w, h) == self.size.get() {
            return false;
        }
        let a = app::app();
        let Ok(s) = Surface::new(&a.gfx, self.hwnd, w, h) else { return false };
        *self.surf.borrow_mut() = s;
        self.size.set((w, h));
        self.glass.place(r.left, r.top, w, h, CORNER * a.scale).is_ok()
    }

    pub fn show(&self) {
        self.glass.show(true);
        unsafe {
            let _ = ShowWindow(self.hwnd, SW_SHOW);
            let _ = SetForegroundWindow(self.hwnd);
        }
    }

    /// Shows the window and stays until it is closed.
    pub fn run(&self) {
        self.show();
        self.stay();
    }

    /// Handles messages until the window is closed.
    pub fn stay(&self) {
        unsafe {
            let mut msg = MSG::default();
            while GetMessageW(&mut msg, None, 0, 0).as_bool() {
                let _ = TranslateMessage(&msg);
                DispatchMessageW(&msg);
            }
        }
    }
}

/// Minimises one of our windows into the dock. The glass is a window of its own and stays behind, so the picture for the
/// animation is drawn without it.
pub fn minimise(me: &dyn Inside) {
    let f = me.frame();
    f.solid.set(true);
    let _ = me.render();
    if !hand(27, f.hwnd) {
        let _ = unsafe { ShowWindow(f.hwnd, SW_MINIMIZE) };
    }
}

/// The messages that are about the frame. None: this one is not.
pub fn msg(me: &dyn Inside, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<Option<LRESULT>> {
    let f = me.frame();
    let s = app::app().scale;
    unsafe {
        match m {
            WM_NCHITTEST => {
                let p = f.corner();
                let (x, y) = ((lo(l) - p.0) as f32 / s, (hi(l) - p.1) as f32 / s);
                let (w, h) = f.size();
                let hit = f.least.and_then(|_| edge(x, y, w, h)).unwrap_or(if me.grip(x, y) { HTCAPTION } else { HTCLIENT });
                return Some(Some(LRESULT(hit as isize)));
            }
            crate::COMMAND if w.0 == SETTINGS_CHANGED => {
                read_settings(me);
                return Some(Some(LRESULT(0)));
            }
            WM_NCLBUTTONDBLCLK if w.0 == HTCAPTION as usize => {
                f.zoom();
                return Some(Some(LRESULT(0)));
            }
            WM_GETMINMAXINFO => {
                if let Some((w, h)) = f.least {
                    (*(l.0 as *mut MINMAXINFO)).ptMinTrackSize = POINT { x: (w * s) as i32, y: (h * s) as i32 };
                    return Some(Some(LRESULT(0)));
                }
            }
            WM_WINDOWPOSCHANGED => {
                let p = f.corner();
                if !IsIconic(h).as_bool() {
                    if f.least.is_some() && f.fit() {
                        me.resized();
                        let _ = me.render();
                    } else {
                        let _ = f.glass.go(p.0, p.1);
                    }
                }
            }
            WM_SYSCOMMAND if w.0 as u32 & 0xfff0 == SC_MINIMIZE => {
                minimise(me);
                return Some(Some(LRESULT(0)));
            }
            WM_SIZE => {
                let away = w.0 as u32 == SIZE_MINIMIZED;
                let was = f.away.replace(away);
                if away != was {
                    f.glass.show(!away);
                }
                // This also comes when the window gets another size, which was drawn already.
                if !away && (f.solid.replace(false) || was) {
                    let _ = me.render();
                }
            }
            WM_ACTIVATE => {
                let now = w.0 & 0xffff != 0;
                if now {
                    let _ = SetWindowPos(f.glass.hwnd, Some(h), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE | SWP_NOOWNERZORDER);
                }
                // Our own list of choices does not count as another window.
                if (now || HWND(l.0 as *mut _) != app::app().menu().hwnd) && f.active.replace(now) != now {
                    if now { me.front() } else { drop(me.render()) }
                }
            }
            _ => return None,
        }
    }
    Some(None)
}

/// The three buttons of a window, grey while another window is in front. The third one only `grows` some windows.
pub fn lights(rt: &ID2D1RenderTarget, s: f32, light: bool, active: bool, over: bool, grows: bool) -> Result<()> {
    let dot = |x: f32, r: f32| D2D1_ELLIPSE { point: Vector2 { X: x * s, Y: 22.0 * s }, radiusX: r * s, radiusY: r * s };
    let dark = |v: f32| brush(rt, rgba(0.0, 0.0, 0.0, v));
    let off = brush(rt, App::ink_on(light, 0.16))?;
    unsafe {
        for (i, col) in [[1.0, 0.37, 0.34], [1.0, 0.74, 0.18], [0.16, 0.79, 0.26]].into_iter().enumerate().take(if grows { 3 } else { 2 }) {
            let x = 22.0 + 20.0 * i as f32;
            if active || over {
                rt.FillEllipse(&dot(x, 6.5), &brush(rt, rgba(col[0], col[1], col[2], 1.0))?);
                rt.DrawEllipse(&dot(x, 6.2), &dark(0.14)?, 0.7 * s, None);
            } else {
                rt.FillEllipse(&dot(x, 6.5), &off);
            }
            if over {
                let p = |dx: f32, dy: f32| Vector2 { X: (x + dx) * s, Y: (22.0 + dy) * s };
                let b = dark(0.55)?;
                if i == 0 {
                    rt.DrawLine(p(-2.4, -2.4), p(2.4, 2.4), &b, 1.2 * s, None);
                    rt.DrawLine(p(2.4, -2.4), p(-2.4, 2.4), &b, 1.2 * s, None);
                } else {
                    rt.DrawLine(p(-3.2, 0.0), p(3.2, 0.0), &b, 1.3 * s, None);
                }
                if i == 2 {
                    rt.DrawLine(p(0.0, -3.2), p(0.0, 3.2), &b, 1.3 * s, None);
                }
            }
        }
        if !grows {
            rt.FillEllipse(&dot(62.0, 6.5), &off);
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn edges_and_corners_can_be_hit() {
        let at = |x, y| edge(x, y, 600.0, 400.0);
        assert_eq!([at(2.0, 200.0), at(597.0, 200.0), at(300.0, 3.0), at(300.0, 396.0)], [HTLEFT, HTRIGHT, HTTOP, HTBOTTOM].map(Some));
        // the middle of each round corner, 2 units inside the curve
        let d = CORNER - (CORNER - 2.0) * std::f32::consts::FRAC_1_SQRT_2;
        assert_eq!([at(d, d), at(600.0 - d, d), at(d, 400.0 - d), at(600.0 - d, 400.0 - d)], [HTTOPLEFT, HTTOPRIGHT, HTBOTTOMLEFT, HTBOTTOMRIGHT].map(Some));
        assert_eq!([at(22.0, 22.0), at(300.0, 20.0), at(300.0, 200.0), at(16.0, 22.0)], [None; 4], "the buttons and the bar stay free");
    }

    #[test]
    fn each_kind_is_known_once() {
        for (i, o) in ALL.iter().enumerate() {
            assert!(by_id(o.id).is_some_and(|b| b.word == o.word));
            assert!(ALL[i + 1..].iter().all(|b| b.id != o.id && b.word != o.word && b.name != o.name));
        }
        assert!(by_id("lumra:none").is_none() && of(HWND::default()).is_none());
    }
}
