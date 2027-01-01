use crate::win::wide;
use std::{fs, path::PathBuf};
use windows::{
    Win32::{
        Foundation::PROPERTYKEY,
        Storage::EnhancedStorage::{PKEY_AppUserModel_IsDestListSeparator, PKEY_Title},
        System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance, IPersistStream, IStream, STREAM_SEEK_CUR, STREAM_SEEK_SET},
        UI::{
            Shell::{
                CMF_DEFAULTONLY, CMINVOKECOMMANDINFO, FOLDERID_RoamingAppData, IContextMenu, IShellLinkW,
                PropertiesSystem::IPropertyStore, SHCreateMemStream, SHLoadIndirectString, ShellLink,
            },
            WindowsAndMessaging::{CreatePopupMenu, DestroyMenu, GetMenuDefaultItem, SW_SHOWNORMAL},
        },
    },
    core::*,
};

const LINK: [u8; 16] = [1, 0x14, 2, 0, 0, 0, 0, 0, 0xc0, 0, 0, 0, 0, 0, 0, 0x46];
const END: u32 = 0xbabf_fbab;
const HEAD: usize = 12;
const NAMED: u32 = 0;
const KNOWN: u32 = 1;
const TASKS: u32 = 2;
const MOST_NAMED: usize = 6;
const MOST_TASKS: usize = 10;
const MOST_LETTERS: usize = 46;
const FIRST_COMMAND: u32 = 1;

#[derive(Clone)]
pub struct Task {
    pub name: String,
    link: IShellLinkW,
}

pub struct Group {
    pub heading: String,
    pub tasks: Vec<Task>,
}

impl Task {
    pub fn start(&self) -> Result<()> {
        unsafe {
            let m: IContextMenu = self.link.cast()?;
            let menu = CreatePopupMenu()?;
            let started = m.QueryContextMenu(menu, 0, FIRST_COMMAND, 0x7fff, CMF_DEFAULTONLY).ok().and_then(|()| {
                let usual = GetMenuDefaultItem(menu, 0, Default::default());
                let verb = PCSTR(usual.saturating_sub(FIRST_COMMAND) as usize as *const u8);
                m.InvokeCommand(&CMINVOKECOMMANDINFO { cbSize: size_of::<CMINVOKECOMMANDINFO>() as u32, lpVerb: verb, nShow: SW_SHOWNORMAL.0, ..Default::default() })
            });
            let _ = DestroyMenu(menu);
            started
        }
    }
}

pub fn of<'a>(ids: impl IntoIterator<Item = &'a str>) -> Vec<Group> {
    let Some(dir) = crate::files::known(&FOLDERID_RoamingAppData).map(|d| d.join(r"Microsoft\Windows\Recent\CustomDestinations")) else { return vec![] };
    let file = |id: &str| -> PathBuf { dir.join(format!("{:x}.customDestinations-ms", hash(id))) };
    ids.into_iter().filter(|id| !id.is_empty()).find_map(|id| fs::read(file(id)).ok()).map_or(vec![], |b| read(&b))
}

fn hash(id: &str) -> u64 {
    id.to_uppercase().encode_utf16().flat_map(u16::to_le_bytes).fold(u64::MAX, |h, b| {
        (0..8).fold(h ^ u64::from(b), |h, _| if h & 1 == 1 { (h >> 1) ^ 0x92c6_4265_d321_39a4 } else { h >> 1 })
    })
}

fn read(b: &[u8]) -> Vec<Group> {
    let mut groups = vec![];
    let Some(s) = (unsafe { SHCreateMemStream(Some(b)) }) else { return groups };
    let _ = group_by_group(&s, b, &mut groups);
    groups.retain(|g: &Group| !g.tasks.is_empty());
    groups
}

fn group_by_group(s: &IStream, b: &[u8], groups: &mut Vec<Group>) -> Option<()> {
    let mut at = HEAD;
    for _ in 0..number(b, 4)? {
        let kind = number(b, at)?;
        at += 4;
        match kind {
            KNOWN => at += 4,
            NAMED | TASKS => {
                let mut heading = String::new();
                if kind == NAMED {
                    let end = at + 2 + 2 * usize::from(u16::from_le_bytes(b.get(at..at + 2)?.try_into().ok()?));
                    heading = shown(&letters(b.get(at + 2..end)?)).unwrap_or_default();
                    at = end;
                }
                let n = number(b, at)?;
                at += 4;
                let mut tasks = vec![];
                for _ in 0..n {
                    if b.get(at..at + LINK.len())? != LINK {
                        return None;
                    }
                    let (link, end) = load(s, at + LINK.len()).ok()?;
                    at = end;
                    tasks.extend(name(&link).map(|name| Task { name, link }));
                }
                tasks.truncate(if kind == TASKS { MOST_TASKS } else { MOST_NAMED });
                groups.push(Group { heading, tasks });
            }
            _ => return None,
        }
        if number(b, at)? != END {
            return None;
        }
        at += 4;
    }
    Some(())
}

fn letters(b: &[u8]) -> String {
    String::from_utf16_lossy(&b.chunks_exact(2).map(|c| u16::from_le_bytes([c[0], c[1]])).collect::<Vec<_>>())
}

fn number(b: &[u8], at: usize) -> Option<u32> {
    Some(u32::from_le_bytes(b.get(at..at + 4)?.try_into().ok()?))
}

fn load(s: &IStream, from: usize) -> Result<(IShellLinkW, usize)> {
    unsafe {
        s.Seek(from as i64, STREAM_SEEK_SET, None)?;
        let link: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER)?;
        link.cast::<IPersistStream>()?.Load(s)?;
        let mut end = 0;
        s.Seek(0, STREAM_SEEK_CUR, Some(&mut end))?;
        Ok((link, end as usize))
    }
}

fn name(link: &IShellLinkW) -> Option<String> {
    let p: IPropertyStore = link.cast().ok()?;
    let of = |k: &PROPERTYKEY| unsafe { p.GetValue(k) }.ok().map(|v| v.to_string()).filter(|s| !s.is_empty());
    if of(&PKEY_AppUserModel_IsDestListSeparator).is_some_and(|s| s != "0") {
        return None;
    }
    shown(&of(&PKEY_Title)?)
}

fn shown(name: &str) -> Option<String> {
    let name = if stands_for_another(name) { spelled_out(name)? } else { name.into() };
    Some(name.chars().take(MOST_LETTERS).collect())
}

fn stands_for_another(name: &str) -> bool {
    let Some(rest) = name.strip_prefix('@') else { return false };
    if let Some(package) = rest.strip_prefix('{') {
        return package.split_once('?').is_some_and(|(p, _)| is_plain(p));
    }
    let Some((file, _)) = rest.rsplit_once(",-") else { return false };
    let file = file.to_lowercase();
    let windows = std::env::var("SystemRoot").unwrap_or_default().to_lowercase();
    let inside = [windows.as_str(), "%systemroot%", "%windir%"].iter().filter(|w| !w.is_empty()).find_map(|w| file.strip_prefix(w));
    is_plain(&file) || inside.is_some_and(|p| p.starts_with('\\') && !p.contains("..") && !p.contains('%'))
}

fn is_plain(name: &str) -> bool {
    !name.is_empty() && !name.contains(['\\', '/', ':', '%'])
}

fn spelled_out(name: &str) -> Option<String> {
    let mut b = [0u16; 256];
    unsafe { SHLoadIndirectString(PCWSTR(wide(name).as_ptr()), &mut b, None) }.ok()?;
    Some(String::from_utf16_lossy(&b[..b.iter().position(|&c| c == 0)?])).filter(|s| !s.is_empty())
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx, STATFLAG_NONAME, STATSTG, StructuredStorage::PROPVARIANT};

    const CMD: &str = r"C:\Windows\System32\cmd.exe";

    fn link(title: &str, args: &str) -> Vec<u8> {
        unsafe {
            let l: IShellLinkW = CoCreateInstance(&ShellLink, None, CLSCTX_INPROC_SERVER).unwrap();
            l.SetPath(&HSTRING::from(CMD)).unwrap();
            l.SetArguments(&HSTRING::from(args)).unwrap();
            let p: IPropertyStore = l.cast().unwrap();
            p.SetValue(&PKEY_Title, &PROPVARIANT::from(title)).unwrap();
            p.Commit().unwrap();
            let s = SHCreateMemStream(None).unwrap();
            l.cast::<IPersistStream>().unwrap().Save(&s, true).unwrap();
            let mut about = STATSTG::default();
            s.Stat(&mut about, STATFLAG_NONAME).unwrap();
            s.Seek(0, STREAM_SEEK_SET, None).unwrap();
            let mut b = vec![0u8; about.cbSize as usize];
            s.Read(b.as_mut_ptr().cast(), b.len() as u32, None).unwrap();
            [&LINK[..], &b].concat()
        }
    }

    fn list(groups: &[(u32, &str, &[Vec<u8>])]) -> Vec<u8> {
        let mut b = [2, groups.len() as u32, 0].map(u32::to_le_bytes).concat();
        for (kind, name, links) in groups {
            b.extend(kind.to_le_bytes());
            if *kind == NAMED {
                b.extend((name.encode_utf16().count() as u16).to_le_bytes());
                b.extend(name.encode_utf16().flat_map(u16::to_le_bytes));
            }
            b.extend(if *kind == KNOWN { u32::MAX } else { links.len() as u32 }.to_le_bytes());
            b.extend(links.concat());
            b.extend(END.to_le_bytes());
        }
        b
    }

    fn names(all: &[Group]) -> Vec<(&str, Vec<&str>)> {
        all.iter().map(|g| (g.heading.as_str(), g.tasks.iter().map(|t| t.name.as_str()).collect())).collect()
    }

    #[test]
    fn the_file_of_an_app_is_found_by_its_name() {
        assert_eq!(hash("Microsoft.Windows.Explorer"), 0xf01b_4d95_cf55_d32a);
        assert_eq!(hash("CHROME"), hash("chrome"));
    }

    #[test]
    fn a_title_never_leads_to_another_computer() {
        for (name, looked_up) in [
            ("@{Microsoft.WindowsTerminal_1.0_x64__8wekyb3d8bbwe?ms-resource://Microsoft.WindowsTerminal/Resources/Name}", true),
            ("@shell32.dll,-22912", true),
            (r"@%SystemRoot%\System32\shell32.dll,-22912", true),
            (r"@C:\Windows\System32\shell32.dll,-22912", true),
            (r"@\\elsewhere\share\x.dll,-1", false),
            ("@//elsewhere/share/x.dll,-1", false),
            (r"@\\?\UNC\elsewhere\share\x.dll,-1", false),
            (r"@%SystemRoot%\..\..\elsewhere\x.dll,-1", false),
            (r"@%LOGONSERVER%\share\x.dll,-1", false),
            (r"@Z:\x.dll,-1", false),
            (r"@{\\elsewhere\share\resources.pri?ms-resource://a/b}", false),
            ("@{file://elsewhere/share?ms-resource://a/b}", false),
            ("@someone said hello", false),
            ("@", false),
            ("New window", false),
        ] {
            assert_eq!(stands_for_another(name), looked_up, "{name}");
        }
        assert_eq!(shown(r"@\\elsewhere\share\x.dll,-1").as_deref(), Some(r"@\\elsewhere\share\x.dll,-1"));
        assert!(shown("@shell32.dll,-22912").is_some_and(|s| !s.starts_with('@')));
    }

    #[test]
    fn every_group_is_read() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let one = |t: &str| link(t, "");
        let b = list(&[(KNOWN, "", &[]), (NAMED, "Recently closed", &[one("A page")]), (TASKS, "", &[one("New window"), one("New private window")])]);
        assert_eq!(names(&read(&b)), [("Recently closed", vec!["A page"]), ("", vec!["New window", "New private window"])]);
        let many: Vec<_> = (0..14).map(|i| one(&i.to_string())).collect();
        assert_eq!(read(&list(&[(NAMED, "x", &many), (TASKS, "", &many)])).iter().map(|g| g.tasks.len()).collect::<Vec<_>>(), [MOST_NAMED, MOST_TASKS]);
    }

    #[test]
    fn a_file_that_ends_early_or_is_something_else_does_no_harm() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let b = list(&[(TASKS, "", &[link("New window", "")]), (TASKS, "", &[link("More", "")])]);
        for n in 0..b.len() {
            assert!(read(&b[..n]).len() <= 2, "{n}");
        }
        assert!(read(&[0xff; 64]).is_empty());
    }

    #[test]
    fn an_action_starts_what_it_stands_for() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let mark = std::env::temp_dir().join(format!("lumra-task-{}", std::process::id()));
        let b = list(&[(TASKS, "", &[link("Make a folder", &format!("/c mkdir \"{}\"", mark.display()))])]);
        read(&b)[0].tasks[0].start().unwrap();
        let made = (0..100).any(|_| {
            std::thread::sleep(std::time::Duration::from_millis(50));
            mark.is_dir()
        });
        let _ = fs::remove_dir(&mark);
        assert!(made);
    }

    #[test]
    #[ignore = "shows what the apps on this PC offer"]
    fn what_the_apps_here_offer() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        for id in ["chrome", "Brave", "Microsoft.VisualStudioCode", "Microsoft.WindowsTerminal_8wekyb3d8bbwe!App", "Claude_pzs8sxrjxfjjc!Claude", "OpenAI.Codex_2p2nqsd0c76g0!App", r"{1AC14E77-02E7-4E5D-B744-2EB1AE5198B7}\WindowsPowerShell\v1.0\powershell.exe"] {
            let t = std::time::Instant::now();
            let all = of([id]);
            println!("{id} {:?}: {:?}", t.elapsed(), names(&all));
        }
    }
}
