//! Files: their times and marks, their real names, and the one step that gives a finished file its name.

use crate::Stamp;
use crate::unix::{READONLY, moment, text, ticks, worked};
use std::ffi::CStr;
use std::fs::{File, Metadata};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd};
use std::os::unix::fs::{MetadataExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::SystemTime;

/// Comes back when the file is on the disk.
pub fn settle(file: &File) -> io::Result<()> {
    file.sync_all()
}

pub fn stamp(meta: &Metadata) -> Stamp {
    // Not every drive knows when a file was made.
    let made = meta.created().ok().and_then(|t| t.duration_since(SystemTime::UNIX_EPOCH).ok());
    Stamp {
        size: meta.size(),
        modified: ticks(meta.mtime(), meta.mtime_nsec()),
        created: made.map_or(0, |t| ticks(t.as_secs() as i64, t.subsec_nanos().into())),
        // Folders are not locked by this on Windows, so it is only told of files.
        attributes: if meta.is_file() && meta.mode() & 0o200 == 0 { READONLY } else { 0 },
    }
}

/// Gives a copy the time of its original. When a file was made is written by Linux itself and cannot be changed.
pub fn set_times(file: &File, like: &Stamp) -> io::Result<()> {
    file.set_modified(moment(like.modified))
}

/// The rights that something should have, from those that it has.
fn wanted(meta: &Metadata, attributes: u32) -> u32 {
    let mode = meta.mode() & 0o7777;
    if attributes & READONLY != 0 && meta.is_file() { mode & !0o222 } else { mode | 0o200 }
}

/// Gives a copy that is still open the time and the rights of its original.
pub fn finish(file: &File, like: &Stamp) -> io::Result<()> {
    set_times(file, like)?;
    let meta = file.metadata()?;
    let mode = wanted(&meta, like.attributes);
    if mode == meta.mode() & 0o7777 { Ok(()) } else { file.set_permissions(PermissionsExt::from_mode(mode)) }
}

/// Gives a copy the attributes of its original.
pub fn set_attributes(path: &Path, like: &Stamp) -> io::Result<()> {
    let meta = std::fs::symlink_metadata(path)?;
    let mode = wanted(&meta, like.attributes);
    if meta.is_symlink() || mode == meta.mode() & 0o7777 {
        return Ok(());
    }
    std::fs::set_permissions(path, PermissionsExt::from_mode(mode))
}

/// Linux has no mark for this. Hidden is what begins with a point, as all of Kaeru's own folders do.
pub fn set_hidden(_: &Path, _: bool) -> io::Result<()> {
    Ok(())
}

/// Gives something another name, unless there is something of that name.
pub(crate) fn rename_new(from: &CStr, to: &CStr) -> io::Result<()> {
    let here = libc::AT_FDCWD;
    // SAFETY: both end with a zero and live as long as the call. Not every C library has a name for this question.
    let answer =
        unsafe { libc::syscall(libc::SYS_renameat2, here, from.as_ptr(), here, to.as_ptr(), libc::RENAME_NOREPLACE) };
    worked(answer as i32)
}

/// The path as it is really written on the drive, without links.
pub fn true_path(path: &Path) -> io::Result<PathBuf> {
    // Only to ask it something. A link is asked itself, and nothing has to be readable.
    let name = text(path)?;
    // SAFETY: the path ends with a zero and lives as long as the call, and what is opened is closed by `file`.
    let file = unsafe {
        let number = libc::open(name.as_ptr(), libc::O_PATH | libc::O_NOFOLLOW | libc::O_CLOEXEC);
        worked(number)?;
        File::from_raw_fd(number)
    };
    std::fs::read_link(format!("/proc/self/fd/{}", file.as_raw_fd()))
}

/// Whether something is this folder or in it. Both as `true_path` writes them.
pub fn is_within(path: &Path, folder: &Path) -> bool {
    path.starts_with(folder)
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
        assert_eq!((std::fs::read(&name).unwrap(), key_of(&name).unwrap()), (b"new".to_vec(), known));
        assert_eq!(std::fs::metadata(&name).unwrap().mode() & 0o777, 0o755, "it may still be run");
        // Other letters are another name.
        std::fs::write(box_.path().join("X.sh"), b"x").unwrap();
        assert!(publish(&name, &box_.path().join("X.sh"), false).is_err());
        publish(&name, &box_.path().join("X.SH"), false).unwrap();
        // A second name of the same file is a name of its own.
        std::fs::hard_link(box_.path().join("X.SH"), box_.path().join("y.sh")).unwrap();
        assert!(publish(&box_.path().join("X.SH"), &box_.path().join("y.sh"), false).is_err());
    }

    #[test]
    fn times_and_rights() {
        let box_ = tempfile::tempdir().unwrap();
        let path = box_.path().join("a.txt");
        std::fs::write(&path, b"hello").unwrap();
        let like = Stamp { size: 5, modified: 130_000_000_000_000_007, created: 5, attributes: 0x23 };
        finish(&open_part(&path, Way::Usual, false).unwrap(), &like).unwrap();
        let now = look(&path).unwrap();
        assert_eq!((now.size, now.modified, now.attributes), (5, like.modified, READONLY));
        assert_eq!(std::fs::metadata(&path).unwrap().mode() & 0o222, 0, "nobody may write to it");
        unlock(&path).unwrap();
        assert_eq!(look(&path).unwrap().attributes, 0);
        set_folder_times(box_.path(), &like).unwrap();
        assert_eq!(look(box_.path()).unwrap().modified, like.modified);
    }

    #[test]
    fn where_something_really_is() {
        let box_ = tempfile::tempdir().unwrap();
        let real = true_path(box_.path()).unwrap();
        std::fs::create_dir(real.join("Deep")).unwrap();
        std::fs::write(real.join("Deep/A.txt"), b"").unwrap();
        std::os::unix::fs::symlink(real.join("Deep"), real.join("way")).unwrap();
        assert_eq!(true_path(&real.join("way/A.txt")).unwrap(), real.join("Deep/A.txt"));
        assert_eq!(true_path(&real.join("way")).unwrap(), real.join("way"), "a link is asked itself");
        assert!(is_link(&std::fs::symlink_metadata(real.join("way")).unwrap()));
        assert!(open_source(&real.join("way"), Way::Usual, false).is_err());
        assert!(is_within(&real.join("Deep/A.txt"), &real) && is_within(&real, &real));
        assert!(!is_within(Path::new("/a/bc"), Path::new("/a/b")) && is_within(Path::new("/a"), Path::new("/")));
    }
}
