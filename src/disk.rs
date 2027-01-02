//! The names of all files on the drives of this PC, for the search box.
//!
//! Each drive has one small file with its folders and names, which is only in memory while the search box is open. Windows
//! keeps a journal of what changes on a drive. Opening the search box reads the part that is new and looks into those
//! folders again, so nothing has to run or wait in between. None of this needs administrator rights.
use crate::{cfg, win::wide};
use std::{
    cell::Cell,
    collections::{HashMap, HashSet},
    path::PathBuf,
    sync::{
        Mutex,
        atomic::{AtomicBool, Ordering},
        mpsc::{Receiver, Sender},
    },
};
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{IO::DeviceIoControl, Ioctl::*, SystemInformation::GetSystemTimeAsFileTime, Threading::*},
        UI::WindowsAndMessaging::PostMessageW,
    },
    core::*,
};

const NONE: u32 = u32::MAX;
const HEAD: &[u8] = b"lumra files 1\n";
/// A list of this drive is good for so many minutes when the drive has no journal.
const GOOD_FOR: u32 = 10;

#[derive(Clone, PartialEq, Debug)]
struct Folder {
    id: u64,
    up: u32, // the folder that it is in. NONE for the drive itself, and for one that is gone
    date: u32,
    name: Box<str>,
    files: Box<[u8]>, // each is: date (4 bytes), length of the name (2 bytes), name
}

pub struct Drive {
    root: String, // "C:\\"
    skip: String,
    journal: u64, // 0 when there is none
    next: i64,    // from here on the journal is new to us
    made: u32,
    folders: Vec<Folder>, // the first is the drive itself
}

/// A file or folder that was found.
#[derive(Clone, PartialEq, Debug)]
pub struct File {
    pub name: String,
    pub path: String,
    pub score: u32,
}

pub enum Job {
    Find(u32, String),
    Ready(Drive),
}

/// (number of the search this answers, what was found)
pub type Found = (u32, Vec<File>);

/// Minutes since 1601. A u32 has room for thousands of years of them.
fn minutes(t: i64) -> u32 {
    (t / 600_000_000).clamp(0, u32::MAX as i64) as u32
}

fn now() -> u32 {
    let t = unsafe { GetSystemTimeAsFileTime() };
    minutes((t.dwHighDateTime as i64) << 32 | t.dwLowDateTime as i64)
}

/// Folders that belong to programs rather than to the person. `mine` are more of them, from the settings.
fn skipped(name: &str, top: bool, mine: &str) -> bool {
    const ANY: [&str; 8] = ["node_modules", "site-packages", "miniconda3", "anaconda3", "__pycache__", "venv", "target", "appdata"];
    const TOP: [&str; 7] = ["windows", "programdata", "program files", "program files (x86)", "system volume information", "recovery", "perflogs"];
    let n = name.to_lowercase();
    n.starts_with(['.', '$']) || ANY.contains(&&*n) || top && TOP.contains(&&*n) || mine.split(',').any(|m| m.trim().to_lowercase() == n)
}

struct Handle(HANDLE);
impl Drop for Handle {
    fn drop(&mut self) {
        let _ = unsafe { CloseHandle(self.0) };
    }
}

const ALL: FILE_SHARE_MODE = FILE_SHARE_MODE(7);

fn open(path: &str) -> Option<Handle> {
    unsafe { CreateFileW(PCWSTR(wide(path).as_ptr()), FILE_LIST_DIRECTORY.0, ALL, None, OPEN_EXISTING, FILE_FLAG_BACKUP_SEMANTICS, None) }.ok().map(Handle)
}

/// Opens a folder by its number, which stays the same when it or one above it gets another name.
fn open_id(drive: &Handle, id: u64) -> Option<Handle> {
    let d = FILE_ID_DESCRIPTOR { dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32, Type: FileIdType, Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: id as i64 } };
    unsafe { OpenFileById(drive.0, &d, FILE_LIST_DIRECTORY.0, ALL, None, FILE_FLAG_BACKUP_SEMANTICS) }.ok().map(Handle)
}

fn id_of(h: &Handle) -> Option<u64> {
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(h.0, &mut i) }.ok()?;
    Some((i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64)
}

/// Folders (number, date, name) and files of a folder. None when it could not be read to its end.
type Inside = (Vec<(u64, u32, String)>, Vec<u8>);
fn list(h: &Handle, top: bool, mine: &str, buf: &mut [u64]) -> Option<Inside> {
    let (mut dirs, mut files) = (vec![], vec![]);
    let mut how = FileIdBothDirectoryRestartInfo;
    loop {
        if let Err(e) = unsafe { GetFileInformationByHandleEx(h.0, how, buf.as_mut_ptr().cast(), size_of_val(buf) as u32) } {
            return (e.code() == ERROR_NO_MORE_FILES.to_hresult() || e.code() == ERROR_FILE_NOT_FOUND.to_hresult()).then_some((dirs, files));
        }
        how = FileIdBothDirectoryInfo;
        let mut at = buf.as_ptr().cast::<u8>();
        loop {
            // Windows filled the buffer, and each record tells where the next one is.
            let i = unsafe { &*at.cast::<FILE_ID_BOTH_DIR_INFO>() };
            let name = String::from_utf16_lossy(unsafe { std::slice::from_raw_parts(std::ptr::addr_of!(i.FileName).cast::<u16>(), i.FileNameLength as usize / 2) });
            let is = |a: FILE_FLAGS_AND_ATTRIBUTES| i.FileAttributes & a.0 != 0;
            // A link to another place would show everything there twice. Folders of OneDrive are of that kind too, but no links.
            let link = is(FILE_ATTRIBUTE_REPARSE_POINT) && i.EaSize & 0x2000_0000 != 0;
            if name == "." || name == ".." || is(FILE_ATTRIBUTE_HIDDEN) {
            } else if is(FILE_ATTRIBUTE_DIRECTORY) {
                if !link && !skipped(&name, top, mine) {
                    dirs.push((i.FileId as u64, minutes(i.LastWriteTime), name));
                }
            } else if ![".lnk", ".pyc"].iter().any(|e| name.len() > 4 && name.as_bytes()[name.len() - 4..].eq_ignore_ascii_case(e.as_bytes())) {
                files.extend(minutes(i.LastWriteTime).to_le_bytes());
                files.extend((name.len() as u16).to_le_bytes());
                files.extend(name.as_bytes());
            }
            if i.NextEntryOffset == 0 {
                break;
            }
            at = unsafe { at.add(i.NextEntryOffset as usize) };
        }
    }
}

/// The files in a list of a folder: (date, name).
fn each(mut b: &[u8]) -> impl Iterator<Item = (u32, &[u8])> {
    std::iter::from_fn(move || {
        let (date, rest) = b.split_first_chunk::<4>()?;
        let (n, rest) = rest.split_first_chunk::<2>()?;
        let (name, rest) = rest.split_at_checked(u16::from_le_bytes(*n) as usize)?;
        b = rest;
        Some((u32::from_le_bytes(*date), name))
    })
}

/// (its number, the first entry that it still has, the next one that it will write)
fn journal(h: &Handle) -> Option<(u64, i64, i64)> {
    let mut j = USN_JOURNAL_DATA_V0::default();
    let mut n = 0;
    unsafe { DeviceIoControl(h.0, FSCTL_QUERY_USN_JOURNAL, None, 0, Some((&raw mut j).cast()), size_of_val(&j) as u32, Some(&mut n), None) }.ok()?;
    Some((j.UsnJournalID, j.FirstUsn, j.NextUsn))
}

/// The folders in which something changed since then, and where the journal goes on. Without administrator rights it does
/// not tell the names, but the folders are enough.
fn changed(h: &Handle, id: u64, from: i64, buf: &mut [u64]) -> Option<(HashSet<u64>, i64)> {
    let what = USN_REASON_FILE_CREATE | USN_REASON_FILE_DELETE | USN_REASON_RENAME_OLD_NAME | USN_REASON_RENAME_NEW_NAME | USN_REASON_DATA_EXTEND | USN_REASON_DATA_OVERWRITE | USN_REASON_DATA_TRUNCATION;
    let mut ask = READ_USN_JOURNAL_DATA_V0 { StartUsn: from, ReasonMask: what, UsnJournalID: id, ..Default::default() };
    let mut folders = HashSet::new();
    loop {
        keep_pace(&HURRY);
        let mut n = 0;
        unsafe { DeviceIoControl(h.0, FSCTL_READ_UNPRIVILEGED_USN_JOURNAL, Some((&raw const ask).cast()), size_of_val(&ask) as u32, Some(buf.as_mut_ptr().cast()), size_of_val(buf) as u32, Some(&mut n), None) }.ok()?;
        let n = n as usize;
        if n >= 8 {
            ask.StartUsn = buf[0] as i64;
        }
        if n <= 8 {
            return Some((folders, ask.StartUsn));
        }
        let mut at = 8;
        while at + size_of::<USN_RECORD_V2>() <= n {
            let r = unsafe { &*buf.as_ptr().cast::<u8>().add(at).cast::<USN_RECORD_V2>() };
            if r.MajorVersion != 2 || r.RecordLength == 0 {
                return None;
            }
            folders.insert(r.ParentFileReferenceNumber);
            at += r.RecordLength as usize;
        }
    }
}

impl Drive {
    /// Goes through the whole drive.
    fn walk(root: &str, skip: &str) -> Option<Self> {
        let h = open(root)?;
        // Read first, so nothing that changes while we walk is missed.
        let (journal, _, next) = journal(&h).unwrap_or_default();
        let top = Folder { id: id_of(&h)?, up: NONE, date: 0, name: "".into(), files: Default::default() };
        let mut d = Self { root: root.into(), skip: skip.into(), journal, next, made: now(), folders: vec![top] };
        d.look(&h, vec![0]);
        Some(d)
    }

    /// Looks into these folders again, and into all that are new in there.
    fn look(&mut self, drive: &Handle, mut todo: Vec<u32>) {
        let mut buf = vec![0u64; 8 << 10];
        let mut known: HashMap<u64, u32> = self.folders.iter().enumerate().map(|(i, f)| (f.id, i as u32)).collect();
        let mut inside: HashMap<u32, Vec<u32>> = HashMap::new();
        for (i, f) in self.folders.iter().enumerate().filter(|(_, f)| f.up != NONE) {
            inside.entry(f.up).or_default().push(i as u32);
        }
        while let Some(at) = todo.pop() {
            keep_pace(&HURRY);
            // One that is gone is missing in the folder above it, which changed too.
            let by_path = || if self.journal == 0 { open(&self.path(at)) } else { None };
            let Some((dirs, files)) = open_id(drive, self.folders[at as usize].id).or_else(by_path).and_then(|h| list(&h, at == 0, &self.skip, &mut buf)) else { continue };
            self.folders[at as usize].files = files.into();
            for f in inside.remove(&at).unwrap_or_default() {
                let f = &mut self.folders[f as usize];
                if f.up == at {
                    f.up = NONE; // until it turns up below, or in another folder
                }
            }
            for (id, date, name) in dirs {
                let i = *known.entry(id).or_insert_with(|| {
                    self.folders.push(Folder { id, up: at, date, name: "".into(), files: Default::default() });
                    todo.push(self.folders.len() as u32 - 1);
                    self.folders.len() as u32 - 1
                });
                let f = &mut self.folders[i as usize];
                (f.up, f.date) = (at, date);
                if *f.name != *name {
                    f.name = name.into();
                }
            }
        }
        self.tidy();
    }

    /// For each folder what `f` makes of it and of the same for the folder above. None for one that is gone.
    fn down<T: Clone>(&self, first: T, f: impl Fn(&T, &Folder) -> T) -> Vec<Option<T>> {
        let mut all: Vec<Option<Option<T>>> = vec![None; self.folders.len()];
        all[0] = Some(Some(first));
        let mut way = vec![];
        for i in 0..self.folders.len() {
            let mut at = i;
            while all[at].is_none() {
                way.push(at);
                match self.folders[at].up as usize {
                    up if up < all.len() && way.len() < 500 => at = up,
                    _ => {
                        all[at] = Some(None);
                        way.pop();
                    }
                }
            }
            while let Some(k) = way.pop() {
                let v = all[self.folders[k].up as usize].clone().flatten().map(|t| f(&t, &self.folders[k]));
                all[k] = Some(v);
            }
        }
        all.into_iter().map(Option::flatten).collect()
    }

    /// Forgets the folders that are gone.
    fn tidy(&mut self) {
        let there = self.down((), |_, _| ());
        if there.iter().all(Option::is_some) {
            return;
        }
        let mut n = 0;
        let new: Vec<u32> = there.iter().map(|t| if t.is_some() { n += 1; n - 1 } else { NONE }).collect();
        let mut i = 0;
        self.folders.retain(|_| {
            i += 1;
            there[i - 1].is_some()
        });
        for f in self.folders.iter_mut().filter(|f| f.up != NONE) {
            f.up = new[f.up as usize];
        }
    }

    /// Brings everything up to date from the journal. None when that is not possible, so somebody has to walk again.
    /// Else whether something was new.
    fn catch_up(&mut self) -> Option<bool> {
        let h = open(&self.root)?;
        let Some((id, first, _)) = journal(&h) else {
            return (self.journal == 0 && now().saturating_sub(self.made) < GOOD_FOR).then_some(false);
        };
        if id != self.journal || self.next < first {
            return None;
        }
        let (folders, next) = changed(&h, id, self.next, &mut vec![0u64; 8 << 10])?;
        let todo: Vec<u32> = (0..).zip(&self.folders).filter(|(_, f)| folders.contains(&f.id)).map(|(i, _)| i).collect();
        let new = next != self.next;
        self.next = next;
        if !todo.is_empty() {
            self.look(&h, todo);
        }
        Some(new)
    }

    fn write(&self) -> Vec<u8> {
        let mut b = HEAD.to_vec();
        let mut put = |x: &[u8]| {
            b.extend((x.len() as u32).to_le_bytes());
            b.extend(x);
        };
        put(self.root.as_bytes());
        put(self.skip.as_bytes());
        put(&[&self.journal.to_le_bytes()[..], &self.next.to_le_bytes(), &self.made.to_le_bytes()].concat());
        for f in &self.folders {
            put(&[&f.id.to_le_bytes()[..], &f.up.to_le_bytes(), &f.date.to_le_bytes(), f.name.as_bytes()].concat());
            put(&f.files);
        }
        b
    }

    fn read(b: &[u8]) -> Option<Self> {
        let mut b = b.strip_prefix(HEAD)?;
        let mut get = || {
            let (n, rest) = b.split_first_chunk::<4>()?;
            let (x, rest) = rest.split_at_checked(u32::from_le_bytes(*n) as usize)?;
            b = rest;
            Some(x)
        };
        let text = |x: &[u8]| String::from_utf8(x.into()).ok();
        let (root, skip, k) = (text(get()?)?, text(get()?)?, get()?);
        let mut d = Self { root, skip, journal: u64::from_le_bytes(*k.get(..8)?.as_array()?), next: i64::from_le_bytes(*k.get(8..16)?.as_array()?), made: u32::from_le_bytes(*k.get(16..20)?.as_array()?), folders: vec![] };
        while let Some(f) = get() {
            let files = get()?.into();
            d.folders.push(Folder { id: u64::from_le_bytes(*f.get(..8)?.as_array()?), up: u32::from_le_bytes(*f.get(8..12)?.as_array()?), date: u32::from_le_bytes(*f.get(12..16)?.as_array()?), name: text(&f[16..])?.into(), files });
        }
        (!d.folders.is_empty() && b.is_empty()).then_some(d)
    }

    fn file(root: &str) -> PathBuf {
        cfg::dir().join("files").join(format!("{}.list", root.chars().next().unwrap_or('_')))
    }

    /// The list from the last time, if it was made for the same settings.
    fn load(root: &str, skip: &str) -> Option<Self> {
        Self::read(&std::fs::read(Self::file(root)).ok()?).filter(|d| d.root == root && d.skip == skip)
    }

    fn save(&self) {
        let to = Self::file(&self.root);
        let part = to.with_extension("part");
        let _ = std::fs::create_dir_all(cfg::dir().join("files"));
        if std::fs::write(&part, self.write()).is_ok() {
            let _ = std::fs::rename(part, to);
        }
    }

    fn path(&self, mut at: u32) -> String {
        let mut names = vec![];
        while at != 0 && names.len() < 500 {
            let f = &self.folders[at as usize];
            names.push(&*f.name);
            at = f.up;
        }
        names.reverse();
        self.root.clone() + &names.join("\\")
    }

    /// Adds the best matches to `best`, which stays sorted and never gets longer than `most`.
    fn find(&self, q: &Query, most: usize, best: &mut Vec<File>) {
        let mut low = vec![];
        let above = self.down((0u8, 0u32), |up, f| (up.0 | q.words_in(f.name.as_bytes(), &mut vec![]), up.1 + 1));
        for (at, f) in (0u32..).zip(&self.folders) {
            let Some((mask, deep)) = above[at as usize] else { continue };
            let mut take = |name: &[u8], outside: u8, date: u32, deep: u32, is_file: bool| {
                let here = q.words_in(name, &mut low);
                if here == 0 || here | outside != q.all {
                    return;
                }
                let score = q.score(&low, here, date, deep);
                if best.len() == most && best[most - 1].score >= score {
                    return;
                }
                let (name, mut path) = (String::from_utf8_lossy(name).into_owned(), self.path(at));
                if is_file {
                    path = format!("{}\\{name}", path.trim_end_matches('\\'));
                }
                best.insert(best.partition_point(|b| b.score >= score), File { name, path, score });
                best.truncate(most);
            };
            if at != 0 {
                let outside = above[f.up as usize].map_or(0, |a| a.0);
                take(f.name.as_bytes(), outside, f.date, deep.saturating_sub(1), false);
            }
            each(&f.files).for_each(|(date, name)| take(name, mask, date, deep, true));
        }
    }
}

/// What was typed. Every word has to be in the name, or in the name of a folder around it, but one at least in the name.
struct Query {
    whole: Vec<u8>,
    words: Vec<Vec<u8>>,
    all: u8,
    now: u32,
}

impl Query {
    fn new(typed: &str, now: u32) -> Option<Self> {
        let whole = typed.trim().to_lowercase();
        let words: Vec<Vec<u8>> = whole.split_whitespace().take(8).map(|w| w.as_bytes().into()).collect();
        (!words.is_empty()).then(|| Self { whole: whole.into(), all: (0..words.len()).fold(0, |a, i| a | 1 << i), words, now })
    }

    /// Which words are in this name. `low` gets the name in small letters.
    fn words_in(&self, name: &[u8], low: &mut Vec<u8>) -> u8 {
        low.clear();
        if name.is_ascii() {
            low.extend_from_slice(name);
            low.make_ascii_lowercase();
        } else {
            low.extend(String::from_utf8_lossy(name).to_lowercase().as_bytes());
        }
        self.words.iter().enumerate().fold(0, |a, (i, w)| a | (place(low, w).is_some() as u8) << i)
    }

    /// How well it fits: the name itself first, then what is new, short and not deep down.
    fn score(&self, low: &[u8], here: u8, date: u32, deep: u32) -> u32 {
        let stem = low.iter().rposition(|c| *c == b'.').map_or(low, |i| &low[..i]);
        let fits = if here != self.all {
            200
        } else if low == self.whole || stem == self.whole {
            900
        } else if low.starts_with(&self.whole) {
            700
        } else if self.words.iter().all(|w| starts_a_word(low, w)) {
            550
        } else {
            350
        };
        let days = self.now.saturating_sub(date) / 1440;
        fits + 150 * 30 / (30 + days) + 40u32.saturating_sub(low.len() as u32) + 30 - (deep * 3).min(30)
    }
}

/// Where `w` is in `s` for the first time.
fn place(s: &[u8], w: &[u8]) -> Option<usize> {
    let (first, last) = (*w.first()?, s.len().checked_sub(w.len())?);
    (0..=last).find(|&i| s[i] == first && s[i..].starts_with(w))
}

fn starts_a_word(s: &[u8], w: &[u8]) -> bool {
    let mut at = 0;
    while let Some(i) = place(&s[at..], w) {
        if at + i == 0 || s[at + i - 1].is_ascii() && !s[at + i - 1].is_ascii_alphanumeric() {
            return true;
        }
        at += i + 1;
    }
    false
}

fn search(drives: &[Drive], typed: &str, most: usize) -> Vec<File> {
    let mut best = vec![];
    if let Some(q) = Query::new(typed, now()) {
        drives.iter().for_each(|d| d.find(&q, most, &mut best));
    }
    best
}

/// The drives that are built in.
fn roots() -> Vec<String> {
    let all = unsafe { GetLogicalDrives() };
    (0..26).filter(|i| all >> i & 1 != 0).map(|i| format!("{}:\\", (b'A' + i) as char)).filter(|r| unsafe { GetDriveTypeW(PCWSTR(wide(r).as_ptr())) } == 3).collect()
}

static HURRY: AtomicBool = AtomicBool::new(false);
thread_local!(static CALM: Cell<bool> = const { Cell::new(false) });

fn calm_down() {
    CALM.set(unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_BEGIN) }.is_ok());
}

fn keep_pace(hurry: &AtomicBool) {
    if CALM.get() && hurry.load(Ordering::Relaxed) {
        CALM.set(false);
        let _ = unsafe { SetThreadPriority(GetCurrentThread(), THREAD_MODE_BACKGROUND_END) };
    }
}

#[derive(Clone, Copy, PartialEq)]
pub enum Effort {
    Calm,
    Full,
}

fn can_wait(effort: Effort, known: Option<&Drive>) -> bool {
    effort == Effort::Calm && known.is_some_and(|d| d.journal == 0)
}

/// Brings the lists of all drives up to date, and hands each over as soon as it is.
pub fn refresh(skip: &str, effort: Effort, ready: impl Fn(Drive) + Sync) {
    static ONE: Mutex<()> = Mutex::new(());
    HURRY.store(effort == Effort::Full, Ordering::Relaxed);
    let _one = ONE.lock().unwrap_or_else(|e| e.into_inner());
    std::thread::scope(|s| {
        for root in roots() {
            let ready = &ready;
            s.spawn(move || {
                if effort == Effort::Calm {
                    calm_down();
                }
                let known = Drive::load(&root, skip);
                if can_wait(effort, known.as_ref()) {
                    return;
                }
                let known = known.and_then(|mut d| d.catch_up().map(|new| (d, new)));
                if let Some((d, new)) = known.or_else(|| Drive::walk(&root, skip).map(|d| (d, true))) {
                    if new {
                        d.save();
                    }
                    ready(d);
                }
            });
        }
    });
}

/// Answers searches until the search box closes. Runs on its own thread. The lists from the last time answer at once, and
/// again when they are up to date.
pub fn worker(jobs: Receiver<Job>, me: Sender<Job>, skip: String, to: isize, msg: u32) {
    let mut drives: Vec<Drive> = roots().iter().filter_map(|r| Drive::load(r, &skip)).collect();
    std::thread::spawn(move || {
        refresh(&skip, Effort::Full, |d| {
            let _ = me.send(Job::Ready(d));
        })
    });
    let (mut asked, mut told) = (None, None);
    while let Ok(job) = jobs.recv() {
        for job in std::iter::once(job).chain(jobs.try_iter()) {
            match job {
                Job::Find(n, q) => asked = Some((n, q)), // only the latest text matters
                Job::Ready(d) => {
                    drives.retain(|x| x.root != d.root);
                    drives.push(d);
                }
            }
        }
        let Some((n, q)) = &asked else { continue };
        let answer: Found = (*n, search(&drives, q, 9));
        if told.as_ref() == Some(&answer) {
            continue;
        }
        told = Some(answer.clone());
        let p = Box::into_raw(Box::new(answer));
        if unsafe { PostMessageW(Some(HWND(to as *mut _)), msg, WPARAM(0), LPARAM(p as isize)) }.is_err() {
            drop(unsafe { Box::from_raw(p) });
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::{fs, time::Instant};

    #[test]
    fn a_drive_without_a_journal_is_not_read_again_at_every_start() {
        let drive = |journal| Drive { root: "X:\\".into(), skip: "".into(), journal, next: 0, made: 0, folders: vec![] };
        assert!(can_wait(Effort::Calm, Some(&drive(0))), "its journal cannot run out, and its list would be old again in ten minutes");
        assert!(!can_wait(Effort::Calm, Some(&drive(7))), "the journal only goes back so far");
        assert!(!can_wait(Effort::Calm, None), "the first search would find nothing");
        assert!(!can_wait(Effort::Full, Some(&drive(0))), "somebody searches");
    }

    #[test]
    fn a_calm_look_hurries_when_somebody_searches() {
        std::thread::spawn(|| {
            let hurry = AtomicBool::new(false);
            let now = || unsafe { GetThreadPriority(GetCurrentThread()) };
            keep_pace(&hurry);
            assert_eq!(now(), THREAD_PRIORITY_NORMAL.0, "a search is never slowed down");
            calm_down();
            keep_pace(&hurry);
            assert!(now() < THREAD_PRIORITY_LOWEST.0, "{}", now());
            hurry.store(true, Ordering::Relaxed);
            keep_pace(&hurry);
            assert_eq!(now(), THREAD_PRIORITY_NORMAL.0);
        })
        .join()
        .unwrap();
    }

    struct Temp(PathBuf);
    impl Temp {
        fn new(name: &str) -> Self {
            let p = std::env::temp_dir().join(format!("lumra-{name}-{}", std::process::id()));
            fs::create_dir_all(&p).unwrap();
            Self(p)
        }
        fn put(&self, name: &str) {
            let p = self.0.join(name);
            fs::create_dir_all(p.parent().unwrap()).unwrap();
            fs::write(p, "x").unwrap();
        }
        fn root(&self) -> String {
            self.0.to_str().unwrap().to_string() + "\\"
        }
    }
    impl Drop for Temp {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    /// What is found, without the way to our folder.
    fn found(d: &Drive, typed: &str) -> Vec<String> {
        let mut v: Vec<_> = search(std::slice::from_ref(d), typed, 9).iter().map(|f| f.path.strip_prefix(&d.root).unwrap().to_string()).collect();
        v.sort();
        v
    }

    #[test]
    fn everything_is_found_except_what_belongs_to_programs() {
        let t = Temp::new("walk");
        for f in ["School\\Report 2026.docx", "School\\Maths\\graph.pdf", "R\u{c9}SUM\u{c9}.txt", "a\\node_modules\\report.js", ".git\\report", "Mine\\report.txt", "report.lnk"] {
            t.put(f);
        }
        let d = Drive::walk(&t.root(), "other, MINE").unwrap();
        assert_eq!(found(&d, "report"), ["School\\Report 2026.docx"]);
        assert_eq!(found(&d, "2026 REP"), ["School\\Report 2026.docx"]); // any order, any case
        assert_eq!(found(&d, ".pdf"), ["School\\Maths\\graph.pdf"]);
        assert_eq!(found(&d, "school graph"), ["School\\Maths\\graph.pdf"]); // one word is a folder
        assert_eq!(found(&d, "school"), ["School"]);
        assert_eq!(found(&d, "r\u{e9}sum\u{e9}"), ["R\u{c9}SUM\u{c9}.txt"]);
        assert!(found(&d, "graph nothing").is_empty() && found(&d, "  ").is_empty());
    }

    #[test]
    fn it_notices_what_changes() {
        let t = Temp::new("journal");
        for f in ["one\\first.txt", "one\\deep\\under.txt", "two\\second.txt"] {
            t.put(f);
        }
        let mut d = Drive::walk(&t.root(), "").unwrap();
        if d.journal == 0 {
            return; // this drive has none
        }
        t.put("one\\third.txt");
        t.put("new\\in\\fourth.txt");
        fs::remove_file(t.0.join("two\\second.txt")).unwrap();
        fs::rename(t.0.join("one\\deep"), t.0.join("two\\moved")).unwrap();
        assert_eq!(d.catch_up(), Some(true));
        assert_eq!(found(&d, "txt"), ["new\\in\\fourth.txt", "one\\first.txt", "one\\third.txt", "two\\moved\\under.txt"]);
        // A folder that gets another name keeps what is in it, and one that goes takes everything along.
        fs::rename(t.0.join("two"), t.0.join("zwei")).unwrap();
        fs::remove_dir_all(t.0.join("one")).unwrap();
        assert_eq!(d.catch_up(), Some(true));
        assert_eq!(found(&d, "txt"), ["new\\in\\fourth.txt", "zwei\\moved\\under.txt"]);
        let mut again = Drive::walk(&t.root(), "").unwrap();
        assert_eq!(again.folders.len(), d.folders.len());
        again.next = 1; // the journal does not go back so far
        assert_eq!(again.catch_up(), None);
    }

    #[test]
    fn a_drive_that_opens_no_folder_by_its_number_is_read_by_path() {
        let t = Temp::new("path");
        t.put("School\\Maths\\graph.pdf");
        let mut d = Drive::walk(&t.root(), "").unwrap();
        for f in &mut d.folders {
            f.id = u64::MAX;
        }
        let maths = d.folders.iter().position(|f| &*f.name == "Maths").unwrap() as u32;
        let drive = open(&t.root()).unwrap();
        t.put("School\\Maths\\new.pdf");
        d.journal = 1;
        d.look(&drive, vec![maths]);
        assert_eq!(found(&d, "pdf"), ["School\\Maths\\graph.pdf"]);
        d.journal = 0;
        d.look(&drive, vec![maths]);
        assert_eq!(found(&d, "pdf"), ["School\\Maths\\graph.pdf", "School\\Maths\\new.pdf"]);
    }

    #[test]
    fn a_list_comes_back_as_it_was_and_a_broken_one_does_not() {
        let t = Temp::new("list");
        t.put("a\\b\\c.txt");
        let d = Drive::walk(&t.root(), "x").unwrap();
        let b = d.write();
        let e = Drive::read(&b).unwrap();
        assert!(e.folders == d.folders && (e.root, e.skip, e.journal, e.next, e.made) == (d.root, d.skip, d.journal, d.next, d.made));
        assert!((0..b.len()).filter(|n| Drive::read(&b[..*n]).is_some_and(|x| x.folders.len() == e.folders.len())).count() == 0);
        assert!(Drive::read(b"").is_none() && Drive::read(b"something else").is_none());
    }

    #[test]
    fn better_names_come_first() {
        let q = Query::new("report", 1_000_000).unwrap();
        let s = |name: &str, date| q.score(name.as_bytes(), q.words_in(name.as_bytes(), &mut vec![]), date, 3);
        assert!(s("report.docx", 0) > s("report 2.docx", 1_000_000));
        assert!(s("report 2.docx", 0) > s("my report.docx", 1_000_000));
        assert!(s("my report.docx", 0) > s("unreported.docx", 1_000_000));
        assert!(s("report 1.docx", 900_000) > s("report 2.docx", 100_000)); // else the newer one
    }

    /// How long everything takes on this PC. Only prints numbers: cargo test --release how_fast -- --ignored --nocapture
    #[test]
    #[ignore]
    fn how_fast() {
        let mut all = vec![];
        for r in roots() {
            let t = Instant::now();
            let mut d = Drive::walk(&r, "").unwrap();
            let walked = t.elapsed();
            let t = Instant::now();
            let b = d.write();
            let e = Drive::read(&b).unwrap();
            let read = t.elapsed();
            assert!(e.folders == d.folders);
            let t = Instant::now();
            let new = d.catch_up();
            let n: usize = d.folders.iter().map(|f| each(&f.files).count()).sum();
            println!("{r} {} folders, {n} files, walked in {walked:.0?}, list {} KB, written and read in {read:.1?}, caught up {new:?} in {:.1?}", d.folders.len(), b.len() / 1024, t.elapsed());
            all.push(d);
        }
        for q in ["re", "report", "readme", ".pdf", "school report", "zzzzzz"] {
            let t = Instant::now();
            let n = (0..10).map(|_| search(&all, q, 9).len()).max().unwrap();
            println!("\"{q}\": {n} shown, {:.1?}", t.elapsed() / 10);
        }
    }
}
