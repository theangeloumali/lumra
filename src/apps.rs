//! Installed apps, open windows and icons, all read through documented Windows calls.
use crate::{own, win::wide};
use std::{cell::RefCell, collections::HashMap, ffi::c_void};
use windows::{
    Win32::{
        Foundation::*,
        Graphics::{Dwm::*, Gdi::*},
        Storage::{EnhancedStorage::*, Packaging::Appx::GetApplicationUserModelId},
        System::{Com::*, Threading::*},
        UI::{
            Shell::{PropertiesSystem::*, *},
            WindowsAndMessaging::*,
        },
    },
    core::*,
};

#[derive(Clone, Debug)]
pub struct Entry {
    pub name: String,
    pub id: String,     // what Windows calls the app (AppUserModelID)
    pub target: String, // program path in lower case, empty for Store apps
}

pub const QUESTION: &str = "lumra:question";
const EXPLORER: &str = "Microsoft.Windows.Explorer";

#[derive(Default)]
pub struct Catalog {
    pub list: Vec<Entry>,
    by_id: HashMap<String, usize>,
    by_exe: HashMap<String, usize>,
    with_arguments: std::collections::HashSet<String>,
}

unsafe fn take(p: PWSTR) -> String {
    unsafe {
        let s = p.to_string().unwrap_or_default();
        CoTaskMemFree(Some(p.0 as *const c_void));
        s
    }
}

impl Catalog {
    /// Reads the same list the Start menu shows. Slow (disk), so call it from a worker thread.
    pub fn read() -> Result<Self> {
        let mut c = Self::default();
        unsafe {
            let folder: IShellItem = SHGetKnownFolderItem(&FOLDERID_AppsFolder, KF_FLAG_DEFAULT, None)?;
            let items: IEnumShellItems = folder.BindToHandler(None, &BHID_EnumItems)?;
            loop {
                let mut one = [None];
                let mut n = 0;
                if items.Next(&mut one, Some(&mut n)).is_err() || n == 0 {
                    break;
                }
                let Some(it) = one[0].take() else { break };
                let (Ok(name), Ok(id)) = (it.GetDisplayName(SIGDN_NORMALDISPLAY), it.GetDisplayName(SIGDN_PARENTRELATIVEPARSING)) else {
                    continue;
                };
                let (name, id) = (take(name), take(id));
                if it.cast::<IShellItem2>().and_then(|i| i.GetString(&PKEY_Link_Arguments)).is_ok_and(|p| !take(p).is_empty()) {
                    c.with_arguments.insert(id.to_lowercase());
                }
                let target = it
                    .cast::<IShellItem2>()
                    .and_then(|i| i.GetString(&PKEY_Link_TargetParsingPath))
                    .map(|p| take(p).to_lowercase())
                    .unwrap_or_default();
                c.add(Entry { name, id, target });
            }
        }
        let me = me().unwrap_or_default();
        for o in own::ALL {
            c.add(Entry { name: o.name.into(), id: o.id.into(), target: me.clone() });
        }
        c.list.sort_by_key(|e| e.name.to_lowercase());
        c.index();
        Ok(c)
    }

    fn add(&mut self, e: Entry) {
        self.list.push(e);
    }

    fn index(&mut self) {
        for (i, e) in self.list.iter().enumerate() {
            self.by_id.entry(e.id.to_lowercase()).or_insert(i);
        }
        if let Some(&i) = self.by_id.get(&EXPLORER.to_lowercase()) {
            self.by_exe.insert(explorer(), i);
        }
        for with_arguments in [false, true] {
            for (i, e) in self.list.iter().enumerate() {
                if e.target.ends_with(".exe") && own::by_id(&e.id).is_none() && self.with_arguments.contains(&e.id.to_lowercase()) == with_arguments {
                    self.by_exe.entry(e.target.clone()).or_insert(i);
                }
            }
        }
    }

    pub fn by_id(&self, id: &str) -> Option<&Entry> {
        self.by_id.get(&id.to_lowercase()).map(|&i| &self.list[i])
    }

    pub fn pinned_as(&self, ids: [Option<String>; 2], target: Option<String>, name: Option<String>) -> Option<String> {
        let by_exe = || target.as_ref().and_then(|t| self.by_exe.get(&t.to_lowercase())).map(|&i| &self.list[i]);
        let by_name = || name.and_then(|n| self.list.iter().find(|e| e.name.eq_ignore_ascii_case(&n)));
        let listed = ids.iter().flatten().find_map(|i| self.by_id(i)).or_else(by_name).or_else(by_exe).map(|e| e.id.clone());
        let store_app = || ids.iter().flatten().find(|i| i.contains('!')).cloned();
        let program = || target.clone().filter(|t| t.to_lowercase().ends_with(".exe"));
        listed.or_else(store_app).or_else(program)
    }

    /// Finds the app a window belongs to. Apps that are not in the Start menu are named after their file.
    pub fn of_window(&self, h: HWND) -> Option<Entry> {
        if is_question(h) {
            return Some(Entry { name: "Windows needs your permission".into(), id: QUESTION.into(), target: String::new() });
        }
        let (id, exe) = identity(h);
        if let Some(e) = id.as_deref().and_then(|i| self.by_id(i)) {
            return Some(e.clone());
        }
        let exe = exe?;
        if me().is_some_and(|m| m == exe.to_lowercase()) {
            return self.by_id(own::of(h)?.id).cloned(); // only these windows of ours count as apps
        }
        if let Some(&i) = self.by_exe.get(&exe.to_lowercase()) {
            return Some(self.list[i].clone());
        }
        Some(Entry { name: program_name(&exe), id: exe.clone(), target: exe.to_lowercase() })
    }
}

thread_local!(static NAMES: RefCell<HashMap<String, String>> = Default::default());

pub fn program_name(path: &str) -> String {
    let read = || crate::procs::description(path).or_else(|| Some(std::path::Path::new(path).file_stem()?.to_string_lossy().into())).unwrap_or_else(|| path.into());
    NAMES.with_borrow_mut(|n| n.entry(path.into()).or_insert_with(read).clone())
}

fn is_question_class(name: &str) -> bool {
    name == "$$$Secure UAP Dummy Window Class For Interim Dialog"
}

fn is_question(h: HWND) -> bool {
    let mut b = [0u16; 64];
    let n = unsafe { GetClassNameW(h, &mut b) } as usize;
    is_question_class(&String::from_utf16_lossy(&b[..n]))
}

fn explorer() -> String {
    format!("{}\\explorer.exe", std::env::var("SystemRoot").unwrap_or_else(|_| "C:\\Windows".into())).to_lowercase()
}

/// The path of this program, in lower case.
fn me() -> Option<String> {
    std::env::current_exe().ok().map(|p| p.to_string_lossy().to_lowercase())
}

pub fn told_id(h: HWND) -> Option<String> {
    let id = unsafe { SHGetPropertyStoreForWindow::<IPropertyStore>(h).and_then(|s| s.GetValue(&PKEY_AppUserModel_ID)) };
    id.ok().map(|v| v.to_string()).filter(|s| !s.is_empty())
}

fn identity(h: HWND) -> (Option<String>, Option<String>) {
    unsafe {
        let mut id = told_id(h);
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        let Ok(p) = OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) else {
            return (id, None);
        };
        if id.is_none() {
            let mut b = [0u16; 256];
            let mut n = b.len() as u32;
            if GetApplicationUserModelId(p, &mut n, Some(PWSTR(b.as_mut_ptr()))).is_ok() && n > 1 {
                id = Some(String::from_utf16_lossy(&b[..n as usize - 1]));
            }
        }
        let mut b = [0u16; 1024];
        let mut n = b.len() as u32;
        let exe = QueryFullProcessImageNameW(p, PROCESS_NAME_WIN32, PWSTR(b.as_mut_ptr()), &mut n)
            .is_ok()
            .then(|| String::from_utf16_lossy(&b[..n as usize]));
        let _ = CloseHandle(p);
        (id, exe)
    }
}

/// True for windows that Alt+Tab would show.
pub fn is_app_window(h: HWND) -> bool {
    unsafe {
        if !IsWindowVisible(h).as_bool() || GetWindowTextLengthW(h) == 0 {
            return false;
        }
        let ex = WINDOW_EX_STYLE(GetWindowLongPtrW(h, GWL_EXSTYLE) as u32);
        if ex.contains(WS_EX_TOOLWINDOW) || ex.contains(WS_EX_NOACTIVATE) {
            return false;
        }
        if !ex.contains(WS_EX_APPWINDOW) && GetWindow(h, GW_OWNER).is_ok_and(|o| !o.is_invalid()) {
            return false;
        }
        let mut cloaked = 0u32;
        let _ = DwmGetWindowAttribute(h, DWMWA_CLOAKED, &mut cloaked as *mut _ as *mut _, 4);
        let mut pid = 0;
        GetWindowThreadProcessId(h, Some(&mut pid));
        cloaked == 0 && pid != GetCurrentProcessId()
    }
}

pub fn windows() -> Vec<HWND> {
    unsafe extern "system" fn each(h: HWND, l: LPARAM) -> BOOL {
        if is_app_window(h) {
            unsafe { (*(l.0 as *mut Vec<HWND>)).push(h) };
        }
        true.into()
    }
    let mut v: Vec<HWND> = vec![];
    let _ = unsafe { EnumWindows(Some(each), LPARAM(&mut v as *mut _ as isize)) };
    v
}

pub fn activate(h: HWND) {
    // The settings window and its short-lived helpers have no dock, and no shared state yet.
    if crate::app::ready() && crate::app::app().genie.get().is_some_and(|g| g.come(h)) {
        return;
    }
    activate_now(h)
}

/// The same without the way out of the dock, for Alt+Tab.
pub fn activate_now(h: HWND) {
    unsafe {
        if IsIconic(h).as_bool() {
            show(h, SW_RESTORE);
        }
        let _ = SetForegroundWindow(h);
    }
}

pub fn minimise(h: HWND) {
    if own::of(h).is_some() {
        let _ = unsafe { PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_MINIMIZE as usize), LPARAM(0)) };
    } else {
        minimise_now(h)
    }
}

pub fn minimise_now(h: HWND) {
    if !crate::app::app().genie.get().is_some_and(|g| g.send(h)) {
        show(h, SW_MINIMIZE);
    }
}

/// Minimises, restores or zooms a window. Windows refuses that when its program has administrator rights, like Task Manager,
/// but still takes what the buttons of its title bar send. Zooming is refused both ways.
pub fn show(h: HWND, how: SHOW_WINDOW_CMD) {
    if !unsafe { ShowWindowAsync(h, how) }.as_bool() {
        if let Some(c) = button(how) {
            let _ = unsafe { PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(c as usize), LPARAM(0)) };
        }
    }
}

fn button(how: SHOW_WINDOW_CMD) -> Option<u32> {
    match how {
        SW_MINIMIZE | SW_SHOWMINNOACTIVE => Some(SC_MINIMIZE),
        SW_RESTORE => Some(SC_RESTORE),
        _ => None,
    }
}

/// Asks a window to close, also one with administrator rights.
pub fn close(h: HWND) {
    unsafe {
        if PostMessageW(Some(h), WM_CLOSE, WPARAM(0), LPARAM(0)).is_err() {
            let _ = PostMessageW(Some(h), WM_SYSCOMMAND, WPARAM(SC_CLOSE as usize), LPARAM(0));
        }
    }
}

/// Opens an app by its id, or a file, folder, settings page or web address.
pub fn open(what: &str) {
    if let Some(o) = own::by_id(what) {
        return o.open(0);
    }
    let path = if what.contains('!') || (!what.contains(':') && !what.contains('\\')) || what.starts_with('{') {
        format!("shell:AppsFolder\\{what}")
    } else {
        what.to_string()
    };
    let verb = if opens_a_folder(&path) { PCWSTR::null() } else { w!("open") };
    unsafe {
        ShellExecuteW(None, verb, PCWSTR(wide(&path).as_ptr()), None, None, SW_SHOWNORMAL);
    }
    if let Some(d) = crate::app::ready().then(|| crate::app::app().dock.get()).flatten() {
        d.launching(what);
    }
}

/// Square icon pixels, premultiplied BGRA.
#[derive(Clone)]
pub struct Pixels {
    pub size: u32,
    pub data: Vec<u8>,
}

pub fn icon(id: &str, px: i32) -> Option<Pixels> {
    unsafe {
        let direct = id.contains(":\\") || id.starts_with("shell:") || id.starts_with("::");
        let path = if direct { id.to_string() } else { format!("shell:AppsFolder\\{id}") };
        let f: IShellItemImageFactory = SHCreateItemFromParsingName(PCWSTR(wide(&path).as_ptr()), None).ok()?;
        let bmp = f.GetImage(SIZE { cx: px, cy: px }, SIIGBF_ICONONLY | SIIGBF_BIGGERSIZEOK).ok()?;
        let r = pixels(bmp);
        let _ = DeleteObject(bmp.into());
        r
    }
}

unsafe fn pixels(bmp: HBITMAP) -> Option<Pixels> {
    unsafe {
        let mut b = BITMAP::default();
        if GetObjectW(bmp.into(), size_of::<BITMAP>() as i32, Some(&mut b as *mut _ as *mut _)) == 0 || b.bmWidth != b.bmHeight {
            return None;
        }
        let mut bi = BITMAPINFO {
            bmiHeader: BITMAPINFOHEADER {
                biSize: size_of::<BITMAPINFOHEADER>() as u32,
                biWidth: b.bmWidth,
                biHeight: -b.bmHeight,
                biPlanes: 1,
                biBitCount: 32,
                ..Default::default()
            },
            ..Default::default()
        };
        let mut data = vec![0u8; (b.bmWidth * b.bmHeight * 4) as usize];
        let dc = CreateCompatibleDC(None);
        let ok = GetDIBits(dc, bmp, 0, b.bmHeight as u32, Some(data.as_mut_ptr() as *mut _), &mut bi, DIB_RGB_COLORS);
        let _ = DeleteDC(dc);
        if ok == 0 {
            return None;
        }
        if data.chunks_exact(4).all(|p| p[3] == 0) {
            data.chunks_exact_mut(4).for_each(|p| p[3] = 255); // icon without transparency
        } else {
            for p in data.chunks_exact_mut(4) {
                let a = p[3];
                p[..3].iter_mut().for_each(|c| *c = (*c).min(a)); // keep it valid for blending
            }
        }
        Some(Pixels { size: b.bmWidth as u32, data })
    }
}

fn opens_a_folder(path: &str) -> bool {
    match path.strip_prefix("shell:") {
        Some(known) => !known.starts_with("AppsFolder\\"),
        None => std::path::Path::new(path).is_dir(),
    }
}

/// Starts a program by file name, with optional arguments.
pub fn run(exe: &str, args: &str) {
    unsafe {
        ShellExecuteW(None, w!("open"), PCWSTR(wide(exe).as_ptr()), PCWSTR(wide(args).as_ptr()), None, SW_SHOWNORMAL);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_opens_with_what_the_user_chose() {
        for (path, folder) in [("shell:Downloads", true), ("C:\\Windows", true), ("shell:AppsFolder\\Chrome", false), ("C:\\Windows\\explorer.exe", false)] {
            assert_eq!(opens_a_folder(path), folder, "{path}");
        }
    }

    fn catalog(all: &[(&str, &str, &str, bool)]) -> Catalog {
        let mut c = Catalog::default();
        for (name, id, target, with_arguments) in all {
            c.add(Entry { name: (*name).into(), id: (*id).into(), target: target.to_lowercase() });
            if *with_arguments {
                c.with_arguments.insert(id.to_lowercase());
            }
        }
        c.index();
        c
    }

    #[test]
    fn a_shortcut_that_only_uses_a_program_is_not_that_program() {
        let c = catalog(&[
            ("Windows Software Development Kit", "sdk", &explorer(), true),
            ("File Explorer", EXPLORER, "", false),
            ("Mail", "mail", "C:\\b\\chrome.exe", true),
            ("Google Chrome", "chrome", "C:\\b\\chrome.exe", false),
            ("Chat", "chat", "C:\\c\\update.exe", true),
        ]);
        let of = |exe: &str| c.by_exe.get(&exe.to_lowercase()).map(|&i| c.list[i].name.as_str());
        assert_eq!(of(&explorer()), Some("File Explorer"));
        assert_eq!(of("C:\\b\\chrome.exe"), Some("Google Chrome"));
        assert_eq!(of("C:\\c\\update.exe"), Some("Chat"), "there is no better one");
    }

    #[test]
    fn a_program_outside_the_app_list_has_its_own_name() {
        assert_eq!(program_name(&explorer()), "Windows Explorer");
        assert_eq!(program_name("D:\\gone\\Old Game.exe"), "Old Game");
    }

    #[test]
    fn a_question_of_windows_is_known_by_its_kind_of_window() {
        assert!(is_question_class("$$$Secure UAP Dummy Window Class For Interim Dialog"));
        assert!(!is_question_class("Chrome_WidgetWin_1") && !is_question_class(""));
    }

    #[test]
    fn what_is_pinned_to_the_taskbar_is_found_in_the_app_list() {
        let c = catalog(&[("Google Chrome", "{6D80}\\chrome.exe", "C:\\b\\chrome.exe", false), ("Terminal", "Terminal_8wek!App", "", false)]);
        let some = |s: &str| Some(s.to_string());
        assert_eq!(c.pinned_as([None, some("terminal_8wek!App")], None, None), some("Terminal_8wek!App"));
        assert_eq!(c.pinned_as([some("Chrome"), some("Google Chrome.lnk")], some("C:\\B\\Chrome.exe"), some("Google Chrome")), some("{6D80}\\chrome.exe"));
        assert_eq!(c.pinned_as([some("Chrome"), None], some("C:\\B\\Chrome.exe"), some("My browser")), some("{6D80}\\chrome.exe"));
        assert_eq!(c.pinned_as([some("Chrome"), some("Chrome.lnk")], some("D:\\New\\new.exe"), some("New")), some("D:\\New\\new.exe"), "its entry in the Start menu is broken");
        assert_eq!(c.pinned_as([some("Chat_2p2n!App"), some("Chat_2p2n!App")], None, some("Chat")), some("Chat_2p2n!App"), "it is being updated right now");
        assert_eq!(c.pinned_as([None, some("Page.lnk")], some("mailto:a@b.c"), some("Page")), None);
    }

    #[test]
    fn a_refused_window_gets_the_buttons_of_its_title_bar() {
        assert_eq!(button(SW_MINIMIZE), Some(SC_MINIMIZE));
        assert_eq!(button(SW_SHOWMINNOACTIVE), Some(SC_MINIMIZE), "Hide Others");
        assert_eq!(button(SW_RESTORE), Some(SC_RESTORE));
        assert_eq!(button(SW_MAXIMIZE), None, "Windows refuses that one too");
    }
}
