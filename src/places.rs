//! Keeps the icons on the desktop where they are while the dock changes the free area: Windows places them anew then,
//! and can throw them all to the left. Not for a desktop that arranges its icons by itself.
use std::{
    sync::{Mutex, atomic::{AtomicU32, Ordering::SeqCst}, mpsc},
    thread,
    time::Duration,
};
use windows::Win32::{
    Foundation::*,
    System::{Com::*, Variant::VARIANT},
    UI::{Shell::{Common::ITEMIDLIST, *}, WindowsAndMessaging::*},
};
use windows::core::*;

type Spot = (String, (i32, i32));

/// The number of the last change, and where the icons belong while one is under way.
static TURN: AtomicU32 = AtomicU32::new(0);
static HOME: Mutex<Option<Vec<Spot>>> = Mutex::new(None);

/// Notes where the icons are, does `change`, and puts them back once Windows has moved them. `change` returns the strip
/// of the screen that belongs to the dock now.
pub fn keep(change: impl FnOnce() -> Option<RECT>) {
    let turn = TURN.fetch_add(1, SeqCst) + 1;
    let ((noted, note), (go, wait)) = (mpsc::channel(), mpsc::channel::<Option<RECT>>());
    thread::spawn(move || {
        unsafe {
            if CoInitializeEx(None, COINIT_APARTMENTTHREADED).is_err() {
                return;
            }
        }
        let _ = watch(turn, &noted, &wait);
        // However it ended: places from this change must not come back with a later one.
        let mut home = HOME.lock().unwrap();
        if TURN.load(SeqCst) == turn {
            *home = None;
        }
        drop(home);
        unsafe { CoUninitialize() };
    });
    let ready = note.recv_timeout(Duration::from_millis(400)).is_ok(); // Explorer may hang, the dock must not
    let strip = change();
    if ready {
        let _ = go.send(strip);
    }
}

fn watch(turn: u32, noted: &mpsc::Sender<()>, wait: &mpsc::Receiver<Option<RECT>>) -> Result<()> {
    let view = view()?;
    if unsafe { view.GetCurrentFolderFlags()? } & FWF_AUTOARRANGE.0 as u32 != 0 {
        return Ok(());
    }
    // A change right after another one: the icons may be on their way, so the places from before that one count.
    let known = HOME.lock().unwrap().clone();
    let home = match known {
        Some(h) => h,
        None => icons(&view)?.into_iter().map(|i| (i.name.clone(), i.at)).collect(),
    };
    *HOME.lock().unwrap() = Some(home.clone());
    let _ = noted.send(());
    match wait.recv() {
        Ok(strip) => settle(turn, &view, &home, strip),
        Err(_) => Ok(()),
    }
}

/// Puts the icons back as often as Windows moves them, until it has left them alone for a second and a half.
fn settle(turn: u32, view: &IFolderView2, home: &[Spot], strip: Option<RECT>) -> Result<()> {
    let (mut last, mut calm, mut tries) = (home.to_vec(), 0, 0);
    let cell = unsafe {
        let mut p = POINT::default();
        view.GetSpacing(&mut p)?;
        (p.x.max(1), p.y.max(1))
    };
    while calm < 15 && tries < 5 {
        thread::sleep(Duration::from_millis(100));
        if TURN.load(SeqCst) != turn {
            return Ok(()); // the next change looks after them
        }
        let now = icons(view)?;
        if now.iter().all(|i| last.iter().all(|l| l.0 != i.name || l.1 == i.at)) {
            calm += 1;
            continue;
        }
        let (mine, want): (Vec<&Icon>, Vec<_>) = now.iter().filter_map(|i| home.iter().find(|h| h.0 == i.name).map(|h| (i, h.1))).unzip();
        put(view, &mine, &fit(&want, cell, strip.map(on_desktop), on_desktop(free())))?;
        // With a grid they land on it, so where they are now is what counts.
        last = icons(view)?.into_iter().map(|i| (i.name.clone(), i.at)).collect();
        (calm, tries) = (0, tries + 1);
    }
    Ok(())
}

/// Where the icons go: back to `want`, but those that would lie under the dock take the next free place above it.
fn fit(want: &[(i32, i32)], cell: (i32, i32), dock: Option<RECT>, free: RECT) -> Vec<(i32, i32)> {
    let under = |p: (i32, i32)| dock.is_some_and(|d| p.0 < d.right && p.0 + cell.0 > d.left && p.1 < d.bottom && p.1 + cell.1 > d.top);
    let mut taken: Vec<_> = want.iter().copied().filter(|&p| !under(p)).collect();
    want.iter().map(|&p| {
        if !under(p) {
            return p;
        }
        let near = |q: &(i32, i32)| (q.0 - p.0).abs() + (q.1 - p.1).abs();
        let (cols, rows) = ((free.right - free.left) / cell.0 + 1, (free.bottom - free.top) / cell.1 + 1);
        let spots = (-cols..=cols).flat_map(|c| (-rows..=rows).map(move |r| (p.0 + c * cell.0, p.1 + r * cell.1)));
        let open = |q: &(i32, i32)| {
            q.0 >= free.left && q.1 >= free.top && q.0 + cell.0 <= free.right && q.1 + cell.1 <= free.bottom && !under(*q)
                && taken.iter().all(|t| (t.0 - q.0).abs() >= cell.0 || (t.1 - q.1).abs() >= cell.1)
        };
        let q = spots.filter(open).min_by_key(near).unwrap_or(p);
        taken.push(q);
        q
    }).collect()
}

/// The free area of the main screen.
fn free() -> RECT {
    let mut r = RECT::default();
    unsafe {
        let _ = SystemParametersInfoW(SPI_GETWORKAREA, 0, Some(&mut r as *mut _ as _), Default::default());
    }
    r
}

/// The desktop counts from the corner of all screens together, which is not that of the main one.
fn on_desktop(r: RECT) -> RECT {
    let (x, y) = unsafe { (GetSystemMetrics(SM_XVIRTUALSCREEN), GetSystemMetrics(SM_YVIRTUALSCREEN)) };
    RECT { left: r.left - x, top: r.top - y, right: r.right - x, bottom: r.bottom - y }
}

struct Icon {
    name: String,
    at: (i32, i32),
    id: *mut ITEMIDLIST,
}

impl Drop for Icon {
    fn drop(&mut self) {
        unsafe { CoTaskMemFree(Some(self.id as _)) };
    }
}

fn view() -> Result<IFolderView2> {
    unsafe {
        let w: IShellWindows = CoCreateInstance(&ShellWindows, None, CLSCTX_ALL)?;
        let mut h = 0;
        let d = w.FindWindowSW(&VARIANT::from(0i32), &VARIANT::default(), SWC_DESKTOP, &mut h, SWFO_NEEDDISPATCH)?;
        let b: IShellBrowser = d.cast::<IServiceProvider>()?.QueryService(&SID_STopLevelBrowser)?;
        b.QueryActiveShellView()?.cast()
    }
}

fn icons(v: &IFolderView2) -> Result<Vec<Icon>> {
    unsafe {
        (0..v.ItemCount(SVGIO_ALLVIEW)?).map(|n| {
            let mut i = Icon { name: String::new(), at: (0, 0), id: v.Item(n)? };
            let p = v.GetItemPosition(i.id)?;
            i.at = (p.x, p.y);
            let s = v.GetItem::<IShellItem>(n)?.GetDisplayName(SIGDN_DESKTOPABSOLUTEPARSING)?;
            i.name = s.to_string().unwrap_or_default();
            CoTaskMemFree(Some(s.0 as _));
            Ok(i)
        }).collect()
    }
}

fn put(v: &IFolderView2, icons: &[&Icon], at: &[(i32, i32)]) -> Result<()> {
    let ids: Vec<*const ITEMIDLIST> = icons.iter().map(|i| i.id as *const _).collect();
    let at: Vec<_> = at.iter().map(|p| POINT { x: p.0, y: p.1 }).collect();
    unsafe { v.SelectAndPositionItems(ids.len() as u32, ids.as_ptr(), Some(at.as_ptr()), SVSI_POSITIONITEM.0 as u32) }
}

#[cfg(test)]
mod tests {
    use super::*;

    const FREE: RECT = RECT { left: 0, top: 30, right: 1000, bottom: 700 };
    const DOCK: RECT = RECT { left: 0, top: 700, right: 1000, bottom: 800 };

    #[test]
    fn icons_go_back_to_their_places() {
        let want = [(10, 40), (400, 340), (10, 640)];
        assert_eq!(fit(&want, (100, 100), None, RECT { bottom: 800, ..FREE }), want);
        assert_eq!(fit(&want[..2], (100, 100), Some(DOCK), FREE), want[..2]);
    }

    #[test]
    fn those_under_the_dock_take_the_next_free_place() {
        let got = fit(&[(10, 640), (10, 540), (400, 640)], (100, 100), Some(DOCK), FREE);
        assert_eq!(got[1], (10, 540), "one that has room stays");
        assert_eq!(got[2], (400, 540), "right above it");
        assert!(got[0] == (110, 540) || got[0] == (10, 440), "{got:?}");
    }

    #[test]
    fn a_full_desktop_loses_none() {
        let full: Vec<_> = (0..10).flat_map(|c| (0..7).map(move |r| (c * 100, 40 + r * 100))).collect();
        assert_eq!(fit(&full, (100, 100), Some(DOCK), FREE).len(), full.len());
    }

    #[test]
    fn icons_on_another_screen_are_not_under_the_dock() {
        assert_eq!(fit(&[(1500, 690)], (100, 100), Some(DOCK), FREE), [(1500, 690)]);
    }
}
