//! Drives: how to know one again after it was unplugged, and what kind of disk is below it.

use super::{letters, read, wide, worked};
use crate::{Kind, Volume};
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::OnceLock;
use windows_sys::Win32::Storage::FileSystem::{
    BusTypeUsb, FILE_SHARE_READ, FILE_SHARE_WRITE, GetDiskFreeSpaceExW, GetDriveTypeW, GetVolumeInformationW,
    GetVolumeNameForVolumeMountPointW, GetVolumePathNameW, GetVolumePathNamesForVolumeNameW,
    IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    DEVICE_SEEK_PENALTY_DESCRIPTOR, DISK_EXTENT, IOCTL_STORAGE_QUERY_PROPERTY, PropertyStandardQuery,
    STORAGE_DEVICE_DESCRIPTOR, STORAGE_PROPERTY_QUERY, StorageDeviceProperty, StorageDeviceSeekPenaltyProperty,
    VOLUME_DISK_EXTENTS,
};
use windows_sys::Win32::System::WindowsProgramming::{DRIVE_FIXED, DRIVE_REMOTE, DRIVE_REMOVABLE};

const FILE_NAMED_STREAMS: u32 = 0x0004_0000;

/// How a portable Kaeru calls the drive it lies on. Windows gives many USB sticks another number on every computer, and what was
/// noted about this one has to be found again on all of them.
const OURS: &str = "the drive of this Kaeru";

/// The number that this drive has here. None: this Kaeru is not portable, or its drive never goes anywhere.
fn ours() -> Option<&'static str> {
    static ID: OnceLock<Option<String>> = OnceLock::new();
    ID.get_or_init(|| {
        let volume = seen(&super::portable()?).ok()?;
        (volume.kind == Kind::Removable || volume.usb).then_some(volume.id)
    })
    .as_deref()
}

/// The drive that this path is on. The path itself need not exist, its drive has to.
pub fn volume_of(path: &Path) -> io::Result<Volume> {
    let mut volume = seen(path)?;
    if ours() == Some(&*volume.id) {
        volume.id = OURS.into();
    }
    Ok(volume)
}

fn seen(path: &Path) -> io::Result<Volume> {
    let mut root = [0u16; 1024];
    let asked = super::plain(path);
    let asked: Vec<u16> = if asked.as_os_str().len() < 1000 { letters(&asked.to_string_lossy()) } else { wide(path) };
    // SAFETY: the path ends with a zero, and there is room for as many letters as it says.
    worked(unsafe { GetVolumePathNameW(asked.as_ptr(), root.as_mut_ptr(), root.len() as u32) })?;
    let shown = super::plain(Path::new(&read(&root)));
    let (mut label, mut format, mut can) = ([0u16; 261], [0u16; 261], 0u32);
    // SAFETY: as above, for both texts. The three that are not asked for may be null.
    worked(unsafe {
        GetVolumeInformationW(
            root.as_ptr(),
            label.as_mut_ptr(),
            label.len() as u32,
            null_mut(),
            null_mut(),
            &mut can,
            format.as_mut_ptr(),
            format.len() as u32,
        )
    })?;
    let mut name = [0u16; 64];
    // SAFETY: as above.
    let named = unsafe { GetVolumeNameForVolumeMountPointW(root.as_ptr(), name.as_mut_ptr(), name.len() as u32) } != 0;
    // SAFETY: the text ends with a zero.
    let kind = match unsafe { GetDriveTypeW(root.as_ptr()) } {
        DRIVE_FIXED => Kind::Fixed,
        DRIVE_REMOVABLE => Kind::Removable,
        DRIVE_REMOTE => Kind::Network,
        _ => Kind::Other,
    };
    let id = if named { read(&name) } else { shown.to_string_lossy().to_lowercase() };
    let disks = if named { disks_below(&id) } else { Vec::new() };
    let about: Vec<(Option<bool>, bool)> = disks.iter().map(|d| about_disk(*d)).collect();
    let spins = if about.iter().any(|a| a.0 == Some(true)) {
        Some(true)
    } else if !about.is_empty() && about.iter().all(|a| a.0 == Some(false)) {
        Some(false)
    } else {
        None
    };
    Ok(Volume {
        id,
        root: shown,
        label: read(&label),
        format: read(&format),
        kind,
        disks,
        spins,
        usb: about.iter().any(|a| a.1),
        streams: can & FILE_NAMED_STREAMS != 0,
    })
}

/// Where this drive is now. None: it is not connected.
pub fn find_volume(id: &str) -> Option<PathBuf> {
    let id = if id == OURS { ours()? } else { id };
    if !id.starts_with(r"\\?\Volume{") {
        // A network drive is known by its place.
        return std::fs::metadata(id).is_ok().then(|| id.into());
    }
    let (mut names, mut long) = (vec![0u16; 2048], 0u32);
    let asked = letters(id);
    // SAFETY: the text ends with a zero, and there is room for as many letters as it says.
    let found =
        unsafe { GetVolumePathNamesForVolumeNameW(asked.as_ptr(), names.as_mut_ptr(), names.len() as u32, &mut long) }
            != 0;
    let first = read(&names);
    if !found || first.is_empty() {
        return None;
    }
    // A drive can be there without its disk: a card reader, or one that was pulled out a moment ago.
    // SAFETY: as above, and nothing is asked for.
    let alive = unsafe {
        GetVolumeInformationW(asked.as_ptr(), null_mut(), 0, null_mut(), null_mut(), null_mut(), null_mut(), 0)
    } != 0;
    alive.then(|| first.into())
}

/// What this user can still put there, in bytes.
pub fn free_space(path: &Path) -> io::Result<u64> {
    let mut free = 0u64;
    let mut folder = path;
    loop {
        // SAFETY: the path ends with a zero, and the two numbers not asked for may be null.
        let answer = unsafe { GetDiskFreeSpaceExW(wide(folder).as_ptr(), &mut free, null_mut(), null_mut()) };
        match (worked(answer), folder.parent()) {
            (Ok(()), _) => return Ok(free),
            // The folder is made later.
            (Err(_), Some(above)) => folder = above,
            (Err(e), None) => return Err(e),
        }
    }
}

/// Only to ask it something. That needs no special rights.
pub(super) fn ask(device: &str) -> io::Result<File> {
    OpenOptions::new().access_mode(0).share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE).open(device)
}

fn disks_below(id: &str) -> Vec<u32> {
    let Ok(volume) = ask(id.trim_end_matches('\\')) else { return Vec::new() };
    // Room for a volume over 16 disks. The numbers inside are of eight bytes.
    let mut room = [0u64; (size_of::<VOLUME_DISK_EXTENTS>() + 15 * size_of::<DISK_EXTENT>()).div_ceil(8)];
    let mut got = 0u32;
    // SAFETY: the buffer is as large as it says and stands where such a structure may stand; Windows fills as many parts of
    // it as `NumberOfDiskExtents` says, and it only does so if they fit.
    unsafe {
        let answer = DeviceIoControl(
            volume.as_raw_handle(),
            IOCTL_VOLUME_GET_VOLUME_DISK_EXTENTS,
            null(),
            0,
            room.as_mut_ptr().cast(),
            size_of_val(&room) as u32,
            &mut got,
            null_mut(),
        );
        if answer == 0 {
            return Vec::new();
        }
        let all = room.as_ptr().cast::<VOLUME_DISK_EXTENTS>();
        let first = (&raw const (*all).Extents).cast::<DISK_EXTENT>();
        let mut disks: Vec<u32> =
            (0..((*all).NumberOfDiskExtents as usize).min(16)).map(|i| (*first.add(i)).DiskNumber).collect();
        disks.sort_unstable();
        disks.dedup();
        disks
    }
}

/// Whether a disk has a moving head, and whether it hangs on USB.
fn about_disk(number: u32) -> (Option<bool>, bool) {
    let Ok(disk) = ask(&format!(r"\\.\PhysicalDrive{number}")) else { return (None, false) };
    let question = |property, room: *mut std::ffi::c_void, size: usize| {
        // SAFETY: zeros are a valid beginning for the question; the caller gives a buffer of that size.
        unsafe {
            let mut asked: STORAGE_PROPERTY_QUERY = zeroed();
            asked.PropertyId = property;
            asked.QueryType = PropertyStandardQuery;
            let mut got = 0u32;
            DeviceIoControl(
                disk.as_raw_handle(),
                IOCTL_STORAGE_QUERY_PROPERTY,
                (&raw const asked).cast(),
                size_of::<STORAGE_PROPERTY_QUERY>() as u32,
                room,
                size as u32,
                &mut got,
                null_mut(),
            ) != 0
        }
    };
    // SAFETY: zeros are a valid beginning for both answers.
    let (mut seek, mut about): (DEVICE_SEEK_PENALTY_DESCRIPTOR, STORAGE_DEVICE_DESCRIPTOR) =
        unsafe { (zeroed(), zeroed()) };
    let spins =
        question(StorageDeviceSeekPenaltyProperty, (&raw mut seek).cast(), size_of::<DEVICE_SEEK_PENALTY_DESCRIPTOR>())
            .then_some(seek.IncursSeekPenalty);
    let usb = question(StorageDeviceProperty, (&raw mut about).cast(), size_of::<STORAGE_DEVICE_DESCRIPTOR>())
        && about.BusType == BusTypeUsb;
    (spins, usb)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_drive_of_a_folder_is_found_again() {
        let box_ = tempfile::tempdir().unwrap();
        let volume = volume_of(&box_.path().join("not").join("there yet")).unwrap();
        assert!(volume.id.starts_with(r"\\?\Volume{"), "{volume:?}");
        assert!(!volume.disks.is_empty(), "{volume:?}");
        assert_eq!(find_volume(&volume.id).unwrap(), volume.root);
        assert!(find_volume(r"\\?\Volume{00000000-0000-0000-0000-000000000000}\").is_none());
        assert!(free_space(&box_.path().join("not").join("there yet")).unwrap() > 0);
        // Seen with --nocapture: what this computer says about all of its drives.
        for letter in 'C'..='Z' {
            if let Ok(v) = volume_of(Path::new(&format!(r"{letter}:\"))) {
                println!("{letter}: {:?} disks {:?} spins {:?} usb {} {}", v.kind, v.disks, v.spins, v.usb, v.format);
            }
        }
    }
}
