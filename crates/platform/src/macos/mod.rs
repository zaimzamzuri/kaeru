//! macOS. It has what folders in step, the service and the command line need. Copying, backups and the clipboard are only there
//! on Windows so far, and nothing here pretends otherwise.
#![allow(unsafe_code)]

mod file;
mod session;
mod volume;
mod watch;

pub use file::*;
pub use session::*;
pub use volume::{find_volume, free_space, volume_of};
pub use watch::FolderWatch;

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// How the system is called.
pub const SYSTEM: &str = "macOS";
/// What the system keeps for itself at the top of a drive, in small letters.
pub const OF_THE_SYSTEM: [&str; 7] = [
    "$recycle.bin",
    "system volume information",
    ".spotlight-v100",
    ".trashes",
    ".fseventsd",
    ".temporaryitems",
    ".documentrevisions-v100",
];

/// There is no file of this name, or no folder on the way to it.
pub const NOT_THERE: &[i32] = &[libc::ENOENT, libc::ENOTDIR];
pub const IN_USE: &[i32] = &[libc::EBUSY, libc::ETXTBSY];
pub const NO_ROOM: &[i32] = &[libc::ENOSPC, libc::EDQUOT];
pub const NOT_EMPTY: &[i32] = &[libc::ENOTEMPTY, libc::EEXIST];

/// The Finder's bin can only be asked through the Finder's own way of doing things, which is not built yet.
pub const HAS_BIN: bool = false;
pub fn to_bin(_: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// Its firewall is off unless somebody has switched it on, and then it asks by itself.
pub fn gate(_: &Path, _: u16) -> Option<crate::Gate> {
    None
}

/// Here every path is taken as it is.
pub fn long(path: &Path) -> PathBuf {
    path.into()
}

/// The form people know.
pub fn plain(path: &Path) -> PathBuf {
    path.into()
}

/// Where something lies, from the way Kaeru writes it for all computers: `a\b`.
pub fn from_told(path: &str) -> PathBuf {
    path.split('\\').collect()
}

/// The way Kaeru writes a path below a folder for all computers. None: a name in it cannot be written that way.
pub fn told(path: &Path) -> Option<String> {
    let names = path.components().map(|c| match c {
        Component::Normal(name) => name.to_str().filter(|n| !n.contains('\\')),
        _ => None,
    });
    let names: Option<Vec<&str>> = names.collect();
    // The Finder writes an ä as an a with two dots after it. Everybody else writes it as one letter, and here both are the
    // same name.
    names.map(|n| crate::composed(&n.join("\\")).into_owned())
}

fn text(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

/// Turns the answer of a function of the system into a result.
fn worked(answer: i32) -> io::Result<()> {
    if answer == -1 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[test]
fn how_paths_are_told() {
    assert_eq!(from_told(r"a\b c\d.txt"), Path::new("a/b c/d.txt"));
    assert_eq!(told(Path::new("a/b c/d.txt")).unwrap(), r"a\b c\d.txt");
    assert_eq!(told(Path::new("Ma\u{308}rz/A\u{30a}.txt")).unwrap(), "M\u{e4}rz\\\u{c5}.txt");
    for odd in [r"a\b", "../a", "/a"] {
        assert_eq!(told(Path::new(odd)), None, "{odd}");
    }
}
