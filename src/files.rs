//! What Files knows about files: what is in a folder, its order, what is chosen and where one has been. No window here.
use crate::{
    apps, dates, own,
    tags::{self, Tag, Tags},
    win::wide,
};
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet, VecDeque},
    ffi::{OsStr, OsString},
    fs, io,
    os::windows::{
        ffi::{OsStrExt, OsStringExt},
        fs::MetadataExt,
    },
    path::{Path, PathBuf},
    sync::{
        Arc,
        atomic::{AtomicU32, Ordering::SeqCst},
    },
    time::{Duration, Instant},
};
use windows::{
    Win32::{
        Foundation::*,
        Globalization::*,
        Storage::FileSystem::*,
        System::{Com::*, Threading::*, Time::*},
        UI::{Shell::*, WindowsAndMessaging::PostMessageW},
    },
    core::*,
};

/// One line of a folder. 20,000 of them take some 3 MB.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Item {
    pub rel: OsString,           // the name, or the whole way below the folder when it was found by a search
    pub title: Option<Box<str>>, // shown instead of the name, for things that are no files
    pub dir: bool,
    pub size: u64,
    pub date: u64, // last changed, and made, as Windows counts: 100 nanoseconds since 1601
    pub born: u64,
    pub attr: u32,
    pub kind: Arc<str>,
}

impl Item {
    fn new(rel: OsString, m: &fs::Metadata, kinds: &mut Kinds) -> Self {
        let attr = m.file_attributes();
        let dir = attr & FILE_ATTRIBUTE_DIRECTORY.0 != 0;
        let kind = kinds.of(&rel, dir);
        Self { rel, title: None, dir, size: m.file_size(), date: m.last_write_time(), born: m.creation_time(), attr, kind }
    }

    pub fn at(path: &Path) -> io::Result<Self> {
        let name = path.file_name().unwrap_or(path.as_os_str()).to_os_string();
        Ok(Self::new(name, &fs::symlink_metadata(path)?, &mut Kinds::default()))
    }

    pub fn file_name(&self) -> &OsStr {
        if self.title.is_some() { &self.rel } else { Path::new(&self.rel).file_name().unwrap_or(&self.rel) }
    }

    pub fn name(&self) -> String {
        self.title.as_ref().map_or_else(|| self.file_name().to_string_lossy().into_owned(), |t| t.to_string())
    }

    /// Its content is only in the cloud, so looking into it would download it.
    pub fn away(&self) -> bool {
        self.attr & (FILE_ATTRIBUTE_OFFLINE.0 | FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0 | FILE_ATTRIBUTE_RECALL_ON_OPEN.0) != 0
    }

    pub fn hidden(&self) -> bool {
        self.attr & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0
    }

    pub fn ending(&self) -> String {
        ending(self.file_name())
    }
}

/// The ending of a name in small letters, without the dot.
pub fn ending(name: &OsStr) -> String {
    Path::new(name).extension().map_or(String::new(), |e| e.to_string_lossy().to_lowercase())
}

/// What Windows calls each kind of file, asked once for each ending.
#[derive(Default)]
struct Kinds(HashMap<String, Arc<str>>);

impl Kinds {
    fn of(&mut self, name: &OsStr, dir: bool) -> Arc<str> {
        let key = if dir { "\\".into() } else { ending(name) };
        if let Some(k) = self.0.get(&key) {
            return k.clone();
        }
        let mut i = SHFILEINFOW::default();
        let path = wide(&if dir { "folder".into() } else { format!("a.{key}") });
        let attr = if dir { FILE_ATTRIBUTE_DIRECTORY } else { FILE_ATTRIBUTE_NORMAL };
        // It only looks at the ending, not at any file.
        unsafe { SHGetFileInfoW(PCWSTR(path.as_ptr()), attr, Some(&mut i), size_of::<SHFILEINFOW>() as u32, SHGFI_TYPENAME | SHGFI_USEFILEATTRIBUTES) };
        let n = i.szTypeName.iter().position(|c| *c == 0).unwrap_or(0);
        let k: Arc<str> = String::from_utf16_lossy(&i.szTypeName[..n]).into();
        self.0.insert(key, k.clone());
        k
    }
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub enum By {
    #[default]
    Name,
    Date,
    Size,
    Kind,
}

impl By {
    pub const ALL: [(By, &str); 4] = [(By::Name, "Name"), (By::Date, "Date Modified"), (By::Size, "Size"), (By::Kind, "Kind")];
}

#[derive(Clone, Copy, PartialEq, Debug, Default)]
pub struct Sort {
    pub by: By,
    pub down: bool,
}

/// The order of names in Windows: "2" comes before "10".
fn by_name(a: &[u16], b: &[u16]) -> Ordering {
    unsafe { StrCmpLogicalW(PCWSTR(a.as_ptr()), PCWSTR(b.as_ptr())) }.cmp(&0)
}

/// A merge sort that gives the places in their new order. The one of Rust may stop the whole program when an order
/// contradicts itself, and Windows does not promise that its own never does.
fn sorted(n: usize, before: impl Fn(usize, usize) -> bool) -> Vec<usize> {
    let (mut a, mut b): (Vec<usize>, Vec<usize>) = ((0..n).collect(), vec![0; n]);
    let mut run = 1;
    while run < n {
        for s in (0..n).step_by(2 * run) {
            let (mid, end) = ((s + run).min(n), (s + 2 * run).min(n));
            if mid == end || !before(a[mid], a[mid - 1]) {
                b[s..end].copy_from_slice(&a[s..end]); // Windows hands most folders out nearly in order
                continue;
            }
            let (mut i, mut j) = (s, mid);
            for k in s..end {
                let right = i == mid || j < end && before(a[j], a[i]);
                let from = if right { &mut j } else { &mut i };
                b[k] = a[*from];
                *from += 1;
            }
        }
        std::mem::swap(&mut a, &mut b);
        run *= 2;
    }
    a
}

/// Puts things in order. Folders come first, equal things by name.
pub fn arrange(v: &mut Vec<Item>, s: Sort) {
    let names: Vec<Vec<u16>> = v.iter().map(|i| i.title.as_ref().map_or_else(|| i.file_name().encode_wide().chain([0]).collect(), |t| wide(t))).collect();
    let order = |a: usize, b: usize| {
        let (x, y) = (&v[a], &v[b]);
        let turn = |o: Ordering| if s.down { o.reverse() } else { o };
        let names = || by_name(&names[a], &names[b]).then_with(|| x.rel.cmp(&y.rel));
        y.dir.cmp(&x.dir).then_with(|| match s.by {
            By::Name => turn(names()),
            By::Date => turn(x.date.cmp(&y.date)).then_with(names),
            By::Size => turn(x.size.cmp(&y.size)).then_with(names),
            By::Kind => turn(if Arc::ptr_eq(&x.kind, &y.kind) { Ordering::Equal } else { x.kind.cmp(&y.kind) }).then_with(names),
        })
    };
    let to = sorted(v.len(), |a, b| order(a, b) == Ordering::Less);
    let mut old: Vec<Option<Item>> = std::mem::take(v).into_iter().map(Some).collect();
    v.extend(to.into_iter().filter_map(|i| old[i].take()));
}

/// Where a window is.
#[derive(Clone, PartialEq, Debug)]
pub enum Place {
    Dir(PathBuf),
    Apps, // everything in the Start menu
    Tag(Tag),
}

impl Place {
    pub fn dir(&self) -> Option<&Path> {
        if let Place::Dir(p) = self { Some(p) } else { None }
    }
    pub fn base(&self) -> Option<&Path> {
        if let Place::Tag(_) = self { Some(Path::new("")) } else { self.dir() }
    }
    pub fn name(&self) -> String {
        match self {
            Place::Dir(p) => p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned()),
            Place::Apps => "Applications".into(),
            Place::Tag(t) => t.name(),
        }
    }
    pub fn up(&self) -> Option<Place> {
        self.dir().and_then(Path::parent).map(|p| Place::Dir(p.into()))
    }
}

/// Why a folder cannot be shown.
#[derive(Clone, Copy, PartialEq, Debug)]
pub enum Trouble {
    Denied,
    Gone,
    Other,
}

impl Trouble {
    fn of(e: &io::Error) -> Self {
        match e.kind() {
            io::ErrorKind::PermissionDenied => Trouble::Denied,
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => Trouble::Gone,
            _ => Trouble::Other,
        }
    }
}

/// A question for the reader.
#[derive(Clone)]
pub struct Ask {
    pub place: Place,
    pub find: String, // shows what has this in its name, also in the folders below
    pub hidden: bool,
    pub sort: Sort,
    pub quiet: bool, // the folder is on the screen already, so only the whole answer counts
}

/// An answer. Large folders and searches give several, each one with everything found so far and in order.
pub struct List {
    pub turn: u32,
    pub items: Vec<Item>,
    pub done: bool,
    pub trouble: Option<Trouble>,
    pub watch: Option<Watch>,
}

/// More would be of no use to anybody, and only take memory.
const FOUND: usize = 10_000;

/// Whether a name has all these words in it. They are in small letters.
fn has(name: &str, words: &[String]) -> bool {
    let name = name.to_lowercase();
    words.iter().all(|w| name.contains(w.as_str()))
}

/// Reads a folder, or searches it and all below it, and hands out what it has: soon the first part, then more, then all.
pub fn gather(ask: &Ask, stop: &dyn Fn() -> bool, give: &mut dyn FnMut(Vec<Item>, bool, Option<Trouble>)) {
    let words: Vec<String> = ask.find.to_lowercase().split_whitespace().map(Into::into).collect();
    let mut kinds = Kinds::default();
    let mut all: Vec<Item> = vec![];
    let mut trouble = None;
    match &ask.place {
        Place::Apps => {
            let kind: Arc<str> = "Application".into();
            let list = apps::Catalog::read().map(|c| c.list).unwrap_or_default();
            all.extend(list.into_iter().filter(|e| has(&e.name, &words)).map(|e| Item { rel: e.id.into(), title: Some(e.name.into()), kind: kind.clone(), ..Default::default() }));
        }
        Place::Tag(tag) => {
            if tags::follow().unwrap_or(false) {
                own::tell_settings();
            }
            match Tags::read() {
                Ok(list) => {
                    let there = list.with(*tag).filter_map(|p| Some((p, fs::symlink_metadata(p).ok()?)));
                    let found = there.map(|(p, m)| Item::new(p.into(), &m, &mut kinds));
                    all.extend(found.filter(|i| has(&i.name(), &words)));
                }
                Err(e) => trouble = Some(Trouble::of(&e)),
            }
        }
        Place::Dir(root) => {
            let mut last = Instant::now();
            let mut wait = Duration::from_millis(60);
            let mut next: VecDeque<PathBuf> = [PathBuf::new()].into(); // the near folders first
            'all: while let Some(below) = next.pop_front() {
                let list = match fs::read_dir(if below.as_os_str().is_empty() { root.clone() } else { root.join(&below) }) {
                    Ok(l) => l,
                    Err(e) => {
                        if below.as_os_str().is_empty() {
                            trouble = Some(Trouble::of(&e));
                        }
                        continue;
                    }
                };
                for e in list.flatten() {
                    if stop() || all.len() >= FOUND && !words.is_empty() {
                        break 'all;
                    }
                    let Ok(m) = e.metadata() else { continue };
                    if !ask.hidden && m.file_attributes() & (FILE_ATTRIBUTE_HIDDEN.0 | FILE_ATTRIBUTE_SYSTEM.0) != 0 {
                        continue;
                    }
                    let name = e.file_name();
                    let hit = words.is_empty() || has(&name.to_string_lossy(), &words);
                    let rel = if below.as_os_str().is_empty() { name } else { below.join(name).into_os_string() };
                    // Links to other folders could lead round in a circle.
                    if !words.is_empty() && m.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0 && !m.file_type().is_symlink() {
                        next.push_back(rel.clone().into());
                    }
                    if hit {
                        all.push(Item::new(rel, &m, &mut kinds));
                    }
                    if !ask.quiet && !all.is_empty() && last.elapsed() > wait {
                        let mut some = all.clone();
                        arrange(&mut some, ask.sort);
                        give(some, false, None);
                        (last, wait) = (Instant::now(), (wait * 3).min(Duration::from_millis(1500)));
                    }
                }
            }
        }
    }
    if !stop() {
        arrange(&mut all, ask.sort);
        give(all, true, trouble);
    }
}

/// Reads folders beside the window. A new question ends the one before.
pub struct Reader {
    turn: Arc<AtomicU32>,
    to: isize,
    msg: u32,
    changed: u32,
}

impl Reader {
    /// `msg` brings a List, `changed` says that something happened in the folder.
    pub fn new(to: HWND, msg: u32, changed: u32) -> Self {
        Self { turn: Default::default(), to: to.0 as isize, msg, changed }
    }

    pub fn now(&self) -> u32 {
        self.turn.load(SeqCst)
    }

    pub fn stop(&self) -> u32 {
        self.turn.fetch_add(1, SeqCst) + 1
    }

    pub fn ask(&self, ask: Ask) {
        let turn = self.stop();
        let (to, msg, changed, all) = (self.to, self.msg, self.changed, self.turn.clone());
        std::thread::spawn(move || unsafe {
            let _ = CoInitializeEx(None, COINIT_APARTMENTTHREADED);
            // Before it is read, so that nothing can happen in between. A search is not kept up to date.
            let mut watch = ask.place.dir().filter(|_| ask.find.is_empty()).and_then(|d| Watch::folder(HWND(to as *mut _), changed, d));
            if !ask.find.is_empty() {
                let _ = SetThreadPriority(GetCurrentThread(), THREAD_PRIORITY_BELOW_NORMAL);
            }
            gather(&ask, &|| all.load(SeqCst) != turn, &mut |items, done, trouble| {
                let watch = if done { watch.take() } else { None };
                let l = Box::into_raw(Box::new(List { turn, items, done, trouble, watch }));
                if PostMessageW(Some(HWND(to as *mut _)), msg, WPARAM(0), LPARAM(l as isize)).is_err() {
                    drop(Box::from_raw(l));
                }
            });
        });
    }
}

/// Tells a window when something happens in a folder. A small thread sleeps until Windows wakes it.
pub struct Watch(isize);

impl Watch {
    /// A stick could not be taken out while somebody looks at it, so only drives that stay are watched.
    fn folder(to: HWND, msg: u32, p: &Path) -> Option<Self> {
        let root = HSTRING::from(p.ancestors().last()?);
        if !matches!(unsafe { GetDriveTypeW(&root) }, 3 | 4) {
            return None;
        }
        let what = FILE_NOTIFY_CHANGE_FILE_NAME | FILE_NOTIFY_CHANGE_DIR_NAME | FILE_NOTIFY_CHANGE_ATTRIBUTES | FILE_NOTIFY_CHANGE_SIZE | FILE_NOTIFY_CHANGE_LAST_WRITE;
        let (seen, stop) = unsafe { (FindFirstChangeNotificationW(&HSTRING::from(p), false, what).ok()?, CreateEventW(None, false, false, None).ok()?) };
        let (to, seen, end) = (to.0 as isize, seen.0 as isize, stop.0 as isize);
        std::thread::Builder::new().stack_size(64 * 1024).spawn(move || unsafe {
            let (seen, end) = (HANDLE(seen as *mut _), HANDLE(end as *mut _));
            while WaitForMultipleObjects(&[end, seen], false, INFINITE).0 == WAIT_OBJECT_0.0 + 1 {
                let _ = PostMessageW(Some(HWND(to as *mut _)), msg, WPARAM(0), LPARAM(0));
                // A file that grows changes all the time. Windows keeps in mind what happens meanwhile.
                if WaitForSingleObject(end, 250) == WAIT_OBJECT_0 {
                    break;
                }
                if FindNextChangeNotification(seen).is_err() {
                    WaitForSingleObject(end, INFINITE); // the folder is gone
                    break;
                }
            }
            let _ = FindCloseChangeNotification(seen);
            let _ = CloseHandle(end);
        }).ok()?;
        Some(Self(stop.0 as isize))
    }
}

impl Drop for Watch {
    fn drop(&mut self) {
        let _ = unsafe { SetEvent(HANDLE(self.0 as *mut _)) };
    }
}

/// What is chosen, by name: a list that changes under it cannot make it mean something else.
#[derive(Clone, Default, Debug, PartialEq)]
pub struct Chosen {
    names: HashSet<OsString>,
    from: Option<OsString>, // where a row chosen with Shift begins
    at: Option<OsString>,   // the last one, which the arrow keys start from
}

impl Chosen {
    pub fn has(&self, i: &Item) -> bool {
        self.names.contains(&i.rel)
    }
    pub fn len(&self) -> usize {
        self.names.len()
    }
    pub fn names(&self) -> Vec<OsString> {
        self.names.iter().cloned().collect()
    }
    /// The chosen ones in the order they are shown.
    pub fn of<'a>(&'a self, all: &'a [Item]) -> impl Iterator<Item = &'a Item> {
        all.iter().filter(|i| self.has(i))
    }
    pub fn at(&self, all: &[Item]) -> Option<usize> {
        self.at.as_ref().and_then(|n| all.iter().position(|i| i.rel == *n))
    }
    pub fn clear(&mut self) {
        *self = Self::default();
    }
    pub fn all(&mut self, all: &[Item]) {
        self.names = all.iter().map(|i| i.rel.clone()).collect();
    }
    pub fn only(&mut self, names: Vec<OsString>) {
        self.at = names.last().cloned();
        self.from = names.first().cloned();
        self.names = names.into_iter().collect();
    }

    /// A click, with Ctrl or Shift held down.
    pub fn click(&mut self, all: &[Item], i: usize, ctrl: bool, shift: bool) {
        let Some(item) = all.get(i) else { return };
        let one = item.rel.clone();
        if shift {
            let from = self.from.as_ref().and_then(|n| all.iter().position(|i| i.rel == *n)).unwrap_or(0);
            if !ctrl {
                self.names.clear();
            }
            self.names.extend(all[from.min(i)..=from.max(i)].iter().map(|i| i.rel.clone()));
            self.from = Some(all[from].rel.clone());
        } else {
            if !ctrl {
                self.names.clear();
            }
            if !(ctrl && self.names.remove(&one)) {
                self.names.insert(one.clone());
            }
            self.from = Some(one.clone());
        }
        self.at = Some(one);
    }

    /// The box drawn with the mouse holds these. With Ctrl or Shift, `before` stays chosen, and what was in it is taken out.
    pub fn band(&mut self, all: &[Item], inside: &[usize], before: Option<&Chosen>) {
        self.names = before.map(|b| b.names.clone()).unwrap_or_default();
        for i in inside.iter().filter_map(|i| all.get(*i)) {
            if !self.names.remove(&i.rel) {
                self.names.insert(i.rel.clone());
            }
        }
        self.at = inside.last().and_then(|i| all.get(*i)).map(|i| i.rel.clone());
        self.from = inside.first().and_then(|i| all.get(*i)).map(|i| i.rel.clone());
    }

    /// The folder was read again. What is gone is no longer chosen, and neither is another file that took its name.
    pub fn keep(&mut self, old: &[Item], all: &[Item]) {
        if self.names.is_empty() && self.at.is_none() {
            return;
        }
        let was: HashMap<&OsString, (bool, u64)> = self.of(old).map(|i| (&i.rel, (i.dir, i.born))).collect();
        let here: HashSet<OsString> = all.iter().filter(|i| was.get(&i.rel).is_none_or(|w| *w == (i.dir, i.born))).map(|i| i.rel.clone()).collect();
        self.names.retain(|n| here.contains(n));
        self.at = self.at.take().filter(|n| here.contains(n));
        self.from = self.from.take().filter(|n| here.contains(n));
    }
}

/// The next one after `now` whose name begins with this, or the first one when there is none after it.
pub fn jump(all: &[Item], typed: &str, now: Option<usize>) -> Option<usize> {
    let t = typed.to_lowercase();
    let mut chars = t.chars();
    // The same letter again and again goes through all that begin with it.
    let same = chars.next().filter(|c| t.chars().count() > 1 && chars.all(|d| d == *c)).map(|c| c.to_string());
    let find = |t: &str, from: usize| (0..all.len()).map(|i| (i + from) % all.len()).find(|i| all[*i].name().to_lowercase().starts_with(t));
    // Another letter to the word may still mean the one that is chosen.
    let first = if t.chars().count() > 1 { now.unwrap_or(0) } else { now.map_or(0, |n| n + 1) };
    find(&t, first).or_else(|| same.and_then(|c| find(&c, now.map_or(0, |n| n + 1))))
}

/// A place one has been, as it looked then.
#[derive(Clone, PartialEq, Debug)]
pub struct Spot {
    pub place: Place,
    pub scroll: f32,
    pub chosen: Vec<OsString>,
}

#[derive(Default)]
pub struct History {
    back: Vec<Spot>,
    ahead: Vec<Spot>,
}

impl History {
    /// Leaves `now` for a new place.
    pub fn leave(&mut self, now: Spot) {
        self.ahead.clear();
        self.back.push(now);
        if self.back.len() > 50 {
            self.back.remove(0);
        }
    }
    /// The place before (or after) this one.
    pub fn step(&mut self, now: Spot, forward: bool) -> Option<Spot> {
        let (from, to) = if forward { (&mut self.ahead, &mut self.back) } else { (&mut self.back, &mut self.ahead) };
        let next = from.pop()?;
        to.push(now);
        Some(next)
    }
    pub fn can(&self, forward: bool) -> bool {
        !if forward { &self.ahead } else { &self.back }.is_empty()
    }
}

pub fn size_text(b: u64) -> String {
    let n = b as f64;
    match b {
        0 => "Zero bytes".into(),
        1..1024 => format!("{b} bytes"),
        1024..1048576 => format!("{:.0} KB", (n / 1024.0).ceil()),
        1048576..1073741824 => format!("{:.1} MB", n / 1048576.0),
        1073741824..1099511627776 => format!("{:.2} GB", n / 1073741824.0),
        _ => format!("{:.2} TB", n / 1099511627776.0),
    }
}

/// The free space of a drive, in few letters.
pub fn room_text(b: u64) -> String {
    let gb = b as f64 / 1073741824.0;
    if gb >= 1000.0 { format!("{:.1} TB", gb / 1024.0) } else if gb >= 10.0 { format!("{gb:.0} GB") } else { format!("{gb:.1} GB") }
}

/// "1 item", "20,000 items"
pub fn count_text(n: usize) -> String {
    let t = n.to_string();
    let mut s = String::new();
    for (i, c) in t.chars().enumerate() {
        if i > 0 && (t.len() - i) % 3 == 0 {
            s.push(',');
        }
        s.push(c);
    }
    s + if n == 1 { " item" } else { " items" }
}

pub fn now() -> u64 {
    let t = unsafe { windows::Win32::System::SystemInformation::GetSystemTimeAsFileTime() };
    (t.dwHighDateTime as u64) << 32 | t.dwLowDateTime as u64
}

/// "Today at 14:05", with the clock as the user set it.
pub fn date_text(t: u64, now: u64) -> String {
    let local = |t: u64| {
        let (mut utc, mut st, mut back) = (SYSTEMTIME::default(), SYSTEMTIME::default(), FILETIME::default());
        unsafe {
            FileTimeToSystemTime(&FILETIME { dwLowDateTime: t as u32, dwHighDateTime: (t >> 32) as u32 }, &mut utc).ok()?;
            SystemTimeToTzSpecificLocalTime(None, &utc, &mut st).ok()?;
            SystemTimeToFileTime(&st, &mut back).ok()?;
        }
        Some((st, ((back.dwHighDateTime as u64) << 32 | back.dwLowDateTime as u64) / 864_000_000_000))
    };
    let (Some((st, day)), Some((_, today))) = ((t > 0).then(|| local(t)).flatten(), local(now)) else { return "--".into() };
    let date = match today as i64 - day as i64 {
        0 => "Today".into(),
        1 => "Yesterday".into(),
        _ => dates::name(&st, "d MMM yyyy"),
    };
    let mut b = [0u16; 40];
    let n = unsafe { GetTimeFormatEx(PCWSTR::null(), TIME_NOSECONDS, Some(&st), PCWSTR::null(), Some(&mut b)) };
    format!("{date} at {}", String::from_utf16_lossy(&b[..(n.max(1) - 1) as usize]))
}

/// A folder that Windows knows by a name of its own, wherever it is.
pub fn known(id: &GUID) -> Option<PathBuf> {
    unsafe {
        let p = SHGetKnownFolderPath(id, KF_FLAG_DONT_VERIFY, None).ok()?;
        let s = PathBuf::from(p.to_hstring().to_os_string());
        CoTaskMemFree(Some(p.0.cast()));
        (!s.as_os_str().is_empty()).then_some(s)
    }
}

pub fn same(a: &Path, b: &Path) -> bool {
    a.as_os_str().to_string_lossy().trim_end_matches('\\').to_lowercase() == b.as_os_str().to_string_lossy().trim_end_matches('\\').to_lowercase()
}

/// Whether `p` lies somewhere in `dir`.
pub fn inside(p: &Path, dir: &Path) -> bool {
    let part = |p: &Path| p.components().map(|c| c.as_os_str().to_string_lossy().to_lowercase()).collect::<Vec<_>>();
    let (p, d) = (part(p), part(dir));
    p.len() > d.len() && p[..d.len()] == d[..] && !p.iter().any(|c| c == "..")
}

pub fn full_name(p: &Path) -> PathBuf {
    let given = wide(&p.to_string_lossy());
    let mut full = vec![0u16; 32768];
    let n = unsafe { GetLongPathNameW(PCWSTR(given.as_ptr()), Some(&mut full)) } as usize;
    if n == 0 || n > full.len() { p.into() } else { OsString::from_wide(&full[..n]).into() }
}

pub fn inside_by_any_name(p: &Path, dir: &Path) -> bool {
    inside(p, dir) || inside(p, &full_name(dir))
}

/// A drive for the sidebar.
#[derive(Clone, PartialEq, Debug)]
pub struct Drive {
    pub root: PathBuf,
    pub name: String,
    pub free: Option<u64>,
}

/// The drives that have something in them. One in the network may take its time.
pub fn drives() -> Vec<Drive> {
    let all = unsafe { GetLogicalDrives() };
    let one = |i: u32| {
        let root = format!("{}:\\", (b'A' + i as u8) as char);
        let w = wide(&root);
        let mut label = [0u16; 64];
        if unsafe { GetVolumeInformationW(PCWSTR(w.as_ptr()), Some(&mut label), None, None, None, None) }.is_err() {
            return None; // no disk in it
        }
        let label = String::from_utf16_lossy(&label[..label.iter().position(|c| *c == 0).unwrap_or(0)]);
        let usual = match unsafe { GetDriveTypeW(PCWSTR(w.as_ptr())) } {
            2 => "USB Drive",
            4 => "Network Drive",
            5 => "Disc",
            _ => "Local Disk",
        };
        let name = format!("{} ({})", if label.is_empty() { usual } else { &label }, &root[..2]);
        Some(Drive { free: free(Path::new(&root)), root: root.into(), name })
    };
    (0..26).filter(|i| all >> i & 1 == 1).filter_map(one).collect()
}

pub fn free(p: &Path) -> Option<u64> {
    let mut n = 0;
    unsafe { GetDiskFreeSpaceExW(PCWSTR(HSTRING::from(p).as_ptr()), Some(&mut n), None, None) }.ok().map(|_| n)
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use windows::Win32::UI::WindowsAndMessaging::*;

    pub fn item(name: &str, size: u64, date: u64) -> Item {
        let dir = name.ends_with('\\');
        let rel = name.trim_end_matches('\\');
        let kind = if dir { "File folder".into() } else { format!("{} File", ending(OsStr::new(rel)).to_uppercase()) };
        Item { rel: rel.into(), dir, size, date, born: 7, kind: kind.as_str().into(), ..Default::default() }
    }

    /// A folder of its own under the temp folder, which goes away at the end.
    pub struct Temp(pub PathBuf);
    impl Temp {
        pub fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("lumra-test-{name}-{}-{}", std::process::id(), now()));
            fs::create_dir_all(&p).unwrap();
            Self(full_name(&p))
        }
        pub fn file(&self, name: &str) -> PathBuf {
            let p = self.0.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(&p, name).unwrap();
            p
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    #[test]
    fn a_folder_is_known_by_its_short_name_too() {
        let t = Temp::new("a long name for a folder");
        let file = t.file("in.txt");
        let long = wide(&t.0.to_string_lossy());
        let mut short = [0u16; 1024];
        let n = unsafe { GetShortPathNameW(PCWSTR(long.as_ptr()), Some(&mut short)) } as usize;
        let short = PathBuf::from(String::from_utf16_lossy(&short[..n]));
        assert_eq!(full_name(&short), full_name(&t.0));
        assert!(inside_by_any_name(&full_name(&file), &short) && inside_by_any_name(&short.join("in.txt"), &short));
        assert!(!inside_by_any_name(&t.0.with_extension("txt"), &short));
        assert_eq!(full_name(Path::new("C:\\not there at all")), Path::new("C:\\not there at all"));
    }

    fn names(v: &[Item]) -> Vec<String> {
        v.iter().map(|i| i.rel.to_string_lossy().into_owned()).collect()
    }

    fn sort(v: &[Item], by: By, down: bool) -> Vec<String> {
        let mut v = v.to_vec();
        arrange(&mut v, Sort { by, down });
        names(&v)
    }

    #[test]
    fn names_are_in_the_order_of_windows() {
        let v = [item("img 10.png", 5, 3), item("Zoo\\", 0, 9), item("img 2.png", 9, 1), item("alpha.txt", 5, 2), item("Img 1.png", 1, 4), item("bar\\", 0, 1)];
        assert_eq!(sort(&v, By::Name, false), ["bar", "Zoo", "alpha.txt", "Img 1.png", "img 2.png", "img 10.png"], "numbers count as numbers, and folders come first");
        assert_eq!(sort(&v, By::Name, true), ["Zoo", "bar", "img 10.png", "img 2.png", "Img 1.png", "alpha.txt"]);
        assert_eq!(sort(&v, By::Size, true)[2..], ["img 2.png", "alpha.txt", "img 10.png", "Img 1.png"], "equal ones stay in the order of their names");
        assert_eq!(sort(&v, By::Date, false), ["bar", "Zoo", "img 2.png", "alpha.txt", "img 10.png", "Img 1.png"]);
        assert_eq!(sort(&v, By::Kind, false)[2..], ["Img 1.png", "img 2.png", "img 10.png", "alpha.txt"]);
        // An order that makes no sense must still end, with everything in it once.
        let mut mad = sorted(500, |a, b| (a * 7 + b * 13) % 3 == 0);
        mad.sort();
        assert_eq!(mad, (0..500).collect::<Vec<_>>());
        for n in [0, 1, 2, 3, 7, 64, 100] {
            assert_eq!(sorted(n, |a, b| (a * 37 % 101) < (b * 37 % 101)).iter().map(|a| a * 37 % 101).collect::<Vec<_>>(), { let mut v: Vec<_> = (0..n).map(|a| a * 37 % 101).collect(); v.sort(); v });
        }
    }

    #[test]
    fn twenty_thousand_names_are_sorted_quickly() {
        let mut v: Vec<Item> = (0..20_000).map(|i| item(&format!("Picture {} of {}.jpg", i * 7919 % 20_000, i % 13), i, i)).collect();
        let t = Instant::now();
        arrange(&mut v, Sort::default());
        println!("20,000 names in {:?}", t.elapsed());
        assert!(v.windows(2).all(|w| by_name(&wide(&w[0].name()), &wide(&w[1].name())) != Ordering::Greater));
    }

    #[test]
    fn a_folder_is_read_and_searched() {
        let t = Temp::new("read");
        for f in ["b 10.txt", "b 2.txt", "sub\\deep\\Blue note.txt", "sub\\red note.md", "secret.txt"] {
            t.file(f);
        }
        let hide = t.0.join("secret.txt");
        unsafe { SetFileAttributesW(PCWSTR(HSTRING::from(hide.as_path()).as_ptr()), FILE_ATTRIBUTE_HIDDEN) }.unwrap();
        let read = |find: &str, hidden| {
            let (mut all, mut ends) = (vec![], 0);
            gather(&Ask { place: Place::Dir(t.0.clone()), find: find.into(), hidden, sort: Sort::default(), quiet: false }, &|| false, &mut |v, done, trouble| {
                assert_eq!(trouble, None);
                ends += done as u32;
                all = v;
            });
            assert_eq!(ends, 1);
            all
        };
        let v = read("", false);
        assert_eq!(names(&v), ["sub", "b 2.txt", "b 10.txt"]);
        assert!(v[0].dir && v[1].size == 7 && v[1].date > 0 && !v[1].kind.is_empty() && !v[1].away());
        assert_eq!(names(&read("", true)), ["sub", "b 2.txt", "b 10.txt", "secret.txt"]);
        assert_eq!(names(&read("NOTE", false)), ["sub\\deep\\Blue note.txt", "sub\\red note.md"]);
        assert_eq!(names(&read("note blue", false)), ["sub\\deep\\Blue note.txt"], "every word has to be there");
        assert_eq!(read("blue", false)[0].name(), "Blue note.txt");
        let mut told = None;
        let gone = Ask { place: Place::Dir(t.0.join("nowhere")), find: String::new(), hidden: false, sort: Sort::default(), quiet: false };
        gather(&gone, &|| false, &mut |v, done, trouble| told = Some((v.len(), done, trouble)));
        assert_eq!(told, Some((0, true, Some(Trouble::Gone))));
        gather(&Ask { find: "note".into(), place: Place::Dir(t.0.clone()), ..gone }, &|| true, &mut |_, _, _| panic!("a stopped search says nothing"));
    }

    fn some() -> Vec<Item> {
        ["a\\", "b.txt", "beta.txt", "c.txt", "d.txt"].map(|n| item(n, 1, 1)).into()
    }

    fn chosen(c: &Chosen, all: &[Item]) -> Vec<String> {
        c.of(all).map(|i| i.name()).collect()
    }

    #[test]
    fn clicks_choose_as_on_windows() {
        let all = some();
        let mut c = Chosen::default();
        c.click(&all, 1, false, false);
        assert_eq!(chosen(&c, &all), ["b.txt"]);
        c.click(&all, 3, true, false);
        assert_eq!(chosen(&c, &all), ["b.txt", "c.txt"]);
        c.click(&all, 3, true, false);
        assert_eq!((chosen(&c, &all), c.at(&all)), (vec!["b.txt".into()], Some(3)), "Ctrl takes one out again");
        c.click(&all, 1, false, false);
        c.click(&all, 4, false, true);
        assert_eq!(c.len(), 4);
        c.click(&all, 0, false, true);
        assert_eq!(chosen(&c, &all), ["a", "b.txt"], "a row begins where the first click was");
        c.all(&all);
        assert_eq!(c.len(), 5);
        let before = { c.click(&all, 0, false, false); c.clone() };
        c.band(&all, &[0, 1], Some(&before));
        assert_eq!(chosen(&c, &all), ["b.txt"], "with Ctrl the box turns round what is in it");
        c.band(&all, &[2, 3], None);
        assert_eq!(chosen(&c, &all), ["beta.txt", "c.txt"]);
        c.click(&all, 99, false, false); // nothing there
        assert_eq!(c.len(), 2);
    }

    #[test]
    fn a_changed_folder_does_not_change_what_is_chosen() {
        let mut all = some();
        let mut c = Chosen::default();
        c.click(&all, 2, false, false);
        c.click(&all, 3, true, false);
        let old = all.clone();
        all.insert(0, item("0 new.txt", 1, 1));
        c.keep(&old, &all);
        assert_eq!(chosen(&c, &all), ["beta.txt", "c.txt"], "not the ones that are at these places now");
        let old = all.clone();
        all.retain(|i| i.rel != "c.txt");
        c.keep(&old, &all);
        assert_eq!((chosen(&c, &all), c.at(&all)), (vec!["beta.txt".into()], None));
        let old = all.clone();
        all.iter_mut().filter(|i| i.rel == "beta.txt").for_each(|i| i.born += 1);
        c.keep(&old, &all);
        assert_eq!(c.len(), 0, "another file with the same name is not the one that was chosen");
    }

    #[test]
    fn letters_jump_to_a_name() {
        let all = some();
        assert_eq!(jump(&all, "b", None), Some(1));
        assert_eq!(jump(&all, "b", Some(1)), Some(2), "the same letter goes on");
        assert_eq!(jump(&all, "bb", Some(2)), Some(1), "and round");
        assert_eq!((jump(&all, "be", Some(1)), jump(&all, "BET", Some(2)), jump(&all, "x", Some(2)), jump(&[], "a", None)), (Some(2), Some(2), None, None));
    }

    #[test]
    fn back_and_forward() {
        let s = |n: &str| Spot { place: Place::Dir(n.into()), scroll: 3.0, chosen: vec!["x".into()] };
        let mut h = History::default();
        assert!(!h.can(false) && h.step(s("a"), false).is_none());
        h.leave(s("a"));
        h.leave(s("b"));
        assert_eq!(h.step(s("c"), false), Some(s("b")));
        assert_eq!(h.step(s("b"), false), Some(s("a")));
        assert!(h.can(true) && !h.can(false));
        assert_eq!(h.step(s("a"), true), Some(s("b")));
        h.leave(s("b"));
        assert!(!h.can(true), "a new way ends the old one");
    }

    #[test]
    fn numbers_and_dates_read_well() {
        assert_eq!([0, 12, 1500, 3 << 20, 3 << 29, 5 << 40].map(size_text), ["Zero bytes", "12 bytes", "2 KB", "3.0 MB", "1.50 GB", "5.00 TB"]);
        assert_eq!([1, 20_000, 0, 1_234_567].map(count_text), ["1 item", "20,000 items", "0 items", "1,234,567 items"]);
        assert_eq!([5 << 30, 120 << 30, 1500 << 30].map(room_text), ["5.0 GB", "120 GB", "1.5 TB"]);
        let n = now();
        assert!(date_text(n, n).starts_with("Today at "), "{}", date_text(n, n));
        assert!(date_text(n - 864_000_000_000, n).starts_with("Yesterday at "));
        assert!(date_text(116_444_736_000_000_000 + 864_000_000_000 * 20, n).contains(" 1970 at "));
        assert_eq!(date_text(0, n), "--");
    }

    #[test]
    fn paths_are_compared_as_windows_does() {
        let p = Path::new;
        assert!(same(p("C:\\Users\\A"), p("c:\\users\\a\\")) && !same(p("C:\\a"), p("C:\\b")));
        assert!(inside(p("C:\\Test\\a\\b"), p("c:\\test")) && !inside(p("C:\\test"), p("C:\\test")) && !inside(p("C:\\test2\\a"), p("C:\\test")));
        assert!(!inside(p("C:\\test\\..\\a"), p("C:\\test")));
        assert_eq!((Place::Dir("C:\\".into()).name(), Place::Dir("C:\\a\\b".into()).name(), Place::Dir("C:\\".into()).up()), ("C:\\".into(), "b".into(), None));
    }

    #[test]
    fn a_tag_lists_what_has_it_wherever_it_is() {
        crate::cfg::tests::with_folder("files::tests::a_tag_lists_what_has_it_wherever_it_is", || {
            let d = Temp::new("tag-place");
            let (a, b) = (d.file("one\\a10.txt"), d.file("two\\a2.txt"));
            let (tag, other) = (Tag::all().next().unwrap(), Tag::all().last().unwrap());
            tags::turn(&[a.clone(), b.clone()], tag).unwrap();
            let list = |tag, find: &str| {
                let mut all = vec![];
                let ask = Ask { place: Place::Tag(tag), find: find.into(), hidden: false, sort: Sort::default(), quiet: false };
                gather(&ask, &|| false, &mut |v, _, _| all = v);
                all
            };
            let found = list(tag, "");
            assert_eq!(found.iter().map(Item::name).collect::<Vec<_>>(), ["a2.txt", "a10.txt"]);
            assert_eq!(Place::Tag(tag).base().unwrap().join(&found[0].rel), b);
            assert_eq!((list(tag, "10").len(), list(other, "").len()), (1, 0));
            fs::remove_file(&a).unwrap();
            assert_eq!(list(tag, "").len(), 1);
        });
    }

    #[test]
    fn a_window_hears_of_changes() {
        const HEARD: u32 = WM_APP + 9;
        let t = Temp::new("watch");
        unsafe {
            // Only for messages, so nothing is shown.
            let h = CreateWindowExW(WINDOW_EX_STYLE(0), w!("STATIC"), w!(""), WINDOW_STYLE(0), 0, 0, 0, 0, Some(HWND_MESSAGE), None, None, None).unwrap();
            let w = Watch::folder(h, HEARD, &t.0).expect("Windows watches it");
            let waits = |ms: u64| {
                let (from, mut m) = (Instant::now(), MSG::default());
                while from.elapsed() < Duration::from_millis(ms) {
                    if PeekMessageW(&mut m, Some(h), HEARD, HEARD, PM_REMOVE).as_bool() {
                        return Some(from.elapsed());
                    }
                    std::thread::sleep(Duration::from_millis(5));
                }
                None
            };
            while waits(400).is_some() {} // the folder was made a moment ago
            t.file("new.txt");
            let took = waits(8000);
            println!("heard after {took:?}");
            assert!(took.is_some());
            while waits(400).is_some() {}
            drop(w);
            t.file("another.txt");
            assert!(waits(700).is_none(), "it has stopped");
            let _ = DestroyWindow(h);
        }
    }

    #[test]
    fn there_is_a_drive_and_a_home() {
        let d = drives();
        assert!(d.iter().any(|d| d.free.is_some_and(|f| f > 0) && d.name.ends_with(":)")));
        assert!(known(&FOLDERID_Profile).is_some_and(|p| p.is_dir()));
    }
}
