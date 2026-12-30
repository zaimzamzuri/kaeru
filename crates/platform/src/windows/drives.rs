//! Drives that can be taken out: which device they are on, and how Windows is asked to let it go.
#![allow(non_upper_case_globals, reason = "Windows calls its reasons so")]

use super::log::notes;
use super::{letters, only_ask_device, read, volume_of};
use crate::{Kind, Volume};
use serde::Serialize;
use std::mem::{size_of, zeroed};
use std::os::windows::io::AsRawHandle;
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::time::Duration;
use windows_sys::Win32::Devices::DeviceAndDriverInstallation::*;
use windows_sys::Win32::Devices::Properties::DEVPKEY_Device_InstanceId;
use windows_sys::Win32::Storage::FileSystem::{GetDiskFreeSpaceExW, GetLogicalDrives};
use windows_sys::Win32::System::IO::DeviceIoControl;
use windows_sys::Win32::System::Ioctl::{
    GUID_DEVINTERFACE_DISK, IOCTL_STORAGE_GET_DEVICE_NUMBER, STORAGE_DEVICE_NUMBER,
};
use windows_sys::Win32::System::SystemInformation::GetSystemWindowsDirectoryW;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Drive {
    #[serde(flatten)]
    pub volume: Volume,
    pub size: u64,
    pub free: u64,
    /// What has to be let go before it can be pulled out. None: Windows does not think that it can be.
    pub device: Option<Device>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Device {
    pub id: String,
    /// What its maker calls it.
    pub name: String,
}

/// Why a device stays.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Kept {
    pub why: String,
    /// The program that Windows names, as its number and its file.
    pub by: Option<(u32, String)>,
}

fn found(node: u32) -> Option<String> {
    let mut room = [0u16; 512];
    // SAFETY: the system is told how much room there is.
    let e = unsafe { CM_Get_Device_IDW(node, room.as_mut_ptr(), room.len() as u32, 0) };
    (e == CR_SUCCESS).then(|| read(&room))
}

fn node(id: &str) -> Option<u32> {
    let mut node = 0;
    // SAFETY: the text ends with a zero.
    let e = unsafe { CM_Locate_DevNodeW(&mut node, letters(id).as_ptr(), CM_LOCATE_DEVNODE_NORMAL) };
    (e == CR_SUCCESS).then_some(node)
}

fn can_go(node: u32) -> bool {
    let (mut can, mut long) = (0u32, size_of::<u32>() as u32);
    // SAFETY: there is room for the one number that is asked for.
    let e = unsafe {
        CM_Get_DevNode_Registry_PropertyW(node, CM_DRP_CAPABILITIES, null_mut(), (&raw mut can).cast(), &mut long, 0)
    };
    e == CR_SUCCESS && can & CM_DEVCAP_REMOVABLE != 0
}

fn called(node: u32) -> Option<String> {
    [CM_DRP_FRIENDLYNAME, CM_DRP_DEVICEDESC].into_iter().find_map(|what| {
        let mut room = [0u16; 512];
        let mut long = size_of_val(&room) as u32;
        // SAFETY: the system is told how much room there is.
        let e = unsafe {
            CM_Get_DevNode_Registry_PropertyW(node, what, null_mut(), room.as_mut_ptr().cast(), &mut long, 0)
        };
        (e == CR_SUCCESS).then(|| read(&room)).filter(|t| !t.is_empty())
    })
}

/// All disks by their numbers, with the device that has to go so that the disk can.
fn disks() -> Vec<(u32, Option<Device>)> {
    let mut names = vec![0u16; 1];
    // SAFETY: the size is asked for first, and the system is told how much room there is.
    unsafe {
        let mut long = 0;
        let disks = &GUID_DEVINTERFACE_DISK;
        if CM_Get_Device_Interface_List_SizeW(&mut long, disks, null(), CM_GET_DEVICE_INTERFACE_LIST_PRESENT)
            == CR_SUCCESS
        {
            // Another disk can arrive in the meantime.
            names.resize(long as usize + 1024, 0);
            CM_Get_Device_Interface_ListW(
                disks,
                null(),
                names.as_mut_ptr(),
                names.len() as u32,
                CM_GET_DEVICE_INTERFACE_LIST_PRESENT,
            );
        }
    }
    names.split(|c| *c == 0).take_while(|n| !n.is_empty()).filter_map(|n| disk(&String::from_utf16_lossy(n))).collect()
}

fn disk(door: &str) -> Option<(u32, Option<Device>)> {
    let file = only_ask_device(door).ok()?;
    // SAFETY: zeros are a valid beginning, and the system is told how much room there is.
    let number = unsafe {
        let (mut number, mut got): (STORAGE_DEVICE_NUMBER, u32) = (zeroed(), 0);
        let fine = DeviceIoControl(
            file.as_raw_handle(),
            IOCTL_STORAGE_GET_DEVICE_NUMBER,
            null(),
            0,
            (&raw mut number).cast(),
            size_of::<STORAGE_DEVICE_NUMBER>() as u32,
            &mut got,
            null_mut(),
        );
        (fine != 0).then_some(number.DeviceNumber)?
    };
    let mut room = [0u16; 512];
    let (mut kind, mut long) = (0, size_of_val(&room) as u32);
    // SAFETY: the text ends with a zero, and the system is told how much room there is.
    let e = unsafe {
        CM_Get_Device_Interface_PropertyW(
            letters(door).as_ptr(),
            &DEVPKEY_Device_InstanceId,
            &mut kind,
            room.as_mut_ptr().cast(),
            &mut long,
            0,
        )
    };
    let disk = (e == CR_SUCCESS).then(|| node(&read(&room))).flatten()?;
    let mut above = 0;
    // The disk itself is only a part of what hangs on the cable.
    // SAFETY: a question with numbers.
    let above = (unsafe { CM_Get_Parent(&mut above, disk, 0) } == CR_SUCCESS).then_some(above);
    let goes = above.filter(|n| can_go(*n)).or(Some(disk).filter(|n| can_go(*n)));
    let device = goes.and_then(found).map(|id| Device { id, name: called(disk).unwrap_or_default() });
    Some((number, device))
}

/// The devices that Windows itself runs from. Some computers, most of all virtual ones, say that these can be pulled out too.
fn of_windows(disks: &[(u32, Option<Device>)]) -> Vec<String> {
    let mut room = [0u16; 512];
    // SAFETY: the system is told how much room there is.
    unsafe { GetSystemWindowsDirectoryW(room.as_mut_ptr(), room.len() as u32) };
    let below = volume_of(Path::new(&read(&room))).map(|v| v.disks).unwrap_or_default();
    disks.iter().filter(|d| below.contains(&d.0)).filter_map(|d| Some(d.1.as_ref()?.id.clone())).collect()
}

/// All drives with a letter, without those in the network and without discs.
pub fn drives() -> Vec<Drive> {
    // SAFETY: it only says a number.
    let there = unsafe { GetLogicalDrives() };
    let mut disks = disks();
    let stays = of_windows(&disks);
    for (_, device) in &mut disks {
        device.take_if(|d| stays.contains(&d.id));
    }
    let one = |letter: u8| {
        let root = PathBuf::from(format!("{}:\\", char::from(letter)));
        let volume = volume_of(&root).ok().filter(|v| matches!(v.kind, Kind::Fixed | Kind::Removable))?;
        let (mut free, mut size) = (0, 0);
        // SAFETY: the text ends with a zero, and the number not asked for may be null.
        unsafe { GetDiskFreeSpaceExW(letters(&root.to_string_lossy()).as_ptr(), &mut free, &mut size, null_mut()) };
        let device = disks.iter().find(|d| volume.disks == [d.0]).and_then(|d| d.1.clone());
        Some(Drive { volume, size, free, device })
    };
    (0..26u8).filter(|i| there & 1 << i != 0).filter_map(|i| one(b'A' + i)).collect()
}

/// Asks Windows to let a device go, so that it can be pulled out. Windows writes down first what is still to be written, and
/// says no as long as something on it is open. It is never forced.
pub fn let_go(device: &str) -> Result<(), Kept> {
    let gone = |why: &str| Kept { why: why.into(), by: None };
    if of_windows(&disks()).iter().any(|id| id.eq_ignore_ascii_case(device)) {
        return Err(gone("Windows runs from this one."));
    }
    let mut last = gone("Windows does not say why.");
    // What was closed a moment ago can take a moment longer.
    for wait in [0, 400, 900] {
        std::thread::sleep(Duration::from_millis(wait));
        let node = node(device).ok_or(gone("This device is not there any more."))?;
        let (mut kind, mut name) = (PNP_VetoTypeUnknown, [0u16; 512]);
        // SAFETY: the system is told how much room there is.
        let e = unsafe { CM_Request_Device_EjectW(node, &mut kind, name.as_mut_ptr(), name.len() as u32, 0) };
        if e == CR_SUCCESS && kind == PNP_VetoTypeUnknown {
            return Ok(());
        }
        last = Kept { why: reason(e, kind), by: None };
        if kind == PNP_VetoAlreadyRemoved {
            return Ok(());
        }
    }
    last.by = blocked_by(device);
    Err(last)
}

fn reason(e: u32, kind: PNP_VETO_TYPE) -> String {
    match kind {
        PNP_VetoOutstandingOpen | PNP_VetoWindowsApp | PNP_VetoWindowsService | PNP_VetoPendingClose => {
            "Something on it is still open.".into()
        }
        PNP_VetoDevice | PNP_VetoDriver | PNP_VetoLegacyDevice | PNP_VetoLegacyDriver => {
            "One of its parts does not let go yet.".into()
        }
        PNP_VetoNonDisableable => "Windows itself needs it.".into(),
        PNP_VetoInsufficientRights => "Windows wants an administrator for this one.".into(),
        _ if e == CR_ACCESS_DENIED => "Windows wants an administrator for this one.".into(),
        _ => format!("Windows says no, without a reason ({e}, {kind})."),
    }
}

/// Windows notes which program was in the way. The note of the last half a minute about this device, if there is one.
fn blocked_by(device: &str) -> Option<(u32, String)> {
    const WHAT: &str = "*[System[Provider[@Name='Microsoft-Windows-Kernel-PnP'] and (EventID=225) \
                        and TimeCreated[timediff(@SystemTime) <= 30000]]]";
    let mut out = None;
    notes(WHAT, |xml| {
        out = note(xml, device);
        out.is_none()
    });
    out
}

fn note(xml: &str, device: &str) -> Option<(u32, String)> {
    let part = |name: &str| {
        let from = xml.find(&format!("Name='{name}'>"))? + name.len() + 8;
        let text = &xml[from..from + xml[from..].find("</Data>")?];
        Some(text.replace("&lt;", "<").replace("&gt;", ">").replace("&amp;", "&"))
    };
    if !part("DeviceInstance")?.eq_ignore_ascii_case(device) {
        return None;
    }
    let file = part("ProcessName")?;
    let file = Path::new(&file).file_name().map_or(file.clone(), |n| n.to_string_lossy().into_owned());
    Some((part("ProcessId")?.parse().ok()?, file))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Only asks. Nothing is ever let go in a test.
    #[test]
    fn the_drive_of_windows_is_there_and_stays() {
        let all = drives();
        let windows = std::env::var("SystemDrive").unwrap().to_uppercase();
        let own = all.iter().find(|d| d.volume.root.to_string_lossy().to_uppercase().starts_with(&windows)).unwrap();
        assert!(own.size > own.free && own.free > 0, "{own:?}");
        assert_eq!(own.device, None);
        // On a computer that would let even this one go, Windows is not asked.
        for id in of_windows(&disks()) {
            assert_eq!(let_go(&id).unwrap_err().why, "Windows runs from this one.");
        }
        assert_eq!(let_go("USB\\KAERU\\NOT_THERE").unwrap_err().why, "This device is not there any more.");
        // Seen with --nocapture: what this computer says about its drives.
        for d in all {
            println!(
                "{} {:?} {} of {} {:?}",
                d.volume.root.display(),
                d.volume.kind,
                d.free >> 30,
                d.size >> 30,
                d.device
            );
        }
    }

    #[test]
    fn the_note_of_windows_about_who_was_in_the_way() {
        let xml = r"<Event><EventData><Data Name='ProcessId'>4711</Data><Data Name='ProcessNameLength'>56</Data><Data Name='ProcessName'>\Device\HarddiskVolume3\Program Files\A &amp; B\player.exe</Data><Data Name='DeviceInstance'>USB\VID_0BDA&amp;PID_9210\MSFT30</Data></EventData></Event>";
        assert_eq!(note(xml, r"usb\VID_0BDA&PID_9210\MSFT30"), Some((4711, "player.exe".into())));
        assert_eq!(note(xml, r"USB\VID_0BDA&PID_9210\OTHER"), None);
        assert_eq!(
            note(
                &xml.replace(r"\Device\HarddiskVolume3\Program Files\A &amp; B\player.exe", "System"),
                r"USB\VID_0BDA&PID_9210\MSFT30"
            ),
            Some((4711, "System".into()))
        );
    }
}
