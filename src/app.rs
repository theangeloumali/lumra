//! State shared by every part, plus the look that keeps them consistent.
use crate::{
    apps::{self, Catalog, Entry},
    ask::Ask,
    bar::Bar,
    center::Center,
    cfg::Cfg,
    control::Control,
    dock::Dock,
    genie::Genie,
    gfx::*,
    glass::{Compose, Glass},
    island::Island,
    lens,
    menu::Menu,
    search::Search,
    sys,
};
use std::{
    cell::{Cell, OnceCell, RefCell},
    rc::Rc,
    sync::atomic::{AtomicPtr, Ordering},
};
use windows::{
    Win32::{Foundation::*, Graphics::Direct2D::Common::D2D1_COLOR_F},
    core::*,
};

pub struct App {
    pub gfx: Gfx,
    pub compose: Compose,
    pub cfg: RefCell<Rc<Cfg>>,
    pub scale: f32,
    pub sw: i32,
    pub sh: i32,
    pub main: HWND,
    pub active: Cell<HWND>, // last window that is not ours
    pub catalog: RefCell<Rc<Catalog>>,
    pub cpu: sys::Cpu,
    pub sliding: Cell<Option<f32>>, // the Glass slider while it moves
    pub trying: Cell<bool>, // a slider in the settings window is moving, so nothing slow now
    pub look: Cell<(bool, bool)>, // light mode and transparency effects, to notice changes
    pub power_drops: Cell<u32>, // times the charger cut out since start
    pub menu: OnceCell<Rc<Menu>>,
    pub bar: OnceCell<Rc<Bar>>,
    pub dock: OnceCell<Rc<Dock>>,
    pub search: OnceCell<Rc<Search>>,
    pub control: OnceCell<Rc<Control>>, // made when it is first opened
    pub center: OnceCell<Rc<Center>>,   // the same
    pub ask: OnceCell<Rc<Ask>>,         // the same
    pub island: OnceCell<Rc<Island>>,
    pub genie: OnceCell<Rc<Genie>>,
}

static APP: AtomicPtr<App> = AtomicPtr::new(std::ptr::null_mut());

/// The one App. It is created before any window handles messages and lives until the process ends.
pub fn app() -> &'static App {
    unsafe { &*APP.load(Ordering::Relaxed) }
}
pub fn ready() -> bool {
    !APP.load(Ordering::Relaxed).is_null()
}
pub fn install(a: App) -> &'static App {
    APP.store(Box::into_raw(Box::new(a)), Ordering::Relaxed);
    app()
}

impl App {
    pub fn cfg(&self) -> Rc<Cfg> {
        self.cfg.borrow().clone()
    }
    pub fn menu(&self) -> &Rc<Menu> {
        self.menu.get().expect("menu is created at startup")
    }
    /// Where panels at the right end: at the edge of the screen, or beside a dock that stands there.
    pub fn right(&self) -> i32 {
        self.sw - self.dock.get().map_or(0, |d| d.keeps_right())
    }
    /// Something that belongs to the menu bar is open: a menu, Control Center or Notification Center. So does a folder of the dock.
    pub fn bar_busy(&self) -> bool {
        self.menu().open.get() || self.dock.get().and_then(|d| d.stack.get()).is_some_and(|s| s.on()) || self.control.get().is_some_and(|c| c.open.get()) || self.center.get().is_some_and(|c| c.open.get())
    }
    pub fn light(&self) -> bool {
        sys::light(&self.cfg().s("look.theme", "auto"))
    }
    /// Text colour on glass.
    pub fn ink(&self, a: f32) -> D2D1_COLOR_F {
        Self::ink_on(self.light(), a)
    }
    pub fn ink_on(light: bool, a: f32) -> D2D1_COLOR_F {
        if light { rgba(0.0, 0.0, 0.0, 0.88 * a) } else { rgba(1.0, 1.0, 1.0, 0.94 * a) }
    }
    pub fn corner(&self) -> f32 {
        self.cfg().n("look.corner", 20.0, 0.0, 40.0) * self.scale
    }
    /// 0 is clear glass, 1 is fully tinted. While the slider moves, its value counts and not the one in the file.
    pub fn clear(&self) -> f32 {
        self.sliding.get().unwrap_or_else(|| self.cfg().n("look.glass", 0.35, 0.0, 1.0))
    }
    /// Glass with text on it: menus and panels.
    pub fn tint(&self, g: &Glass) -> Result<()> {
        self.colour(g, if lens::on() { 0.12 + 0.60 * self.clear() } else { 0.24 + 0.70 * self.clear() })
    }
    /// The dock only holds icons, so it can be much clearer.
    pub fn tint_dock(&self, g: &Glass) -> Result<()> {
        self.colour(g, if lens::on() { 0.05 + 0.55 * self.clear() } else { 0.03 + 0.62 * self.clear().powf(1.5) })
    }
    pub fn sheer(&self) -> bool {
        sys::transparency() && self.cfg().s("look.style", "liquid") != "solid"
    }
    pub fn follow_glass(&self) -> bool {
        let (c, b) = (self.cfg(), sys::battery());
        let on = self.sheer() && c.s("look.style", "liquid") == "liquid" && (!b.present || b.plugged || c.b("look.battery", false));
        lens::set(on.then(|| lens::Look { bend: c.n("look.bend", 1.0, 0.0, 1.5), frost: c.n("look.blur", 0.42, 0.0, 1.0), shine: c.n("look.shine", 1.0, 0.0, 1.5) }))
    }
    fn colour(&self, g: &Glass, a: f32) -> Result<()> {
        // With transparency effects off there is no blur to look through, so use a solid panel.
        let a = if self.sheer() { (a * 255.0) as u8 } else { 250 };
        if self.light() { g.set_tint(a, 246, 246, 250) } else { g.set_tint(a, 30, 30, 34) }
    }
    pub fn entry(&self, h: HWND) -> Option<Entry> {
        self.catalog.borrow().of_window(h)
    }
    pub fn note_active(&self, h: HWND) {
        if apps::is_app_window(h) {
            self.active.set(h);
            crate::badge::front(h);
            if let Some(g) = self.genie.get() {
                g.seen(h);
            }
            crate::switcher::used(h);
        }
    }
}


