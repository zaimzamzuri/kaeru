//! Files: opening them past the cache, knowing them again, and putting a finished one in its place in one step.

use super::{long, read, wide, worked};
use crate::{Stamp, Way};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::ffi::OsStrExt;
use std::os::windows::fs::{FileExt, FileTimesExt, MetadataExt, OpenOptionsExt};
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr::null;
use std::time::{Duration, SystemTime};
use windows_sys::Win32::Foundation::{ERROR_HANDLE_EOF, GetLastError, INVALID_HANDLE_VALUE};
use windows_sys::Win32::Storage::FileSystem::{
    BY_HANDLE_FILE_INFORMATION, FILE_ALLOCATION_INFO, FILE_ATTRIBUTE_ARCHIVE, FILE_ATTRIBUTE_HIDDEN,
    FILE_ATTRIBUTE_NORMAL, FILE_ATTRIBUTE_NOT_CONTENT_INDEXED, FILE_ATTRIBUTE_READONLY,
    FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS, FILE_ATTRIBUTE_RECALL_ON_OPEN, FILE_ATTRIBUTE_REPARSE_POINT,
    FILE_ATTRIBUTE_SYSTEM, FILE_BASIC_INFO, FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_NO_BUFFERING,
    FILE_FLAG_SEQUENTIAL_SCAN, FILE_ID_INFO, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    FILE_WRITE_ATTRIBUTES, FileAllocationInfo, FileBasicInfo, FileIdInfo, FindClose, FindFirstStreamW, FindNextStreamW,
    FindStreamInfoStandard, GetFileInformationByHandle, GetFileInformationByHandleEx, MOVEFILE_REPLACE_EXISTING,
    MOVEFILE_WRITE_THROUGH, MoveFileExW, SetFileAttributesW, SetFileInformationByHandle, WIN32_FIND_STREAM_DATA,
};
use windows_sys::Win32::UI::Shell::{SHCNE_ATTRIBUTES, SHCNF_PATHW, SHChangeNotify};

/// What of a file's attributes goes along with a copy. The others describe the place, not the file.
const TAKEN_ALONG: u32 = FILE_ATTRIBUTE_READONLY
    | FILE_ATTRIBUTE_HIDDEN
    | FILE_ATTRIBUTE_SYSTEM
    | FILE_ATTRIBUTE_ARCHIVE
    | FILE_ATTRIBUTE_NOT_CONTENT_INDEXED;

fn flags(way: Way) -> u32 {
    match way {
        Way::Direct => FILE_FLAG_NO_BUFFERING,
        Way::Usual => FILE_FLAG_SEQUENTIAL_SCAN,
    }
}

/// Opens a file to read it. `alone`: nobody may write to it meanwhile, and it fails if somebody does already.
pub fn open_source(path: &Path, way: Way, alone: bool) -> io::Result<File> {
    let share = FILE_SHARE_READ | FILE_SHARE_DELETE | if alone { 0 } else { FILE_SHARE_WRITE };
    OpenOptions::new().read(true).share_mode(share).custom_flags(flags(way)).open(long(path))
}

/// Opens the unfinished copy, and makes it if it is new. Only this program writes to it.
pub fn open_part(path: &Path, way: Way, new: bool) -> io::Result<File> {
    let mut how = OpenOptions::new();
    how.read(true)
        .write(true)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(flags(way));
    if new {
        how.create(true).truncate(true).attributes(FILE_ATTRIBUTE_HIDDEN);
    }
    how.open(long(path))
}

/// Reads until the buffer is full or the file ends.
pub fn read_at(file: &File, way: Way, mut buffer: &mut [u8], mut at: u64) -> io::Result<usize> {
    let mut got = 0;
    while !buffer.is_empty() {
        match file.seek_read(buffer, at) {
            Ok(0) => break,
            Ok(n) => {
                got += n;
                at += n as u64;
                buffer = &mut buffer[n..];
                // Only the end of a file gives an odd number, and from there a direct read cannot go on.
                if way == Way::Direct && n % crate::STEP != 0 {
                    break;
                }
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) if e.raw_os_error() == Some(ERROR_HANDLE_EOF as i32) => break,
            Err(e) => return Err(e),
        }
    }
    Ok(got)
}

pub fn write_at(file: &File, mut data: &[u8], mut at: u64) -> io::Result<()> {
    while !data.is_empty() {
        match file.seek_write(data, at) {
            Ok(0) => return Err(io::ErrorKind::WriteZero.into()),
            Ok(n) => {
                at += n as u64;
                data = &data[n..];
            }
            Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
            Err(e) => return Err(e),
        }
    }
    Ok(())
}

/// Comes back when the disk has what was written.
pub fn settle(file: &File) -> io::Result<()> {
    file.sync_all()
}

/// Reserves the room for the whole file, so that a full disk shows at the beginning and not after an hour. The length of
/// the file does not change.
pub fn reserve(file: &File, size: u64) -> io::Result<()> {
    let info = FILE_ALLOCATION_INFO { AllocationSize: size as i64 };
    // SAFETY: the handle is open as long as `file`, and the structure is as large as it says.
    worked(unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileAllocationInfo,
            (&raw const info).cast(),
            size_of::<FILE_ALLOCATION_INFO>() as u32,
        )
    })
}

pub fn stamp(meta: &std::fs::Metadata) -> Stamp {
    Stamp {
        size: meta.file_size(),
        modified: meta.last_write_time(),
        created: meta.creation_time(),
        attributes: meta.file_attributes(),
    }
}

/// How the file at this place looks. A link is looked at itself, not where it leads.
pub fn look(path: &Path) -> io::Result<Stamp> {
    std::fs::symlink_metadata(long(path)).map(|m| stamp(&m))
}

/// Leads somewhere else: a symbolic link, a junction, a mounted folder.
pub fn is_link(meta: &std::fs::Metadata) -> bool {
    // Files of OneDrive are reparse points as well, but they are no links.
    meta.file_type().is_symlink()
}

/// Only Mac and Linux know it.
pub fn mode_of(_: &std::fs::Metadata) -> u32 {
    0
}

pub fn set_mode(_: &Path, _: u32) -> io::Result<()> {
    Ok(())
}

/// Making links takes the rights of an administrator here, so they are not taken along.
pub fn leads_to(_: &Path) -> Option<String> {
    None
}

pub fn lead(_: &Path, to: &str, _: bool) -> io::Result<()> {
    Err(io::Error::other(format!("It is a link to {to}. Kaeru makes links only on a Mac and on Linux.")))
}

/// Only its name is on this computer. Reading it would download it.
pub fn is_online_only(attributes: u32) -> bool {
    attributes & (FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS | FILE_ATTRIBUTE_RECALL_ON_OPEN) != 0
}

pub fn is_reparse(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_REPARSE_POINT != 0
}

/// Which file this is, whatever its name. It stays the same when the file is renamed.
pub fn key(file: &File) -> io::Result<String> {
    // SAFETY: zeros are a valid beginning for this structure, and its size is right.
    unsafe {
        let mut info: FILE_ID_INFO = zeroed();
        let size = size_of::<FILE_ID_INFO>() as u32;
        if GetFileInformationByHandleEx(file.as_raw_handle(), FileIdInfo, (&raw mut info).cast(), size) != 0 {
            let id: String = info.FileId.Identifier.iter().rev().map(|b| format!("{b:02x}")).collect();
            return Ok(format!("{:x}:{}", info.VolumeSerialNumber, id.trim_start_matches('0')));
        }
        // FAT and some network drives only know the older question.
        let mut info: BY_HANDLE_FILE_INFORMATION = zeroed();
        worked(GetFileInformationByHandle(file.as_raw_handle(), &mut info))?;
        Ok(format!(
            "{:x}:{:x}",
            info.dwVolumeSerialNumber,
            u64::from(info.nFileIndexHigh) << 32 | u64::from(info.nFileIndexLow)
        ))
    }
}

/// Which folder or file this is, without reading it.
pub fn key_of(path: &Path) -> io::Result<String> {
    key(&OpenOptions::new()
        .access_mode(0)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(long(path))?)
}

fn moment(ticks: u64) -> SystemTime {
    // Windows counts from 1601, the standard library from 1970.
    const BETWEEN: u64 = 116_444_736_000_000_000;
    let part = |t: u64| Duration::new(t / 10_000_000, (t % 10_000_000) as u32 * 100);
    if ticks >= BETWEEN {
        SystemTime::UNIX_EPOCH + part(ticks - BETWEEN)
    } else {
        SystemTime::UNIX_EPOCH - part(BETWEEN - ticks)
    }
}

/// Gives a copy the times of its original.
pub fn set_times(file: &File, like: &Stamp) -> io::Result<()> {
    file.set_times(std::fs::FileTimes::new().set_modified(moment(like.modified)).set_created(moment(like.created)))
}

/// Gives a copy that is still open the times and the attributes of its original, all at once.
pub fn finish(file: &File, like: &Stamp) -> io::Result<()> {
    let attributes = match like.attributes & TAKEN_ALONG {
        0 => FILE_ATTRIBUTE_NORMAL,
        some => some,
    };
    let info = FILE_BASIC_INFO {
        CreationTime: like.created as i64,
        LastAccessTime: 0,
        LastWriteTime: like.modified as i64,
        ChangeTime: 0,
        FileAttributes: attributes,
    };
    // SAFETY: the handle belongs to an open file, and the structure has the size that is said.
    worked(unsafe {
        SetFileInformationByHandle(
            file.as_raw_handle(),
            FileBasicInfo,
            (&raw const info).cast(),
            size_of::<FILE_BASIC_INFO>() as u32,
        )
    })
}

pub fn set_folder_times(path: &Path, like: &Stamp) -> io::Result<()> {
    let folder = OpenOptions::new()
        .access_mode(FILE_WRITE_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(long(path))?;
    set_times(&folder, like)
}

fn give(path: &Path, attributes: u32) -> io::Result<()> {
    let attributes = if attributes == 0 { FILE_ATTRIBUTE_NORMAL } else { attributes };
    // SAFETY: the path ends with a zero.
    worked(unsafe { SetFileAttributesW(wide(path).as_ptr(), attributes) })
}

/// Gives a copy the attributes of its original.
pub fn set_attributes(path: &Path, like: &Stamp) -> io::Result<()> {
    give(path, like.attributes & TAKEN_ALONG)
}

pub fn is_hidden(attributes: u32) -> bool {
    attributes & FILE_ATTRIBUTE_HIDDEN != 0
}

/// Here a name says nothing about that. `.gitignore` is a file like any other.
pub fn is_hidden_name(_: &str) -> bool {
    false
}

/// Hides a file or a folder as its properties do, or shows it, and leaves everything else about it as it is. Explorer hears of
/// it at once.
pub fn set_hidden(path: &Path, hidden: bool) -> io::Result<()> {
    let now = look(path)?.attributes;
    if is_hidden(now) == hidden {
        return Ok(());
    }
    give(path, if hidden { now | FILE_ATTRIBUTE_HIDDEN } else { now & !FILE_ATTRIBUTE_HIDDEN })?;
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    // SAFETY: the path ends with a zero and lives as long as the call.
    unsafe { SHChangeNotify(SHCNE_ATTRIBUTES as i32, SHCNF_PATHW, name.as_ptr().cast(), null()) };
    Ok(())
}

/// Somebody may write to it or remove it again. Nothing happens if that is so already.
pub fn unlock(path: &Path) -> io::Result<()> {
    let now = look(path)?.attributes;
    if now & FILE_ATTRIBUTE_READONLY == 0 {
        return Ok(());
    }
    give(path, now & TAKEN_ALONG & !FILE_ATTRIBUTE_READONLY)
}

/// Gives a finished file its real name in one step, and comes back when the disk has it. Without `replace` it fails if there
/// is a file of that name.
pub fn publish(part: &Path, name: &Path, replace: bool) -> io::Result<()> {
    let how = MOVEFILE_WRITE_THROUGH | if replace { MOVEFILE_REPLACE_EXISTING } else { 0 };
    // SAFETY: both paths end with a zero.
    worked(unsafe { MoveFileExW(wide(part).as_ptr(), wide(name).as_ptr(), how) })
}

/// Another program has the file open and lets nobody rename or remove it. Windows says "access denied" to that.
pub fn is_in_use(path: &Path) -> bool {
    const DELETE: u32 = 0x0001_0000;
    let all = FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE;
    let open = OpenOptions::new()
        .access_mode(DELETE)
        .share_mode(all)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS)
        .open(long(path));
    open.is_err_and(|e| e.raw_os_error() == Some(32))
}

/// The extra streams of a file and their sizes, such as `:Zone.Identifier`. Its own content is not among them.
pub fn streams(path: &Path) -> io::Result<Vec<(String, u64)>> {
    let mut out = Vec::new();
    // SAFETY: the path ends with a zero, zeros are a valid beginning for the structure, and the search is closed.
    unsafe {
        let mut found: WIN32_FIND_STREAM_DATA = zeroed();
        let search = FindFirstStreamW(wide(path).as_ptr(), FindStreamInfoStandard, (&raw mut found).cast(), 0);
        if search == INVALID_HANDLE_VALUE {
            let e = GetLastError();
            // A file without any content at all, or a drive that knows no streams.
            return if e == ERROR_HANDLE_EOF { Ok(out) } else { Err(io::Error::from_raw_os_error(e as i32)) };
        }
        loop {
            let name = read(&found.cStreamName);
            if name != "::$DATA"
                && let Some(name) = name.strip_suffix(":$DATA")
            {
                out.push((name.to_string(), found.StreamSize as u64));
            }
            if FindNextStreamW(search, (&raw mut found).cast()) == 0 {
                break;
            }
        }
        FindClose(search);
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_finished_file_gets_its_name_in_one_step_and_never_by_accident() {
        let box_ = tempfile::tempdir().unwrap();
        let (part, name) = (box_.path().join("x.part"), box_.path().join("x.bin"));
        let file = open_part(&part, Way::Usual, true).unwrap();
        write_at(&file, b"new", 0).unwrap();
        let known = key(&file).unwrap();
        drop(file);
        std::fs::write(&name, b"old").unwrap();
        let e = publish(&part, &name, false).unwrap_err();
        assert_eq!(e.kind(), io::ErrorKind::AlreadyExists, "{e}");
        assert_eq!(std::fs::read(&name).unwrap(), b"old");
        publish(&part, &name, true).unwrap();
        assert_eq!(std::fs::read(&name).unwrap(), b"new");
        assert_eq!(key_of(&name).unwrap(), known, "it is still the same file");
    }

    #[test]
    fn times_attributes_and_streams() {
        let box_ = tempfile::tempdir().unwrap();
        let path = box_.path().join("from the internet.txt");
        std::fs::write(&path, b"hello").unwrap();
        std::fs::write(format!("{}:Zone.Identifier", path.display()), b"[ZoneTransfer]\r\nZoneId=3").unwrap();
        assert_eq!(streams(&path).unwrap(), [(":Zone.Identifier".to_string(), 24)]);
        let like =
            Stamp { size: 0, modified: 130_000_000_000_000_000, created: 129_000_000_000_000_007, attributes: 0x3 };
        set_times(&OpenOptions::new().write(true).open(&path).unwrap(), &like).unwrap();
        set_attributes(&path, &like).unwrap();
        let now = look(&path).unwrap();
        assert_eq!((now.modified, now.created, now.attributes & 0x3), (like.modified, like.created, 0x3));
        unlock(&path).unwrap();
        assert_eq!(look(&path).unwrap().attributes & 0x3, 0x2, "only the lock is gone");
        assert!(moment(1) < SystemTime::UNIX_EPOCH);
    }
}
