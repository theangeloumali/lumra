use crate::{app::app, full, win::*};
use std::{
    cell::{Cell, RefCell},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

const KEYS: [&str; 4] = ["corners.top_left", "corners.top_right", "corners.bottom_left", "corners.bottom_right"];
const SIZE: i32 = 2;
const AWAY: f32 = 40.0;

thread_local!(static WATCHED: RefCell<[Option<Rc<Corner>>; 4]> = RefCell::default());

struct Corner {
    hwnd: HWND,
    at: POINT,
    what: &'static str,
    ready: Cell<bool>,
}

impl Corner {
    fn new(n: usize) -> Result<Rc<Self>> {
        let a = app();
        let at = POINT { x: if n % 2 == 0 { 0 } else { a.sw - SIZE }, y: if n < 2 { 0 } else { a.sh - SIZE } };
        let hwnd = create(w!("lumra corner"), false)?;
        let me = Rc::new(Self { hwnd, at, what: KEYS[n], ready: Cell::new(true) });
        attach(hwnd, me.clone());
        unsafe {
            SetLayeredWindowAttributes(hwnd, COLORREF(0), 1, LWA_ALPHA)?;
            SetWindowPos(hwnd, Some(HWND_TOPMOST), at.x, at.y, SIZE, SIZE, SWP_NOACTIVATE | SWP_SHOWWINDOW)?;
        }
        Ok(me)
    }

    fn touched(&self) {
        let held = [VK_LBUTTON, VK_RBUTTON].iter().any(|k| unsafe { GetAsyncKeyState(k.0 as i32) } < 0);
        if held || full::on() || !self.ready.replace(false) {
            return;
        }
        unsafe { SetTimer(Some(self.hwnd), 1, 100, None) };
        act(&app().cfg().s(self.what, ""));
    }

    fn left(&self) {
        let mut p = POINT::default();
        let _ = unsafe { GetCursorPos(&mut p) };
        if ((p.x - self.at.x).abs().max((p.y - self.at.y).abs()) as f32) > AWAY * app().scale {
            let _ = unsafe { KillTimer(Some(self.hwnd), 1) };
            self.ready.set(true);
        }
    }
}

impl Win for Corner {
    fn msg(&self, _: HWND, m: u32, _: WPARAM, _: LPARAM) -> Option<LRESULT> {
        match m {
            WM_MOUSEMOVE => self.touched(),
            WM_TIMER => self.left(),
            _ => return None,
        }
        Some(LRESULT(0))
    }
}

fn act(what: &str) {
    match what {
        "windows" => {
            crate::switcher::nudge();
            crate::overview::toggle();
        }
        "lock" => crate::lock::lock(),
        "desktop" => show_desktop(),
        _ => {}
    }
}

fn show_desktop() {
    if std::env::var_os("LUMRA_CONFIG").is_some() {
        let _ = std::fs::write(crate::cfg::dir().join("corner.txt"), "desktop");
        return;
    }
    let key = |k, f| INPUT { r#type: INPUT_KEYBOARD, Anonymous: INPUT_0 { ki: KEYBDINPUT { wVk: k, dwFlags: f, ..Default::default() } } };
    let press = KEYBD_EVENT_FLAGS(0);
    let windows_d = [key(VK_LWIN, press), key(VK_D, press), key(VK_D, KEYEVENTF_KEYUP), key(VK_LWIN, KEYEVENTF_KEYUP)];
    unsafe { SendInput(&windows_d, size_of::<INPUT>() as i32) };
}

pub fn apply() {
    let c = app().cfg();
    WATCHED.with_borrow_mut(|all| {
        for (n, corner) in all.iter_mut().enumerate() {
            let want = !full::on() && !c.s(KEYS[n], "").is_empty();
            if want && corner.is_none() {
                *corner = Corner::new(n).ok();
            } else if !want && let Some(old) = corner.take() {
                destroy(old.hwnd);
            }
        }
    })
}

pub fn raise() {
    WATCHED.with_borrow(|all| {
        for c in all.iter().flatten() {
            if unsafe { WindowFromPoint(c.at) } != c.hwnd {
                let _ = unsafe { SetWindowPos(c.hwnd, Some(HWND_TOPMOST), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE) };
            }
        }
    })
}

pub fn describe() -> String {
    WATCHED.with_borrow(|all| all.iter().flatten().map(|c| format!("{} {} {} ready={}\n", c.what, c.at.x, c.at.y, c.ready.get())).collect())
}
