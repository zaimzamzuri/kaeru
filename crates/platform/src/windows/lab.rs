//! Only for tests. A program that is started here gets a clipboard of its own, which has nothing to do with the one of the
//! person at this computer.

use super::{letters, read, worked};
use std::io;
use std::mem::{size_of, zeroed};
use std::path::Path;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{CloseHandle, GENERIC_ALL, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::System::StationsAndDesktops::{
    CreateDesktopW, CreateWindowStationW, GetProcessWindowStation, GetUserObjectInformationW, SetProcessWindowStation,
    UOI_NAME,
};
use windows_sys::Win32::System::Threading::{
    CreateMutexW, CreateProcessW, GetExitCodeProcess, PROCESS_INFORMATION, ReleaseMutex, STARTUPINFOW,
    TerminateProcess, WaitForSingleObject,
};

fn name_of(station: HANDLE) -> io::Result<String> {
    let mut room = [0u16; 256];
    let long = size_of_val(&room) as u32;
    // SAFETY: Windows is told how much room there is.
    worked(unsafe { GetUserObjectInformationW(station, UOI_NAME, room.as_mut_ptr().cast(), long, null_mut()) })?;
    Ok(read(&room))
}

/// False: what happens here with the clipboard would happen to the one of the user.
pub fn has_own_clipboard() -> bool {
    // SAFETY: only a question. What it gives does not have to be closed.
    name_of(unsafe { GetProcessWindowStation() }).is_ok_and(|n| !n.eq_ignore_ascii_case("WinSta0"))
}

/// Runs a program with these arguments, as they would be typed, and gives the number with which it ends. It ends at the latest
/// after a minute.
pub fn run_apart(program: &Path, args: &str) -> io::Result<u32> {
    // SAFETY: all texts end with a zero and live as long as they are used, the structures are as large as they say, and what
    // was opened for this is closed again. The place for the windows goes away with the last program in it.
    unsafe {
        // All such places of a user are one and the same, so only one test at a time may use its clipboard.
        let turn = CreateMutexW(null(), 0, letters("Local\\kaeru-lab-clipboard").as_ptr());
        WaitForSingleObject(turn, 90_000);
        let home = GetProcessWindowStation();
        let station = CreateWindowStationW(null(), 0, GENERIC_ALL, null());
        if station.is_null() {
            return Err(io::Error::last_os_error());
        }
        let place = name_of(station)?;
        worked(SetProcessWindowStation(station))?;
        let desk = CreateDesktopW(letters("tests").as_ptr(), null(), null(), 0, GENERIC_ALL, null());
        worked(SetProcessWindowStation(home))?;
        if desk.is_null() || place.eq_ignore_ascii_case("WinSta0") {
            return Err(io::Error::other("There is no place for a clipboard of its own."));
        }
        let mut desk = letters(&format!("{place}\\tests"));
        let mut line = letters(&format!("\"{}\" {args}", program.display()));
        let mut start: STARTUPINFOW = zeroed();
        (start.cb, start.lpDesktop) = (size_of::<STARTUPINFOW>() as u32, desk.as_mut_ptr());
        let mut made: PROCESS_INFORMATION = zeroed();
        worked(CreateProcessW(null(), line.as_mut_ptr(), null(), null(), 1, 0, null(), null(), &start, &mut made))?;
        CloseHandle(made.hThread);
        if WaitForSingleObject(made.hProcess, 60_000) != WAIT_OBJECT_0 {
            TerminateProcess(made.hProcess, 99);
        }
        let mut code = 0;
        let fine = worked(GetExitCodeProcess(made.hProcess, &mut code));
        CloseHandle(made.hProcess);
        ReleaseMutex(turn);
        CloseHandle(turn);
        fine.map(|()| code)
    }
}
