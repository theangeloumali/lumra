//! Updates from GitHub. Lumra only goes online for this when somebody clicks Check Now or Update, or once a day when that
//! is switched on. It reads the checksums of the newest release, which also tell its version, and the list of changes. What it
//! downloads has to match its checksum. Then tools/update.ps1 puts it in place, because a program cannot replace itself.
use crate::{cfg, leave, screens, win::wide};
use std::{
    cell::{Cell, RefCell},
    ffi::c_void,
    fs,
    path::{Path, PathBuf},
    process::Command,
    time::{Duration, Instant, SystemTime},
};
use windows::{
    Win32::{
        Foundation::*,
        Networking::WinHttp::*,
        Security::Cryptography::{BCRYPT_SHA256_ALG_HANDLE, BCryptHash},
        UI::WindowsAndMessaging::*,
    },
    core::*,
};

pub const NOW: &str = env!("CARGO_PKG_VERSION");
const SITE: &str = "https://github.com";
const HOME: &str = env!("CARGO_PKG_REPOSITORY");
pub const PAGE: &str = concat!(env!("CARGO_PKG_REPOSITORY"), "/releases/latest");
/// Tells the desktop that there is something new to read in `update.txt`.
pub const HEARD: usize = 68;

const DAY: Duration = Duration::from_secs(24 * 3600);
const HOUR: Duration = Duration::from_secs(3600);
const MOST: usize = 60 << 20; // a download ten times as large as today's is none of ours

/// What the settings window shows.
#[derive(Clone, PartialEq, Debug)]
pub enum State {
    /// Nobody asked yet, or a while ago.
    Idle,
    Asking,
    /// This is the newest one.
    Newest,
    Found(Fresh),
    /// So many percent of the download are here.
    Loading(u32),
    /// It is unpacked in this folder.
    Ready(PathBuf, String),
    Failed(String),
}

/// A newer version.
#[derive(Clone, PartialEq, Debug)]
pub struct Fresh {
    pub version: String,
    pub changes: Vec<String>,
}

fn parts(v: &str) -> Vec<u32> {
    v.trim().split('.').map(|p| p.parse().unwrap_or(0)).collect()
}

/// Is the first version older than the second? 0.2.9 is older than 0.2.10.
pub fn older(a: &str, b: &str) -> bool {
    parts(a) < parts(b)
}

/// Only numbers and dots, because it becomes a part of addresses, file names and a command.
fn valid(v: &str) -> bool {
    let p: Vec<&str> = v.split('.').collect();
    p.len() == 3 && p.iter().all(|n| (1..=4).contains(&n.len()) && n.bytes().all(|b| b.is_ascii_digit()))
}

/// The version and the checksum of Lumra in SHA256SUMS.txt. The sign-in page stands there too.
fn newest(sums: &str) -> Option<(String, String)> {
    sums.lines().find_map(|l| {
        let (sum, name) = l.trim().split_once(char::is_whitespace)?;
        let v = name.trim_start().strip_prefix("lumra-")?.strip_suffix("-x64.zip")?;
        (valid(v) && sum.len() == 64 && sum.bytes().all(|b| b.is_ascii_hexdigit())).then(|| (v.into(), sum.to_lowercase()))
    })
}

/// The first changes of a version in CHANGELOG.md, as short as they fit in a question.
fn changes(log: &str, version: &str) -> Vec<String> {
    let mine = |l: &str| l.strip_prefix("## ").is_some_and(|l| l.split(',').next() == Some(version));
    let short = |l: &str| {
        let l = l.replace(['*', '`'], "");
        let end = l.find(": ").into_iter().chain(l.find(". ")).min().unwrap_or(l.len());
        let t: String = l[..end].trim_end_matches('.').chars().filter(|c| !c.is_control()).collect();
        if t.chars().count() <= 76 { t } else { t.chars().take(75).collect::<String>().rsplit_once(' ').map_or("", |w| w.0).to_string() + "\u{2026}" }
    };
    log.lines().skip_while(|l| !mine(l)).skip(1).take_while(|l| !l.starts_with("## ")).filter_map(|l| l.strip_prefix("- ")).map(short).take(4).collect()
}

fn hex(data: &[u8]) -> Option<String> {
    let mut sum = [0u8; 32];
    unsafe { BCryptHash(BCRYPT_SHA256_ALG_HANDLE, None, data, &mut sum) }.is_ok().then(|| sum.iter().map(|b| format!("{b:02x}")).collect())
}

struct Net(*mut c_void);

impl Net {
    fn new(h: *mut c_void) -> Result<Self> {
        if h.is_null() { Err(Error::from_thread()) } else { Ok(Self(h)) }
    }
}
impl Drop for Net {
    fn drop(&mut self) {
        let _ = unsafe { WinHttpCloseHandle(self.0) };
    }
}

const AWAY: &str = "GitHub could not be reached. Try again later.";
const GONE: u32 = 404;

#[derive(Clone, Copy, PartialEq, Debug)]
enum Miss {
    NotThere,
    Away,
}

impl From<Error> for Miss {
    fn from(_: Error) -> Self {
        Miss::Away
    }
}

impl From<Miss> for String {
    fn from(_: Miss) -> Self {
        AWAY.into()
    }
}

fn ours(path: &str) -> String {
    format!("{}{path}", HOME.trim_start_matches(SITE))
}

/// Reads a file over https. Windows checks the certificate and does not follow a way to http. Only the name "Lumra" is sent.
fn read(host: &str, path: &str, most: usize, seen: &mut dyn FnMut(usize, usize)) -> std::result::Result<Vec<u8>, Miss> {
    unsafe {
        let s = Net::new(WinHttpOpen(w!("Lumra"), WINHTTP_ACCESS_TYPE_AUTOMATIC_PROXY, PCWSTR::null(), PCWSTR::null(), 0))?;
        WinHttpSetTimeouts(s.0, 10_000, 10_000, 15_000, 15_000)?;
        let c = Net::new(WinHttpConnect(s.0, PCWSTR(wide(host).as_ptr()), INTERNET_DEFAULT_HTTPS_PORT, 0))?;
        let r = Net::new(WinHttpOpenRequest(c.0, w!("GET"), PCWSTR(wide(path).as_ptr()), PCWSTR::null(), PCWSTR::null(), std::ptr::null(), WINHTTP_FLAG_SECURE))?;
        WinHttpSendRequest(r.0, None, None, 0, 0, 0)?;
        WinHttpReceiveResponse(r.0, std::ptr::null_mut())?;
        let number = |what: u32| {
            let (mut v, mut n) = (0u32, 4u32);
            WinHttpQueryHeaders(r.0, what | WINHTTP_QUERY_FLAG_NUMBER, PCWSTR::null(), Some(&mut v as *mut _ as *mut _), &mut n, std::ptr::null_mut()).map(|_| v)
        };
        match number(WINHTTP_QUERY_STATUS_CODE)? {
            200 => {}
            GONE => return Err(Miss::NotThere),
            _ => return Err(Miss::Away),
        }
        let all = number(WINHTTP_QUERY_CONTENT_LENGTH).unwrap_or(0) as usize;
        let (mut data, mut part) = (vec![], vec![0u8; 64 << 10]);
        loop {
            let mut n = 0;
            WinHttpReadData(r.0, part.as_mut_ptr().cast(), part.len() as u32, &mut n)?;
            if n == 0 {
                break;
            }
            data.extend_from_slice(&part[..n as usize]);
            if data.len() > most {
                return Err(Miss::Away);
            }
            seen(data.len(), all);
        }
        if all != 0 && data.len() != all {
            return Err(Miss::Away); // it broke off
        }
        Ok(data)
    }
}

/// A copy with its own settings folder is a test. It never goes online, and finds the files in the folder "server" there.
fn test() -> bool {
    std::env::var_os("LUMRA_CONFIG").is_some()
}

fn get(host: &str, path: &str, most: usize, seen: &mut dyn FnMut(usize, usize)) -> std::result::Result<Vec<u8>, Miss> {
    if test() {
        let server = cfg::dir().join("server");
        let d = fs::read(server.join(path.rsplit('/').next().unwrap_or(""))).map_err(|_| if server.is_dir() { Miss::NotThere } else { Miss::Away })?;
        for i in 1..=4 {
            seen(d.len() * i / 4, d.len());
            std::thread::sleep(Duration::from_millis(150));
        }
        return Ok(d);
    }
    read(host, path, most, seen)
}

fn answer(sums: std::result::Result<String, Miss>) -> std::result::Result<Option<(String, String)>, String> {
    match sums {
        Ok(t) => newest(&t).map(Some).ok_or_else(|| "The newest version could not be read. Try again later.".into()),
        Err(Miss::NotThere) => Ok(None),
        Err(Miss::Away) => Err(AWAY.into()),
    }
}

fn sums() -> std::result::Result<Option<(String, String)>, String> {
    answer(get("github.com", &ours("/releases/latest/download/SHA256SUMS.txt"), 64 << 10, &mut |_, _| ()).map(|t| String::from_utf8_lossy(&t).into()))
}

fn paper() -> PathBuf {
    cfg::dir().join("update.txt")
}

/// Asks GitHub which version is the newest, writes that down and tells the desktop. This takes a moment.
pub fn ask() -> State {
    let v = match sums() {
        Ok(newest) => newest.map_or_else(|| NOW.to_string(), |(v, _)| v),
        Err(e) => return State::Failed(e),
    };
    let found = older(NOW, &v).then(|| {
        let log = get("raw.githubusercontent.com", &ours(&format!("/v{v}/CHANGELOG.md")), 1 << 20, &mut |_, _| ());
        Fresh { changes: log.map(|t| changes(&String::from_utf8_lossy(&t), &v)).unwrap_or_default(), version: v.clone() }
    });
    let _ = fs::write(paper(), [vec![v], found.iter().flat_map(|f| f.changes.clone()).collect()].concat().join("\n"));
    for h in (1..=screens::list().len()).filter_map(screens::window) {
        let _ = unsafe { PostMessageW(Some(h), crate::COMMAND, WPARAM(HEARD), LPARAM(0)) };
    }
    found.map_or(State::Newest, State::Found)
}

/// The newer version that was found earlier.
pub fn known() -> Option<Fresh> {
    let t = fs::read_to_string(paper()).ok()?;
    let mut l = t.lines();
    let version = l.next()?.trim().to_string();
    (valid(&version) && older(NOW, &version)).then(|| Fresh { version, changes: l.map(Into::into).collect() })
}

/// Downloads the newest version, checks and unpacks it. `seen` hears how much is here, in percent.
pub fn load(wanted: &str, seen: &mut dyn FnMut(u32)) -> State {
    match unpacked(wanted, seen) {
        Ok((folder, version)) => State::Ready(folder, version),
        Err(e) => State::Failed(e),
    }
}

fn agreed(newest: Option<(String, String)>, wanted: &str) -> std::result::Result<(String, String), String> {
    match newest.filter(|(v, _)| older(NOW, v)) {
        None => Err("This is the newest version already.".into()),
        Some((v, _)) if v != wanted => Err(format!("Lumra {v} came out in the meantime, so nothing was changed. Look again.")),
        Some(found) => Ok(found),
    }
}

fn unpacked(wanted: &str, seen: &mut dyn FnMut(u32)) -> std::result::Result<(PathBuf, String), String> {
    let (v, sum) = agreed(sums()?, wanted)?;
    let zip = get("github.com", &ours(&format!("/releases/download/v{v}/lumra-{v}-x64.zip")), MOST, &mut |n, all| {
        if all > 0 {
            seen((n * 100 / all) as u32);
        }
    })?;
    if hex(&zip).as_deref() != Some(&sum) {
        return Err("The download is damaged, so nothing was changed.".into());
    }
    let room = |e: std::io::Error| format!("The download could not be unpacked. {e}");
    let to = place();
    let _ = fs::remove_dir_all(&to);
    fs::create_dir_all(&to).map_err(room)?;
    fs::write(to.join("lumra.zip"), &zip).map_err(room)?;
    let tar = leave::windows().join("System32\\tar.exe");
    let ok = leave::quiet(Command::new(tar).arg("-xf").arg(to.join("lumra.zip")).arg("-C").arg(&to)).status().map_err(room)?.success();
    let _ = fs::remove_file(to.join("lumra.zip"));
    let folder = to.join(format!("lumra-{v}"));
    if !ok || !["lumra.exe", "install.ps1", "tools\\common.ps1"].iter().all(|f| folder.join(f).is_file()) {
        return Err("The download could not be unpacked, so nothing was changed.".into());
    }
    Ok((folder, v))
}

fn place() -> PathBuf {
    cfg::dir().join("update")
}

/// False for a copy that was built here and runs from another folder: that one is not replaced.
pub fn possible() -> bool {
    let same = |p: PathBuf| p.to_string_lossy().to_lowercase() == cfg::dir().join("lumra.exe").to_string_lossy().to_lowercase();
    test() || std::env::current_exe().is_ok_and(same)
}

/// Starts the script that puts the new version in place. It first asks Lumra to quit, with all its windows.
pub fn go(folder: &Path, version: &str) -> std::io::Result<()> {
    if test() {
        return fs::write(cfg::dir().join("updating.txt"), format!("{version}\n{}", folder.display()));
    }
    let to = place();
    fs::write(to.join("common.ps1"), include_str!("../tools/common.ps1"))?;
    fs::write(to.join("update.ps1"), include_str!("../tools/update.ps1"))?;
    leave::script(&to.join("update.ps1"), &["-Folder".as_ref(), folder.as_ref(), "-Version".as_ref(), version.as_ref()])
}

thread_local! {
    static WAITS: RefCell<Option<String>> = const { RefCell::new(None) }; // the newer version, for the menu bar
    static TRIED: Cell<Option<Instant>> = const { Cell::new(None) };      // when the desktop last asked, or started
}

/// The version that waits to be installed.
pub fn waits() -> Option<String> {
    WAITS.with_borrow(|w| w.clone())
}

/// Reads again what is known, at the start and after somebody asked.
pub fn heard() {
    WAITS.set(known().map(|f| f.version));
}

/// Is it time to ask? `asked` is how long ago GitHub last answered, `tried` how long ago we last tried or started.
fn due(on: bool, asked: Option<Duration>, tried: Duration) -> bool {
    on && asked.is_none_or(|a| a >= DAY) && tried >= HOUR
}

/// Once a day a small second program asks, so nothing of it stays in the memory of the desktop.
pub fn tick(on: bool) {
    let first = Instant::now().checked_sub(HOUR - Duration::from_secs(60)); // a minute after the start
    let tried = TRIED.get().or_else(|| {
        TRIED.set(first.or_else(|| Some(Instant::now())));
        TRIED.get()
    });
    let Some(t) = tried.filter(|t| t.elapsed() >= HOUR) else { return };
    let asked = fs::metadata(paper()).and_then(|m| m.modified()).ok().map(|m| SystemTime::now().duration_since(m).unwrap_or(DAY));
    if due(on, asked, t.elapsed()) {
        TRIED.set(Some(Instant::now()));
        if let Ok(e) = std::env::current_exe() {
            let _ = Command::new(e).arg("update-check").spawn();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const SUM: &str = "19732878cbc1c6f86d8e886310bb26c193b2e3fc91eb02c278639e8f4c23f007";

    #[test]
    fn finds_the_version_and_its_checksum() {
        let sums = format!("{}  lumra-signin-0.2.3-x64.zip\n{}  lumra-0.2.3-x64.zip\n", SUM.replace('1', "2"), SUM.to_uppercase());
        assert_eq!(newest(&sums), Some(("0.2.3".into(), SUM.into())));
        for bad in ["", "<html>Not Found</html>", "abc  lumra-0.2.3-x64.zip", &format!("{SUM}  lumra-0.2.3.4-x64.zip"), &format!("{SUM}  lumra-..\\..\\x-x64.zip"), &format!("{SUM}  lumra-0.2.3' ;-x64.zip"), &format!("{SUM}  lumra-0.2.-x64.zip")] {
            assert_eq!(newest(bad), None, "{bad}");
        }
    }

    #[test]
    fn ten_is_more_than_nine() {
        assert!(older("0.2.9", "0.2.10") && older("0.2.10", "0.3.0") && older("0.9.9", "1.0.0"));
        assert!(!older("0.2.3", "0.2.3") && !older("0.3.0", "0.2.9"));
    }

    #[test]
    fn the_changes_are_short_and_of_that_version_only() {
        let log = "# Changes\r\n\r\n## 0.2.10, soon\r\n\r\n- other\r\n\r\n## 0.2.1, 3 May 2027\r\n\r\n- **Badges on icons:** a red number.\r\n- One click on `x` does it. A second one not.\r\n- Plain one.\r\n\r\n## 0.2.0, before\r\n\r\n- older\r\n";
        assert_eq!(changes(log, "0.2.1"), ["Badges on icons", "One click on x does it", "Plain one"]);
        assert!(changes(log, "9.9.9").is_empty());
        let long = changes(&format!("## 1.0.0, x\n- {}\n", "word ".repeat(40)), "1.0.0");
        assert!(long[0].chars().count() <= 76 && long[0].ends_with('\u{2026}'));
    }

    #[test]
    fn our_own_list_of_changes_can_be_read() {
        let log = include_str!("../CHANGELOG.md");
        assert!(!changes(log, NOW).is_empty(), "write down what is new in {NOW}");
    }

    #[test]
    fn checksums_are_those_everybody_uses() {
        assert_eq!(hex(b"abc").unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");
    }

    #[test]
    fn it_asks_once_a_day_and_only_when_it_may() {
        let min = Duration::from_secs(60);
        assert!(!due(false, None, DAY), "switched off");
        assert!(due(true, None, HOUR) && due(true, Some(DAY), HOUR));
        assert!(!due(true, Some(DAY - min), DAY), "it asked today");
        assert!(!due(true, None, min), "without an answer it waits an hour");
    }

    #[test]
    fn the_script_knows_these_words_and_the_installer_too() {
        let (u, i) = (include_str!("../tools/update.ps1"), include_str!("../install.ps1"));
        assert!(u.is_ascii() && include_str!("../tools/common.ps1").is_ascii(), "Windows PowerShell takes anything else for another alphabet");
        let line = |t: &str| t.lines().find(|l| l.starts_with("param(")).unwrap().to_string();
        assert!(line(u).contains("$Folder") && line(u).contains("$Version"));
        for w in ["KeepWallpaper", "KeepSuggestions", "KeepDelay", "KeepLockScreen"] {
            assert!(u.contains(&format!("-{w}")) && line(i).contains(&format!("${w}")), "{w}");
        }
    }

    #[test]
    fn no_address_leads_to_the_project_this_was_forked_from() {
        let original = ["nylla", "8444"].concat();
        for (file, text) in [("update.rs", include_str!("update.rs")), ("welcome.rs", include_str!("welcome.rs")), ("settings.rs", include_str!("settings.rs"))] {
            assert!(!text.contains(&original), "{file} would replace our version with theirs");
        }
        assert!(PAGE.starts_with(HOME) && ours("/x").ends_with("/lumra/x") && !HOME.contains(&original));
    }

    #[test]
    fn only_the_version_that_was_agreed_to_is_installed() {
        let there = |v: &str| Some((v.to_string(), SUM.to_string()));
        assert_eq!(agreed(there("9.0.1"), "9.0.1"), Ok(("9.0.1".into(), SUM.into())));
        assert!(agreed(there("9.0.2"), "9.0.1").unwrap_err().contains("9.0.2"), "it came out after the question");
        assert!(agreed(there(NOW), NOW).is_err() && agreed(None, "9.0.1").is_err());
    }

    #[test]
    fn a_project_without_a_release_has_nothing_newer() {
        assert_eq!(answer(Err(Miss::NotThere)), Ok(None));
        assert_eq!(answer(Err(Miss::Away)), Err(AWAY.to_string()));
        assert_eq!(answer(Ok(format!("{SUM}  lumra-0.2.9-x64.zip"))), Ok(Some(("0.2.9".into(), SUM.into()))));
        assert!(answer(Ok("<html>".into())).is_err());
    }

    /// Really installs what is unpacked in that folder, so only for a virtual machine: set UPDATE_FOLDER and UPDATE_VERSION.
    #[test]
    #[ignore]
    fn puts_it_in_place() {
        let (Ok(f), Ok(v)) = (std::env::var("UPDATE_FOLDER"), std::env::var("UPDATE_VERSION")) else { return };
        go(Path::new(&f), &v).unwrap();
    }

    /// Really goes online: cargo test github -- --ignored --nocapture
    #[test]
    #[ignore]
    fn github_answers() {
        let Some((v, sum)) = sums().unwrap() else { return println!("{HOME} has no release yet") };
        let (mut steps, start) = (0, Instant::now());
        let zip = get("github.com", &ours(&format!("/releases/download/v{v}/lumra-{v}-x64.zip")), MOST, &mut |_, _| steps += 1).unwrap();
        println!("{v}, {} KB in {} steps and {} ms, right: {}", zip.len() >> 10, steps, start.elapsed().as_millis(), hex(&zip).unwrap() == sum);
        let log = get("raw.githubusercontent.com", &ours(&format!("/v{v}/CHANGELOG.md")), 1 << 20, &mut |_, _| ()).unwrap();
        println!("{:#?}", changes(&String::from_utf8_lossy(&log), &v));
        assert_eq!(hex(&zip).unwrap(), sum);
        assert!(get("github.com", &ours("/releases/download/v0.0.0/none.zip"), MOST, &mut |_, _| ()) == Err(Miss::NotThere), "a file that is not there");
        assert!(read("no-such-place.invalid", "/", 99, &mut |_, _| ()) == Err(Miss::Away));
    }
}
