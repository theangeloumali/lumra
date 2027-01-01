//! The lock screen as on a Mac: the wallpaper, the date, a large glass clock, and your picture and name at the bottom.
//!
//! It is a screen saver, so Windows starts it (lumra /s), and Windows keeps the PC locked while it runs. It only shows a
//! picture: any key or click ends it, and then Windows asks for the password. lock.rs starts it and has a way out when it fails.
use crate::{
    cfg::{self, Cfg},
    dates,
    gfx::*,
    lock::{self, SC_SCREENSAVE},
    page::*,
    sys,
    win::{Win, attach, create, wide},
};
use std::{
    cell::{Cell, RefCell},
    path::PathBuf,
    rc::Rc,
    time::Instant,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::*,
        NetworkManagement::NetManagement::*,
        Security::{Authorization::ConvertSidToStringSidW, *},
        System::{Com::*, Registry::*, SystemInformation::*, Threading::*},
        UI::{Input::KeyboardAndMouse::*, WindowsAndMessaging::*},
    },
    core::*,
};

/// Set once the screen is really there. lock.rs waits for it.
pub const SHOWN: PCWSTR = w!("Local\\lumra lock screen shown");
/// Held for as long as the screen is there.
pub const ALIVE: PCWSTR = w!("Local\\lumra lock screen alive");
const HINT: &str = "Press any key to enter your password";

impl Me {
    /// Who is signed in.
    fn read() -> Self {
        let user = std::env::var("USERNAME").unwrap_or_default();
        Self { name: full_name(&user).filter(|n| !n.trim().is_empty()).unwrap_or(user), face: face().ok().and_then(|p| std::fs::read(p).ok()) }
    }
}

fn full_name(user: &str) -> Option<String> {
    unsafe {
        let mut p = std::ptr::null_mut();
        if NetUserGetInfo(None, PCWSTR(wide(user).as_ptr()), 10, &mut p) != 0 || p.is_null() {
            return None;
        }
        let n = (*(p as *const USER_INFO_10)).usri10_full_name.to_string().ok();
        NetApiBufferFree(Some(p.cast()));
        n
    }
}

/// The account picture, where Windows notes it for its own sign-in screen.
fn face() -> Result<PathBuf> {
    unsafe {
        let mut t = HANDLE::default();
        OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut t)?;
        let (mut b, mut n) = ([0u64; 32], 0);
        let r = GetTokenInformation(t, TokenUser, Some(b.as_mut_ptr().cast()), size_of_val(&b) as u32, &mut n);
        let _ = CloseHandle(t);
        r?;
        let mut s = PWSTR::null();
        ConvertSidToStringSidW((*(b.as_ptr() as *const TOKEN_USER)).User.Sid, &mut s)?;
        let key = format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AccountPicture\\Users\\{}", s.to_string()?);
        let _ = LocalFree(Some(HLOCAL(s.0.cast())));
        lock::read(HKEY_LOCAL_MACHINE, &key, "Image192").map(Into::into).ok_or(E_FAIL.into())
    }
}

fn view(g: &Gfx, h: HWND, me: &Me) -> Result<View> {
    let c = unsafe { GetSysColor(COLOR_DESKTOP) };
    let plain = 0xff000000 | (c & 255) << 16 | (c & 0xff00) | c >> 16 & 255;
    let wall = lock::wallpaper().and_then(|p| std::fs::read(p).ok());
    View::new(g, h, me, wall.as_deref().ok_or(plain), HINT)
}

struct Curtain {
    gfx: Gfx,
    cfg: Cfg,
    me: Me,
    view: RefCell<View>,
    drawn: RefCell<String>,
    start: Instant,
    dark: Cell<bool>, // the display is off
    over: Cell<bool>,
}

impl Curtain {
    fn refresh(&self) -> Result<()> {
        let or = |v: String, d: &str| if v.trim().is_empty() { d.to_string() } else { v };
        let date = dates::name(&unsafe { GetLocalTime() }, &or(self.cfg.s("bar.clock_date", ""), "ddd MMM d"));
        let time = sys::time(&time_format(&self.cfg.s("bar.clock_time", "h:mm tt")));
        let (bat, net) = (sys::battery(), sys::net());
        let key = format!("{date}|{time}|{bat:?}|{net:?}|{:?}", whole());
        if *self.drawn.borrow() != key {
            self.view.borrow().draw(&self.gfx, &date, &time, bat, net)?;
            *self.drawn.borrow_mut() = key;
        }
        Ok(())
    }

    /// Turns the display off after a while without a key or the mouse, as Windows' own lock screen does.
    fn rest(&self, h: HWND) {
        let limit = self.cfg.n("lock.display_off", 60.0, 0.0, 86400.0) as u32 * 1000;
        let mut i = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
        let idle = unsafe { if GetLastInputInfo(&mut i).as_bool() { GetTickCount().wrapping_sub(i.dwTime) } else { 0 } };
        let idle = idle.min(self.start.elapsed().as_millis() as u32);
        let off = limit > 0 && idle >= limit;
        if off && !self.dark.replace(off) {
            unsafe { DefWindowProcW(h, WM_SYSCOMMAND, WPARAM(SC_MONITORPOWER as usize), LPARAM(2)) };
        }
        self.dark.set(off);
    }

    fn end(&self, h: HWND, m: u32) {
        // The key or click that started the lock screen must not end it.
        // Closing a window also takes it from the front, which leads here a second time.
        if self.start.elapsed().as_millis() > 400 && !self.over.replace(true) {
            if std::env::var_os("LUMRA_CONFIG").is_some() {
                // For the tests: what ended it. Never which key, and only in a copy with its own settings folder.
                let _ = std::fs::write(cfg::dir().join("ended.txt"), if m == WM_ACTIVATE { "another window" } else if matches!(m, WM_KEYDOWN | WM_SYSKEYDOWN) { "a key" } else { "a click" });
            }
            let _ = unsafe { DestroyWindow(h) };
        }
    }
}

/// Keys for the volume and for music do not end the lock screen. A key that is still held down does not either.
fn wakes(key: u32, l: isize) -> bool {
    !(0xAD..=0xB7).contains(&key) && l & 1 << 30 == 0
}

impl Win for Curtain {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT> {
        match m {
            WM_TIMER => {
                let _ = self.refresh();
                self.rest(h);
            }
            WM_KEYDOWN | WM_SYSKEYDOWN if !wakes(w.0 as u32, l.0) => return None,
            WM_KEYDOWN | WM_SYSKEYDOWN | WM_LBUTTONDOWN | WM_RBUTTONDOWN | WM_MBUTTONDOWN => self.end(h, m),
            WM_ACTIVATE if w.0 & 0xffff == 0 => self.end(h, m), // something else came to the front
            WM_SETCURSOR => {
                let _ = unsafe { SetCursor(None) };
            }
            WM_DISPLAYCHANGE => {
                if let Ok(v) = view(&self.gfx, h, &self.me) {
                    self.view.replace(v);
                    self.drawn.borrow_mut().clear();
                    let _ = self.refresh();
                }
            }
            WM_SYSCOMMAND if matches!(w.0 as u32 & 0xfff0, SC_SCREENSAVE | SC_CLOSE) => {}
            WM_DESTROY => unsafe { PostQuitMessage(0) },
            _ => return None,
        }
        Some(LRESULT(1))
    }
}

/// lumra /s, which is how Windows starts a screen saver.
pub fn run() -> Result<()> {
    unsafe {
        CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()?;
        let _alive = CreateMutexW(None, true, ALIVE)?;
        let gfx = Gfx::new()?;
        let cfg = Cfg::parse(&cfg::text_if_there(&cfg::file()).ok().flatten().unwrap_or_else(|| cfg::DEFAULT.into()));
        gfx.use_font(&cfg.s("look.font", "Inter"));
        let me = Me::read();
        let h = create(w!("lumra lock screen"), true)?;
        let view = view(&gfx, h, &me)?.into();
        let c = Rc::new(Curtain { gfx, cfg, me, view, drawn: Default::default(), start: Instant::now(), dark: Default::default(), over: Default::default() });
        c.refresh()?;
        attach(h, c);
        let _ = ShowWindow(h, SW_SHOW);
        let _ = SetForegroundWindow(h);
        SetTimer(Some(h), 1, 1000, None);
        if let Ok(e) = OpenEventW(EVENT_MODIFY_STATE, false, SHOWN) {
            let _ = SetEvent(e);
        }
        let mut msg = MSG::default();
        while GetMessageW(&mut msg, None, 0, 0).as_bool() {
            DispatchMessageW(&msg);
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_new_real_key_ends_it() {
        assert!(wakes(0x20, 0) && wakes(0x41, 1));
        assert!(!wakes(0x41, 1 << 30)); // still held down from the shortcut
        assert!(!wakes(0xAF, 0) && !wakes(0xB3, 0)); // louder, play
    }

}
