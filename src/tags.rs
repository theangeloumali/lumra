use crate::{
    app,
    cfg::{self, Cfg},
    game, gfx::rgba,
    hue,
};
use std::{
    collections::BTreeMap,
    fs, io,
    os::windows::{
        fs::OpenOptionsExt,
        io::{AsRawHandle, FromRawHandle, OwnedHandle},
    },
    path::{Path, PathBuf},
};
use windows::Win32::{
    Foundation::HANDLE,
    Graphics::Direct2D::Common::D2D1_COLOR_F,
    Storage::FileSystem::*,
};

pub const USUAL_NAMES: [(&str, &str); 7] = [("red", "Red"), ("orange", "Orange"), ("yellow", "Yellow"), ("green", "Green"), ("blue", "Blue"), ("purple", "Purple"), ("grey", "Grey")];
const LONGEST_NAME: usize = 24;

#[derive(Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Debug)]
pub struct Tag(usize);

impl Tag {
    pub fn all() -> impl Iterator<Item = Tag> {
        (0..USUAL_NAMES.len()).map(Tag)
    }

    fn keyed(key: &str) -> Option<Tag> {
        USUAL_NAMES.iter().position(|n| n.0 == key).map(Tag)
    }

    fn key(self) -> &'static str {
        USUAL_NAMES[self.0].0
    }

    pub fn colour(self) -> D2D1_COLOR_F {
        hue::named(self.key()).unwrap_or(rgba(0.56, 0.56, 0.58, 1.0))
    }

    pub fn name(self) -> String {
        if app::ready() { name_in(&app::app().cfg().s("files.tag_names", ""), self) } else { USUAL_NAMES[self.0].1.into() }
    }

    pub fn rename(self, name: &str) -> io::Result<()> {
        let names = with_name(&Cfg::read()?.s("files.tag_names", ""), self, name);
        cfg::set("files", "tag_names", &format!("\"{names}\""))
    }
}

fn given_names(names: &str) -> BTreeMap<Tag, String> {
    let pairs = names.split('/').filter_map(|p| p.split_once('='));
    pairs.filter_map(|(key, name)| Some((Tag::keyed(key.trim())?, name.trim().to_string()))).filter(|n| !n.1.is_empty()).collect()
}

fn name_in(names: &str, tag: Tag) -> String {
    given_names(names).remove(&tag).unwrap_or_else(|| USUAL_NAMES[tag.0].1.into())
}

fn with_name(names: &str, tag: Tag, name: &str) -> String {
    let clean: String = name.chars().filter(|c| !c.is_control() && !matches!(c, '/' | '=' | '"' | '\\' | '#')).take(LONGEST_NAME).collect();
    let mut all = given_names(names);
    match clean.trim() {
        n if n.is_empty() || n == USUAL_NAMES[tag.0].1 => drop(all.remove(&tag)),
        n => drop(all.insert(tag, n.into())),
    }
    all.iter().map(|(t, n)| format!("{}={n}", t.key())).collect::<Vec<_>>().join(" / ")
}

pub fn offered(c: &Cfg) -> Vec<Tag> {
    let hidden = game::names(&c.s("files.tags_hide", ""));
    Tag::all().filter(|t| !hidden.iter().any(|h| h == t.key())).collect()
}

#[derive(Clone, Copy, PartialEq, Debug)]
struct FileId {
    volume: u32,
    number: u64,
}

#[derive(Clone, PartialEq, Debug)]
struct Tagged {
    path: PathBuf,
    tags: Vec<Tag>,
    id: Option<FileId>,
}

#[derive(Clone, Default, PartialEq, Debug)]
pub struct Tags(BTreeMap<String, Tagged>);

fn key_of(path: &Path) -> String {
    path.to_string_lossy().trim_end_matches('\\').to_lowercase()
}

fn file() -> PathBuf {
    cfg::dir().join("files-tags.txt")
}

impl Tags {
    pub fn read() -> io::Result<Self> {
        Ok(cfg::text_if_there(&file())?.map_or_else(Self::default, |t| Self::parse(&t)))
    }

    pub fn shown(c: &Cfg) -> io::Result<Self> {
        let (mut all, offered) = (Self::read()?, offered(c));
        all.0.values_mut().for_each(|t| t.tags.retain(|t| offered.contains(t)));
        all.0.retain(|_, t| !t.tags.is_empty());
        Ok(all)
    }

    fn parse(text: &str) -> Self {
        let one = |line: &str| {
            let (tags, rest) = line.split_once('\t')?;
            let (id, path) = rest.split_once('\t')?;
            let mut tags: Vec<Tag> = tags.split(',').filter_map(Tag::keyed).collect();
            tags.sort();
            tags.dedup();
            let id = id.split_once('-').and_then(|(v, n)| Some(FileId { volume: v.parse().ok()?, number: n.parse().ok()? }));
            (!tags.is_empty() && !path.is_empty()).then(|| (key_of(Path::new(path)), Tagged { path: path.into(), tags, id }))
        };
        Self(text.lines().filter_map(one).collect())
    }

    fn write(&self) -> String {
        let one = |t: &Tagged| {
            let tags: Vec<_> = t.tags.iter().map(|t| t.key()).collect();
            format!("{}\t{}\t{}\n", tags.join(","), t.id.map_or(String::new(), |i| format!("{}-{}", i.volume, i.number)), t.path.display())
        };
        self.0.values().map(one).collect()
    }

    fn save(&self) -> io::Result<()> {
        let new = file().with_extension(format!("{}.new", std::process::id()));
        fs::write(&new, self.write())?;
        fs::rename(&new, file())
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    pub fn of(&self, path: &Path) -> &[Tag] {
        if self.is_empty() { &[] } else { self.0.get(&key_of(path)).map_or(&[], |t| &t.tags) }
    }

    pub fn with(&self, tag: Tag) -> impl Iterator<Item = &Path> {
        self.0.values().filter(move |t| t.tags.contains(&tag)).map(|t| t.path.as_path())
    }

    pub fn used(&self) -> Vec<Tag> {
        Tag::all().filter(|t| self.with(*t).next().is_some()).collect()
    }

    pub fn all_have(&self, paths: &[PathBuf], tag: Tag) -> bool {
        !paths.is_empty() && paths.iter().all(|p| self.of(p).contains(&tag))
    }

    fn turn(&mut self, paths: &[PathBuf], tag: Tag) {
        let off = self.all_have(paths, tag);
        for p in paths {
            let t = self.0.entry(key_of(p)).or_insert_with(|| Tagged { path: p.clone(), tags: vec![], id: id_of(p) });
            t.tags.retain(|t| *t != tag);
            if !off {
                t.tags.push(tag);
                t.tags.sort();
            }
        }
        self.0.retain(|_, t| !t.tags.is_empty());
    }

    fn follow(&mut self) -> bool {
        let before = self.clone();
        let mut moved = vec![];
        for (key, t) in &mut self.0 {
            match id_of(&t.path) {
                Some(id) => t.id = Some(id),
                None => moved.extend(t.id.and_then(|id| now_at(&t.path, id)).filter(|p| !is_in_bin(p)).map(|p| (key.clone(), p))),
            }
        }
        for (key, path) in moved {
            let Some(mut t) = self.0.remove(&key) else { continue };
            if let Some(there) = self.0.get(&key_of(&path)) {
                t.tags.extend(&there.tags);
                t.tags.sort();
                t.tags.dedup();
            }
            self.0.insert(key_of(&path), Tagged { path, ..t });
        }
        *self != before
    }
}

pub fn turn(paths: &[PathBuf], tag: Tag) -> io::Result<()> {
    let mut all = Tags::read()?;
    all.turn(paths, tag);
    all.save()
}

pub fn follow() -> io::Result<bool> {
    let mut all = Tags::read()?;
    let changed = all.follow();
    if changed {
        all.save()?;
    }
    Ok(changed)
}

fn is_in_bin(path: &Path) -> bool {
    path.components().any(|c| c.as_os_str().eq_ignore_ascii_case("$Recycle.Bin"))
}

fn opened(path: &Path) -> Option<fs::File> {
    fs::OpenOptions::new().access_mode(0).custom_flags(FILE_FLAG_BACKUP_SEMANTICS.0 | FILE_FLAG_OPEN_REPARSE_POINT.0).open(path).ok()
}

fn about(f: &fs::File) -> Option<BY_HANDLE_FILE_INFORMATION> {
    let mut i = BY_HANDLE_FILE_INFORMATION::default();
    unsafe { GetFileInformationByHandle(HANDLE(f.as_raw_handle()), &mut i) }.ok().map(|()| i)
}

fn id_of(path: &Path) -> Option<FileId> {
    let i = about(&opened(path)?)?;
    Some(FileId { volume: i.dwVolumeSerialNumber, number: (i.nFileIndexHigh as u64) << 32 | i.nFileIndexLow as u64 })
}

fn now_at(was: &Path, id: FileId) -> Option<PathBuf> {
    let drive = opened(was.ancestors().last()?)?;
    if about(&drive)?.dwVolumeSerialNumber != id.volume {
        return None;
    }
    let what = FILE_ID_DESCRIPTOR { dwSize: size_of::<FILE_ID_DESCRIPTOR>() as u32, Type: FileIdType, Anonymous: FILE_ID_DESCRIPTOR_0 { FileId: id.number as i64 } };
    let mut b = [0u16; 2048];
    let n = unsafe {
        let h = OpenFileById(HANDLE(drive.as_raw_handle()), &what, 0, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE, None, FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OPEN_REPARSE_POINT).ok()?;
        let _closes = OwnedHandle::from_raw_handle(h.0);
        GetFinalPathNameByHandleW(h, &mut b, FILE_NAME_NORMALIZED) as usize
    };
    let path = String::from_utf16(b.get(..n).filter(|p| !p.is_empty())?).ok()?;
    Some(match path.strip_prefix(r"\\?\UNC\") {
        Some(share) => format!(r"\\{share}").into(),
        None => path.strip_prefix(r"\\?\").unwrap_or(&path).into(),
    })
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use crate::files::tests::Temp;

    pub fn tagged(all: &[(&str, &[usize])]) -> Tags {
        Tags(all.iter().map(|(p, t)| (key_of(Path::new(p)), Tagged { path: p.into(), tags: t.iter().map(|t| Tag(*t)).collect(), id: None })).collect())
    }

    #[test]
    fn names_are_kept_with_their_colours() {
        let names = with_name("", Tag(0), "Urgent");
        let names = with_name(&names, Tag(4), " My \"Clients\" / 2 = # ");
        assert_eq!(names, "red=Urgent / blue=My Clients  2");
        assert_eq!([0, 1, 4].map(|t| name_in(&names, Tag(t))), ["Urgent", "Orange", "My Clients  2"]);
        assert_eq!(with_name(&with_name(&names, Tag(0), "Red"), Tag(4), "  "), "", "the usual names need no place");
        assert_eq!(with_name("", Tag(1), &"x".repeat(200)).len(), "orange=".len() + LONGEST_NAME);
    }

    #[test]
    fn a_tag_is_put_on_and_taken_off() {
        let (a, b) = (PathBuf::from(r"C:\x\A.txt"), PathBuf::from(r"C:\x\b"));
        let mut t = Tags::default();
        t.turn(std::slice::from_ref(&a), Tag(4));
        t.turn(std::slice::from_ref(&a), Tag(0));
        assert_eq!(t.of(Path::new(r"c:\X\a.TXT")), [Tag(0), Tag(4)], "Windows does not tell large letters from small ones");
        t.turn(&[a.clone(), b.clone()], Tag(0));
        assert!(t.all_have(&[a.clone(), b.clone()], Tag(0)), "when only some have it, all get it");
        assert_eq!(t.used(), [Tag(0), Tag(4)]);
        assert_eq!(Tags::parse(&t.write()), t);
        t.turn(&[a.clone(), b.clone()], Tag(0));
        assert_eq!((t.of(&a), t.of(&b)), (&[Tag(4)][..], &[][..]));
        t.turn(&[a], Tag(4));
        assert!(t.is_empty());
    }

    #[test]
    fn a_damaged_line_costs_only_itself() {
        let t = Tags::parse("red\t\tC:\\a\nnonsense\npink\t\tC:\\b\nblue,blue\t1-x\tC:\\c\n\t\t\n");
        assert_eq!(t, tagged(&[("C:\\a", &[0]), ("C:\\c", &[4])]));
    }

    #[test]
    fn tags_go_where_the_file_goes() {
        let d = Temp::new("tags");
        let (old, new) = (d.file("old.txt"), d.0.join("Sub").join("new.txt"));
        let folder = d.file("Folder\\in it.txt").parent().unwrap().to_path_buf();
        fs::create_dir_all(new.parent().unwrap()).unwrap();
        let mut t = Tags::default();
        t.turn(&[old.clone(), folder.clone()], Tag(2));
        assert!(!t.follow(), "nothing has moved");
        fs::rename(&old, &new).unwrap();
        fs::rename(&folder, d.0.join("Renamed")).unwrap();
        assert!(t.follow());
        assert_eq!((t.of(&new), t.of(&d.0.join("Renamed"))), (&[Tag(2)][..], &[Tag(2)][..]));
        assert!(t.of(&old).is_empty() && t.of(&folder).is_empty());
        fs::remove_file(&new).unwrap();
        assert!(!t.follow(), "one that is gone may come back, from the bin for example");
        assert_eq!(t.of(&new), [Tag(2)]);
    }

    #[test]
    fn a_file_that_is_saved_anew_keeps_its_tags() {
        let d = Temp::new("tags-saved");
        let (path, draft) = (d.file("letter.txt"), d.file("draft.tmp"));
        let mut t = Tags::default();
        t.turn(std::slice::from_ref(&path), Tag(1));
        fs::rename(&path, d.0.join("letter.bak")).unwrap();
        fs::rename(&draft, &path).unwrap();
        t.follow();
        assert_eq!((t.of(&path), t.of(&d.0.join("letter.bak"))), (&[Tag(1)][..], &[][..]));
    }

    #[test]
    fn a_list_that_cannot_be_read_is_not_overwritten() {
        cfg::tests::with_folder("tags::tests::a_list_that_cannot_be_read_is_not_overwritten", || {
            turn(&["C:\\x".into()], Tag(3)).unwrap();
            let before = fs::read(file()).unwrap();
            {
                let _held = cfg::tests::locked(&file());
                assert!(turn(&["C:\\y".into()], Tag(3)).is_err());
            }
            assert_eq!(fs::read(file()).unwrap(), before);
            assert_eq!(Tags::shown(&Cfg::parse("[files]\ntags_hide = \"green\"\n")).unwrap(), Tags::default());
            assert!(!Tags::shown(&Cfg::parse("")).unwrap().is_empty());
        });
    }
}
