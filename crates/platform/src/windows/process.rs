//! Other programs: what they are, and how they are asked to close.

use super::{read, wide, worked};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io;
use std::mem::{size_of, zeroed};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::{
    CloseHandle, FILETIME, HANDLE, HWND, INVALID_HANDLE_VALUE, LPARAM, WAIT_OBJECT_0,
};
use windows_sys::Win32::Storage::FileSystem::{GetFileVersionInfoSizeW, GetFileVersionInfoW, VerQueryValueW};
use windows_sys::Win32::System::Diagnostics::ToolHelp::{
    CreateToolhelp32Snapshot, PROCESSENTRY32W, Process32FirstW, Process32NextW, TH32CS_SNAPPROCESS,
};
use windows_sys::Win32::System::RemoteDesktop::ProcessIdToSessionId;
use windows_sys::Win32::System::Services::{
    CloseServiceHandle, ENUM_SERVICE_STATUS_PROCESSW, EnumServicesStatusExW, OpenSCManagerW, SC_ENUM_PROCESS_INFO,
    SC_MANAGER_ENUMERATE_SERVICE, SERVICE_ACTIVE, SERVICE_WIN32,
};
use windows_sys::Win32::System::Threading::{
    GetCurrentProcessId, GetProcessTimes, IsProcessCritical, OpenProcess, PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_SYNCHRONIZE, PROCESS_TERMINATE, QueryFullProcessImageNameW, TerminateProcess, WaitForSingleObject,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    EnumWindows, GW_OWNER, GetWindow, GetWindowThreadProcessId, IsWindowVisible, PostMessageW, WM_CLOSE,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ProgramKind {
    App,
    Explorer,
    /// Kaeru itself.
    Mine,
    Service,
    /// A part of Windows, or a program about which Windows says nothing.
    System,
}

/// A program that runs. Its number can belong to another one a moment later, so it is always used together with `began`.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Program {
    pub pid: u32,
    pub began: u64,
    pub path: Option<PathBuf>,
    pub name: String,
    pub kind: ProgramKind,
    /// It has a window, so it can be asked to close.
    pub window: bool,
    /// Windows would let this user end it.
    pub can_end: bool,
}

struct Owned(HANDLE);

impl Drop for Owned {
    fn drop(&mut self) {
        // SAFETY: it was opened by whoever made this, and nobody else closes it.
        unsafe { CloseHandle(self.0) };
    }
}

fn open(pid: u32, access: u32) -> io::Result<Owned> {
    // SAFETY: a plain question with numbers.
    let handle = unsafe { OpenProcess(access, 0, pid) };
    if handle.is_null() { Err(io::Error::last_os_error()) } else { Ok(Owned(handle)) }
}

/// What is known about all programs that run without opening one of them.
#[derive(Debug, Default)]
pub struct Names {
    files: HashMap<u32, String>,
    services: HashMap<u32, Vec<String>>,
}

impl Names {
    pub fn now() -> Names {
        Names { files: program_files(), services: services() }
    }
}

/// The services of Windows and others that run, as they are called for people, by the number of their program.
fn services() -> HashMap<u32, Vec<String>> {
    let mut out: HashMap<u32, Vec<String>> = HashMap::new();
    let mut room: Vec<u64> = vec![0; 1 << 15];
    // SAFETY: the system is told how much room there is, the texts lie inside it, and the door is closed again.
    unsafe {
        let door = OpenSCManagerW(null(), null(), SC_MANAGER_ENUMERATE_SERVICE);
        if door.is_null() {
            return out;
        }
        let mut from = 0;
        loop {
            let (mut need, mut count) = (0, 0);
            let long = size_of_val(&room[..]) as u32;
            let all = EnumServicesStatusExW(
                door,
                SC_ENUM_PROCESS_INFO,
                SERVICE_WIN32,
                SERVICE_ACTIVE,
                room.as_mut_ptr().cast(),
                long,
                &mut need,
                &mut count,
                &mut from,
                null(),
            ) != 0;
            for i in 0..count as usize {
                let one = &*room.as_ptr().cast::<ENUM_SERVICE_STATUS_PROCESSW>().add(i);
                let end = (0..).take_while(|i| *one.lpDisplayName.add(*i) != 0).count();
                let name = String::from_utf16_lossy(std::slice::from_raw_parts(one.lpDisplayName, end));
                out.entry(one.ServiceStatusProcess.dwProcessId).or_default().push(name);
            }
            if all || count == 0 {
                break;
            }
        }
        CloseServiceHandle(door);
    }
    out
}

/// The files of all programs that run, also of those that may not be opened.
fn program_files() -> HashMap<u32, String> {
    let mut out = HashMap::new();
    // SAFETY: zeros and the right size are what the system wants to find, and the handle is closed.
    unsafe {
        let all = CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0);
        if all == INVALID_HANDLE_VALUE {
            return out;
        }
        let all = Owned(all);
        let mut one: PROCESSENTRY32W = zeroed();
        one.dwSize = size_of::<PROCESSENTRY32W>() as u32;
        let mut more = Process32FirstW(all.0, &mut one);
        while more != 0 {
            out.insert(one.th32ProcessID, read(&one.szExeFile));
            more = Process32NextW(all.0, &mut one);
        }
    }
    out
}

fn began(process: &Owned) -> io::Result<u64> {
    let mut times = [FILETIME { dwLowDateTime: 0, dwHighDateTime: 0 }; 4];
    let [a, b, c, d] = &mut times;
    // SAFETY: the handle is open and there is room for all four.
    worked(unsafe { GetProcessTimes(process.0, a, b, c, d) })?;
    Ok(u64::from(times[0].dwHighDateTime) << 32 | u64::from(times[0].dwLowDateTime))
}

fn path_of(process: &Owned) -> Option<PathBuf> {
    let mut room = vec![0u16; 32_768];
    let mut long = room.len() as u32;
    // SAFETY: the system is told how much room there is.
    let fine = unsafe { QueryFullProcessImageNameW(process.0, 0, room.as_mut_ptr(), &mut long) } != 0;
    fine.then(|| String::from_utf16_lossy(&room[..long as usize]).into())
}

/// What the makers call their program, as in the Task Manager.
fn title(path: &Path) -> Option<String> {
    let name = wide(path);
    // SAFETY: every size is asked for first, and what is read lies within `room`, which lives until the end.
    unsafe {
        let size = GetFileVersionInfoSizeW(name.as_ptr(), null_mut());
        if size == 0 {
            return None;
        }
        let mut room = vec![0u8; size as usize];
        if GetFileVersionInfoW(name.as_ptr(), 0, size, room.as_mut_ptr().cast()) == 0 {
            return None;
        }
        let ask = |what: &str| {
            let (mut at, mut long) = (null_mut(), 0u32);
            let what: Vec<u16> = what.encode_utf16().chain([0]).collect();
            let fine = VerQueryValueW(room.as_ptr().cast(), what.as_ptr(), &mut at, &mut long) != 0;
            (fine && long > 0).then_some((at, long as usize))
        };
        let (at, long) = ask(r"\VarFileInfo\Translation")?;
        if long < 4 {
            return None;
        }
        let [language, letters] = at.cast::<[u16; 2]>().read_unaligned();
        let (at, long) = ask(&format!(r"\StringFileInfo\{language:04x}{letters:04x}\FileDescription"))?;
        let text = read(std::slice::from_raw_parts(at.cast::<u16>(), long));
        Some(text.trim().to_string()).filter(|t| !t.is_empty())
    }
}

/// The windows of a program that a user can see and close.
fn windows_of(pid: u32) -> Vec<HWND> {
    struct Wanted(u32, Vec<HWND>);
    unsafe extern "system" fn each(window: HWND, wanted: LPARAM) -> i32 {
        // SAFETY: `wanted` is the structure below, which lives as long as the search.
        unsafe {
            let wanted = &mut *(wanted as *mut Wanted);
            let mut pid = 0;
            GetWindowThreadProcessId(window, &mut pid);
            if pid == wanted.0 && IsWindowVisible(window) != 0 && GetWindow(window, GW_OWNER).is_null() {
                wanted.1.push(window);
            }
        }
        1
    }
    let mut wanted = Wanted(pid, Vec::new());
    // SAFETY: the function above fits, and the structure outlives the call.
    unsafe { EnumWindows(Some(each), &raw mut wanted as LPARAM) };
    wanted.1
}

fn session(pid: u32) -> Option<u32> {
    let mut session = 0;
    // SAFETY: a number goes in and a number comes out.
    (unsafe { ProcessIdToSessionId(pid, &mut session) } != 0).then_some(session)
}

/// What runs under this number. `names` helps with those that may not be opened. None: it has ended.
pub fn program(pid: u32, names: &Names) -> Option<Program> {
    let plain = names.files.get(&pid).cloned();
    let serves = names.services.get(&pid).map(|all| all.join(", "));
    let Ok(process) = open(pid, PROCESS_QUERY_LIMITED_INFORMATION) else {
        let kind = if serves.is_some() { ProgramKind::Service } else { ProgramKind::System };
        let name = serves.or(plain)?;
        return Some(Program { pid, began: 0, path: None, name, kind, window: false, can_end: false });
    };
    let path = path_of(&process);
    let file = path.as_deref().and_then(Path::file_name).map(|n| n.to_string_lossy().into_owned()).or(plain)?;
    let mut critical = 0;
    // SAFETY: the handle is open. If the question fails, the answer stays 0.
    unsafe { IsProcessCritical(process.0, &mut critical) };
    // SAFETY: it only says a number.
    let me = unsafe { GetCurrentProcessId() };
    let kind = match file.to_lowercase().as_str() {
        _ if pid <= 4 || critical != 0 => ProgramKind::System,
        "kaeru.exe" | "kaeru-service.exe" | "kaeru-cli.exe" => ProgramKind::Mine,
        _ if serves.is_some() || session(pid) == Some(0) => ProgramKind::Service,
        "explorer.exe" => ProgramKind::Explorer,
        _ => ProgramKind::App,
    };
    let mine = session(pid).is_some() && session(pid) == session(me);
    Some(Program {
        pid,
        began: began(&process).unwrap_or(0),
        name: serves.or_else(|| path.as_deref().and_then(title)).unwrap_or(file),
        path,
        kind,
        window: kind == ProgramKind::App && !windows_of(pid).is_empty(),
        can_end: kind == ProgramKind::App && mine && open(pid, PROCESS_TERMINATE).is_ok(),
    })
}

/// Opens a program only if it is still the one that was meant.
fn the_same(pid: u32, since: u64, access: u32) -> io::Result<Option<Owned>> {
    match open(pid, PROCESS_QUERY_LIMITED_INFORMATION | access) {
        Ok(process) if since != 0 && began(&process)? == since => Ok(Some(process)),
        Ok(_) => Ok(None),
        // There is nothing with this number.
        Err(e) if e.raw_os_error() == Some(87) => Ok(None),
        Err(e) => Err(e),
    }
}

/// Asks a program to close, as its own cross does. It may ask back, for example whether something is to be saved.
/// False: it is not there any more.
pub fn ask_to_close(pid: u32, since: u64) -> io::Result<bool> {
    let Some(_process) = the_same(pid, since, 0)? else { return Ok(false) };
    let windows = windows_of(pid);
    if windows.is_empty() {
        return Err(io::Error::other("It has no window that could be closed."));
    }
    for window in windows {
        // SAFETY: a message without anything in it. If the window is gone by now, nothing happens.
        worked(unsafe { PostMessageW(window, WM_CLOSE, 0, 0) })?;
    }
    Ok(true)
}

/// Ends a program at once. What it has not saved is lost. Never a part of Windows, and never one of somebody else.
pub fn end(pid: u32, since: u64) -> io::Result<bool> {
    let Some(process) = the_same(pid, since, PROCESS_TERMINATE | PROCESS_SYNCHRONIZE)? else { return Ok(false) };
    // Only now, when its number cannot go to another one any more.
    if program(pid, &Names::now()).is_none_or(|p| !p.can_end) {
        return Err(io::Error::other("Kaeru does not end this program."));
    }
    // SAFETY: the handle is open and is the program that was meant.
    worked(unsafe { TerminateProcess(process.0, 1) })?;
    // SAFETY: the handle is open. It only waits.
    let gone = unsafe { WaitForSingleObject(process.0, 5_000) } == WAIT_OBJECT_0;
    if gone { Ok(true) } else { Err(io::Error::other("It does not end.")) }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::process::{Child, Command, Stdio};

    struct Ends(Child);
    impl Drop for Ends {
        fn drop(&mut self) {
            let _ = self.0.kill();
            let _ = self.0.wait();
        }
    }

    /// `timeout` would want a console, `ping` does not.
    fn holder(dir: &Path) -> Ends {
        let mut command = Command::new(r"C:\Windows\System32\ping.exe");
        Ends(command.args(["-n", "60", "127.0.0.1"]).current_dir(dir).stdout(Stdio::null()).spawn().unwrap())
    }

    #[test]
    fn only_the_very_program_that_was_meant_is_ended() {
        let dir = tempfile::tempdir().unwrap();
        let mut ping = holder(dir.path());
        let one = program(ping.0.id(), &Names::now()).unwrap();
        assert!(
            !end(one.pid, one.began + 1).unwrap() && !end(one.pid, 0).unwrap(),
            "another program has its number now"
        );
        assert!(ping.0.try_wait().unwrap().is_none());
        assert_eq!((one.kind, one.window, one.can_end), (ProgramKind::App, false, true), "{one:?}");
        assert!(one.path.as_ref().unwrap().file_name().unwrap().eq_ignore_ascii_case("ping.exe"));
        assert!(ask_to_close(one.pid, one.began).is_err(), "it has no window");
        assert!(end(one.pid, one.began).unwrap());
        assert!(ping.0.try_wait().unwrap().is_some());
        // Services are called what people call them.
        let names = Names::now();
        let (pid, called) = names.services.iter().next().unwrap();
        let one = program(*pid, &names).unwrap();
        assert_eq!((one.kind, one.can_end, one.name), (ProgramKind::Service, false, called.join(", ")));
        // A part of Windows stays, whoever asks.
        for (pid, _) in names.files.iter().filter(|(_, n)| ["System", "csrss.exe", "wininit.exe"].contains(&n.as_str()))
        {
            let one = program(*pid, &names).unwrap();
            assert_eq!((one.kind, one.can_end), (ProgramKind::System, false), "{one:?}");
        }
    }
}
