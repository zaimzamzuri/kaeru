//! Files: their times and marks, their real names, and the one step that gives a finished file its name.

use crate::Stamp;
use crate::unix::{HIDDEN, ONLINE, READONLY, moment, text, ticks, worked};
use std::ffi::CStr;
use std::fs::{File, Metadata, OpenOptions};
use std::io;
use std::os::fd::AsRawFd;
use std::os::macos::fs::{FileTimesExt, MetadataExt};
use std::os::unix::fs::{OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};

/// Marks of a file, from `sys/stat.h`.
const UF_IMMUTABLE: u32 = 0x2;
const UF_HIDDEN: u32 = 0x8000;
const SF_IMMUTABLE: u32 = 0x2_0000;
const SF_DATALESS: u32 = 0x4000_0000;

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

/// Gives a copy the times of its original.
pub fn set_times(file: &File, like: &Stamp) -> io::Result<()> {
    let mut times = std::fs::FileTimes::new().set_modified(moment(like.modified));
    if like.created != 0 {
        times = times.set_created(moment(like.created));
    }
    file.set_times(times)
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

/// Gives something another name, unless there is something of that name.
pub(crate) fn rename_new(from: &CStr, to: &CStr) -> io::Result<()> {
    // SAFETY: both end with a zero and live as long as the call.
    worked(unsafe { libc::renamex_np(from.as_ptr(), to.as_ptr(), libc::RENAME_EXCL) })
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
    use crate::{Way, is_link, key_of, look, open_part, open_source, publish, set_folder_times, unlock, write_at};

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
