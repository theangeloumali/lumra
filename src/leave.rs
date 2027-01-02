//! Uninstalling from the settings window. install.ps1 leaves its counterpart in the settings folder. That does the work, because
//! a program cannot delete itself while it runs.
use crate::cfg;
use std::{ffi::OsStr, os::windows::process::CommandExt, path::{Path, PathBuf}, process::Command};

const NO_WINDOW: u32 = 0x0800_0000; // CREATE_NO_WINDOW

/// The folder of Windows.
pub fn windows() -> PathBuf {
    std::env::var_os("SystemRoot").unwrap_or("C:\\Windows".into()).into()
}

/// Without the black window that a program for the terminal opens.
pub fn quiet(c: &mut Command) -> &mut Command {
    c.creation_flags(NO_WINDOW)
}

/// Starts a PowerShell script that goes on when Lumra ends.
pub fn script(file: &Path, words: &[&OsStr]) -> std::io::Result<()> {
    let mut c = Command::new(windows().join("System32\\WindowsPowerShell\\v1.0\\powershell.exe"));
    c.args(["-NoProfile", "-ExecutionPolicy", "Bypass", "-File"]).arg(file).args(words);
    quiet(&mut c).current_dir(windows()).spawn().map(drop) // it could not delete the folder it stands in
}

fn uninstaller() -> PathBuf {
    cfg::dir().join("uninstall").join("uninstall.ps1")
}

/// False for a copy that was not installed with install.ps1, or by one from before 0.2.3.
pub fn possible() -> bool {
    uninstaller().is_file()
}

/// What the script is told. -Window: there is no terminal, so it says in a window how it went.
fn words(all: bool) -> &'static [&'static str] {
    if all { &["-Window", "-All"] } else { &["-Window"] }
}

/// Starts the uninstaller, which first asks Lumra to quit. With `all` it deletes the settings too.
pub fn go(all: bool) -> std::io::Result<()> {
    // A copy with its own settings folder is a test: it only writes down what it would have done.
    if std::env::var_os("LUMRA_CONFIG").is_some() {
        return std::fs::write(cfg::dir().join("uninstall.txt"), words(all).join(" "));
    }
    script(&uninstaller(), &words(all).iter().map(OsStr::new).collect::<Vec<_>>())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_script_knows_these_words() {
        let text = include_str!("../uninstall.ps1");
        let line = text.lines().find(|l| l.starts_with("param(")).unwrap();
        assert!(words(true).iter().all(|w| line.contains(&format!("${}", &w[1..]))), "{line}");
        assert!(!words(false).contains(&"-All"));
    }

    #[test]
    fn the_installer_brings_all_that_the_script_needs() {
        let (i, u) = (include_str!("../install.ps1"), include_str!("../uninstall.ps1"));
        let copied: Vec<&str> = i.lines().filter(|l| l.contains("Copy-Item") && l.contains("$Home2\\uninstall")).collect();
        let needed: Vec<&str> = u.split("$PSScriptRoot\\tools\\").skip(1).map(|p| p.split('"').next().unwrap()).collect();
        assert_eq!(needed, ["common.ps1", "start-menu.ps1"]);
        for part in needed.iter().chain(&["uninstall.ps1"]) {
            assert!(copied.iter().any(|l| l.contains(part)), "{part}");
        }
    }
}
