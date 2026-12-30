//! Linux. It has what folders in step, the service and the command line need, for computers without a screen too. Copying, backups
//! and the clipboard are only there on Windows so far, and nothing here pretends otherwise.
#![allow(unsafe_code)]

mod file;
mod session;
mod volume;
mod watch;

pub use file::*;
pub use session::*;
pub use volume::{find_volume, free_space, volume_of};
pub use watch::FolderWatch;

use crate::unix::as_told;
use std::path::Path;

/// How the system is called.
pub const SYSTEM: &str = "Linux";
/// Whether an ä of one letter and an ä of two are two names here, and whether large and small letters are.
pub const TWO_WAYS: bool = true;
pub const TWO_CASES: bool = true;
/// What the system keeps for itself at the top of a drive, in small letters.
pub const OF_THE_SYSTEM: [&str; 3] = ["$recycle.bin", "system volume information", "lost+found"];

/// The way Kaeru writes a path below a folder for all computers. None: a name in it cannot be written that way. For Linux every
/// other way to write a name is another name, so nothing is changed.
pub fn told(path: &Path) -> Option<String> {
    as_told(path)
}

#[test]
fn how_paths_are_told() {
    use std::os::unix::ffi::OsStrExt;
    assert_eq!(crate::from_told(r"a\b c\d.txt"), Path::new("a/b c/d.txt"));
    assert_eq!(told(Path::new("Ma\u{308}rz/d.txt")).unwrap(), "Ma\u{308}rz\\d.txt");
    for odd in [r"a\b".as_bytes(), b"../a", b"/a", b"a/\xff"] {
        assert_eq!(told(Path::new(std::ffi::OsStr::from_bytes(odd))), None, "{odd:?}");
    }
}
