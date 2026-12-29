//! Files: knowing them again, and putting a finished one in its place in one step.
//!
//! Times and attributes are written as Windows writes them, because that is how the computers tell each other of them.

use super::{NOT_THERE, text, worked};
use crate::{Stamp, Way};
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::macos::fs::{FileTimesExt, MetadataExt};
use std::os::unix::fs::{FileExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

const READONLY: u32 = 0x1;
const HIDDEN: u32 = 0x2;
/// Reading it would download it.
const ONLINE: u32 = 0x0040_0000;

/// Marks of a file, from `sys/stat.h`.
const UF_IMMUTABLE: u32 = 0x2;
const UF_HIDDEN: u32 = 0x8000;
const SF_IMMUTABLE: u32 = 0x2_0000;
const SF_DATALESS: u32 = 0x4000_0000;

/// Windows counts from 1601 in steps of 100 nanoseconds, macOS from 1970.
const BETWEEN: i64 = 116_444_736_000_000_000;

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

/// Comes back when nothing that is written later can reach the disk before this. That is what a crash must not mix up, and
/// waiting until every disk has emptied its own memory takes many times longer.
pub fn settle(file: &File) -> io::Result<()> {
    // SAFETY: the file is open, and nothing else goes in or out.
    if unsafe { libc::fcntl(file.as_raw_fd(), libc::F_BARRIERFSYNC) } != -1 {
        return Ok(());
    }
    // Not every kind of drive knows that.
    file.sync_all()
}

pub fn stamp(meta: &Metadata) -> Stamp {
    let ticks = |seconds: i64, nanos: i64| (seconds * 10_000_000 + nanos / 100 + BETWEEN).max(0) as u64;
    let (flags, mut attributes) = (meta.st_flags(), 0);
    let locked = flags & (UF_IMMUTABLE | SF_IMMUTABLE) != 0;
    // Folders are not locked by this on Windows, so it is only told of files.
    if locked || (meta.is_file() && meta.st_mode() & 0o200 == 0) {
        attributes |= READONLY;
    }
    if flags & UF_HIDDEN != 0 {
        attributes |= HIDDEN;
    }
    if flags & SF_DATALESS != 0 {
        attributes |= ONLINE;
    }
    Stamp {
        size: meta.st_size(),
        modified: ticks(meta.st_mtime(), meta.st_mtime_nsec()),
        created: ticks(meta.st_birthtime(), meta.st_birthtime_nsec()),
        attributes,
    }
}

/// How the file at this place looks. A link is looked at itself, not where it leads.
pub fn look(path: &Path) -> io::Result<Stamp> {
    std::fs::symlink_metadata(path).map(|m| stamp(&m))
}

/// Leads somewhere else, or is no file at all: a pipe or a device, which would never end.
pub fn is_link(meta: &Metadata) -> bool {
    !meta.is_file() && !meta.is_dir()
}

/// Only its name is on this computer. Reading it would download it.
pub fn is_online_only(attributes: u32) -> bool {
    attributes & ONLINE != 0
}

pub fn is_hidden(attributes: u32) -> bool {
    attributes & HIDDEN != 0
}

/// Which file this is, whatever its name. It stays the same when the file is renamed.
pub fn key_of(path: &Path) -> io::Result<String> {
    std::fs::symlink_metadata(path).map(|m| format!("{:x}:{:x}", m.st_dev(), m.st_ino()))
}

fn moment(ticks: u64) -> SystemTime {
    let part = |t: u64| Duration::new(t / 10_000_000, (t % 10_000_000) as u32 * 100);
    match ticks.checked_sub(BETWEEN as u64) {
        Some(after) => SystemTime::UNIX_EPOCH + part(after),
        None => SystemTime::UNIX_EPOCH - part(BETWEEN as u64 - ticks),
    }
}

/// Gives a copy the times of its original.
pub fn set_times(file: &File, like: &Stamp) -> io::Result<()> {
    let mut times = std::fs::FileTimes::new().set_modified(moment(like.modified));
    if like.created != 0 {
        times = times.set_created(moment(like.created));
    }
    file.set_times(times)
}

pub fn set_folder_times(path: &Path, like: &Stamp) -> io::Result<()> {
    set_times(&OpenOptions::new().read(true).custom_flags(libc::O_NOFOLLOW).open(path)?, like)
}

/// The rights and marks that something should have, from those that it has.
fn wanted(meta: &Metadata, attributes: u32) -> (u32, u32) {
    let mode = meta.st_mode() & 0o7777;
    let mode = if attributes & READONLY != 0 && meta.is_file() { mode & !0o222 } else { mode | 0o200 };
    let flags = meta.st_flags() & !(UF_HIDDEN | UF_IMMUTABLE);
    (mode, if attributes & HIDDEN != 0 { flags | UF_HIDDEN } else { flags })
}

/// Gives a copy that is still open the times and the attributes of its original.
pub fn finish(file: &File, like: &Stamp) -> io::Result<()> {
    set_times(file, like)?;
    let meta = file.metadata()?;
    let (mode, flags) = wanted(&meta, like.attributes);
    if mode != meta.st_mode() & 0o7777 {
        file.set_permissions(PermissionsExt::from_mode(mode))?;
    }
    if flags != meta.st_flags() {
        // SAFETY: the file is open, and only a number goes in.
        worked(unsafe { libc::fchflags(file.as_raw_fd(), flags) })?;
    }
    Ok(())
}

fn mark(path: &Path, flags: u32) -> io::Result<()> {
    // SAFETY: the path ends with a zero and lives as long as the call. A link is marked itself.
    worked(unsafe { libc::lchflags(text(path)?.as_ptr(), flags) })
}

/// Gives a copy the attributes of its original.
pub fn set_attributes(path: &Path, like: &Stamp) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    if meta.is_symlink() {
        return Ok(());
    }
    let (mode, flags) = wanted(&meta, like.attributes);
    if flags != meta.st_flags() {
        mark(path, flags)?;
    }
    if mode != meta.st_mode() & 0o7777 {
        std::fs::set_permissions(path, PermissionsExt::from_mode(mode))?;
    }
    Ok(())
}

/// Hides a file or a folder from the Finder, or shows it, and leaves everything else about it as it is.
pub fn set_hidden(path: &Path, hidden: bool) -> io::Result<()> {
    let flags = std::fs::symlink_metadata(path)?.st_flags();
    let new = if hidden { flags | UF_HIDDEN } else { flags & !UF_HIDDEN };
    if new == flags { Ok(()) } else { mark(path, new) }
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
        // SAFETY: both paths end with a zero and live as long as the call.
        let done = worked(unsafe { libc::renamex_np(text(part)?.as_ptr(), text(name)?.as_ptr(), libc::RENAME_EXCL) });
        match done.as_ref().map_err(io::Error::raw_os_error) {
            Ok(()) => {}
            // Only other letters for the same name: then what is in the way is the file itself.
            Err(Some(libc::EEXIST)) if is_same_name(part, name) => std::fs::rename(part, name)?,
            // Sticks and network drives do not know this step.
            Err(Some(libc::ENOTSUP | libc::EINVAL)) => match std::fs::symlink_metadata(name) {
                Err(e) if e.raw_os_error().is_some_and(|c| NOT_THERE.contains(&c)) => std::fs::rename(part, name)?,
                Err(e) => return Err(e),
                Ok(_) => return Err(io::Error::from_raw_os_error(libc::EEXIST)),
            },
            Err(_) => return done,
        }
    }
    let folder = name.parent().filter(|p| !p.as_os_str().is_empty()).unwrap_or(Path::new("."));
    settle(&File::open(folder)?)
}

/// Windows does not know which files may be run as programs. A new version of one that may be run here may be run as well.
fn may_run(new: &Path, old: &Path) {
    let mode = |p: &Path| std::fs::symlink_metadata(p).ok().filter(Metadata::is_file).map(|m| m.st_mode() & 0o7777);
    if let (Some(old), Some(now)) = (mode(old), mode(new))
        && old & 0o111 & !now != 0
    {
        let _ = std::fs::set_permissions(new, PermissionsExt::from_mode(now | old & 0o111));
    }
}

fn is_same_name(a: &Path, b: &Path) -> bool {
    let small = |p: &Path| p.file_name().map(|n| crate::composed(&n.to_string_lossy()).to_lowercase());
    a.parent() == b.parent() && small(a) == small(b) && key_of(a).is_ok_and(|k| key_of(b).is_ok_and(|l| k == l))
}

/// Nobody can keep somebody else from renaming or removing a file here.
pub fn is_in_use(_: &Path) -> bool {
    false
}

/// The path as it is really written on the drive, without links.
pub fn true_path(path: &Path) -> io::Result<PathBuf> {
    use std::os::unix::ffi::OsStringExt;
    // Only to ask it something. A link is asked itself, and nothing has to be readable.
    let how = libc::O_EVTONLY | libc::O_SYMLINK | libc::O_NONBLOCK;
    let file = OpenOptions::new().read(true).custom_flags(how).open(path)?;
    let mut room = vec![0u8; libc::PATH_MAX as usize];
    // SAFETY: the file is open, and there is as much room as this question wants.
    worked(unsafe { libc::fcntl(file.as_raw_fd(), libc::F_GETPATH, room.as_mut_ptr()) })?;
    room.truncate(room.iter().position(|b| *b == 0).unwrap_or(0));
    Ok(std::ffi::OsString::from_vec(room).into())
}

/// Whether something is this folder or in it. Both as `true_path` writes them.
pub fn is_within(path: &Path, folder: &Path) -> bool {
    let small = |p: &Path| crate::composed(&p.to_string_lossy()).trim_end_matches('/').to_lowercase();
    let (path, folder) = (small(path), small(folder));
    path.strip_prefix(&folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('/'))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_file_gets_its_name_in_one_step_and_never_by_accident() {
        let box_ = tempfile::tempdir().unwrap();
        let (part, name) = (box_.path().join("x.part"), box_.path().join("x.sh"));
        let file = open_part(&part, Way::Usual, true).unwrap();
        write_at(&file, b"new", 0).unwrap();
        settle(&file).unwrap();
        let known = key_of(&part).unwrap();
        std::fs::write(&name, b"old").unwrap();
        std::fs::set_permissions(&name, PermissionsExt::from_mode(0o755)).unwrap();
        let e = publish(&part, &name, false).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
        assert_eq!(std::fs::read(&name).unwrap(), b"old");
        publish(&part, &name, true).unwrap();
        assert_eq!(std::fs::read(&name).unwrap(), b"new");
        assert_eq!(key_of(&name).unwrap(), known, "it is still the same file");
        assert_eq!(std::fs::metadata(&name).unwrap().st_mode() & 0o777, 0o755, "it may still be run");
        // The same name with other letters, and written in another way.
        std::fs::write(box_.path().join("a\u{308}.txt"), b"x").unwrap();
        publish(&box_.path().join("a\u{308}.txt"), &box_.path().join("\u{c4}.txt"), false).unwrap();
        let names: Vec<_> = std::fs::read_dir(box_.path()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(names.iter().any(|n| n == "\u{c4}.txt") && names.len() == 2, "{names:?}");
        // A second name of the same file is a name of its own.
        std::fs::hard_link(&name, box_.path().join("y.sh")).unwrap();
        assert!(publish(&name, &box_.path().join("y.sh"), false).is_err());
    }

    #[test]
    fn times_and_attributes() {
        let box_ = tempfile::tempdir().unwrap();
        let path = box_.path().join("a.txt");
        std::fs::write(&path, b"hello").unwrap();
        let like =
            Stamp { size: 5, modified: 130_000_000_000_000_007, created: 129_000_000_000_000_001, attributes: 0x23 };
        finish(&open_part(&path, Way::Usual, false).unwrap(), &like).unwrap();
        let now = look(&path).unwrap();
        assert_eq!((now.size, now.modified, now.created, now.attributes), (5, like.modified, like.created, 0x3));
        assert!(open_part(&path, Way::Usual, false).is_err(), "nobody may write to it");
        unlock(&path).unwrap();
        assert_eq!(look(&path).unwrap().attributes, HIDDEN, "only the lock is gone");
        mark(&path, UF_IMMUTABLE).unwrap();
        assert_eq!(look(&path).unwrap().attributes, READONLY, "locked in the Finder");
        unlock(&path).unwrap();
        std::fs::remove_file(&path).unwrap();
        set_folder_times(box_.path(), &Stamp { created: 0, ..like }).unwrap();
        assert_eq!(look(box_.path()).unwrap().modified, like.modified);
    }

    #[test]
    fn where_something_really_is() {
        let box_ = tempfile::tempdir().unwrap();
        let real = true_path(box_.path()).unwrap();
        std::fs::create_dir(real.join("Deep")).unwrap();
        std::fs::write(real.join("Deep/A.txt"), b"").unwrap();
        assert_eq!(true_path(&box_.path().join("deep/a.TXT")).unwrap(), real.join("Deep/A.txt"));
        std::os::unix::fs::symlink("/etc", real.join("way")).unwrap();
        assert!(is_link(&std::fs::symlink_metadata(real.join("way")).unwrap()));
        assert!(open_source(&real.join("way"), Way::Usual, false).is_err());
        assert!(is_within(&real.join("deep/a.txt"), &real) && is_within(&real, &real));
        assert!(!is_within(Path::new("/a/bc"), Path::new("/a/b")) && is_within(Path::new("/a"), Path::new("/")));
    }
}
