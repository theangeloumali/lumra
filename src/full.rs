//! Is a full-screen app in front? Windows tells the menu bar, but it also counts a frame that covers the screen and lets
//! the mouse through, like the one Snipping Tool lays over everything while it records. Such a frame hides nothing.
use crate::screens;
use std::cell::Cell;
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Dwm::*,
        System::Threading::GetCurrentProcessId,
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

thread_local! {
    static SAID: Cell<bool> = const { Cell::new(false) }; // what Windows last told us
    static ASKED: Cell<bool> = const { Cell::new(false) }; // that was our own question at the start
    static IS: Cell<bool> = const { Cell::new(false) };   // what the bar and the dock were told
}

/// One visible window, seen from the front.
#[derive(Clone, Copy, Default)]
struct Seen {
    fills: bool,   // covers the whole screen
    through: bool, // the mouse goes through it
    above: bool,   // always on top, like a small toolbar
    ours: bool,    // Overview
}

/// Windows says there is a full-screen app. False when that is only a frame with ordinary windows behind it.
fn real(front_to_back: &[Seen], only_screen: bool) -> bool {
    let mut frame = false;
    for w in front_to_back {
        match w {
            Seen { through, ours, fills, .. } if *through || *ours => frame |= fills,
            Seen { fills: true, .. } => return true,
            Seen { above: true, .. } => {}
            _ => break, // an ordinary window or the desktop
        }
    }
    only_screen && !frame
}

fn look(h: HWND) -> Option<Seen> {
    unsafe {
        let (mut hidden, mut r) = (0u32, RECT::default());
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut hidden as *mut _ as *mut _, 4);
        if !IsWindowVisible(h).as_bool() || IsIconic(h).as_bool() || hidden != 0 || GetWindowRect(h, &mut r).is_err() || r.right <= r.left || r.bottom <= r.top {
            return None;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        let s = screens::here();
        if r.right <= s.left || r.left >= s.right || r.bottom <= s.top || r.top >= s.bottom {
            return None;
        }
        let fills = r.left <= s.left && r.top <= s.top && r.right >= s.right && r.bottom >= s.bottom && !desktop(h);
        if !fills && GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return None; // a dialog or tooltip says nothing about the window it belongs to
        }
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        Some(Seen { fills, through: ex.contains(WS_EX_TRANSPARENT | WS_EX_LAYERED), above: ex.contains(WS_EX_TOPMOST), ours: pid == GetCurrentProcessId() })
    }
}

pub fn desktop(h: HWND) -> bool {
    let mut b = [0u16; 16];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    matches!(String::from_utf16_lossy(&b[..n]).as_str(), "Progman" | "WorkerW")
}

fn windows() -> Vec<Seen> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        if let Some(s) = look(h) {
            unsafe { (*(l.0 as *mut Vec<Seen>)).push(s) };
        }
        true.into()
    }
    let mut v: Vec<Seen> = vec![];
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize)) };
    v
}

/// True while a game has the display for itself ("exclusive" full screen), so that no other window can be seen.
pub fn owned() -> bool {
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| s == QUNS_RUNNING_D3D_FULL_SCREEN)
}

/// A full-screen app is in front.
pub fn on() -> bool {
    IS.get() || owned()
}

/// Nothing should pop up now: something has the whole screen, a recording runs, somebody presents, or nobody is here.
pub fn busy() -> bool {
    let said = |s| matches!(s, QUNS_NOT_PRESENT | QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN | QUNS_PRESENTATION_MODE);
    SAID.get() || unsafe { SHQueryUserNotificationState() }.is_ok_and(said)
}

/// Windows only tells when something changes. A desktop that starts while a full-screen app is there has to ask.
pub fn start() {
    let on = ask();
    said(on);
    ASKED.set(on);
}

fn ask() -> bool {
    unsafe { SHQueryUserNotificationState() }.is_ok_and(|s| matches!(s, QUNS_BUSY | QUNS_RUNNING_D3D_FULL_SCREEN))
}

/// Is that full-screen app still there? Windows does not tell when one goes that was there before us, so ask again.
fn still(said: bool, asked: bool, ask: impl FnOnce() -> bool) -> bool {
    said && (!asked || ask())
}

/// Windows says that a full-screen app came or went.
pub fn said(on: bool) {
    ASKED.set(false);
    SAID.set(on);
    check();
}

/// Looks again, because Windows stays silent when a video goes full screen while the frame is there.
pub fn check() {
    SAID.set(still(SAID.get(), ASKED.get(), ask));
    let on = SAID.get() && real(&windows(), screens::list().len() < 2);
    if IS.replace(on) != on {
        crate::fullscreen(on);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const APP: Seen = Seen { fills: false, through: false, above: false, ours: false };
    const GAME: Seen = Seen { fills: true, ..APP };
    const FRAME: Seen = Seen { fills: true, through: true, above: true, ours: false };
    const TOOLBAR: Seen = Seen { above: true, ..APP };

    #[test]
    fn a_recording_frame_is_not_a_full_screen_app() {
        assert!(!real(&[TOOLBAR, FRAME, APP], true), "recording the desktop");
        assert!(!real(&[TOOLBAR, FRAME, APP, GAME], true), "the full-screen app is behind another window");
        assert!(!real(&[TOOLBAR, FRAME], true), "nothing open at all");
        assert!(real(&[TOOLBAR, FRAME, GAME, APP], true), "recording a game");
        assert!(real(&[FRAME, TOOLBAR, Seen { above: true, ..GAME }], true), "recording a game that is always on top");
    }

    #[test]
    fn mission_control_is_not_a_full_screen_app() {
        let ours = Seen { ours: true, ..GAME };
        assert!(!real(&[Seen { ours: true, ..TOOLBAR }, ours, ours, APP], true));
        assert!(real(&[ours, ours, GAME], true), "over a game");
    }

    #[test]
    fn a_full_screen_app_from_before_the_start_can_go() {
        assert!(!still(true, true, || false), "it went, and Windows said nothing");
        assert!(still(true, true, || true), "it is still there");
        assert!(still(true, false, || panic!("asked")), "Windows told us about this one and will tell when it goes");
        assert!(!still(false, false, || panic!("asked")), "nothing there");
    }

    #[test]
    fn a_full_screen_app_only_counts_on_its_own_screen() {
        assert!(!real(&[APP, APP], false), "it is on the other screen");
        assert!(!real(&[], false), "nothing is on this one");
        assert!(real(&[TOOLBAR, GAME, APP], false), "it is on this one");
        assert!(!real(&[APP, GAME], false), "something lies over it here");
    }

    #[test]
    fn without_a_frame_windows_is_right() {
        assert!(real(&[GAME, APP], true));
        assert!(real(&[APP, APP], true), "a game that Windows knows and we do not");
        assert!(real(&[Seen { through: true, ..TOOLBAR }, APP], true), "a small overlay is no frame");
    }
}
