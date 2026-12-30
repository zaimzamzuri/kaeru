//! Windows.
#![allow(unsafe_code)]

mod bin;
mod clipboard;
mod clips;
mod clock;
mod com;
mod drives;
mod file;
mod firewall;
mod health;
mod keys;
#[cfg(feature = "lab")]
pub mod lab;
mod line;
mod log;
mod moments;
mod open;
mod process;
mod seal;
mod session;
mod uses;
mod volume;
mod watch;

pub use bin::{HAS_BIN, to_bin};
pub use clipboard::clipboard_files;
pub use clips::{Clip, Heard, Picture, Watch, copied_now};
pub use clock::{computer, local};
pub use drives::{Device, Drive, Kept, drives, let_go};
pub use file::*;
pub use firewall::gate;
pub use health::{Disk, Errors, Health, disks};
pub use keys::{Keys, front, to_front};
pub use line::{is_metered, on_battery};
pub use moments::{Moment, Moments};
pub use open::{can_run, open_in_its_program};
pub use process::*;
pub use seal::{seal, unseal};
pub use session::*;
pub use uses::*;
use volume::ask as only_ask_device;
pub use volume::{find_volume, free_space, volume_of};
pub use watch::{FolderWatch, random};

use std::ffi::{OsStr, OsString};
use std::io;
use std::os::windows::ffi::{OsStrExt, OsStringExt};
use std::path::{Component, Path, PathBuf, Prefix};

/// How the system is called.
pub const SYSTEM: &str = "Windows";
/// Whether an ä of one letter and an ä of two are two names here, and whether large and small letters are.
pub const TWO_WAYS: bool = true;
pub const TWO_CASES: bool = false;
/// What a system keeps for itself at the top of a drive, in small letters.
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
pub const NOT_THERE: &[i32] = &[2, 3];
pub const IN_USE: &[i32] = &[32, 33];
pub const NO_ROOM: &[i32] = &[112, 39];
pub const NOT_EMPTY: &[i32] = &[145];

/// Where something lies, from the way Kaeru writes it for all computers: `a\b`.
pub fn from_told(path: &str) -> PathBuf {
    path.into()
}

/// The way Kaeru writes a path below a folder for all computers. None: a name in it cannot be written that way.
pub fn told(path: &Path) -> Option<String> {
    path.to_str().map(String::from)
}

/// The form of a path that Windows takes as it is: longer than 260 letters, and with names it would otherwise change.
pub fn long(path: &Path) -> PathBuf {
    let Some(Component::Prefix(prefix)) = path.components().next() else { return path.into() };
    let with = |before: &str, rest: &OsStr| {
        // In this form only one of the two slashes means anything.
        let rest: Vec<u16> =
            rest.encode_wide().map(|c| if c == u16::from(b'/') { u16::from(b'\\') } else { c }).collect();
        let mut out = OsString::from(before);
        out.push(OsString::from_wide(&rest));
        PathBuf::from(out)
    };
    match prefix.kind() {
        Prefix::Disk(_) => with(r"\\?\", path.as_os_str()),
        Prefix::UNC(..) => {
            let text: Vec<u16> = path.as_os_str().encode_wide().skip(2).collect();
            with(r"\\?\UNC\", &OsString::from_wide(&text))
        }
        _ => path.into(),
    }
}

/// The form people know.
pub fn plain(path: &Path) -> PathBuf {
    let text = path.to_string_lossy();
    if let Some(rest) = text.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}").into();
    }
    match text.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.into(),
        _ => path.into(),
    }
}

fn wide(path: &Path) -> Vec<u16> {
    long(path).as_os_str().encode_wide().chain([0]).collect()
}

fn letters(text: &str) -> Vec<u16> {
    text.encode_utf16().chain([0]).collect()
}

/// The text up to its closing zero.
fn read(wide: &[u16]) -> String {
    let end = wide.iter().position(|c| *c == 0).unwrap_or(wide.len());
    String::from_utf16_lossy(&wide[..end])
}

/// Turns the answer of a Windows function into a result.
fn worked(answer: i32) -> io::Result<()> {
    if answer == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn long_paths_and_back() {
        for (short, full) in [
            (r"C:\a\b.gguf", r"\\?\C:\a\b.gguf"),
            (r"\\nas\share\x", r"\\?\UNC\nas\share\x"),
            (r"\\?\C:\a", r"\\?\C:\a"),
            ("C:/a/b", r"\\?\C:\a\b"),
        ] {
            assert_eq!(long(Path::new(short)), Path::new(full));
        }
        assert_eq!(plain(Path::new(r"\\?\C:\a\b")), Path::new(r"C:\a\b"));
        assert_eq!(plain(Path::new(r"\\?\UNC\nas\share\x")), Path::new(r"\\nas\share\x"));
        assert_eq!(plain(Path::new(r"\\?\Volume{12}\x")), Path::new(r"\\?\Volume{12}\x"));
    }
}
