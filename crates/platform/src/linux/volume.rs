//! Drives: how to know one again after it was unplugged.

use crate::unix::{text, worked};
use crate::{Kind, Volume};
use std::ffi::OsString;
use std::io;
use std::mem::zeroed;
use std::os::unix::ffi::OsStringExt;
use std::os::unix::fs::MetadataExt;
use std::path::{Path, PathBuf};

/// Drives in the network. They have no number of their own and are known by where they come from.
const FAR: [&str; 14] = [
    "9p",
    "afs",
    "ceph",
    "cifs",
    "davfs",
    "fuse.davfs2",
    "fuse.glusterfs",
    "fuse.rclone",
    "fuse.sshfs",
    "glusterfs",
    "nfs",
    "nfs4",
    "smb3",
    "smbfs",
];

/// One line of the system's list: a drive, or only a folder of it, that is shown at a place.
#[derive(Debug, PartialEq)]
struct Mount {
    /// The number of the disk, as `8:1`.
    number: String,
    /// The folder of the drive that is shown. In a container that is hardly ever the whole drive.
    inside: String,
    at: PathBuf,
    format: String,
    source: String,
}

fn mounts() -> io::Result<Vec<Mount>> {
    // It is read as it is: names need not be proper text.
    Ok(std::fs::read("/proc/self/mountinfo")?.split(|b| *b == b'\n').filter_map(parse).collect())
}

fn parse(line: &[u8]) -> Option<Mount> {
    let mut words = line.split(|b| *b == b' ').skip(2);
    let (number, inside, at) = (words.next()?, words.next()?, words.next()?);
    // Then come as many marks as the system likes, and a line.
    let mut rest = words.skip_while(|w| *w != b"-").skip(1);
    let (format, source) = (rest.next()?, rest.next()?);
    let read = |word: &[u8]| String::from_utf8_lossy(&plain(word)).into_owned();
    let at = PathBuf::from(OsString::from_vec(plain(at)));
    Some(Mount { number: read(number), inside: read(inside), at, format: read(format), source: read(source) })
}

/// The system writes spaces and the like as `\040`.
fn plain(word: &[u8]) -> Vec<u8> {
    let (mut out, mut at) = (Vec::with_capacity(word.len()), 0);
    while at < word.len() {
        let code = word.get(at + 1..at + 4).filter(|d| word[at] == b'\\' && d.iter().all(|d| (b'0'..b'8').contains(d)));
        match code {
            Some(d) => {
                out.push(d.iter().fold(0u32, |n, d| n * 8 + u32::from(d - b'0')) as u8);
                at += 4;
            }
            None => {
                out.push(word[at]);
                at += 1;
            }
        }
    }
    out
}

/// The part of the path that is there already. The rest is made later.
fn there(path: &Path) -> io::Result<PathBuf> {
    let mut folder = path;
    loop {
        match (std::fs::canonicalize(folder), folder.parent()) {
            (Err(_), Some(above)) => folder = above,
            (found, _) => return found,
        }
    }
}

/// The drive that shows this path. What was put over something else comes later in the list and counts.
fn mount_of(path: &Path) -> io::Result<Mount> {
    let path = there(path)?;
    let all = mounts()?.into_iter().filter(|m| path.starts_with(&m.at));
    all.max_by_key(|m| m.at.as_os_str().len()).ok_or_else(|| io::ErrorKind::NotFound.into())
}

fn space(at: &Path) -> io::Result<libc::statvfs> {
    let at = text(at)?;
    // SAFETY: zeros are a valid beginning for the structure, and the path ends with a zero.
    unsafe {
        let mut found: libc::statvfs = zeroed();
        worked(libc::statvfs(at.as_ptr(), &mut found)).map(|()| found)
    }
}

/// The numbers by which this drive is known, the best one first. In a container only the second one is there.
fn ids(m: &Mount) -> Vec<String> {
    let mut all = Vec::new();
    if FAR.contains(&m.format.as_str()) {
        all.push(m.source.clone());
    } else {
        let device = std::fs::canonicalize(&m.source).ok().filter(|d| d.starts_with("/dev"));
        let known = std::fs::read_dir("/dev/disk/by-uuid").into_iter().flatten().flatten();
        let mine = |e: &std::fs::DirEntry| device.is_some() && std::fs::canonicalize(e.path()).ok() == device;
        all.extend(known.into_iter().find(mine).map(|e| e.file_name().to_string_lossy().to_lowercase()));
        all.extend(space(&m.at).ok().filter(|s| s.f_fsid != 0).map(|s| format!("{:016x}", s.f_fsid)));
        if all.is_empty() {
            all.push(m.source.clone());
        }
    }
    // Two folders of one drive that are shown at two places are not the same place.
    let inside = if m.inside == "/" { "" } else { &m.inside };
    all.into_iter().map(|id| id + inside).collect()
}

/// What the system says about the disk below a drive. None: there is none, or it is not a real one.
fn disk(m: &Mount) -> Option<PathBuf> {
    let number = if m.number.starts_with("0:") {
        // Some kinds of drives, such as btrfs, have a number of their own and not that of the disk.
        let device = std::fs::metadata(Path::new(&m.source).strip_prefix("/dev").is_ok().then_some(&m.source)?).ok()?;
        format!("{}:{}", libc::major(device.rdev()), libc::minor(device.rdev()))
    } else {
        m.number.clone()
    };
    let at = std::fs::canonicalize(format!("/sys/dev/block/{number}")).ok()?;
    // A part of a disk is a folder in that of the disk.
    if at.join("partition").exists() { at.parent().map(Path::to_path_buf) } else { Some(at) }
}

/// The drive that this path is on. The path itself need not exist.
pub fn volume_of(path: &Path) -> io::Result<Volume> {
    let mount = mount_of(path)?;
    let disk = disk(&mount);
    let says = |what: &str| std::fs::read_to_string(disk.as_ref()?.join(what)).ok().map(|t| t.trim() == "1");
    let is_at = |words: &[&str]| disk.as_ref().is_some_and(|d| words.iter().any(|w| d.to_string_lossy().contains(w)));
    let usb = is_at(&["/usb"]);
    let kind = if FAR.contains(&mount.format.as_str()) {
        Kind::Network
    } else if usb || says("removable") == Some(true) {
        Kind::Removable
    } else {
        Kind::Fixed
    };
    Ok(Volume {
        id: ids(&mount).swap_remove(0),
        label: mount.at.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        root: mount.at,
        format: mount.format,
        kind,
        disks: Vec::new(),
        // The disk of a virtual computer says that it spins, whatever is below it.
        spins: says("queue/rotational").filter(|_| !is_at(&["/virtio", "/vmbus", "VMBUS", "/xen", "/loop"])),
        usb,
        streams: false,
    })
}

/// Where this drive is now. None: it is not connected.
pub fn find_volume(id: &str) -> Option<PathBuf> {
    let all = mounts().ok()?.into_iter().filter(|m| ids(m).iter().any(|i| i == id)).map(|m| m.at);
    // The same can be shown at several places. The shortest path is the one that people know.
    all.min_by_key(|at| at.as_os_str().len())
}

/// What this user can still put there, in bytes.
#[allow(clippy::unnecessary_cast, reason = "the numbers have another size on other computers")]
pub fn free_space(path: &Path) -> io::Result<u64> {
    space(&there(path)?).map(|s| s.f_bavail as u64 * s.f_frsize as u64)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_of_the_system_is_read() {
        let line = br"36 35 98:0 /my\040files /mnt/a\134b rw,noatime master:1 shared:2 - ext4 /dev/sd\011a1 rw,errors=continue";
        let m = parse(line).unwrap();
        assert_eq!((m.number.as_str(), m.inside.as_str(), m.format.as_str()), ("98:0", "/my files", "ext4"));
        assert_eq!((m.at.as_path(), m.source.as_str()), (Path::new(r"/mnt/a\b"), "/dev/sd\ta1"));
        assert_eq!(parse(b"1 2 0:5 / /proc rw - proc proc rw").unwrap().format, "proc");
        assert!(parse(b"").is_none() && parse(b"1 2 3:4 / /x rw").is_none());
    }

    #[test]
    fn the_drive_of_a_folder_is_found_again() {
        let box_ = tempfile::tempdir().unwrap();
        let later = box_.path().join("not").join("there yet");
        let volume = volume_of(&later).unwrap();
        let root = find_volume(&volume.id).unwrap();
        // It can be shown at two places. Then it is the same folder at both.
        assert_eq!(crate::key_of(&root).unwrap(), crate::key_of(&volume.root).unwrap(), "{volume:?}");
        assert!(super::super::true_path(box_.path()).unwrap().starts_with(&volume.root), "{volume:?}");
        assert!(find_volume("not a drive").is_none() && !volume.id.is_empty());
        assert!(free_space(&later).unwrap() > 1 << 20 && !volume.coarse_times(), "{volume:?}");
    }
}
