//! Drives: how to know one again after it was unplugged.

use crate::unix::{text, worked};
use crate::{Kind, Volume};
use std::ffi::CStr;
use std::io;
use std::mem::zeroed;
use std::path::{Path, PathBuf};
use std::ptr::null_mut;

/// macOS shows two volumes of its disk as one. The user's files are on this one, and everybody calls it "/".
const DATA: &str = "/System/Volumes/Data";
/// From `sys/mount.h`.
const MNT_REMOVABLE: u32 = 0x200;

fn about(path: &Path) -> io::Result<libc::statfs> {
    let mut folder = path;
    loop {
        // SAFETY: zeros are a valid beginning for the structure, and the path ends with a zero.
        let (answer, found) = unsafe {
            let mut found: libc::statfs = zeroed();
            (worked(libc::statfs(text(folder)?.as_ptr(), &mut found)), found)
        };
        match (answer, folder.parent()) {
            (Ok(()), _) => return Ok(found),
            // The folder is made later.
            (Err(_), Some(above)) => folder = above,
            (Err(e), None) => return Err(e),
        }
    }
}

fn read(room: &[libc::c_char]) -> String {
    // SAFETY: the system ends its texts with a zero, and the last place is looked at only if there was none before.
    let whole = room.contains(&0);
    if whole { unsafe { CStr::from_ptr(room.as_ptr()) }.to_string_lossy().into_owned() } else { String::new() }
}

fn root_of(found: &libc::statfs) -> PathBuf {
    let at = read(&found.f_mntonname);
    if at == DATA { "/".into() } else { at.into() }
}

/// The number that a drive keeps for all its life. Drives in the network have none and are known by where they come from.
fn id_of(found: &libc::statfs) -> String {
    #[repr(C)]
    struct Answer {
        size: u32,
        uuid: [u8; 16],
    }
    const ATTR_VOL_INFO: u32 = 0x8000_0000;
    const ATTR_VOL_UUID: u32 = 0x0004_0000;
    // SAFETY: zeros are a valid beginning for the question, and the answer has as much room as is said.
    unsafe {
        let mut asked: libc::attrlist = zeroed();
        asked.bitmapcount = 5;
        asked.volattr = ATTR_VOL_INFO | ATTR_VOL_UUID;
        let mut answer = Answer { size: 0, uuid: [0; 16] };
        let (from, room) = ((&raw mut asked).cast(), size_of::<Answer>());
        let fine = libc::getattrlist(found.f_mntonname.as_ptr(), from, (&raw mut answer).cast(), room, 0) == 0;
        if fine && answer.size as usize == room && answer.uuid != [0; 16] {
            return answer.uuid.iter().map(|b| format!("{b:02x}")).collect();
        }
    }
    read(&found.f_mntfromname)
}

/// The drive that this path is on. The path itself need not exist.
pub fn volume_of(path: &Path) -> io::Result<Volume> {
    let found = about(path)?;
    let root = root_of(&found);
    let kind = if found.f_flags & libc::MNT_LOCAL as u32 == 0 {
        Kind::Network
    } else if found.f_flags & MNT_REMOVABLE != 0 {
        Kind::Removable
    } else {
        Kind::Fixed
    };
    Ok(Volume {
        id: id_of(&found),
        label: root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default(),
        root,
        format: read(&found.f_fstypename),
        kind,
        // macOS says these only to programs that ask much more of it.
        disks: Vec::new(),
        spins: None,
        usb: false,
        streams: false,
    })
}

/// Where this drive is now. None: it is not connected.
pub fn find_volume(id: &str) -> Option<PathBuf> {
    // SAFETY: first it is asked how many there are, then there is room for as many as is said.
    let all = unsafe {
        let count = libc::getfsstat(null_mut(), 0, libc::MNT_NOWAIT).max(0) as usize + 4;
        let mut all: Vec<libc::statfs> = vec![zeroed(); count];
        let room = (count * size_of::<libc::statfs>()) as i32;
        let got = libc::getfsstat(all.as_mut_ptr(), room, libc::MNT_NOWAIT).max(0) as usize;
        all.truncate(got);
        all
    };
    all.iter().find(|one| id_of(one) == id).map(root_of)
}

/// What this user can still put there, in bytes.
pub fn free_space(path: &Path) -> io::Result<u64> {
    about(path).map(|found| found.f_bavail * u64::from(found.f_bsize))
}

#[test]
fn the_drive_of_a_folder_is_found_again() {
    let box_ = tempfile::tempdir().unwrap();
    let volume = volume_of(&box_.path().join("not").join("there yet")).unwrap();
    assert!(volume.id.len() == 32 && volume.kind == Kind::Fixed, "{volume:?}");
    assert_eq!(find_volume(&volume.id).unwrap(), volume.root);
    assert!(super::true_path(box_.path()).unwrap().starts_with(&volume.root), "{volume:?}");
    assert!(find_volume("00000000000000000000000000000000").is_none());
    let free = free_space(&box_.path().join("not").join("there yet")).unwrap();
    assert!(free > 1 << 30 && !volume.coarse_times(), "{free} {volume:?}");
}
