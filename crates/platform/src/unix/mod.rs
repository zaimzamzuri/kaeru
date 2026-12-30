//! What macOS and Linux do in the same way.
#![allow(unsafe_code)]

mod file;
mod session;

pub use file::*;
pub use session::*;

use std::ffi::CString;
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Component, Path, PathBuf};

/// There is no file of this name, or no folder on the way to it.
pub const NOT_THERE: &[i32] = &[libc::ENOENT, libc::ENOTDIR];
pub const IN_USE: &[i32] = &[libc::EBUSY, libc::ETXTBSY];
pub const NO_ROOM: &[i32] = &[libc::ENOSPC, libc::EDQUOT];
pub const NOT_EMPTY: &[i32] = &[libc::ENOTEMPTY, libc::EEXIST];

/// The bin can only be asked through the way of the desktop program that shows it, which is not built yet.
pub const HAS_BIN: bool = false;
pub fn to_bin(_: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

/// macOS asks by itself if its firewall is on. Linux has many firewalls, and none of them can be asked without more rights.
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

/// A path below a folder in the way Kaeru writes it for all computers. None: a name in it cannot be written that way.
pub(crate) fn as_told(path: &Path) -> Option<String> {
    let names = path.components().map(|c| match c {
        Component::Normal(name) => name.to_str().filter(|n| !n.contains('\\')),
        _ => None,
    });
    let names: Option<Vec<&str>> = names.collect();
    names.map(|n| n.join("\\"))
}

pub(crate) fn text(path: &Path) -> io::Result<CString> {
    CString::new(path.as_os_str().as_bytes()).map_err(|_| io::ErrorKind::InvalidInput.into())
}

/// Turns the answer of a function of the system into a result.
pub(crate) fn worked(answer: i32) -> io::Result<()> {
    if answer == -1 { Err(io::Error::last_os_error()) } else { Ok(()) }
}
