//! What the page shows: the names and pictures of the accounts, and the wallpaper and the way the time is written of the
//! one that is signed in.
//!
//! This runs with more rights than the user has, and the user chooses the files. So a picture must be a normal file on a
//! disk of this PC, and a PNG, JPEG or BMP, which Windows can read itself. Decoders of other programs never run here.
//! (Reading with the user's own rights does not work: the sign-in screen may not ask for them, Windows says 1300.)
use crate::{log, page::{Me, time_format}, win::wide};
use windows::{
    Wdk::{
        Foundation::OBJECT_ATTRIBUTES,
        Storage::FileSystem::{FILE_NON_DIRECTORY_FILE, FILE_OPEN, FILE_SYNCHRONOUS_IO_NONALERT, NtCreateFile},
    },
    Win32::{
        Foundation::{GENERIC_ALL, GENERIC_READ, HANDLE, HLOCAL, LUID, OBJ_CASE_INSENSITIVE, OBJ_DONT_REPARSE, UNICODE_STRING},
        Security::{Authorization::*, *},
        Storage::FileSystem::{FILE_ATTRIBUTE_NORMAL, FILE_GENERIC_READ, FILE_READ_DATA, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDriveTypeW, QueryDosDeviceW},
        System::{Registry::*, SystemServices::{ACCESS_ALLOWED_ACE_TYPE, ACCESS_DENIED_ACE_TYPE, SE_GROUP_ENABLED}, WindowsProgramming::GetComputerNameW},
    },
    core::*,
};
use std::{fs::File, io::Read, os::windows::io::{AsRawHandle, FromRawHandle}};

/// An account that can sign in here.
#[derive(Clone)]
pub struct Account {
    pub sid: String,
    pub name: String,
    pub shown: String, // the name as people read it
    pub pin: bool,     // or a password
}

pub struct Person {
    pub me: Me,
    pub pin: bool,
}

pub struct User {
    pub people: Vec<Person>,
    pub start: usize, // the one that is signed in, or was last
    pub first: bool,  // nobody is signed in yet
    pub known: bool,  // who has a PIN
    pub wall: Option<Vec<u8>>,
    pub clock: String,
}

fn value(root: HKEY, key: &str, name: &str) -> Option<String> {
    let mut b = [0u16; 1024];
    let mut n = size_of_val(&b) as u32;
    unsafe { RegGetValueW(root, PCWSTR(wide(key).as_ptr()), PCWSTR(wide(name).as_ptr()), RRF_RT_REG_SZ | RRF_RT_REG_EXPAND_SZ, None, Some(b.as_mut_ptr().cast()), Some(&mut n)) }.ok().ok()?;
    Some(String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0)?])).filter(|s| !s.is_empty())
}

/// Who signed in last.
pub fn last() -> Option<String> {
    value(HKEY_LOCAL_MACHINE, "SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\Authentication\\LogonUI", "LastLoggedOnUserSID")
}

/// A picture that Windows itself can read.
fn plain(b: &[u8]) -> bool {
    b.starts_with(b"\x89PNG") || b.starts_with(b"\xff\xd8\xff") || b.starts_with(b"BM")
}

/// "C:\\..." on a disk of this PC. Nothing from a network, a stick or a device.
fn local(path: &str) -> bool {
    let b = path.as_bytes();
    b.len() > 3 && b[0].is_ascii_alphabetic() && &b[1..3] == b":\\" && unsafe { GetDriveTypeW(PCWSTR(wide(&path[..3]).as_ptr())) } == 3 // DRIVE_FIXED
}

fn open_without_links(path: &str) -> Option<File> {
    let path = std::path::absolute(path).ok()?;
    let path = path.to_str().filter(|p| local(p))?;
    let mut disk = [0u16; 1024];
    unsafe { QueryDosDeviceW(PCWSTR(wide(&path[..2]).as_ptr()), Some(&mut disk)) };
    let mut name: Vec<u16> = disk.into_iter().take_while(|c| *c != 0).chain(path[2..].encode_utf16()).collect();
    let bytes = u16::try_from(size_of_val(&name[..])).ok()?;
    let name = UNICODE_STRING { Length: bytes, MaximumLength: bytes, Buffer: PWSTR(name.as_mut_ptr()) };
    let what = OBJECT_ATTRIBUTES { Length: size_of::<OBJECT_ATTRIBUTES>() as u32, ObjectName: &name, Attributes: OBJ_CASE_INSENSITIVE | OBJ_DONT_REPARSE, ..Default::default() };
    let (mut file, mut state) = Default::default();
    unsafe {
        let shared = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
        NtCreateFile(&mut file, FILE_GENERIC_READ, &what, &mut state, None, FILE_ATTRIBUTE_NORMAL, shared, FILE_OPEN, FILE_SYNCHRONOUS_IO_NONALERT | FILE_NON_DIRECTORY_FILE, None, 0).ok().ok()?;
        Some(File::from_raw_handle(file.0))
    }
}

const GROUPS_OF_EVERY_ACCOUNT: [WELL_KNOWN_SID_TYPE; 5] = [WinWorldSid, WinAuthenticatedUserSid, WinBuiltinUsersSid, WinInteractiveSid, WinLocalSid];

fn is_of_this_pc(account: PSID) -> Result<bool> {
    unsafe {
        let (mut name, mut n) = ([0u16; 256], 256);
        GetComputerNameW(Some(PWSTR(name.as_mut_ptr())), &mut n)?;
        let (mut sid, mut size) = ([0u32; SECURITY_MAX_SID_SIZE as usize / 4], SECURITY_MAX_SID_SIZE);
        let (mut place, mut m, mut kind) = ([0u16; 256], 256, SID_NAME_USE::default());
        let pc = PSID(sid.as_mut_ptr().cast());
        LookupAccountNameW(None, PCWSTR(name.as_ptr()), Some(pc), &mut size, Some(PWSTR(place.as_mut_ptr())), &mut m, &mut kind)?;
        let mut same = BOOL::default();
        EqualDomainSid(account, pc, &mut same)?;
        Ok(same.as_bool())
    }
}

unsafe fn kinds_and_rights(list: *const ACL) -> Result<Vec<(u32, u32)>> {
    let entries = unsafe { list.as_ref() }.map_or(0, |l| l.AceCount as u32);
    let one = |i| unsafe {
        let mut entry = std::ptr::null_mut();
        GetAce(list, i, &mut entry)?;
        let entry = &*entry.cast::<ACCESS_DENIED_ACE>();
        Ok((entry.Header.AceType as u32, entry.Mask))
    };
    (0..entries).map(one).collect()
}

fn may_read(sid: &str, f: &File) -> Result<bool> {
    unsafe {
        let (mut rights, mut list) = (PSECURITY_DESCRIPTOR::default(), std::ptr::null_mut());
        GetSecurityInfo(HANDLE(f.as_raw_handle()), SE_FILE_OBJECT, OWNER_SECURITY_INFORMATION | GROUP_SECURITY_INFORMATION | DACL_SECURITY_INFORMATION, None, None, Some(&mut list), None, Some(&mut rights)).ok()?;
        let _rights = Owned::new(HLOCAL(rights.0));
        let entries = kinds_and_rights(list)?;
        if entries.iter().any(|(kind, _)| !matches!(*kind, ACCESS_ALLOWED_ACE_TYPE | ACCESS_DENIED_ACE_TYPE)) {
            return Ok(false);
        }
        let mut account = PSID::default();
        ConvertStringSidToSidW(&HSTRING::from(sid), &mut account)?;
        let _account = Owned::new(HLOCAL(account.0));

        let mut manager = Owned::new(AUTHZ_RESOURCE_MANAGER_HANDLE::default());
        AuthzInitializeResourceManager(AUTHZ_RM_FLAG_NO_AUDIT.0, None, None, None, None, &mut *manager)?;
        let mut alone = Owned::new(AUTHZ_CLIENT_CONTEXT_HANDLE::default());
        let with_its_groups = is_of_this_pc(account).unwrap_or(false) && AuthzInitializeContextFromSid(0, account, *manager, None, LUID::default(), None, &mut *alone).is_ok();
        if !with_its_groups {
            if entries.iter().any(|(kind, rights)| *kind == ACCESS_DENIED_ACE_TYPE && rights & (FILE_READ_DATA.0 | GENERIC_READ.0 | GENERIC_ALL.0) != 0) {
                return Ok(false);
            }
            AuthzInitializeContextFromSid(AUTHZ_SKIP_TOKEN_GROUPS, account, *manager, None, LUID::default(), None, &mut *alone)?;
        }
        let mut sids = [[0u32; SECURITY_MAX_SID_SIZE as usize / 4]; GROUPS_OF_EVERY_ACCOUNT.len()];
        let mut groups = [SID_AND_ATTRIBUTES::default(); GROUPS_OF_EVERY_ACCOUNT.len()];
        for ((kind, sid), group) in GROUPS_OF_EVERY_ACCOUNT.into_iter().zip(&mut sids).zip(&mut groups) {
            *group = SID_AND_ATTRIBUTES { Sid: PSID(sid.as_mut_ptr().cast()), Attributes: SE_GROUP_ENABLED as u32 };
            CreateWellKnownSid(kind, None, Some(group.Sid), &mut SECURITY_MAX_SID_SIZE.clone())?;
        }
        let mut member = Owned::new(AUTHZ_CLIENT_CONTEXT_HANDLE::default());
        AuthzAddSidsToContext(*alone, Some(groups.as_ptr()), groups.len() as u32, None, 0, &mut *member)?;

        let (mut granted, mut error) = (0, 0);
        let request = AUTHZ_ACCESS_REQUEST { DesiredAccess: FILE_READ_DATA.0, ..Default::default() };
        let mut reply = AUTHZ_ACCESS_REPLY { ResultListLength: 1, GrantedAccessMask: &mut granted, Error: &mut error, ..Default::default() };
        AuthzAccessCheck(Default::default(), *member, &request, None, rights, None, &mut reply, None)?;
        Ok(error == 0 && granted & FILE_READ_DATA.0 != 0)
    }
}

fn read(path: &str, sid: &str) -> Option<Vec<u8>> {
    let mut f = open_without_links(path)?;
    let m = f.metadata().ok()?;
    if !m.is_file() || m.len() > 64 << 20 || !may_read(sid, &f).unwrap_or(false) {
        return None;
    }
    let mut b = Vec::with_capacity(m.len() as usize);
    f.read_to_end(&mut b).ok()?;
    plain(&b).then_some(b)
}

impl User {
    pub fn read(all: &[Account], start: usize, first: bool) -> Self {
        let face = |a: &Account| value(HKEY_LOCAL_MACHINE, &format!("SOFTWARE\\Microsoft\\Windows\\CurrentVersion\\AccountPicture\\Users\\{}", a.sid), "Image192").and_then(|p| read(&p, &a.sid));
        let people: Vec<_> = all.iter().map(|a| Person { me: Me { name: a.shown.clone(), face: face(a) }, pin: a.pin }).collect();
        let theirs = |key: &str, name: &str| value(HKEY_USERS, &format!("{}\\Control Panel\\{key}", all[start].sid), name);
        // Before somebody signs in, Windows has not opened their settings. The copy of the wallpaper is where it always is.
        let copy = || value(HKEY_LOCAL_MACHINE, &format!("SOFTWARE\\Microsoft\\Windows NT\\CurrentVersion\\ProfileList\\{}", all[start].sid), "ProfileImagePath").map(|p| p + "\\AppData\\Roaming\\Microsoft\\Windows\\Themes\\TranscodedWallpaper");
        let wall = theirs("Desktop", "WallPaper").or_else(copy);
        let w = wall.as_deref().and_then(|p| read(p, &all[start].sid));
        log(format!("wallpaper {} of {}, pictures {} of {}", w.is_some(), wall.is_some(), people.iter().filter(|p| p.me.face.is_some()).count(), people.len()));
        Self { people, start, first, known: true, wall: w, clock: time_format(&crate::clock(theirs("International", "sShortTime"))) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn whoami(what: &str) -> String {
        let o = std::process::Command::new("C:\\Windows\\System32\\whoami.exe").args([what, "/fo", "csv", "/nh"]).output().unwrap();
        String::from_utf8_lossy(&o.stdout).into()
    }

    #[test]
    fn the_own_groups_of_an_account_count() {
        const ADMINISTRATORS: &str = "S-1-5-32-544";
        let user = whoami("/user");
        let (name, me) = (user.split('"').nth(1).unwrap(), user.split('"').nth(3).unwrap());
        let of_this_pc = name.split('\\').next().unwrap().eq_ignore_ascii_case(&std::env::var("COMPUTERNAME").unwrap());
        let member = whoami("/groups").contains(ADMINISTRATORS);
        let file = std::env::temp_dir().join(format!("lumra-groups-{}.bmp", std::process::id()));
        std::fs::write(&file, b"BM12").unwrap();
        let open = File::open(&file).unwrap();
        let rights = |args: &[&str]| assert!(std::process::Command::new("icacls").arg(&file).args(args).output().unwrap().status.success());
        rights(&["/inheritance:r", "/grant:r", &format!("*{ADMINISTRATORS}:R"), "/remove:g", &format!("*{me}")]);
        let granted = may_read(me, &open).unwrap();
        rights(&["/grant", "*S-1-1-0:R", "/deny", &format!("*{ADMINISTRATORS}:R")]);
        let denied = !may_read(me, &open).unwrap();
        rights(&["/reset"]);
        std::fs::remove_file(&file).unwrap();
        assert_eq!((granted, denied), (member && of_this_pc, member || !of_this_pc));
    }

    #[test]
    fn only_pictures_that_the_account_may_open() {
        let me = whoami("/user").split('"').nth(3).unwrap().to_string();
        let stranger = "S-1-5-19";
        let own = std::env::temp_dir().join(format!("lumra-own-{}.bmp", std::process::id()));
        std::fs::write(&own, b"BM12").unwrap();
        let path = own.to_str().unwrap();
        let rights = |args: &[&str]| assert!(std::process::Command::new("icacls").arg(path).args(args).output().unwrap().status.success());
        let seen = || [me.as_str(), stranger, "nobody"].map(|sid| read(path, sid).is_some());
        rights(&["/inheritance:r", "/grant:r", &format!("*{me}:F")]);
        let private = seen();
        rights(&["/grant", "*S-1-5-32-545:R"]);
        let shared = seen();
        rights(&["/deny", "*S-1-5-32-546:(WD)"]);
        let guests_may_not_write = seen();
        rights(&["/deny", "*S-1-5-32-546:(RD)"]);
        let guests_may_not_read = seen();
        rights(&["/remove:d", "*S-1-5-32-546", "/deny", &format!("*{stranger}:R")]);
        let denied = seen();
        std::fs::remove_file(&own).unwrap();
        assert_eq!([guests_may_not_write, guests_may_not_read], [[true, true, false], [true, false, false]]);
        assert_eq!([private, shared, denied], [[true, false, false], [true, true, false], [true, false, false]]);
        let windows = "C:\\Windows\\Web\\Wallpaper\\Windows\\img0.jpg";
        assert_eq!(read(windows, stranger).is_some(), std::path::Path::new(windows).exists());
    }

    #[test]
    fn no_link_leads_to_a_picture() {
        let all = std::env::temp_dir().join(format!("lumra-links-{}", std::process::id()));
        let (folder, link) = (all.join("folder"), all.join("link"));
        std::fs::create_dir_all(&folder).unwrap();
        std::fs::write(folder.join("a.bmp"), b"BM12").unwrap();
        assert!(std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).args([&link, &folder]).output().unwrap().status.success());
        let me = whoami("/user").split('"').nth(3).unwrap().to_string();
        let seen = [&folder, &link].map(|d| read(d.join("a.bmp").to_str().unwrap(), &me).is_some());
        let other_way_to_write_it = read(&format!("{}/../folder/a.bmp", folder.display()), &me).is_some();
        std::fs::remove_dir(&link).unwrap();
        std::fs::remove_dir_all(&all).unwrap();
        assert_eq!((seen, other_way_to_write_it), ([true, false], true));
    }

    #[test]
    fn rights_of_a_kind_that_is_not_known_show_nothing() {
        let file = std::env::temp_dir().join(format!("lumra-kinds-{}.bmp", std::process::id()));
        std::fs::write(&file, b"BM12").unwrap();
        let open = File::open(&file).unwrap();
        let me = whoami("/user").split('"').nth(3).unwrap().to_string();
        let seen = ["D:P(A;;FA;;;WD)", "D:P(OD;;0x1;bf967aba-0de6-11d0-a285-00aa003049e2;;BU)(A;;FA;;;WD)"].map(|rights| {
            unsafe {
                let mut list = PSECURITY_DESCRIPTOR::default();
                ConvertStringSecurityDescriptorToSecurityDescriptorW(&HSTRING::from(rights), SDDL_REVISION_1, &mut list, None).unwrap();
                let _list = Owned::new(HLOCAL(list.0));
                SetFileSecurityW(&HSTRING::from(file.as_path()), DACL_SECURITY_INFORMATION, list).unwrap();
            }
            [me.as_str(), "S-1-5-19"].map(|sid| may_read(sid, &open).unwrap())
        });
        std::fs::remove_file(&file).unwrap();
        assert_eq!(seen, [[true, true], [false, false]]);
    }

    #[test]
    fn only_pictures_on_this_pc() {
        assert!(plain(b"\x89PNG\r\n") && plain(b"\xff\xd8\xff\xe0") && plain(b"BM12"));
        assert!(!plain(b"") && !plain(b"RIFFxxxxWEBP") && !plain(b"MZ") && !plain(b"<svg"));
        assert!(local("C:\\Windows\\Web\\a.jpg"));
        for p in ["", "C:", "C:\\", "\\\\server\\share\\a.png", "\\\\?\\C:\\a.png", "\\\\.\\PhysicalDrive0", "..\\a.png", "C:a.png", "1:\\a.png", "é:\\a.png"] {
            assert!(!local(p), "{p}");
        }
        assert!(read("C:\\Windows\\System32\\user32.dll", "S-1-5-18").is_none());
    }
}
