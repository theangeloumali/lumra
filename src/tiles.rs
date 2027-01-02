use crate::{app::app, apps, cfg::Cfg, full, genie, own};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::Gdi::{GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromWindow},
        System::Threading::GetCurrentProcessId,
        UI::{
            Accessibility::{HWINEVENTHOOK, SetWinEventHook},
            WindowsAndMessaging::*,
        },
    },
};

pub const LOOK: usize = 5;
pub const ARRANGED: u32 = WM_APP + 30;
pub const FIRST: i32 = 8;
const USUAL_KEYS: &str = "ctrl+win+alt";
const USUAL_GAP: f32 = 8.0;
const ARROWS: [(&str, Way); 4] = [("left", Way::Left), ("right", Way::Right), ("up", Way::Up), ("down", Way::Down)];
const OTHERS: [(&str, &str); 3] = [("tiles.centre", "ctrl+win+alt+c"), ("tiles.fill", "ctrl+win+alt+enter"), ("tiles.back", "ctrl+win+alt+backspace")];
const NEAR: i32 = 2;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Way {
    Left,
    Right,
    Up,
    Down,
}

#[derive(Clone, Copy, PartialEq, Debug)]
enum Span {
    First,
    All,
    Last,
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Place {
    across: Span,
    down: Span,
}

const WHOLE: Place = Place { across: Span::All, down: Span::All };

impl Place {
    fn toward(self, way: Way) -> Self {
        let side = if matches!(way, Way::Left | Way::Up) { Span::First } else { Span::Last };
        match way {
            Way::Left | Way::Right if self.across == side => Self { down: Span::All, ..self },
            Way::Left | Way::Right => Self { across: side, ..self },
            _ if self.down == side => Self { across: Span::All, ..self },
            _ => Self { down: side, ..self },
        }
    }

    fn on(self, room: &RECT, gap: i32) -> RECT {
        let span = |from: i32, to: i32, s: Span| {
            let middle = (from + to).div_euclid(2);
            match s {
                Span::All => (from + gap, to - gap),
                Span::First => (from + gap, middle - gap / 2),
                Span::Last => (middle + gap - gap / 2, to - gap),
            }
        };
        let (left, right) = span(room.left, room.right, self.across);
        let (top, bottom) = span(room.top, room.bottom, self.down);
        RECT { left, top, right, bottom }
    }
}

fn size(r: &RECT) -> (i32, i32) {
    (r.right - r.left, r.bottom - r.top)
}

fn in_the_middle(of: &RECT, (w, h): (i32, i32)) -> RECT {
    let (w, h) = (w.min(of.right - of.left), h.min(of.bottom - of.top));
    let (left, top) = ((of.left + of.right - w) / 2, (of.top + of.bottom - h) / 2);
    RECT { left, top, right: left + w, bottom: top + h }
}

fn kept_inside(r: &RECT, room: &RECT) -> RECT {
    let (w, h) = size(r);
    let (left, top) = (r.left.min(room.right - w).max(room.left), r.top.min(room.bottom - h).max(room.top));
    RECT { left, top, right: left + w, bottom: top + h }
}

fn with_gaps(r: &RECT, room: &RECT, gap: i32) -> Option<RECT> {
    let at = [(r.left, room.left), (r.top, room.top), (r.right, room.right), (r.bottom, room.bottom)].map(|(a, b)| (a - b).abs() <= NEAR);
    if gap == 0 || !at.contains(&true) {
        return None;
    }
    let by = |edge: bool| if edge { gap } else { gap / 2 };
    Some(RECT { left: r.left + by(at[0]), top: r.top + by(at[1]), right: r.right - by(at[2]), bottom: r.bottom - by(at[3]) })
}

fn taken_out(before: (i32, i32), now: &RECT, mouse: i32) -> RECT {
    let share = (mouse - now.left) as f32 / (now.right - now.left).max(1) as f32;
    let left = mouse - (share.clamp(0.0, 1.0) * before.0 as f32) as i32;
    RECT { left, top: now.top, right: left + before.0, bottom: now.top + before.1 }
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct Kept {
    place: Option<Place>,
    now: RECT,
    before: RECT,
    zoomed: bool,
}

thread_local! {
    static KEPT: RefCell<HashMap<isize, Kept>> = RefCell::default();
    static MOVED: Cell<HWND> = Cell::default();
}

fn kept(h: HWND) -> Option<Kept> {
    KEPT.with_borrow(|k| k.get(&(h.0 as isize)).copied())
}

fn forget(h: HWND) -> Option<Kept> {
    KEPT.with_borrow_mut(|k| k.remove(&(h.0 as isize)))
}

fn remember(h: HWND, k: Kept) {
    KEPT.with_borrow_mut(|all| {
        all.retain(|h, _| unsafe { IsWindow(Some(HWND(*h as *mut _))) }.as_bool());
        all.insert(h.0 as isize, k);
    })
}

fn gap() -> i32 {
    let a = app();
    (a.cfg().n("tiles.gap", USUAL_GAP, 0.0, 40.0) * a.scale).round() as i32
}

fn room(h: HWND) -> RECT {
    let mut m = MONITORINFO { cbSize: size_of::<MONITORINFO>() as u32, ..Default::default() };
    let _ = unsafe { GetMonitorInfoW(MonitorFromWindow(h, MONITOR_DEFAULTTONEAREST), &mut m) };
    m.rcWork
}

fn outline(h: HWND) -> RECT {
    let mut r = RECT::default();
    let _ = unsafe { GetWindowRect(h, &mut r) };
    r
}

fn stretches(h: HWND) -> bool {
    unsafe {
        if GetWindowLongW(h, GWL_STYLE) as u32 & WS_THICKFRAME.0 != 0 {
            return true;
        }
        let mut limits = MINMAXINFO::default();
        own::of(h).is_some() && {
            SendMessageTimeoutW(h, WM_GETMINMAXINFO, WPARAM(0), LPARAM(&mut limits as *mut _ as isize), SMTO_ABORTIFHUNG, 200, None);
            limits.ptMinTrackSize.x > 0
        }
    }
}

fn move_to(h: HWND, r: &RECT) -> bool {
    let (w, t) = size(r);
    unsafe { SetWindowPos(h, None, r.left, r.top, w, t, SWP_NOZORDER | SWP_NOACTIVATE | SWP_NOOWNERZORDER) }.is_ok()
}

fn put(h: HWND, want: &RECT) -> Option<RECT> {
    let (seen, whole) = (genie::frame(h)?, outline(h));
    let edges = (whole.left - seen.left, whole.top - seen.top, whole.right - seen.right, whole.bottom - seen.bottom);
    let around = |r: &RECT| RECT { left: r.left + edges.0, top: r.top + edges.1, right: r.right + edges.2, bottom: r.bottom + edges.3 };
    if !move_to(h, &around(want)) {
        return None;
    }
    let got = genie::frame(h)?;
    let inside = kept_inside(&got, &room(h));
    if size(&got) == size(want) || inside == got {
        return Some(got);
    }
    move_to(h, &around(&inside));
    genie::frame(h)
}

fn front() -> Option<HWND> {
    let h = unsafe { GetForegroundWindow() };
    let ours = unsafe {
        let mut p = 0;
        GetWindowThreadProcessId(h, Some(&mut p));
        p == GetCurrentProcessId()
    };
    (!h.is_invalid() && !ours && !full::on() && apps::is_app_window(h) && !unsafe { IsHungAppWindow(h) }.as_bool()).then_some(h)
}

enum To {
    Side(Way),
    Middle,
    Fill,
}

fn tile(h: HWND, to: To) -> Option<()> {
    let old = kept(h);
    let here = genie::frame(h);
    let same = old.filter(|k| here == Some(k.now));
    let zoomed = unsafe { IsZoomed(h) }.as_bool();
    if zoomed || here.is_none() {
        let _ = unsafe { ShowWindow(h, SW_RESTORE) };
    }
    let (before, was_zoomed) = same.map_or_else(|| (outline(h), zoomed), |k| (k.before, k.zoomed));
    let (room, gap) = (room(h), gap());
    let place = match to {
        To::Side(way) => Some(same.and_then(|k| k.place).unwrap_or(WHOLE).toward(way)),
        To::Fill => Some(WHOLE),
        To::Middle => None,
    };
    let slot = place.unwrap_or(WHOLE).on(&room, gap);
    let want = if place.is_some() && stretches(h) { slot } else { in_the_middle(&slot, size(&genie::frame(h)?)) };
    let now = put(h, &want)?;
    remember(h, Kept { place, now, before, zoomed: was_zoomed });
    Some(())
}

fn back(h: HWND) {
    let Some(k) = forget(h) else { return };
    move_to(h, &k.before);
    if k.zoomed {
        let _ = unsafe { ShowWindow(h, SW_MAXIMIZE) };
    }
}

pub fn shortcuts(c: &Cfg) -> Vec<(i32, String)> {
    let mods = c.s("tiles.keys", USUAL_KEYS);
    let arrows = ARROWS.iter().map(|(key, _)| if mods.trim().is_empty() { String::new() } else { format!("{mods}+{key}") });
    (FIRST..).zip(arrows.chain(OTHERS.iter().map(|(key, normal)| c.s(key, normal)))).collect()
}

pub fn pressed(n: i32) {
    let Some(h) = front() else { return };
    let n = (n - FIRST) as usize;
    let to = match (ARROWS.get(n), n.checked_sub(ARROWS.len())) {
        (Some((_, way)), _) => To::Side(*way),
        (_, Some(0)) => To::Middle,
        (_, Some(1)) => To::Fill,
        _ => return back(h),
    };
    tile(h, to);
}

pub fn start() {
    unsafe extern "system" fn ended(_: HWINEVENTHOOK, _: u32, h: HWND, _: i32, _: i32, _: u32, _: u32) {
        MOVED.set(h);
        later();
    }
    unsafe { SetWinEventHook(EVENT_SYSTEM_MOVESIZEEND, EVENT_SYSTEM_MOVESIZEEND, None, Some(ended), 0, 0, WINEVENT_OUTOFCONTEXT | WINEVENT_SKIPOWNPROCESS) };
}

pub fn later() {
    unsafe { SetTimer(Some(app().main), LOOK, 150, None) };
}

pub fn look() {
    let _ = unsafe { KillTimer(Some(app().main), LOOK) };
    let moved = MOVED.replace(HWND::default());
    let Some(h) = front() else { return };
    if unsafe { IsWindowArranged(h) }.as_bool() {
        let Some(r) = genie::frame(h).and_then(|r| with_gaps(&r, &room(h), gap())) else { return };
        forget(h);
        put(h, &r);
        return;
    }
    let Some(k) = (h == moved).then(|| forget(h)).flatten() else { return };
    let Some(now) = genie::frame(h).filter(|r| size(r) == size(&k.now) && *r != k.now && !unsafe { IsZoomed(h) }.as_bool()) else { return };
    let mut mouse = POINT::default();
    let _ = unsafe { GetCursorPos(&mut mouse) };
    move_to(h, &taken_out(size(&k.before), &now, mouse.x));
}

pub fn describe() -> String {
    let tiled = KEPT.with_borrow(|k| k.iter().map(|(h, k)| format!("window {h} {:?} zoomed={}\n", k.place, k.zoomed)).collect::<String>());
    format!("gap={}\n{}{tiled}", gap(), crate::corners::describe())
}

#[cfg(test)]
mod tests {
    use super::*;

    const ROOM: RECT = RECT { left: 0, top: 48, right: 3840, bottom: 2040 };

    fn corners(r: &RECT) -> (i32, i32, i32, i32) {
        (r.left, r.top, r.right, r.bottom)
    }

    fn after(keys: &[Way]) -> Place {
        keys.iter().fold(WHOLE, |p, way| p.toward(*way))
    }

    #[test]
    fn arrows_give_halves_and_then_quarters() {
        use {Span::*, Way::*};
        let is = |keys: &[Way], across, down| assert_eq!(after(keys), Place { across, down }, "{keys:?}");
        is(&[Left], First, All);
        is(&[Up], All, First);
        is(&[Left, Up], First, First);
        is(&[Up, Left], First, First);
        is(&[Left, Up, Right], Last, First);
        is(&[Left, Up, Down], First, Last);
        is(&[Left, Up, Left], First, All);
        is(&[Left, Up, Up], All, First);
        is(&[Left, Left], First, All);
        is(&[Left, Right], Last, All);
    }

    #[test]
    fn places_share_the_room_with_one_gap_between_them() {
        use Way::*;
        for room in [ROOM, RECT { left: 130, top: 48, right: 3840, bottom: 2160 }, RECT { left: -1920, top: 31, right: -101, bottom: 1047 }] {
            for gap in [0, 1, 8, 13] {
                let [l, r, t, b, lt, rb] = [&[Left][..], &[Right], &[Up], &[Down], &[Left, Up], &[Right, Down]].map(|k| after(k).on(&room, gap));
                assert_eq!((r.left - l.right, b.top - t.bottom), (gap, gap), "{room:?} {gap}");
                assert_eq!((rb.left - lt.right, rb.top - lt.bottom), (gap, gap));
                assert_eq!(corners(&WHOLE.on(&room, gap)), (room.left + gap, room.top + gap, room.right - gap, room.bottom - gap));
                assert_eq!((l.left, l.top, r.right, b.bottom), (room.left + gap, room.top + gap, room.right - gap, room.bottom - gap));
                assert!((size(&l).0 - size(&r).0).abs() <= 1 && (size(&t).1 - size(&b).1).abs() <= 1);
            }
        }
    }

    #[test]
    fn the_middle_keeps_the_size() {
        assert_eq!(corners(&in_the_middle(&ROOM, (1000, 600))), (1420, 744, 2420, 1344));
        assert_eq!(in_the_middle(&ROOM, (9000, 9000)), ROOM);
    }

    #[test]
    fn a_window_that_stays_larger_does_not_leave_the_screen() {
        let r = RECT { left: 3300, top: 1900, right: 4300, bottom: 2300 };
        assert_eq!(corners(&kept_inside(&r, &ROOM)), (2840, 1640, 3840, 2040));
        let huge = RECT { left: 100, top: 100, right: 5000, bottom: 400 };
        assert_eq!(kept_inside(&huge, &ROOM).left, ROOM.left);
    }

    #[test]
    fn what_windows_arranged_gets_the_same_gaps_once() {
        let left = RECT { left: 0, top: 48, right: 1920, bottom: 2040 };
        let right = RECT { left: 1920, ..ROOM };
        let (l, r) = (with_gaps(&left, &ROOM, 8).unwrap(), with_gaps(&right, &ROOM, 8).unwrap());
        assert_eq!((l, r), (after(&[Way::Left]).on(&ROOM, 8), after(&[Way::Right]).on(&ROOM, 8)));
        assert_eq!(with_gaps(&l, &ROOM, 8), None);
        assert_eq!(with_gaps(&left, &ROOM, 0), None);
        let third = RECT { left: 1280, right: 2560, ..ROOM };
        assert_eq!(corners(&with_gaps(&third, &ROOM, 8).unwrap()), (1284, 56, 2556, 2032));
    }

    #[test]
    fn a_window_that_is_dragged_out_stays_under_the_mouse() {
        let now = RECT { left: 1000, top: 300, right: 2900, bottom: 2200 };
        let r = taken_out((800, 500), &now, 1950);
        assert_eq!(corners(&r), (1550, 300, 2350, 800));
        assert_eq!(taken_out((800, 500), &now, 1000).left, 1000);
    }

    #[test]
    fn every_shortcut_can_be_read() {
        let c = Cfg::parse(crate::cfg::DEFAULT);
        let all = shortcuts(&c);
        assert_eq!(all.iter().map(|s| s.0).collect::<Vec<_>>(), (8..15).collect::<Vec<_>>());
        for (_, keys) in &all {
            assert!(crate::search::hotkey(keys).is_some(), "{keys}");
        }
        let none = Cfg::parse("[tiles]\nkeys = \"\"\ncentre = \"\"\n");
        assert_eq!(shortcuts(&none).iter().filter(|s| s.1.is_empty()).count(), 5);
    }
}
