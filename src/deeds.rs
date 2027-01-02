//! Everything Files does to files goes through here: first a plan that can be checked without the disk, then Windows itself
//! carries it out (IFileOperation), with its own questions and progress. Nothing is ever deleted for good.
use crate::{
    cfg::{self, Cfg},
    files::{self, inside, same},
    win::wide,
};
use std::{
    cell::{Cell, RefCell},
    collections::HashSet,
    ffi::{OsStr, OsString},
    os::windows::fs::MetadataExt,
    path::{Path, PathBuf},
    rc::Rc,
};
use windows::{
    Win32::{
        Foundation::*,
        Storage::FileSystem::*,
        System::{Com::*, DataExchange::*, Memory::*, Ole::*},
        UI::{Shell::*, WindowsAndMessaging::*},
    },
    core::*,
};

/// A file or folder as it was when the user chose it.
#[derive(Clone, Debug, PartialEq)]
pub struct Thing {
    pub path: PathBuf,
    pub dir: bool,
    pub born: u64, // when it was made: another file can take its name, but not this
}

impl Thing {
    pub fn at(path: PathBuf) -> Option<Self> {
        look(&path).map(|(dir, born)| Self { path, dir, born })
    }
}

/// What is at a place now: whether it is a folder, and when it was made.
pub fn look(p: &Path) -> Option<(bool, u64)> {
    let m = std::fs::symlink_metadata(p).ok()?;
    Some((m.file_attributes() & FILE_ATTRIBUTE_DIRECTORY.0 != 0, m.creation_time()))
}

#[derive(Clone, Debug, PartialEq)]
pub enum What {
    Copy(PathBuf),
    Move(PathBuf),
    /// Into the Recycle Bin, or not at all.
    Bin,
    Rename(OsString),
    /// A new folder in this one.
    Folder(PathBuf),
    /// Each thing goes back to exactly this place.
    Home(Vec<PathBuf>),
    /// Back out of the Recycle Bin. These are Windows' own names for the things in it.
    Restore(Vec<PathBuf>), // where the files lie in the Recycle Bin
}

#[derive(Clone, Debug, PartialEq)]
pub struct Plan {
    pub what: What,
    pub things: Vec<Thing>,
}

/// One step for Windows.
#[derive(Clone, Debug, PartialEq)]
pub enum Act {
    Copy { from: PathBuf, to: PathBuf, name: Option<OsString> },
    Move { from: PathBuf, to: PathBuf, name: Option<OsString> },
    Bin(PathBuf),
    Rename { from: PathBuf, name: OsString },
    Folder { to: PathBuf, name: OsString },
    Restore(PathBuf),
}

/// Why nothing is done.
#[derive(Clone, Debug, PartialEq)]
pub enum No {
    Nothing, // there is nothing to do, so there is nothing to say
    Changed(String),
    NoFolder,
    Itself(String),
    Kept(String),
    Name(&'static str),
}

impl No {
    pub fn text(&self) -> String {
        match self {
            No::Nothing => String::new(),
            No::Changed(n) => format!("“{n}” has changed or is gone, so nothing was done."),
            No::NoFolder => "The folder it should go to is not there any more.".into(),
            No::Itself(n) => format!("“{n}” cannot be put into itself."),
            No::Kept(n) => format!("Windows needs “{n}” where it is."),
            No::Name(t) => (*t).into(),
        }
    }
}

fn said(p: &Path) -> String {
    p.file_name().map_or_else(|| p.display().to_string(), |n| n.to_string_lossy().into_owned())
}

/// A name as Windows takes it, or what is wrong with it.
pub fn good_name(s: &str) -> std::result::Result<OsString, &'static str> {
    let s = s.trim();
    let base = s.split('.').next().unwrap_or("").trim_end().to_uppercase();
    let numbered = |k: &str| base.strip_prefix(k).is_some_and(|n| n.chars().count() == 1 && n.chars().all(|c| c.is_ascii_digit() || "¹²³".contains(c)));
    if s.is_empty() {
        Err("A name is needed.")
    } else if s.chars().any(|c| c.is_control() || "\\/:*?\"<>|".contains(c)) {
        Err("A name cannot have any of these in it:  \\ / : * ? \" < > |")
    } else if s.ends_with('.') {
        Err("A name cannot end with a dot.")
    } else if ["CON", "PRN", "AUX", "NUL", "CONIN$", "CONOUT$"].contains(&base.as_str()) || numbered("COM") || numbered("LPT") {
        Err("Windows keeps this name for itself.")
    } else if s.encode_utf16().count() > 255 {
        Err("This name is too long.")
    } else {
        Ok(s.into())
    }
}

/// "Letter copy.txt", then "Letter copy 2.txt": the first one that is not taken.
fn copy_name(name: &OsStr, dir: bool, taken: &dyn Fn(&OsStr) -> bool) -> OsString {
    let p = Path::new(name);
    let (stem, end) = if dir { (name, None) } else { (p.file_stem().unwrap_or(name), p.extension()) };
    // A copy of a copy counts on.
    let s = stem.to_string_lossy();
    let base = s.rsplit_once(" copy").filter(|(_, n)| n.is_empty() || n.strip_prefix(' ').is_some_and(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))).map_or(stem.to_os_string(), |(b, _)| b.into());
    numbered(&base, " copy", end, taken)
}

fn numbered(base: &OsStr, word: &str, end: Option<&OsStr>, taken: &dyn Fn(&OsStr) -> bool) -> OsString {
    let mut n = 1;
    loop {
        let mut s = base.to_os_string();
        s.push(word);
        if n > 1 {
            s.push(format!(" {n}"));
        }
        if let Some(e) = end {
            s.push(".");
            s.push(e);
        }
        if !taken(&s) {
            return s;
        }
        n += 1;
    }
}

/// Folders that Windows or the user's account would miss, and everything that holds one of them.
fn needed(p: &Path, known: &[PathBuf]) -> bool {
    p.parent().is_none() || known.iter().any(|k| same(k, p) || inside(k, p))
}

fn known() -> Vec<PathBuf> {
    let all = [
        FOLDERID_Profile, FOLDERID_Desktop, FOLDERID_Documents, FOLDERID_Downloads, FOLDERID_Pictures, FOLDERID_Music, FOLDERID_Videos, FOLDERID_SkyDrive, FOLDERID_RoamingAppData, FOLDERID_LocalAppData, FOLDERID_Public,
        FOLDERID_ProgramData, FOLDERID_Windows, FOLDERID_System, FOLDERID_ProgramFiles, FOLDERID_ProgramFilesX86,
    ];
    all.iter().filter_map(files::known).collect()
}

impl Plan {
    /// The steps, if everything is still as it was when the user chose it. `look` tells what is at a place.
    pub fn acts(&self, look: &dyn Fn(&Path) -> Option<(bool, u64)>, known: &[PathBuf]) -> std::result::Result<Vec<Act>, No> {
        if let What::Folder(to) = &self.what {
            if !look(to).is_some_and(|f| f.0) {
                return Err(No::NoFolder);
            }
            return Ok(vec![Act::Folder { to: to.clone(), name: numbered(OsStr::new("untitled folder"), "", None, &|n| look(&to.join(n)).is_some()) }]);
        }
        if let What::Restore(ids) = &self.what {
            return if ids.is_empty() { Err(No::Nothing) } else { Ok(ids.iter().cloned().map(Act::Restore).collect()) };
        }
        if self.things.is_empty() {
            return Err(No::Nothing);
        }
        for t in &self.things {
            let whole = t.path.is_absolute() && !t.path.components().any(|c| c.as_os_str() == "..");
            if !whole || look(&t.path) != Some((t.dir, t.born)) {
                return Err(No::Changed(said(&t.path)));
            }
            if !matches!(self.what, What::Copy(_)) && needed(&t.path, known) {
                return Err(No::Kept(said(&t.path)));
            }
        }
        let into = |to: &Path| {
            if !look(to).is_some_and(|f| f.0) {
                return Err(No::NoFolder);
            }
            self.things.iter().find(|t| t.dir && (same(&t.path, to) || inside(to, &t.path))).map_or(Ok(()), |t| Err(No::Itself(said(&t.path))))
        };
        let here = |t: &Thing, to: &Path| t.path.parent().is_some_and(|p| same(p, to));
        let from = |t: &Thing| t.path.clone();
        let acts: Vec<Act> = match &self.what {
            What::Copy(to) => {
                into(to)?;
                let mut new: HashSet<OsString> = HashSet::new(); // two things must not get the same new name
                let mut one = |t: &Thing| {
                    let name = here(t, to).then(|| copy_name(t.path.file_name().unwrap_or_default(), t.dir, &|n| new.contains(n) || look(&to.join(n)).is_some()));
                    new.extend(name.clone());
                    Act::Copy { from: from(t), to: to.clone(), name }
                };
                self.things.iter().map(&mut one).collect()
            }
            What::Move(to) => {
                into(to)?;
                self.things.iter().filter(|t| !here(t, to)).map(|t| Act::Move { from: from(t), to: to.clone(), name: None }).collect()
            }
            What::Bin => self.things.iter().map(|t| Act::Bin(from(t))).collect(),
            What::Rename(new) => {
                let new = good_name(&new.to_string_lossy()).map_err(No::Name)?;
                self.things.iter().take(1).filter(|t| t.path.file_name() != Some(&new)).map(|t| Act::Rename { from: from(t), name: new.clone() }).collect()
            }
            What::Home(to) => {
                let one = |(t, to): (&Thing, &PathBuf)| {
                    let (dir, name) = (to.parent()?, to.file_name()?.to_os_string());
                    if !look(dir).is_some_and(|f| f.0) {
                        return None;
                    }
                    Some(if here(t, dir) { Act::Rename { from: from(t), name } } else { Act::Move { from: from(t), to: dir.into(), name: Some(name) } })
                };
                self.things.iter().zip(to).map(one).collect::<Option<_>>().ok_or(No::NoFolder)?
            }
            What::Folder(_) | What::Restore(_) => unreachable!("done above"),
        };
        if acts.is_empty() { Err(No::Nothing) } else { Ok(acts) }
    }
}

/// What became of one step.
#[derive(Clone, Debug, PartialEq, Default)]
pub struct Did {
    from: PathBuf,
    now: Option<Thing>,  // where it is now
    bin: Option<PathBuf>, // or where its file lies in the Recycle Bin
}

#[derive(Clone, Debug, PartialEq)]
pub struct Undo {
    pub name: &'static str,
    pub plan: Plan,
}

/// How to take back what was done. Things that took the place of others, or were put into a folder that was there before,
/// are left alone: `old` are the places that were taken already.
fn undo(what: &What, did: &[Did], old: &HashSet<PathBuf>) -> Option<Undo> {
    let new = |d: &&Did| d.now.as_ref().is_some_and(|t| !old.iter().any(|o| same(o, &t.path)));
    let things = || did.iter().filter(new).filter_map(|d| d.now.clone()).collect::<Vec<_>>();
    let homes = || What::Home(did.iter().filter(new).map(|d| d.from.clone()).collect());
    let (name, what, things) = match what {
        What::Copy(_) => ("Copy", What::Bin, things()),
        What::Folder(_) => ("New Folder", What::Bin, things()),
        What::Move(_) => ("Move", homes(), things()),
        // The new name can differ from the old one only in large and small letters.
        What::Rename(_) => ("Rename", What::Home(did.iter().map(|d| d.from.clone()).collect()), did.iter().filter_map(|d| d.now.clone()).collect()),
        What::Bin => {
            let ids: Vec<_> = did.iter().filter_map(|d| d.bin.clone()).collect();
            return (!ids.is_empty()).then_some(Undo { name: "Move to Trash", plan: Plan { what: What::Restore(ids), things: vec![] } });
        }
        What::Home(_) | What::Restore(_) => return None,
    };
    (!things.is_empty()).then_some(Undo { name, plan: Plan { what, things } })
}

/// The answer to the window.
#[derive(Default, Debug)]
pub struct Done {
    pub made: Vec<PathBuf>,
    pub undo: Option<Undo>,
    pub trouble: Option<String>,
    pub cut: bool, // it came from the clipboard, where it now is of no use
    pub folder: bool, // it is a new folder, and wants a name
}

fn path_of(i: &IShellItem) -> Option<PathBuf> {
    unsafe {
        let p = i.GetDisplayName(SIGDN_FILESYSPATH).ok()?;
        let s = p.to_hstring().to_os_string();
        CoTaskMemFree(Some(p.0.cast()));
        Some(s.into())
    }
}

/// Listens to Windows while it works.
#[implement(IFileOperationProgressSink)]
struct Sink {
    asked: HashSet<PathBuf>, // what we asked for. Windows also tells about everything inside these
    bin: bool,
    did: Rc<RefCell<Vec<Did>>>,
    refused: Rc<Cell<bool>>,
}

impl Sink {
    fn note(&self, from: Ref<IShellItem>, r: HRESULT, new: Ref<IShellItem>) {
        let from = from.as_ref().and_then(path_of).unwrap_or_default();
        if r.is_ok() && self.asked.contains(&from) {
            let now = new.as_ref().and_then(path_of).and_then(Thing::at);
            self.did.borrow_mut().push(Did { from, now, bin: None });
        }
    }
}

impl IFileOperationProgressSink_Impl for Sink_Impl {
    fn StartOperations(&self) -> Result<()> { Ok(()) }
    fn FinishOperations(&self, _: HRESULT) -> Result<()> { Ok(()) }
    fn PreRenameItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostRenameItem(&self, _: u32, i: Ref<IShellItem>, _: &PCWSTR, r: HRESULT, new: Ref<IShellItem>) -> Result<()> { self.note(i, r, new); Ok(()) }
    fn PreMoveItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostMoveItem(&self, _: u32, i: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, r: HRESULT, new: Ref<IShellItem>) -> Result<()> { self.note(i, r, new); Ok(()) }
    fn PreCopyItem(&self, _: u32, _: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostCopyItem(&self, _: u32, i: Ref<IShellItem>, _: Ref<IShellItem>, _: &PCWSTR, r: HRESULT, new: Ref<IShellItem>) -> Result<()> { self.note(i, r, new); Ok(()) }
    fn PreDeleteItem(&self, flags: u32, _: Ref<IShellItem>) -> Result<()> {
        // Without this flag Windows would delete it for good, for example on a stick, which has no Recycle Bin.
        if self.bin && flags & TSF_DELETE_RECYCLE_IF_POSSIBLE.0 as u32 == 0 {
            self.refused.set(true);
            return Err(E_ABORT.into());
        }
        Ok(())
    }
    fn PostDeleteItem(&self, _: u32, i: Ref<IShellItem>, r: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        let from = i.as_ref().and_then(path_of).unwrap_or_default();
        if let (true, true, Some(new)) = (self.bin && r.is_ok(), self.asked.contains(&from), new.as_ref()) {
            self.did.borrow_mut().push(Did { from, now: None, bin: path_of(new) });
        }
        Ok(())
    }
    fn PreNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR) -> Result<()> { Ok(()) }
    fn PostNewItem(&self, _: u32, _: Ref<IShellItem>, _: &PCWSTR, _: &PCWSTR, _: u32, r: HRESULT, new: Ref<IShellItem>) -> Result<()> {
        if let (true, Some(p)) = (r.is_ok(), new.as_ref().and_then(path_of)) {
            self.did.borrow_mut().push(Did { from: PathBuf::new(), now: Thing::at(p), bin: None });
        }
        Ok(())
    }
    fn UpdateProgress(&self, _: u32, _: u32) -> Result<()> { Ok(()) }
    fn ResetTimer(&self) -> Result<()> { Ok(()) }
    fn PauseTimer(&self) -> Result<()> { Ok(()) }
    fn ResumeTimer(&self) -> Result<()> { Ok(()) }
}

fn item(p: &Path) -> Result<IShellItem> {
    unsafe { SHCreateItemFromParsingName(&HSTRING::from(p), None) }
}

/// The things in the Recycle Bin whose files lie at these places. After a delete Windows only tells about the file itself
/// (C:\$Recycle.Bin\...\$R1234.txt), and that knows nothing about where it came from. Its place in the bin does.
fn in_bin(places: &[PathBuf]) -> Result<Vec<IShellItem>> {
    let mut found = vec![];
    unsafe {
        let bin: IShellItem = SHGetKnownFolderItem(&FOLDERID_RecycleBinFolder, KF_FLAG_DEFAULT, None)?;
        let all: IEnumShellItems = bin.BindToHandler(None, &BHID_EnumItems)?;
        while found.len() < places.len() {
            let mut one = [None];
            let _ = all.Next(&mut one, None);
            let Some(i) = one[0].take() else { break };
            if path_of(&i).is_some_and(|p| places.iter().any(|q| same(&p, q))) {
                found.push(i);
            }
        }
    }
    Ok(found)
}

/// Takes one thing out of the Recycle Bin, back to where it was.
fn restore(i: &IShellItem, owner: HWND, quiet: bool) -> Result<()> {
    unsafe {
        let m: IContextMenu = i.BindToHandler(None, &BHID_SFUIObject)?;
        let silent = if quiet { SEE_MASK_FLAG_NO_UI } else { 0 };
        // The menu is never shown, but without filling it Windows can answer that the parameter is incorrect.
        let menu = CreatePopupMenu()?;
        let r = m.QueryContextMenu(menu, 0, 1, 0x7fff, CMF_NORMAL).ok().and_then(|_| m.InvokeCommand(&CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, fMask: SEE_MASK_NOASYNC | silent, hwnd: owner, lpVerb: s!("undelete"), nShow: SW_SHOWNORMAL.0, ..Default::default() }));
        let _ = DestroyMenu(menu);
        r
    }
}

/// Lets Windows do all steps. `quiet` is for tests: no window, and a name that is taken stops everything.
fn perform(what: &What, acts: &[Act], owner: HWND, quiet: bool) -> Done {
    let taken: HashSet<PathBuf> = acts
        .iter()
        .filter_map(|a| match a {
            Act::Copy { from, to, name } | Act::Move { from, to, name } => Some(to.join(name.as_deref().or(from.file_name())?)),
            Act::Rename { from, name } => Some(from.with_file_name(name)),
            _ => None,
        })
        .filter(|p| look(p).is_some())
        .collect();
    let (did, refused) = (Rc::new(RefCell::new(vec![])), Rc::new(Cell::new(false)));
    let work = || -> Result<bool> {
        if quiet && !taken.is_empty() && !matches!(what, What::Rename(_)) {
            return Err(E_ACCESSDENIED.into());
        }
        if let What::Restore(ids) = what {
            let all = in_bin(ids)?;
            for i in &all {
                restore(i, owner, quiet)?;
            }
            return if all.len() == ids.len() { Ok(false) } else { Err(ERROR_FILE_NOT_FOUND.into()) };
        }
        unsafe {
            let op: IFileOperation = CoCreateInstance(&FileOperation, None, CLSCTX_ALL)?;
            let bin = matches!(what, What::Bin);
            let flags = FOF_ALLOWUNDO | if bin { FOFX_RECYCLEONDELETE | FOF_WANTNUKEWARNING } else { FILEOPERATION_FLAGS(0) } | if quiet { FOF_NO_UI } else { FOFX_SHOWELEVATIONPROMPT };
            op.SetOperationFlags(flags)?;
            if !owner.is_invalid() {
                op.SetOwnerWindow(owner)?;
            }
            let mut asked = HashSet::new();
            for a in acts {
                let name = |n: &Option<OsString>| n.as_ref().map(HSTRING::from);
                let ptr = |n: &Option<HSTRING>| n.as_ref().map_or(PCWSTR::null(), |n| PCWSTR(n.as_ptr()));
                // Windows may write a path in its own way, and that is how it comes back.
                let mut one = |p: &Path| item(p).inspect(|i| asked.extend(path_of(i)));
                match a {
                    Act::Copy { from, to, name: n } => op.CopyItem(&one(from)?, &item(to)?, ptr(&name(n)), None)?,
                    Act::Move { from, to, name: n } => op.MoveItem(&one(from)?, &item(to)?, ptr(&name(n)), None)?,
                    Act::Bin(from) => op.DeleteItem(&one(from)?, None)?,
                    Act::Rename { from, name } => op.RenameItem(&one(from)?, &HSTRING::from(name.as_os_str()), None)?,
                    Act::Folder { to, name } => op.NewItem(&item(to)?, FILE_ATTRIBUTE_DIRECTORY.0, &HSTRING::from(name.as_os_str()), None, None)?,
                    Act::Restore(_) => {}
                }
            }
            let sink: IFileOperationProgressSink = Sink { asked, bin, did: did.clone(), refused: refused.clone() }.into();
            let n = op.Advise(&sink)?;
            let r = op.PerformOperations();
            let stopped = op.GetAnyOperationsAborted().is_ok_and(|b| b.as_bool());
            let _ = op.Unadvise(n);
            r.map(|_| stopped)
        }
    };
    let r = work();
    let did = did.take();
    // Saying no in one of Windows' own questions is no trouble.
    let said_no = |e: &Error| [E_ABORT, HRESULT::from_win32(ERROR_CANCELLED.0), HRESULT(0x80270000u32 as i32)].contains(&e.code());
    let gone = r.as_ref().is_err_and(|e| e.code() == HRESULT::from_win32(ERROR_FILE_NOT_FOUND.0));
    let trouble = match r {
        _ if refused.get() => Some("There is no Recycle Bin for this place, and nothing is deleted for good here. File Explorer can do that.".into()),
        Err(_) if matches!(what, What::Restore(_)) && gone => Some("It is no longer in the Recycle Bin.".into()),
        Err(e) if !said_no(&e) => Some(format!("Windows could not do it: {}", e.message())),
        _ => None,
    };
    Done { undo: undo(what, &did, &taken), made: did.iter().filter_map(|d| d.now.as_ref().map(|t| t.path.clone())).collect(), trouble, folder: matches!(what, What::Folder(_)), ..Default::default() }
}

/// A copy with its own settings folder is a test. It may only work in the folder that its settings name.
fn guard() -> Option<Option<PathBuf>> {
    std::env::var_os("LUMRA_CONFIG")?;
    let only = Cfg::load().s("files.only", "");
    Some((!only.is_empty()).then(|| PathBuf::from(only)))
}

/// Whether all of this happens in that folder.
fn within(acts: &[Act], only: Option<&Path>) -> bool {
    let Some(only) = only.filter(|o| o.is_absolute() && o.parent().is_some()) else { return false };
    let to = |p: &Path| same(p, only) || inside(p, only);
    acts.iter().all(|a| match a {
        Act::Copy { from, to: d, .. } | Act::Move { from, to: d, .. } => inside(from, only) && to(d),
        Act::Bin(from) | Act::Rename { from, .. } => inside(from, only),
        Act::Folder { to: d, .. } => to(d),
        Act::Restore(_) => true, // only what was put there before
    })
}

/// Writes down what a test would have done.
fn note(s: &str) {
    use std::io::Write;
    if let Ok(mut f) = std::fs::OpenOptions::new().create(true).append(true).open(cfg::dir().join("files.txt")) {
        let _ = writeln!(f, "{s}");
    }
}

/// Whether files may be given to other programs. In a test only its own ones may.
pub fn may_drag(paths: &[PathBuf]) -> bool {
    let ok = guard().is_none_or(|only| only.is_some_and(|o| paths.iter().all(|p| inside(p, &o))));
    if !ok {
        note(&format!("Drag {paths:?}"));
    }
    ok
}

/// True in a copy under test, after writing down what it would have done.
pub fn only_told(what: &str) -> bool {
    let test = std::env::var_os("LUMRA_CONFIG").is_some();
    if test {
        note(what);
    }
    test
}

/// Files as they are now, for those that come from the clipboard or another program. One that is not there stops everything.
pub fn things(paths: Vec<PathBuf>) -> Vec<Thing> {
    paths.into_iter().map(|p| Thing::at(p.clone()).unwrap_or(Thing { path: p, dir: false, born: 0 })).collect()
}

fn run(plan: &Plan, owner: HWND) -> Done {
    let acts = match plan.acts(&look, &known()) {
        Ok(a) => a,
        Err(no) => return Done { trouble: Some(no.text()).filter(|t| !t.is_empty()), ..Default::default() },
    };
    if let Some(only) = guard() {
        if !within(&acts, only.as_deref()) {
            acts.iter().for_each(|a| note(&format!("{a:?}")));
            return Done { trouble: Some("This is a test, so nothing was done.".into()), ..Default::default() };
        }
    }
    perform(&plan.what, &acts, owner, false)
}

/// Does it beside the window, and posts a Done.
pub fn start(owner: HWND, msg: u32, plan: impl FnOnce() -> Plan + Send + 'static, cut: bool) {
    let to = owner.0 as isize;
    std::thread::spawn(move || unsafe {
        let _ = OleInitialize(None);
        let owner = HWND(to as *mut _);
        let d = run(&plan(), owner);
        let cut = cut && !d.made.is_empty();
        let d = Box::into_raw(Box::new(Done { cut, ..d }));
        if PostMessageW(Some(owner), msg, WPARAM(0), LPARAM(d as isize)).is_err() {
            drop(Box::from_raw(d));
        }
        OleUninitialize();
    });
}

/// Opens things with the programs that Windows has for them, each in its own folder.
pub fn open(paths: Vec<PathBuf>) {
    if only_told(&format!("Open {paths:?}")) {
        return;
    }
    std::thread::spawn(move || unsafe {
        let _ = OleInitialize(None);
        for p in paths {
            let (file, dir) = (HSTRING::from(p.as_path()), HSTRING::from(p.parent().unwrap_or(&p)));
            let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_NOASYNC, lpFile: PCWSTR(file.as_ptr()), lpDirectory: PCWSTR(dir.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
            let _ = ShellExecuteExW(&mut i); // Windows itself says what is wrong
        }
        OleUninitialize();
    });
}

pub fn empty_bin() {
    if only_told("Empty the Recycle Bin") {
        return;
    }
    std::thread::spawn(|| {
        let _ = unsafe { OleInitialize(None) };
        let _ = empty(None);
        unsafe { OleUninitialize() };
    });
}

fn empty(drive: Option<&str>) -> Result<()> {
    let drive = drive.map(HSTRING::from);
    unsafe { SHEmptyRecycleBinW(None, drive.as_ref().map_or(PCWSTR::null(), |d| PCWSTR(d.as_ptr())), 0) }
}

/// Windows' own window with everything about a file.
pub fn properties(owner: HWND, p: &Path) {
    if only_told(&format!("Properties {p:?}")) {
        return;
    }
    let file = HSTRING::from(p);
    let mut i = SHELLEXECUTEINFOW { cbSize: size_of::<SHELLEXECUTEINFOW>() as u32, fMask: SEE_MASK_INVOKEIDLIST, hwnd: owner, lpVerb: w!("properties"), lpFile: PCWSTR(file.as_ptr()), nShow: SW_SHOWNORMAL.0, ..Default::default() };
    let _ = unsafe { ShellExecuteExW(&mut i) };
}

pub fn in_explorer(dir: &Path) {
    if !only_told(&format!("Open {dir:?} in File Explorer")) {
        let dir = dir.display().to_string();
        crate::apps::run("explorer.exe", &if dir.ends_with('\\') { dir } else { format!("\"{dir}\"") });
    }
}

/// Shows a file in File Explorer.
pub fn reveal(p: &Path) {
    if !only_told(&format!("Show {p:?}")) {
        crate::apps::run("explorer.exe", &format!("/select,\"{}\"", p.display()));
    }
}

/// Files on their way from one window to another.
#[derive(Clone, Debug, PartialEq)]
pub struct Clip {
    pub paths: Vec<PathBuf>,
    pub cut: bool,
}

/// The list of files as Windows keeps it on the clipboard and while files are dragged.
pub fn pack(paths: &[PathBuf]) -> Vec<u8> {
    let head = DROPFILES { pFiles: size_of::<DROPFILES>() as u32, fWide: true.into(), ..Default::default() };
    let mut b = unsafe { std::slice::from_raw_parts((&raw const head).cast::<u8>(), size_of::<DROPFILES>()) }.to_vec();
    for p in paths {
        b.extend(HSTRING::from(p.as_path()).iter().copied().chain([0]).flat_map(u16::to_le_bytes));
    }
    b.extend([0, 0]);
    b
}

/// Reads such a list with Windows' own function, so it also takes those of old programs.
pub fn unpack(h: HDROP) -> Vec<PathBuf> {
    unsafe {
        let n = DragQueryFileW(h, u32::MAX, None);
        let one = |i| {
            let mut b = vec![0u16; DragQueryFileW(h, i, None) as usize + 1];
            let n = DragQueryFileW(h, i, Some(&mut b)) as usize;
            PathBuf::from(HSTRING::from_wide(&b[..n]).to_os_string())
        };
        (0..n).map(one).filter(|p| p.is_absolute()).collect()
    }
}

fn effect_format() -> u32 {
    unsafe { RegisterClipboardFormatW(CFSTR_PREFERREDDROPEFFECT) }
}

/// Memory as the clipboard wants it. It belongs to the clipboard afterwards.
pub fn global(b: &[u8]) -> Result<HGLOBAL> {
    unsafe {
        let h = GlobalAlloc(GMEM_MOVEABLE, b.len())?;
        std::ptr::copy_nonoverlapping(b.as_ptr(), GlobalLock(h).cast(), b.len());
        let _ = GlobalUnlock(h);
        Ok(h)
    }
}

/// A test keeps its own clipboard in a file, so that it leaves the one of the user alone.
fn own_clip() -> Option<PathBuf> {
    std::env::var_os("LUMRA_CONFIG").map(|_| cfg::dir().join("files-clip.txt"))
}

/// Puts files on the clipboard, for Explorer too. Returns a number that changes with the next thing copied anywhere.
pub fn put(owner: HWND, c: &Clip) -> u32 {
    if let Some(f) = own_clip() {
        let _ = std::fs::write(f, format!("{}\n{}", c.cut, c.paths.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join("\n")));
        return clip_number();
    }
    unsafe {
        if OpenClipboard(Some(owner)).is_ok() {
            let _ = EmptyClipboard();
            let effect = if c.cut { DROPEFFECT_MOVE } else { DROPEFFECT(DROPEFFECT_COPY.0 | DROPEFFECT_LINK.0) };
            for (f, b) in [(CF_HDROP.0 as u32, pack(&c.paths)), (effect_format(), effect.0.to_le_bytes().to_vec())] {
                if let Ok(h) = global(&b) {
                    if SetClipboardData(f, Some(HANDLE(h.0))).is_err() {
                        let _ = GlobalFree(Some(h));
                    }
                }
            }
            let _ = CloseClipboard();
        }
    }
    clip_number()
}

/// The files on the clipboard, from Explorer or from here.
pub fn take(owner: HWND) -> Option<Clip> {
    if let Some(f) = own_clip() {
        let t = std::fs::read_to_string(f).ok()?;
        let mut l = t.lines();
        return Some(Clip { cut: l.next()? == "true", paths: l.map(Into::into).collect() });
    }
    unsafe {
        IsClipboardFormatAvailable(CF_HDROP.0 as u32).ok()?;
        OpenClipboard(Some(owner)).ok()?;
        let paths = GetClipboardData(CF_HDROP.0 as u32).map(|h| unpack(HDROP(h.0))).unwrap_or_default();
        let effect = GetClipboardData(effect_format()).ok().and_then(|h| {
            let p = GlobalLock(HGLOBAL(h.0)).cast::<u32>();
            let v = (!p.is_null()).then(|| p.read_unaligned());
            let _ = GlobalUnlock(HGLOBAL(h.0));
            v
        });
        let _ = CloseClipboard();
        // Both are allowed when nothing was cut.
        let cut = effect.is_some_and(|e| e & DROPEFFECT_MOVE.0 != 0 && e & DROPEFFECT_COPY.0 == 0);
        (!paths.is_empty()).then_some(Clip { paths, cut })
    }
}

/// Whether there are files on the clipboard.
pub fn has_clip() -> bool {
    own_clip().map_or_else(|| unsafe { IsClipboardFormatAvailable(CF_HDROP.0 as u32) }.is_ok(), |f| f.exists())
}

pub fn clip_number() -> u32 {
    match own_clip() {
        Some(f) => std::fs::metadata(f).map_or(0, |m| m.last_write_time() as u32),
        None => unsafe { GetClipboardSequenceNumber() },
    }
}

/// Files that were cut and pasted are no longer where the clipboard says.
pub fn drop_clip(owner: HWND) {
    if let Some(f) = own_clip() {
        let _ = std::fs::remove_file(f);
        return;
    }
    unsafe {
        if OpenClipboard(Some(owner)).is_ok() {
            let _ = EmptyClipboard();
            let _ = CloseClipboard();
        }
    }
}

pub fn text_clip(owner: HWND, s: &str) {
    if own_clip().is_some() {
        return;
    }
    let b: Vec<u8> = wide(s).into_iter().flat_map(u16::to_le_bytes).collect();
    unsafe {
        if OpenClipboard(Some(owner)).is_ok() {
            let _ = EmptyClipboard();
            if let Ok(h) = global(&b) {
                if SetClipboardData(CF_UNICODETEXT.0 as u32, Some(HANDLE(h.0))).is_err() {
                    let _ = GlobalFree(Some(h));
                }
            }
            let _ = CloseClipboard();
        }
    }
}

pub fn clip_text(owner: HWND) -> Option<String> {
    if own_clip().is_some() {
        return None;
    }
    unsafe {
        OpenClipboard(Some(owner)).ok()?;
        let s = GetClipboardData(CF_UNICODETEXT.0 as u32).ok().and_then(|h| {
            let p = GlobalLock(HGLOBAL(h.0)).cast::<u16>();
            let s = (!p.is_null()).then(|| PCWSTR(p).to_string().ok()).flatten();
            let _ = GlobalUnlock(HGLOBAL(h.0));
            s
        });
        let _ = CloseClipboard();
        s
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::files::{full_name, tests::Temp};
    use std::collections::HashMap;

    /// A disk that only exists here.
    struct World(HashMap<PathBuf, (bool, u64)>);
    impl World {
        fn new(all: &[(&str, bool)]) -> Self {
            Self(all.iter().enumerate().map(|(i, (p, d))| (p.into(), (*d, i as u64 + 1))).collect())
        }
        fn thing(&self, p: &str) -> Thing {
            let (dir, born) = self.0[Path::new(p)];
            Thing { path: p.into(), dir, born }
        }
        fn acts(&self, what: What, things: &[&str]) -> std::result::Result<Vec<Act>, No> {
            self.plan(&Plan { what, things: things.iter().map(|p| self.thing(p)).collect() })
        }
        fn plan(&self, p: &Plan) -> std::result::Result<Vec<Act>, No> {
            p.acts(&|p| self.0.get(p).copied(), &["C:\\Users\\me\\Documents".into(), "C:\\Windows".into()])
        }
    }

    fn some() -> World {
        World::new(&[("C:\\t", true), ("C:\\t\\a.txt", false), ("C:\\t\\a copy.txt", false), ("C:\\t\\in", true), ("C:\\t\\in\\deep", true), ("C:\\t\\untitled folder", true), ("C:\\", true), ("C:\\Users", true), ("C:\\Users\\me\\Documents", true), ("D:\\", true)])
    }

    #[test]
    fn plans_say_what_will_be_done() {
        let w = some();
        let (a, sub) = ("C:\\t\\a.txt", PathBuf::from("C:\\t\\in"));
        assert_eq!(w.acts(What::Move(sub.clone()), &[a]), Ok(vec![Act::Move { from: a.into(), to: sub.clone(), name: None }]));
        assert_eq!(w.acts(What::Copy(sub.clone()), &[a]), Ok(vec![Act::Copy { from: a.into(), to: sub.clone(), name: None }]));
        assert_eq!(w.acts(What::Bin, &[a, "C:\\t\\in"]), Ok(vec![Act::Bin(a.into()), Act::Bin(sub.clone())]));
        // In its own folder a copy gets a name of its own, and two at once do not get the same one.
        let two = w.acts(What::Copy("C:\\t".into()), &[a, "C:\\t\\a copy.txt"]).unwrap();
        let names: Vec<_> = two.iter().map(|a| if let Act::Copy { name: Some(n), .. } = a { n.to_str().unwrap() } else { "" }).collect();
        assert_eq!(names, ["a copy 2.txt", "a copy 3.txt"]);
        assert_eq!(w.acts(What::Move("C:\\t".into()), &[a]), Err(No::Nothing), "it is there already");
        assert_eq!(w.acts(What::Folder("C:\\t".into()), &[]), Ok(vec![Act::Folder { to: "C:\\t".into(), name: "untitled folder 2".into() }]));
        assert_eq!(w.acts(What::Rename("b.txt".into()), &[a]), Ok(vec![Act::Rename { from: a.into(), name: "b.txt".into() }]));
        assert_eq!(w.acts(What::Rename("A.txt".into()), &[a]), Ok(vec![Act::Rename { from: a.into(), name: "A.txt".into() }]), "large letters are a new name");
        assert_eq!(w.acts(What::Rename("a.txt".into()), &[a]), Err(No::Nothing));
    }

    #[test]
    fn nothing_happens_when_something_changed() {
        let mut w = some();
        let p = Plan { what: What::Bin, things: vec![w.thing("C:\\t\\a.txt"), w.thing("C:\\t\\in")] };
        assert!(w.plan(&p).is_ok());
        w.0.insert("C:\\t\\a.txt".into(), (false, 99));
        assert_eq!(w.plan(&p), Err(No::Changed("a.txt".into())), "another file has this name now");
        w.0.insert("C:\\t\\a.txt".into(), (true, 2));
        assert_eq!(w.plan(&p), Err(No::Changed("a.txt".into())), "now it is a folder");
        w.0.remove(Path::new("C:\\t\\a.txt"));
        assert_eq!(w.plan(&p), Err(No::Changed("a.txt".into())), "and the other one is left alone too");
        assert_eq!(w.acts(What::Move("C:\\gone".into()), &["C:\\t\\in"]), Err(No::NoFolder));
        assert_eq!(w.acts(What::Bin, &[]), Err(No::Nothing));
    }

    #[test]
    fn some_things_are_never_done() {
        let w = some();
        assert_eq!(w.acts(What::Move("C:\\t\\in\\deep".into()), &["C:\\t\\in"]), Err(No::Itself("in".into())));
        assert_eq!(w.acts(What::Copy("C:\\t\\in".into()), &["C:\\t\\in"]), Err(No::Itself("in".into())));
        for p in ["C:\\", "C:\\Users", "C:\\Users\\me\\Documents", "D:\\"] {
            assert!(matches!(w.acts(What::Bin, &[p]), Err(No::Kept(_))), "{p}");
            assert!(matches!(w.acts(What::Rename("x".into()), &[p]), Err(No::Kept(_))), "{p}");
        }
        assert!(w.acts(What::Copy("C:\\t".into()), &["C:\\Users\\me\\Documents"]).is_ok(), "a copy leaves them where they are");
        let sly = Plan { what: What::Bin, things: vec![Thing { path: "C:\\t\\..\\Users".into(), dir: true, born: 8 }] };
        assert!(matches!(sly.acts(&|_| Some((true, 8)), &[]), Err(No::Changed(_))));
    }

    #[test]
    fn names_that_windows_forbids() {
        for n in ["", "  ", "a/b", "a\\b", "what?", "a:b", "x\t", "con", "NUL.txt", "Com1", "lpt9.log", "aux .x", "end.", "a\"", "<", "\u{7}", "COM²"] {
            let ok = n == "x\t"; // spaces at the ends are taken off
            assert_eq!(good_name(n).is_ok(), ok, "{n:?}");
        }
        for n in ["a", ".gitignore", "console", "com10", "COM", "a.b.c", "Übung é 日本", "100%", "it's [new]"] {
            assert_eq!(good_name(n), Ok(n.into()));
        }
        assert_eq!(good_name("  new name.txt "), Ok("new name.txt".into()));
        assert!(good_name(&"x".repeat(256)).is_err() && good_name(&"x".repeat(255)).is_ok());
    }

    #[test]
    fn copies_are_numbered() {
        let c = |n: &str, dir, taken: &[&str]| copy_name(OsStr::new(n), dir, &|t| taken.iter().any(|x| t == *x)).into_string().unwrap();
        assert_eq!(c("Letter.txt", false, &[]), "Letter copy.txt");
        assert_eq!(c("Letter copy.txt", false, &["Letter copy.txt"]), "Letter copy 2.txt");
        assert_eq!(c("Letter copy 2.txt", false, &["Letter copy.txt", "Letter copy 2.txt"]), "Letter copy 3.txt");
        assert_eq!((c("v1.2", true, &[]), c("photocopy", false, &[]), c(".env", false, &[])), ("v1.2 copy".into(), "photocopy copy".into(), ".env copy".into()));
    }

    #[test]
    fn what_was_done_can_be_taken_back() {
        let t = |p: &str| Thing { path: p.into(), dir: false, born: 5 };
        let did = |from: &str, now: &str| Did { from: from.into(), now: Some(t(now)), bin: None };
        let none = HashSet::new();
        let u = undo(&What::Move("C:\\b".into()), &[did("C:\\a\\x", "C:\\b\\x"), did("C:\\a\\y", "C:\\b\\y (2)")], &none).unwrap();
        assert_eq!((u.name, u.plan), ("Move", Plan { what: What::Home(vec!["C:\\a\\x".into(), "C:\\a\\y".into()]), things: vec![t("C:\\b\\x"), t("C:\\b\\y (2)")] }));
        // What took the place of something else stays: the old one is gone, and a folder may hold what was there before.
        let old: HashSet<PathBuf> = ["C:\\b\\X".into()].into();
        let u = undo(&What::Copy("C:\\b".into()), &[did("C:\\a\\x", "C:\\b\\x"), did("C:\\a\\y", "C:\\b\\y")], &old).unwrap();
        assert_eq!(u.plan, Plan { what: What::Bin, things: vec![t("C:\\b\\y")] });
        assert_eq!(undo(&What::Copy("C:\\b".into()), &[did("C:\\a\\x", "C:\\b\\x")], &old), None);
        let u = undo(&What::Rename("X".into()), &[did("C:\\b\\x", "C:\\b\\X")], &old).unwrap();
        assert_eq!(u.plan.what, What::Home(vec!["C:\\b\\x".into()]));
        let b = undo(&What::Bin, &[Did { from: "C:\\a".into(), now: None, bin: Some("C:\\$Recycle.Bin\\1".into()) }], &none).unwrap();
        assert_eq!(b.plan, Plan { what: What::Restore(vec!["C:\\$Recycle.Bin\\1".into()]), things: vec![] });
        assert_eq!((undo(&What::Bin, &[], &none), undo(&What::Home(vec![]), &[did("a", "b")], &none)), (None, None));
    }

    #[test]
    fn a_test_stays_in_its_folder() {
        let only = Some(Path::new("C:\\t\\in"));
        let bin = |p: &str| [Act::Bin(p.into())];
        assert!(within(&bin("c:\\T\\in\\a"), only) && !within(&bin("C:\\t\\in"), only) && !within(&bin("C:\\t\\a"), only));
        assert!(!within(&bin("C:\\t\\in\\..\\a"), only) && !within(&bin("C:\\t\\in\\a"), None) && !within(&bin("C:\\a"), Some(Path::new("C:\\"))));
        let m = |from: &str, to: &str| [Act::Move { from: from.into(), to: to.into(), name: None }];
        assert!(within(&m("C:\\t\\in\\a", "C:\\t\\in"), only) && !within(&m("C:\\t\\in\\a", "C:\\t"), only) && !within(&m("C:\\t\\a", "C:\\t\\in"), only));
        assert!(within(&[Act::Folder { to: "C:\\t\\in".into(), name: "n".into() }], only) && !within(&[Act::Folder { to: "C:\\t".into(), name: "n".into() }], only));
    }

    #[test]
    fn windows_reads_our_list_of_files() {
        let all: Vec<PathBuf> = ["C:\\a b\\ü.txt", "D:\\日本\\x"].map(Into::into).into();
        let b = pack(&all);
        assert_eq!((b[0], &b[b.len() - 4..]), (20, &[0u8; 4][..]));
        let h = global(&b).unwrap();
        assert_eq!(unpack(HDROP(h.0)), all);
        // An old program writes one byte for each letter.
        let mut old = pack(&[]);
        old.truncate(20);
        old[16] = 0;
        old.extend(b"C:\\old.txt\0\0");
        let o = global(&old).unwrap();
        assert_eq!(unpack(HDROP(o.0)), [PathBuf::from("C:\\old.txt")]);
        unsafe {
            let _ = (GlobalFree(Some(h)), GlobalFree(Some(o)));
        }
    }

    /// Runs a plan with Windows itself, without any window. The files are made here, in a folder of their own.
    fn really(what: What, things: &[&Path]) -> Done {
        let p = Plan { what, things: things.iter().map(|p| Thing::at(p.to_path_buf()).unwrap()).collect() };
        let acts = p.acts(&look, &known()).unwrap();
        assert!(within(&acts, Some(&full_name(&std::env::temp_dir()))));
        perform(&p.what, &acts, HWND::default(), true)
    }

    fn back(d: &Done) {
        let p = &d.undo.as_ref().expect("it can be taken back").plan;
        let acts = p.acts(&look, &known()).unwrap();
        assert!(within(&acts, Some(&full_name(&std::env::temp_dir()))));
        let r = perform(&p.what, &acts, HWND::default(), true);
        assert_eq!(r.trouble, None);
    }

    #[test]
    fn windows_does_it_and_takes_it_back() {
        let _ = unsafe { OleInitialize(None) };
        let t = Temp::new("deeds");
        let (a, b, sub) = (t.file("a.txt"), t.file("b.txt"), t.0.join("sub"));
        t.file("sub\\inner\\c.txt");
        let p = |s: &str| t.0.join(s);
        // a new folder
        let d = really(What::Folder(t.0.clone()), &[]);
        assert_eq!((d.made.clone(), d.trouble.clone(), p("untitled folder").is_dir()), (vec![p("untitled folder")], None, true));
        // names, also when a path is written in another way
        let small = PathBuf::from(a.to_string_lossy().to_lowercase());
        let d = really(What::Rename("new name.txt".into()), &[&small]);
        assert!(d.trouble.is_none() && d.made == [p("new name.txt")] && !a.exists(), "{d:?}");
        back(&d);
        assert!(a.exists() && !p("new name.txt").exists());
        // copies
        let d = really(What::Copy(sub.clone()), &[&a, &b]);
        assert!(d.made.len() == 2 && p("sub\\a.txt").exists() && a.exists());
        let d = really(What::Copy(t.0.clone()), &[&a, &sub]);
        assert_eq!(d.made, [p("a copy.txt"), p("sub copy")]);
        assert_eq!(std::fs::read(p("sub copy\\inner\\c.txt")).unwrap(), b"sub\\inner\\c.txt");
        // moves, with what is inside
        let d = really(What::Move(p("untitled folder")), &[&b, &sub]);
        assert!(p("untitled folder\\sub\\inner\\c.txt").exists() && !b.exists() && d.made.len() == 2, "{d:?}");
        back(&d);
        assert!(b.exists() && sub.join("inner\\c.txt").exists() && !p("untitled folder\\b.txt").exists());
        // a name that is taken: a test does nothing, and the real thing asks
        let d = really(What::Copy(sub.clone()), &[&a]);
        assert!(d.trouble.is_some() && d.made.is_empty());
    }

    /// Puts two small things of its own into the Recycle Bin and takes them out again. The bin is the real one of the user,
    /// so this only runs when somebody asks for it: cargo test the_recycle_bin -- --ignored
    #[test]
    #[ignore]
    fn the_recycle_bin_gives_things_back() {
        let _ = unsafe { OleInitialize(None) };
        let t = Temp::new("bin");
        let (a, sub) = (t.file("one.txt"), t.0.join("two"));
        t.file("two\\three.txt");
        let d = really(What::Bin, &[&a, &sub]);
        assert!(d.trouble.is_none() && !a.exists() && !sub.exists(), "{d:?}");
        back(&d);
        assert_eq!(std::fs::read(&a).unwrap(), b"one.txt");
        assert_eq!(std::fs::read(sub.join("three.txt")).unwrap(), b"two\\three.txt");
    }

    fn in_bin_of(drive: &str) -> i64 {
        let mut i = SHQUERYRBINFO { cbSize: size_of::<SHQUERYRBINFO>() as u32, ..Default::default() };
        unsafe { SHQueryRecycleBinW(&HSTRING::from(drive), &mut i) }.unwrap();
        i.i64NumItems
    }

    fn answer(button: MESSAGEBOX_RESULT) {
        unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
            let mut pid = 0;
            let mut class = [0u16; 16];
            let n = unsafe { GetWindowThreadProcessId(h, Some(&mut pid)); GetClassNameW(h, &mut class) } as usize;
            if pid == std::process::id() && String::from_utf16_lossy(&class[..n]) == "#32770" && unsafe { IsWindowVisible(h) }.as_bool() {
                unsafe { *(l.0 as *mut HWND) = h };
            }
            true.into()
        }
        for _ in 0..100 {
            std::thread::sleep(std::time::Duration::from_millis(100));
            let mut question = HWND::default();
            let _ = unsafe { EnumWindows(Some(each), LPARAM(&raw mut question as isize)) };
            if !question.is_invalid() {
                std::thread::sleep(std::time::Duration::from_millis(300));
                unsafe { PostMessageW(Some(question), WM_COMMAND, WPARAM(button.0 as usize), LPARAM(0)) }.unwrap();
                return;
            }
        }
        panic!("Windows did not ask");
    }

    #[test]
    #[ignore = "empties the real bin of the drive with the temp folder, which must not be C: and must have nothing in its bin"]
    fn the_bin_is_emptied_only_after_a_yes() {
        let t = Temp::new("empty");
        let drive: String = t.0.to_str().unwrap().chars().take(3).collect();
        assert!(!drive.eq_ignore_ascii_case("C:\\"));
        let _ = unsafe { OleInitialize(None) };
        assert_eq!(in_bin_of(&drive), 0);
        let other = in_bin_of("C:\\");
        let (one, two) = (t.file("one.txt"), t.file("two.txt"));
        assert!(really(What::Bin, &[&one, &two]).trouble.is_none());
        assert_eq!(in_bin_of(&drive), 2);
        for (button, left) in [(IDNO, 2), (IDYES, 0)] {
            let asked = std::thread::spawn(move || answer(button));
            let _ = empty(Some(&drive));
            asked.join().unwrap();
            assert_eq!((in_bin_of(&drive), in_bin_of("C:\\")), (left, other));
        }
    }
}
