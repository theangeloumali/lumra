use crate::{apps::Catalog, cfg};
use std::{cell::RefCell, fs, io, path::PathBuf};
use windows::{
    Win32::{
        Storage::EnhancedStorage::*,
        System::{Com::CoTaskMemFree, Registry::*},
        UI::Shell::{Common::ITEMIDLIST, *},
    },
    core::*,
};

const TASKBAND: PCWSTR = w!("Software\\Microsoft\\Windows\\CurrentVersion\\Explorer\\Taskband");
const MOST: usize = 200;

thread_local!(static LAST: RefCell<Vec<u8>> = const { RefCell::new(vec![]) });

fn raw() -> Option<Vec<u8>> {
    unsafe {
        let mut n = 0;
        RegGetValueW(HKEY_CURRENT_USER, TASKBAND, w!("Favorites"), RRF_RT_REG_BINARY, None, None, Some(&mut n)).ok().ok()?;
        let mut b = vec![0u8; n as usize];
        RegGetValueW(HKEY_CURRENT_USER, TASKBAND, w!("Favorites"), RRF_RT_REG_BINARY, None, Some(b.as_mut_ptr().cast()), Some(&mut n)).ok().ok()?;
        b.truncate(n as usize);
        Some(b)
    }
}

fn is_whole_list(mut b: &[u8]) -> bool {
    loop {
        let Some(n) = b.first_chunk::<2>().map(|n| u16::from_le_bytes(*n) as usize) else { return false };
        if n == 0 {
            return b.len() == 2;
        }
        if n < 2 || n > b.len() {
            return false;
        }
        b = &b[n..];
    }
}

fn split(mut b: &[u8]) -> Option<Vec<&[u8]>> {
    let mut v = vec![];
    while let Some((&mark, rest)) = b.split_first() {
        if mark == 0xff {
            return Some(v);
        }
        let n = u32::from_le_bytes(*rest.first_chunk::<4>()?) as usize;
        let one = rest.get(4..4usize.checked_add(n)?)?;
        if mark != 0 || v.len() == MOST || !is_whole_list(one) {
            return None;
        }
        v.push(one);
        b = &rest[4 + n..];
    }
    None
}

unsafe fn taken(p: PWSTR) -> Option<String> {
    unsafe {
        let s = p.to_string().ok();
        CoTaskMemFree(Some(p.0 as *const _));
        s.filter(|s| !s.is_empty())
    }
}

fn id_of(list: &[u8], cat: &Catalog) -> Option<String> {
    unsafe {
        let item: IShellItem2 = SHCreateItemFromIDList(list.as_ptr() as *const ITEMIDLIST).ok()?;
        let said = |k| item.GetString(k).ok().and_then(|p| taken(p));
        let inside = item.GetDisplayName(SIGDN_PARENTRELATIVEPARSING).ok().and_then(|p| taken(p));
        let name = item.GetDisplayName(SIGDN_NORMALDISPLAY).ok().and_then(|p| taken(p));
        cat.pinned_as([said(&PKEY_AppUserModel_ID), inside], said(&PKEY_Link_TargetParsingPath), name)
    }
}

fn follow(pins: &[String], seen: Option<&[String]>, now: &[String]) -> Vec<String> {
    let has = |v: &[String], id: &str| v.iter().any(|x| x.eq_ignore_ascii_case(id));
    let Some(seen) = seen else {
        return now.iter().chain(pins.iter().filter(|p| !has(now, p))).cloned().collect();
    };
    let mut v: Vec<String> = pins.iter().filter(|p| has(now, p) || !has(seen, p)).cloned().collect();
    let both = |a: &[String], b: &[String]| a.iter().filter(|x| has(b, x)).map(|x| x.to_lowercase()).collect::<Vec<_>>();
    if both(seen, now) != both(now, seen) {
        let places: Vec<usize> = (0..v.len()).filter(|&i| has(now, &v[i])).collect();
        let sorted: Vec<String> = now.iter().filter(|n| has(&v, n)).cloned().collect();
        places.into_iter().zip(sorted).for_each(|(i, id)| v[i] = id);
    }
    for (i, id) in now.iter().enumerate().filter(|(_, id)| !has(seen, id)) {
        if has(&v, id) {
            continue;
        }
        let before = now[..i].iter().rev().find_map(|n| v.iter().position(|x| x.eq_ignore_ascii_case(n)));
        v.insert(before.map_or(0, |b| b + 1), id.clone());
    }
    v
}

fn seen_file() -> PathBuf {
    cfg::dir().join("taskbar-pins.txt")
}

fn seen() -> Option<Vec<String>> {
    let t = fs::read_to_string(seen_file()).ok()?;
    Some(t.lines().map(str::trim).filter(|l| !l.is_empty()).map(Into::into).collect())
}

pub fn has_changed() -> bool {
    raw().is_some_and(|b| LAST.with_borrow(|l| *l != b))
}

pub fn take_over(pins: &[String], cat: &Catalog, save: impl Fn(&[String]) -> io::Result<()>) {
    let Some(b) = raw().filter(|b| LAST.with_borrow(|l| l != b)) else { return };
    let now: Option<Vec<String>> = split(&b).map(|v| v.into_iter().filter_map(|l| id_of(l, cat)).collect());
    LAST.set(b);
    if let Some(now) = now.filter(|v| !v.is_empty()) {
        let _ = save(&follow(pins, seen().as_deref(), &now)).and_then(|_| fs::write(seen_file(), now.join("\n") + "\n"));
    }
}

pub fn read_again() {
    LAST.set(vec![]);
}

pub fn forget() {
    read_again();
    let _ = fs::remove_file(seen_file());
}

#[cfg(test)]
mod tests {
    use super::*;

    fn list(s: &str) -> Vec<String> {
        s.split_whitespace().map(Into::into).collect()
    }

    fn entry(body: &[u8]) -> Vec<u8> {
        let mut item = ((body.len() + 2) as u16).to_le_bytes().to_vec();
        item.extend(body);
        item.extend([0, 0]);
        let mut v = vec![0];
        v.extend((item.len() as u32).to_le_bytes());
        v.extend(item);
        v
    }

    #[test]
    fn the_list_of_windows_is_taken_apart() {
        let both = [entry(b"abc"), entry(b"defgh"), vec![0xff]].concat();
        assert_eq!(split(&both).unwrap().len(), 2);
        assert_eq!(split(&[0xff]), Some(vec![]));
    }

    #[test]
    fn a_list_that_is_not_understood_changes_nothing() {
        let good = [entry(b"abc"), vec![0xff]].concat();
        for cut in 0..good.len() - 1 {
            assert_eq!(split(&good[..cut]), None, "cut after {cut} bytes");
        }
        assert_eq!(split(&[7, 1, 0, 0, 0, 0]), None);
        assert_eq!(split(&[0, 0xff, 0xff, 0xff, 0xff, 1]), None, "longer than what is there");
        let mut lies = good.clone();
        lies[5] = 200;
        assert_eq!(split(&lies), None, "a part that reaches beyond its list");
    }

    #[test]
    fn the_first_time_the_dock_becomes_the_taskbar() {
        assert_eq!(follow(&list("files brave own"), None, &list("copilot Files code brave")), list("copilot Files code brave own"));
    }

    #[test]
    fn later_only_changes_of_the_taskbar_count() {
        let (pins, seen) = (list("own b a"), list("a b c"));
        assert_eq!(follow(&pins, Some(&seen), &seen), pins, "what was arranged in the dock stays, and c stays out");
        assert_eq!(follow(&pins, Some(&seen), &list("a new b c")), list("own b a new"), "behind the app it follows in the taskbar");
        assert_eq!(follow(&pins, Some(&seen), &list("new a b c")), list("new own b a"));
        assert_eq!(follow(&pins, Some(&seen), &list("a c")), list("own a"), "unpinned from the taskbar");
        assert_eq!(follow(&pins, Some(&list("b a c")), &list("a b c")), list("own a b"), "put in another order in the taskbar");
        assert_eq!(follow(&list("own new a"), Some(&list("a")), &list("a NEW")), list("own new a"), "never twice");
    }

    #[test]
    #[ignore = "reads the taskbar of this PC"]
    fn the_taskbar_of_this_pc_is_understood() {
        unsafe { windows::Win32::System::Ole::OleInitialize(None).unwrap() };
        let cat = Catalog::read().unwrap();
        let b = raw().unwrap();
        let all = split(&b).unwrap();
        let ids: Vec<Option<String>> = all.iter().map(|l| id_of(l, &cat)).collect();
        println!("lengths {:?}", all.iter().map(|l| l.len()).collect::<Vec<_>>());
        assert!(ids.iter().all(|i| i.is_some()), "{ids:?}");
        for _ in 0..100 {
            let again: Vec<Option<String>> = all.iter().map(|l| id_of(l, &cat)).collect();
            assert_eq!(again, ids);
        }
    }
}
