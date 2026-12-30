//! The user's session: who they are, how this computer is called, and a program that goes on by itself.

use super::{true_path, worked};
use crate::Local;
use std::io;
use std::mem::zeroed;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The number by which macOS knows the user.
pub fn user() -> io::Result<String> {
    // SAFETY: it only says a number.
    Ok(unsafe { libc::getuid() }.to_string())
}

fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute())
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

/// Only this user may look into the folder.
pub fn only_mine(folder: &Path) -> io::Result<()> {
    std::fs::set_permissions(folder, PermissionsExt::from_mode(0o700))
}

/// Starts a program that goes on when this one ends, and when its window is closed.
pub fn start_apart(program: &Path, args: &[&str]) -> io::Result<()> {
    let mut command = Command::new(program);
    command.args(args).current_dir(program.parent().unwrap_or(Path::new("/")));
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: between the two programs only this one function of the system is called, which is allowed there.
    unsafe { command.pre_exec(|| worked(libc::setsid())) };
    command.spawn().map(drop)
}

/// For a program that nobody sees: what goes wrong is written to this file. It starts afresh when it is larger than 1 MB.
pub fn errors_to(file: &Path) -> io::Result<()> {
    let old = std::fs::metadata(file).is_ok_and(|m| m.len() > 1 << 20);
    let log = std::fs::OpenOptions::new().create(true).append(!old).write(true).truncate(old).open(file)?;
    // SAFETY: both are open. The second one leads to the file from now on.
    worked(unsafe { libc::dup2(log.as_raw_fd(), 2) })
}

/// How this computer calls itself.
pub fn computer() -> String {
    // The name that the user gave it. The one in the network has no spaces and an ending.
    let given = Command::new("/usr/sbin/scutil").args(["--get", "ComputerName"]).stdin(Stdio::null()).output();
    let given = given.ok().map(|o| String::from_utf8_lossy(&o.stdout).trim().to_string()).filter(|n| !n.is_empty());
    given.unwrap_or_else(|| {
        let mut room = [0u8; 256];
        // SAFETY: there is as much room as is said, and the last place stays zero.
        unsafe { libc::gethostname(room.as_mut_ptr().cast(), room.len() - 1) };
        let name = String::from_utf8_lossy(&room);
        name.split(['\0', '.']).next().unwrap_or_default().into()
    })
}

/// How many letters fit into a line of the window that this program writes to. None: it writes somewhere else.
pub fn columns() -> Option<usize> {
    // SAFETY: zeros are a valid beginning, and the system fills in no more than the structure has.
    let (answer, size) = unsafe {
        let mut size: libc::winsize = zeroed();
        (libc::ioctl(1, libc::TIOCGWINSZ, &raw mut size), size)
    };
    (answer == 0 && size.ws_col > 0).then_some(usize::from(size.ws_col).max(20))
}

/// Milliseconds since 1970 as people here read them, with the summer time of that day.
pub fn local(ms: i64) -> Local {
    let seconds = ms.div_euclid(1000);
    // SAFETY: zeros are a valid beginning for the structure, and both live as long as the call.
    let t = unsafe {
        let mut t: libc::tm = zeroed();
        libc::localtime_r(&seconds, &mut t);
        t
    };
    let n = |n: i32| n.max(0) as u32;
    Local {
        year: n(t.tm_year + 1900),
        month: n(t.tm_mon + 1),
        day: n(t.tm_mday),
        hour: n(t.tm_hour),
        minute: n(t.tm_min),
        second: n(t.tm_sec),
    }
}

/// So many random bytes, from the system.
pub fn random(size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size];
    for some in out.chunks_mut(256) {
        // SAFETY: there is as much room as is said, and the system gives at most 256 at a time.
        let fine = unsafe { libc::getentropy(some.as_mut_ptr().cast(), some.len()) } == 0;
        assert!(fine, "the system has no random numbers: {}", io::Error::last_os_error());
    }
    out
}

/// The beginning of what is kept without a seal.
const OPEN: &[u8] = b"open:";

/// Windows seals a secret with a key of the user. Here it is kept as it is, as programs like `ssh` keep theirs: what protects it is
/// that nobody but this user can open Kaeru's folder.
pub fn seal(data: &[u8]) -> io::Result<Vec<u8>> {
    Ok([OPEN, data].concat())
}

pub fn unseal(data: &[u8]) -> io::Result<Vec<u8>> {
    data.strip_prefix(OPEN).map(<[u8]>::to_vec).ok_or_else(|| io::ErrorKind::InvalidData.into())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_when_and_what() {
        assert!(user().unwrap().parse::<u32>().is_ok() && !computer().is_empty());
        // The 29th of December 2026, 00:30 in London.
        let t = local(1_798_504_200_000);
        assert_eq!((t.year, t.month), (2026, 12));
        assert!((28..=29).contains(&t.day) && t.minute.is_multiple_of(15) && t.second == 0, "{t:?}");
        assert_eq!(local(1_798_504_200_000 + 86_400_000).days() - t.days(), 1);
        assert!(random(300) != random(300) && random(300).len() == 300);
        assert_eq!(unseal(&seal(b"abc").unwrap()).unwrap(), b"abc");
        assert!(unseal(b"abc").is_err());
    }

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
