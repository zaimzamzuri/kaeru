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

use crate::unix::as_told;
use std::path::Path;

/// How the system is called.
pub const SYSTEM: &str = "macOS";
/// Whether an ä of one letter and an ä of two are two names here, and whether large and small letters are.
pub const TWO_WAYS: bool = false;
pub const TWO_CASES: bool = false;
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

/// The way Kaeru writes a path below a folder for all computers. None: a name in it cannot be written that way.
pub fn told(path: &Path) -> Option<String> {
    // The Finder writes an ä as an a with two dots after it. Everybody else writes it as one letter, and here both are the
    // same name.
    as_told(path).map(|p| crate::composed(&p).into_owned())
}

#[test]
fn how_paths_are_told() {
    assert_eq!(crate::from_told(r"a\b c\d.txt"), Path::new("a/b c/d.txt"));
    assert_eq!(told(Path::new("a/b c/d.txt")).unwrap(), r"a\b c\d.txt");
    assert_eq!(told(Path::new("Ma\u{308}rz/A\u{30a}.txt")).unwrap(), "M\u{e4}rz\\\u{c5}.txt");
    for odd in [r"a\b", "../a", "/a"] {
        assert_eq!(told(Path::new(odd)), None, "{odd}");
    }
}
