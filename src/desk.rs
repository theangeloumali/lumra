use crate::{
    app::app,
    deeds::{self, Done, Plan, What},
    files, full,
    hook::{AGAIN, Hook},
    menu::{At, Item},
    settings, switcher,
    win::*,
};
use std::{
    cell::{Cell, RefCell},
    sync::{
        Mutex,
        atomic::{AtomicU8, AtomicU32, Ordering::SeqCst},
        mpsc::{Receiver, Sender, channel},
    },
};
use windows::{
    Win32::{
        Foundation::*,
        Storage::EnhancedStorage::*,
        System::{Com::*, LibraryLoader::GetModuleHandleW, SystemInformation::GetTickCount, Variant::VARIANT},
        UI::{Accessibility::*, Input::KeyboardAndMouse::*, Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

pub const CLICKED: u32 = WM_APP + 18;
pub const MADE: u32 = WM_APP + 19;
const MINE: usize = 0x004C_554D;

const IDLE: u8 = 0;
const HELD: u8 = 1;
const RELEASED: u8 = 2;
const TAKEN: u8 = 3;

static STATE: AtomicU8 = AtomicU8::new(IDLE);
static HEARD: AtomicU32 = AtomicU32::new(0);
static ASK: Mutex<Option<Sender<POINT>>> = Mutex::new(None);

#[derive(Debug, PartialEq)]
enum Answer {
    Pass,
    Swallow,
    Ask,
}

fn button(state: &AtomicU8, press: bool, empty_or_icon: bool) -> Answer {
    let now = state.load(SeqCst);
    match (press, now) {
        (true, HELD | RELEASED) => Answer::Swallow,
        (true, _) if empty_or_icon => {
            state.store(HELD, SeqCst);
            Answer::Ask
        }
        (true, _) => {
            state.store(IDLE, SeqCst);
            Answer::Pass
        }
        (false, IDLE) => Answer::Pass,
        (false, TAKEN) => {
            state.store(IDLE, SeqCst);
            Answer::Swallow
        }
        (false, _) => {
            state.store(RELEASED, SeqCst);
            Answer::Swallow
        }
    }
}

fn settle(state: &AtomicU8, empty: bool, mut replay: impl FnMut(bool)) {
    if empty {
        if state.compare_exchange(HELD, TAKEN, SeqCst, SeqCst).is_err() {
            state.store(IDLE, SeqCst);
        }
        return;
    }
    replay(true);
    if state.swap(IDLE, SeqCst) == RELEASED {
        replay(false);
    }
}

fn class(h: HWND) -> String {
    let mut b = [0u16; 32];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    String::from_utf16_lossy(&b[..n])
}

fn on_the_desktop(h: HWND) -> bool {
    matches!(class(h).as_str(), "SysListView32" | "SHELLDLL_DefView") && full::desktop(unsafe { GetAncestor(h, GA_ROOT) })
}

fn is_empty_at(p: POINT) -> bool {
    unsafe {
        let h = WindowFromPoint(p);
        if class(h) == "SHELLDLL_DefView" {
            return true;
        }
        if SendMessageTimeoutW(h, WM_NULL, WPARAM(0), LPARAM(0), SMTO_ABORTIFHUNG, 200, None).0 == 0 {
            return false;
        }
        let mut list: Option<IAccessible> = None;
        if AccessibleObjectFromWindow(h, OBJID_CLIENT.0 as u32, &IAccessible::IID, &mut list as *mut _ as *mut _).is_err() {
            return false;
        }
        list.and_then(|l| l.accHitTest(p.x, p.y).ok()).is_some_and(|v: VARIANT| i32::try_from(&v) == Ok(0))
    }
}

fn judge(points: Receiver<POINT>) {
    unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        for p in points {
            let empty = is_empty_at(p);
            settle(&STATE, empty, replay);
            if empty {
                let _ = PostMessageW(Some(app().main), CLICKED, WPARAM(0), LPARAM(((p.y << 16) | (p.x & 0xffff)) as isize));
            }
        }
        CoUninitialize();
    }
}

fn replay(press: bool) {
    let swapped = unsafe { GetSystemMetrics(SM_SWAPBUTTON) } != 0;
    let flags = match (press, swapped) {
        (true, false) => MOUSEEVENTF_RIGHTDOWN,
        (false, false) => MOUSEEVENTF_RIGHTUP,
        (true, true) => MOUSEEVENTF_LEFTDOWN,
        (false, true) => MOUSEEVENTF_LEFTUP,
    };
    let i = INPUT { r#type: INPUT_MOUSE, Anonymous: INPUT_0 { mi: MOUSEINPUT { dwFlags: flags, dwExtraInfo: MINE, ..Default::default() } } };
    unsafe { SendInput(&[i], size_of::<INPUT>() as i32) };
}

unsafe extern "system" fn hook(code: i32, w: WPARAM, l: LPARAM) -> LRESULT {
    unsafe {
        if code == HC_ACTION as i32 {
            HEARD.store(GetTickCount(), SeqCst);
            let press = w.0 as u32 == WM_RBUTTONDOWN;
            let e = &*(l.0 as *const MSLLHOOKSTRUCT);
            if (press || w.0 as u32 == WM_RBUTTONUP) && e.dwExtraInfo != MINE {
                let shift = GetAsyncKeyState(VK_SHIFT.0 as i32) < 0;
                match button(&STATE, press, press && !shift && on_the_desktop(WindowFromPoint(e.pt))) {
                    Answer::Pass => {}
                    Answer::Swallow => return LRESULT(1),
                    Answer::Ask => {
                        if ASK.lock().is_ok_and(|a| a.as_ref().is_some_and(|a| a.send(e.pt).is_ok())) {
                            return LRESULT(1);
                        }
                        STATE.store(IDLE, SeqCst);
                    }
                }
            }
        }
        CallNextHookEx(None, code, w, l)
    }
}

fn set() -> Result<HHOOK> {
    unsafe { SetWindowsHookExW(WH_MOUSE_LL, Some(hook), Some(GetModuleHandleW(None)?.into()), 0) }
}

#[derive(Default)]
struct Desk {
    hook: RefCell<Option<Hook>>,
    covered: Cell<bool>,
    seen: Cell<(u32, POINT)>,
}

thread_local!(static DESK: Desk = Desk::default());

pub fn apply() {
    DESK.with(|d| {
        let want = app().cfg().b("desktop.menu", true) && !d.covered.get();
        if want == d.hook.borrow().is_some() {
            return;
        }
        if !want {
            return stop();
        }
        let (tx, rx) = channel();
        if std::thread::Builder::new().spawn(move || judge(rx)).is_err() {
            return;
        }
        if let Ok(mut a) = ASK.lock() {
            *a = Some(tx);
        }
        STATE.store(IDLE, SeqCst);
        d.hook.replace(Hook::start(set));
    })
}

pub fn covered(on: bool) {
    DESK.with(|d| d.covered.set(on));
    apply();
}

pub fn stop() {
    DESK.with(|d| drop(d.hook.take()));
    if let Ok(mut a) = ASK.lock() {
        *a = None;
    }
}

fn is_deaf(before: (u32, POINT), now: (u32, POINT)) -> bool {
    before.0 == now.0 && before.1 != now.1
}

pub fn check() {
    DESK.with(|d| {
        if let Some(h) = d.hook.borrow().as_ref() {
            let mut p = POINT::default();
            let _ = unsafe { GetCursorPos(&mut p) };
            let now = (HEARD.load(SeqCst), p);
            if is_deaf(d.seen.replace(now), now) {
                h.tell(AGAIN);
            }
        }
    })
}

pub fn clicked(l: LPARAM) {
    let (x, y) = (lo(l), hi(l));
    switcher::nudge();
    let _ = app().menu().show(At::Below(x, y), items(x, y));
}

pub fn made(l: LPARAM) {
    drop(unsafe { Box::from_raw(l.0 as *mut Done) });
}

fn items(x: i32, y: i32) -> Vec<Item> {
    vec![
        Item::new("New Folder", new_folder),
        Item::new("Get Info", || {
            if let Some(p) = files::known(&FOLDERID_Desktop) {
                deeds::properties(app().main, &p);
            }
        }),
        Item::line(),
        Item::new("Sort By...", move || {
            let _ = app().menu().show(At::Below(x, y), orders());
        }),
        Item::new("Change Wallpaper...", || settings::open(settings::WALLPAPER)),
        Item::new("Edit Widgets...", crate::widgets::edit),
        Item::line(),
        Item::new("Desktop Settings...", || settings::open(0)),
        Item::new("Show More Options", move || {
            let _ = unsafe { SetCursorPos(x, y) };
            replay(true);
            replay(false);
        }),
    ]
}

fn new_folder() {
    if let Some(d) = files::known(&FOLDERID_Desktop) {
        deeds::start(app().main, MADE, move || Plan { what: What::Folder(d), things: vec![] }, false);
    }
}

fn orders() -> Vec<Item> {
    let one = |(name, key, up): (&str, PROPERTYKEY, bool)| Item::new(name, move || sort_by(key, up));
    [("Name", PKEY_ItemNameDisplay, true), ("Kind", PKEY_ItemTypeText, true), ("Date Modified", PKEY_DateModified, false), ("Size", PKEY_Size, false)].map(one).into()
}

fn sort_by(key: PROPERTYKEY, up: bool) {
    if deeds::only_told("Sort the desktop") {
        return;
    }
    std::thread::spawn(move || unsafe {
        let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
        let direction = if up { SORT_ASCENDING } else { SORT_DESCENDING };
        let _ = desktop_view().and_then(|v| v.SetSortColumns(&[SORTCOLUMN { propkey: key, direction }]));
        CoUninitialize();
    });
}

fn desktop_view() -> Result<IFolderView2> {
    unsafe {
        let all: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let (place, none, mut h) = (VARIANT::from(CSIDL_DESKTOP as i32), VARIANT::default(), 0);
        let found = all.FindWindowSW(&place, &none, SWC_DESKTOP, &mut h, SWFO_NEEDDISPATCH)?;
        let browser: IShellBrowser = found.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
        browser.QueryActiveShellView()?.cast()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn played(empty: bool, events: &str) -> (Vec<Answer>, Vec<bool>, u8) {
        let (state, mut answers, mut replayed) = (AtomicU8::new(IDLE), vec![], vec![]);
        for e in events.chars() {
            match e {
                'd' => answers.push(button(&state, true, true)),
                'o' => answers.push(button(&state, true, false)),
                'u' => answers.push(button(&state, false, false)),
                _ => settle(&state, empty, |press| replayed.push(press)),
            }
        }
        (answers, replayed, state.load(SeqCst))
    }

    #[test]
    fn a_click_on_the_empty_desktop_never_reaches_windows() {
        use Answer::*;
        assert_eq!(played(true, "dju"), (vec![Ask, Swallow], vec![], IDLE), "answered while the button was down");
        assert_eq!(played(true, "duj"), (vec![Ask, Swallow], vec![], IDLE), "answered after it came up");
    }

    #[test]
    fn a_click_on_an_icon_reaches_windows_whole() {
        use Answer::*;
        assert_eq!(played(false, "duj"), (vec![Ask, Swallow], vec![true, false], IDLE));
        assert_eq!(played(false, "dju"), (vec![Ask, Pass], vec![true], IDLE), "the button comes up by itself, so icons can be dragged");
    }

    #[test]
    fn clicks_elsewhere_pass_untouched() {
        use Answer::*;
        assert_eq!(played(true, "ouou"), (vec![Pass, Pass, Pass, Pass], vec![], IDLE));
        assert_eq!(played(true, "djou"), (vec![Ask, Pass, Pass], vec![], IDLE), "also when Windows never said that the button came up");
    }

    #[test]
    fn a_second_click_waits_for_the_answer_to_the_first() {
        use Answer::*;
        assert_eq!(played(false, "duduj"), (vec![Ask, Swallow, Swallow, Swallow], vec![true, false], IDLE));
    }

    #[test]
    #[ignore = "asks the desktop of this PC for its order, and changes nothing"]
    fn the_desktop_can_be_sorted() {
        unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            let mut now = [SORTCOLUMN::default()];
            desktop_view().unwrap().GetSortColumns(&mut now).unwrap();
            assert_ne!(now[0].direction, SORTDIRECTION(0));
        }
    }

    #[test]
    fn a_hook_that_windows_took_away_is_noticed() {
        let at = |x| POINT { x, y: 5 };
        assert!(is_deaf((100, at(1)), (100, at(2))));
        assert!(!is_deaf((100, at(1)), (100, at(1))), "the mouse rests");
        assert!(!is_deaf((100, at(1)), (180, at(2))));
    }
}
