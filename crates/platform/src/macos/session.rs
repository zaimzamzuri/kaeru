//! The user's session: their folders, the clipboard, and how this computer is called.

use super::true_path;
use crate::unix::{home, host_name};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Only Linux has them.
pub fn in_container() -> bool {
    false
}

/// Where Kaeru keeps its notes.
pub fn data_folder() -> io::Result<PathBuf> {
    let home = home().ok_or_else(|| io::Error::other("HOME is not set"))?;
    Ok(home.join("Library/Application Support/Kaeru"))
}

/// Runs one of the two small programs of macOS that know the clipboard. Tests use another clipboard than the user's.
fn board(program: &str, give: Option<&str>) -> io::Result<Vec<u8>> {
    use std::io::Write;
    let mut command = Command::new(program);
    // Without this they take letters for something else than they are. LC_ALL would count for more, whatever it says.
    command
        .env_remove("LC_ALL")
        .env("LC_CTYPE", "UTF-8")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null());
    if let Ok(name) = std::env::var("KAERU_PASTEBOARD") {
        command.args(["-pboard", &name]);
    }
    let mut child = command.spawn()?;
    if let (Some(text), Some(mut input)) = (give, child.stdin.take()) {
        input.write_all(text.as_bytes())?;
    }
    let out = child.wait_with_output()?;
    if out.status.success() { Ok(out.stdout) } else { Err(io::Error::other("macOS did not give the clipboard")) }
}

/// The text in the clipboard. Empty: there is none.
pub fn clipboard_text() -> io::Result<String> {
    Ok(String::from_utf8_lossy(&board("/usr/bin/pbpaste", None)?).into_owned())
}

pub fn set_clipboard_text(text: &str) -> io::Result<()> {
    board("/usr/bin/pbcopy", Some(text)).map(drop)
}

/// The user's folder for downloads.
pub fn downloads() -> Option<PathBuf> {
    Some(home()?.join("Downloads"))
}

/// How this computer calls itself.
pub fn computer() -> String {
    // The name that the user gave it. The one in the network has no spaces and an ending.
    let given = Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).stdin(Stdio::null()).output();
    let given = given.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|n| !n.is_empty());
    given.unwrap_or_else(host_name)
}

/// The system, its programs or everything of the user is in there. Nobody wants such a folder on another computer.
pub fn holds_the_system(path: &Path) -> bool {
    let of_system =
        ["/System", "/Library", "/Applications", "/usr", "/bin", "/sbin", "/private/etc", "/private/var/db"];
    let mine = home().map(|h| true_path(&h).unwrap_or(h));
    let programs = mine.iter().map(|h| h.join("Library"));
    let whole = mine.iter().any(|h| super::is_within(h, path));
    whole
        || of_system.iter().any(|s| super::is_within(path, Path::new(s)) || super::is_within(Path::new(s), path))
        || programs.into_iter().any(|p| super::is_within(path, &p) && cloud(path).is_none())
}

/// The program that keeps this folder the same on several computers already, if one does.
pub fn cloud(path: &Path) -> Option<String> {
    let library = home().map(|h| true_path(&h).unwrap_or(h))?.join("Library");
    if super::is_within(path, &library.join("Mobile Documents")) {
        return Some("iCloud Drive".into());
    }
    let others = library.join("CloudStorage");
    super::is_within(path, &others).then(|| {
        let rest = path.components().nth(others.components().count());
        let name = rest.map(|n| n.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
        name.split('-').next().filter(|n| !n.is_empty()).unwrap_or("Another program").into()
    })
}

/// Only Windows is asked for this so far.
pub fn is_metered() -> bool {
    false
}

/// No plug, and so every byte takes something of the battery.
pub fn on_battery() -> bool {
    let told = std::process::Command::new("/usr/bin/pmset").args(["-g", "batt"]).output();
    told.is_ok_and(|t| String::from_utf8_lossy(&t.stdout).contains("'Battery Power'"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn places_that_are_not_shared() {
        let home = true_path(&home().unwrap()).unwrap();
        for bad in ["/", "/Users", "/Library/Fonts", "/usr/local", "/System"] {
            assert!(holds_the_system(Path::new(bad)), "{bad}");
        }
        assert!(holds_the_system(&home) && holds_the_system(&home.join("Library/Caches")));
        assert!(!holds_the_system(&home.join("Photos")) && cloud(&home.join("Photos")).is_none());
        let far = |p: &str| cloud(&home.join("Library").join(p));
        assert_eq!(far("CloudStorage/OneDrive-Personal/x").as_deref(), Some("OneDrive"));
        assert_eq!(far("Mobile Documents/com~apple~CloudDocs/x").as_deref(), Some("iCloud Drive"));
        assert!(!holds_the_system(&home.join("Library/CloudStorage/Dropbox/x")));
    }
}
