//! One window procedure for every window; each window is an object that handles its own messages.
use crate::gfx::register;
use std::rc::Rc;
use windows::{
    Win32::{Foundation::*, System::DataExchange::COPYDATASTRUCT, UI::WindowsAndMessaging::*},
    core::*,
};

pub trait Win {
    fn msg(&self, h: HWND, m: u32, w: WPARAM, l: LPARAM) -> Option<LRESULT>;
}

unsafe extern "system" fn proc(h: HWND, m: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        let p = GetWindowLongPtrW(h, GWLP_USERDATA) as *const Rc<dyn Win>;
        if !p.is_null() {
            // Keep the object alive while it handles the message.
            let o = (*p).clone();
            if let Some(r) = o.msg(h, m, w, l) {
                return r;
            }
        }
        if m == WM_CLOSE {
            return LRESULT(0); // no window of ours goes away by itself, it would leave the program behind without it
        }
        DefWindowProcW(h, m, w, l)
    }
}

pub fn create(title: PCWSTR, activate: bool) -> Result<HWND> {
    create_on(title, activate, None)
}

/// The same for a window that lies on another one of ours. Windows keeps it in front of its owner, also when that one is
/// clicked and comes to the front.
pub fn create_on(title: PCWSTR, activate: bool, owner: Option<HWND>) -> Result<HWND> {
    unsafe {
        let class = w!("LumraWindow");
        let hi = register(class, Some(proc))?;
        let mut ex = WS_EX_LAYERED | WS_EX_TOPMOST | WS_EX_TOOLWINDOW;
        if !activate {
            ex |= WS_EX_NOACTIVATE;
        }
        CreateWindowExW(ex, class, title, WS_POPUP, 0, 0, 0, 0, owner, None, Some(hi), None)
    }
}

/// A window like any other app's: Alt+Tab and the dock show it, and it can lie behind others. `owner` stays right below it.
pub fn create_app(title: PCWSTR, owner: HWND, x: i32, y: i32) -> Result<HWND> {
    unsafe {
        let class = w!("LumraWindow");
        let hi = register(class, Some(proc))?;
        CreateWindowExW(WS_EX_LAYERED | WS_EX_APPWINDOW, class, title, WS_POPUP | WS_SYSMENU | WS_MINIMIZEBOX, x, y, 0, 0, Some(owner), None, Some(hi), None)
    }
}

/// A window without a picture of its own, for things that Windows draws in it. The mouse goes through it.
pub fn create_bare(title: PCWSTR) -> Result<HWND> {
    unsafe {
        let class = w!("LumraWindow");
        let hi = register(class, Some(proc))?;
        let ex = WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE;
        let h = CreateWindowExW(ex, class, title, WS_POPUP, 0, 0, 0, 0, None, None, Some(hi), None)?;
        SetLayeredWindowAttributes(h, COLORREF(0), 255, LWA_ALPHA)?;
        Ok(h)
    }
}

/// A window that is never shown, of a class that other programs look for.
pub fn create_hidden(class: PCWSTR, inside: Option<HWND>, w: i32, h: i32) -> Result<HWND> {
    unsafe {
        let hi = register(class, Some(proc))?;
        let (ex, style) = if inside.is_some() { (WINDOW_EX_STYLE(0), WS_CHILD) } else { (WS_EX_TOPMOST | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE, WS_POPUP) };
        CreateWindowExW(ex, class, None, style, 0, 0, w, h, inside, None, Some(hi), None)
    }
}

/// Brings these windows to the front, the first one on top. The others go in right below it, never above it for a moment:
/// Windows can keep what it blurred then, so the glass would show a blurred copy of the text or icons that belong on it.
pub fn stack(all: &[HWND]) {
    stack_at(HWND_TOPMOST, all)
}

/// The same, but right below another window.
pub fn stack_at(at: HWND, all: &[HWND]) {
    let Some((top, rest)) = all.split_first() else { return };
    let put = |h: HWND, after: HWND| unsafe {
        let _ = SetWindowPos(h, Some(after), 0, 0, 0, 0, SWP_NOMOVE | SWP_NOSIZE | SWP_NOACTIVATE);
    };
    put(*top, at);
    for h in rest.iter().rev() {
        put(*h, *top);
    }
}

pub fn attach(h: HWND, o: Rc<dyn Win>) {
    unsafe {
        SetWindowLongPtrW(h, GWLP_USERDATA, Box::into_raw(Box::new(o)) as isize);
    }
}

/// Removes a window made with `create`, and lets go of its object.
pub fn destroy(h: HWND) {
    unsafe {
        let p = SetWindowLongPtrW(h, GWLP_USERDATA, 0) as *mut Rc<dyn Win>;
        let _ = DestroyWindow(h);
        if !p.is_null() {
            drop(Box::from_raw(p));
        }
    }
}

pub fn wide(s: &str) -> Vec<u16> {
    s.encode_utf16().chain(Some(0)).collect()
}

pub fn send_text(to: HWND, text: &str) {
    let d = COPYDATASTRUCT { dwData: 0, cbData: text.len() as u32, lpData: text.as_ptr() as *mut _ };
    let _ = unsafe { SendMessageTimeoutW(to, WM_COPYDATA, WPARAM(0), LPARAM(&d as *const _ as isize), SMTO_ABORTIFHUNG, 300, None) };
}

pub unsafe fn sent_text(l: LPARAM) -> String {
    let d = unsafe { &*(l.0 as *const COPYDATASTRUCT) };
    if d.cbData == 0 || d.lpData.is_null() {
        return String::new();
    }
    String::from_utf8_lossy(unsafe { std::slice::from_raw_parts(d.lpData as *const u8, d.cbData as usize) }).into()
}

pub fn lo(l: LPARAM) -> i32 {
    (l.0 & 0xffff) as i16 as i32
}
pub fn hi(l: LPARAM) -> i32 {
    ((l.0 >> 16) & 0xffff) as i16 as i32
}
