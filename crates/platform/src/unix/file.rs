//! Files: knowing them again, and putting a finished one in its place in one step.

use super::{NOT_THERE, text};
use crate::{Stamp, Way, rename_new, set_attributes, set_times, settle, stamp};
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::unix::fs::{FileExt, MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::Path;
use std::time::{Duration, SystemTime};

pub(crate) const READONLY: u32 = 0x1;
pub(crate) const HIDDEN: u32 = 0x2;
/// Reading it would download it.
pub(crate) const ONLINE: u32 = 0x0040_0000;

/// Windows counts from 1601 in steps of 100 nanoseconds, Unix from 1970.
const BETWEEN: i64 = 116_444_736_000_000_000;

/// A time as Windows writes it, because that is how the computers tell each other of them.
pub(crate) fn ticks(seconds: i64, nanos: i64) -> u64 {
    (seconds * 10_000_000 + nanos / 100 + BETWEEN).max(0) as u64
}

/// Opens a file to read it. Nobody can be kept from writing to it here. A link is not followed.
pub fn open_source(path: &Path, _: Way, _: bool) -> io::Result<File> {
    OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path)
}

/// Opens the unfinished copy, and makes it if it is new.
pub fn open_part(path: &Path, _: Way, new: bool) -> io::Result<File> {
    let mut how = OpenOptions::new();
    how.read(true).write(true).create(new).truncate(new).custom_flags(libc::O_NOFOLLOW).open(path)
}

/// Reads until the buffer is full or the file ends.
pub fn read_at(file: &File, _: Way, buffer: &mut [u8], at: u64) -> io::Result<usize> {
    let mut got = 0;
    while got < buffer.len() {
        match file.read_at(&mut buffer[got..], at + got as u64) {
            Ok(0) => break,
            Ok(n) => got += n,
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

pub fn write_at(file: &File, data: &[u8], at: u64) -> io::Result<()> {
    file.write_all_at(data, at)
}

/// How the file at this place looks. A link is looked at itself, not where it leads.
pub fn look(path: &Path) -> io::Result<Stamp> {
    std::fs::symlink_metadata(path).map(|m| stamp(&m))
}

/// Leads somewhere else, or is no file at all: a pipe or a device, which would never end.
pub fn is_link(meta: &Metadata) -> bool {
    !meta.is_file() && !meta.is_dir()
}

/// Who may read, write and run it. The marks for running it as somebody else are not taken along, because nobody notes whose
/// it was.
pub fn mode_of(meta: &Metadata) -> u32 {
    meta.mode() & 0o777
}

/// Zero: nobody has noted it.
pub fn set_mode(path: &Path, mode: u32) -> io::Result<()> {
    if mode == 0 { Ok(()) } else { std::fs::set_permissions(path, PermissionsExt::from_mode(mode & 0o777)) }
}

/// Where a link leads, as it is written in it. None: it is not a link, or nobody can write this down.
pub fn leads_to(path: &Path) -> Option<String> {
    std::fs::read_link(path).ok()?.into_os_string().into_string().ok()
}

/// Makes a link. It takes the place of what is there only with `replace`.
pub fn lead(from: &Path, to: &str, replace: bool) -> io::Result<()> {
    if !replace {
        return std::os::unix::fs::symlink(to, from);
    }
    let mut part = from.as_os_str().to_os_string();
    part.push(".kaeru-part");
    let _ = std::fs::remove_file(&part);
    std::os::unix::fs::symlink(to, &part)?;
    std::fs::rename(&part, from)
}

/// Only its name is on this computer. Reading it would download it.
pub fn is_online_only(attributes: u32) -> bool {
    attributes & ONLINE != 0
}

pub fn is_hidden(attributes: u32) -> bool {
    attributes & HIDDEN != 0
}

/// Every program for Unix leaves these out unless somebody asks for them.
pub fn is_hidden_name(name: &str) -> bool {
    name.starts_with('.')
}

/// Which file this is, whatever its name. It stays the same when the file is renamed.
pub fn key_of(path: &Path) -> io::Result<String> {
    std::fs::symlink_metadata(path).map(|m| format!("{:x}:{:x}", m.dev(), m.ino()))
}

pub(crate) fn moment(ticks: u64) -> SystemTime {
    let part = |t: u64| Duration::new(t / 10_000_000, (t % 10_000_000) as u32 * 100);
    match ticks.checked_sub(BETWEEN as u64) {
        Some(after) => SystemTime::UNIX_EPOCH + part(after),
        None => SystemTime::UNIX_EPOCH - part(BETWEEN as u64 - ticks),
    }
}

pub fn set_folder_times(path: &Path, like: &Stamp) -> io::Result<()> {
    set_times(&OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path)?, like)
}

/// Somebody may write to it or remove it again. Nothing happens if that is so already.
pub fn unlock(path: &Path) -> io::Result<()> {
    let now = look(path)?;
    if now.attributes & READONLY == 0 {
        return Ok(());
    }
    set_attributes(path, &Stamp { attributes: now.attributes & !READONLY, ..now })
}

/// Gives a finished file its real name in one step. What is written later reaches the disk after this. Without `replace` it
/// fails if there is a file of that name.
pub fn publish(part: &Path, name: &Path, replace: bool) -> io::Result<()> {
    if replace {
        may_run(part, name);
        std::fs::rename(part, name)?;
    } else {
        let done = rename_new(&text(part)?, &text(name)?);
        match done.as_ref().map_err(io::Error::raw_os_error) {
            Ok(()) => {}
            // Only other letters for the same name: then what is in the way is the file itself.
            Err(Some(libc::EEXIST)) if is_same_name(part, name) => std::fs::rename(part, name)?,
            // Sticks and network drives do not know this step.
            Err(Some(libc::ENOTSUP | libc::EINVAL | libc::ENOSYS)) => match std::fs::symlink_metadata(name) {
                Err(e) if e.raw_os_error().is_some_and(|c| NOT_THERE.contains(&c)) => std::fs::rename(part, name)?,
                Err(e) => return Err(e),
                Ok(_) => return Err(io::Error::from_raw_os_error(libc::EEXIST)),
            },
            Err(_) => return done,
        }
    }
    let folder = name.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    match settle(&File::open(folder)?) {
        // The file has its name. Some drives in the network do not know this for folders.
        Err(e) if matches!(e.raw_os_error(), Some(libc::EINVAL | libc::ENOTSUP)) => Ok(()),
        done => done,
    }
}

/// Windows does not know which files may be run as programs. A new version of one that may be run here may be run as well.
fn may_run(new: &Path, old: &Path) {
    let mode = |p: &Path| std::fs::symlink_metadata(p).ok().filter(Metadata::is_file).map(|m| m.mode() & 0o7777);
    if let (Some(old), Some(now)) = (mode(old), mode(new))
        && old & 0o111 & !now != 0
    {
        let _ = std::fs::set_permissions(new, PermissionsExt::from_mode(now | old & 0o111));
    }
}

/// Only the letters are others, and it is one and the same file: some drives do not tell large letters from small ones.
fn is_same_name(a: &Path, b: &Path) -> bool {
    let small = |p: &Path| p.file_name().map(|n| crate::composed(&n.to_string_lossy()).to_lowercase());
    a.parent() == b.parent() && small(a) == small(b) && key_of(a).is_ok_and(|k| key_of(b).is_ok_and(|l| k == l))
}

/// Nobody can keep somebody else from renaming or removing a file here.
pub fn is_in_use(_: &Path) -> bool {
    false
}
