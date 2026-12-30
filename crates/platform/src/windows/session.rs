//! The user's session: who they are, what starts with Windows, the entry in Explorer's menu.

use super::{letters, read, worked};
use std::ffi::c_void;
use std::io;
use std::os::windows::io::{AsRawHandle, IntoRawHandle};
use std::os::windows::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::ptr::null_mut;
use std::sync::OnceLock;
use windows_sys::Win32::Foundation::{
    CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, HANDLE_FLAG_INHERIT, HWND, LocalFree, SetHandleInformation,
};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, GetSecurityInfo, SDDL_REVISION_1,
    SE_KERNEL_OBJECT,
};
use windows_sys::Win32::Security::{
    GetTokenInformation, OWNER_SECURITY_INFORMATION, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser,
};
use windows_sys::Win32::System::Com::CoTaskMemFree;
use windows_sys::Win32::System::Console::{
    ENABLE_ECHO_INPUT, GetConsoleMode, GetStdHandle, STD_ERROR_HANDLE, STD_INPUT_HANDLE, STD_OUTPUT_HANDLE,
    SetConsoleMode, SetStdHandle,
};
use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, OpenProcessToken};
use windows_sys::Win32::UI::Shell::{
    FOLDERID_Downloads, NIF_INFO, NIIF_LARGE_ICON, NIIF_USER, NIM_MODIFY, NIN_BALLOONUSERCLICK, NOTIFYICONDATAW,
    SHGetKnownFolderPath, Shell_NotifyIconW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CallWindowProcW, DefWindowProcW, GWLP_WNDPROC, GetSystemMetrics, GetWindowLongPtrW, SM_CXSMICON, SetWindowLongPtrW,
    WM_USER, WNDPROC,
};
use winreg::RegKey;
use winreg::enums::{HKEY_CURRENT_USER, HKEY_LOCAL_MACHINE, KEY_READ, KEY_WOW64_64KEY};

/// The number by which Windows knows the user.
pub fn user() -> io::Result<String> {
    // SAFETY: every handle and text that Windows gives is released again, and the buffer is as large as it says and stands
    // where the structure may stand.
    unsafe {
        let mut token: HANDLE = null_mut();
        worked(OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &mut token))?;
        let (mut room, mut long) = ([0u64; 32], 0u32);
        let got = worked(GetTokenInformation(
            token,
            TokenUser,
            room.as_mut_ptr().cast(),
            size_of_val(&room) as u32,
            &mut long,
        ));
        CloseHandle(token);
        got?;
        name_of((*room.as_ptr().cast::<TOKEN_USER>()).User.Sid)
    }
}

/// # Safety
/// `sid` has to be one that Windows gave.
unsafe fn name_of(sid: *mut c_void) -> io::Result<String> {
    // SAFETY: Windows ends the text with a zero, and it is released after it was read.
    unsafe {
        let mut text = null_mut();
        worked(ConvertSidToStringSidW(sid, &mut text))?;
        let end = (0..).take_while(|i| *text.add(*i) != 0).count();
        let out = read(std::slice::from_raw_parts(text, end));
        LocalFree(text.cast());
        Ok(out)
    }
}

/// As long as it lives, what is typed is not shown.
pub struct Unseen(u32);

/// Only where somebody types.
pub fn unseen() -> io::Result<Unseen> {
    let mut now = 0;
    // SAFETY: the number lives as long as the calls, and without a console they only say no.
    unsafe {
        let input = GetStdHandle(STD_INPUT_HANDLE);
        worked(GetConsoleMode(input, &mut now))?;
        worked(SetConsoleMode(input, now & !ENABLE_ECHO_INPUT))?;
    }
    Ok(Unseen(now))
}

impl Drop for Unseen {
    fn drop(&mut self) {
        // SAFETY: it is what Windows gave.
        unsafe { SetConsoleMode(GetStdHandle(STD_INPUT_HANDLE), self.0) };
    }
}

/// Only Linux has them.
pub fn in_container() -> bool {
    false
}

/// Where Kaeru keeps its notes.
pub fn data_folder() -> io::Result<PathBuf> {
    let local = std::env::var_os("LOCALAPPDATA").ok_or_else(|| io::Error::other("LOCALAPPDATA is not set"))?;
    Ok(Path::new(&local).join("Kaeru"))
}

/// The notes of a portable Kaeru: the folder `data` beside its programs. None: this one was installed.
pub fn portable() -> Option<PathBuf> {
    portable_at(&std::env::current_exe().ok()?)
}

fn portable_at(program: &Path) -> Option<PathBuf> {
    let beside = program.parent()?;
    // The command line lies one folder deeper.
    let home =
        if beside.file_name().is_some_and(|n| n.eq_ignore_ascii_case("bin")) { beside.parent()? } else { beside };
    let data = home.join("data");
    (home.join("Kaeru.exe").is_file() && data.is_dir()).then_some(data)
}

/// Another name for each computer, whatever the user is called there.
pub fn this_computer() -> String {
    let known = RegKey::predef(HKEY_LOCAL_MACHINE)
        .open_subkey_with_flags(r"SOFTWARE\Microsoft\Cryptography", KEY_READ | KEY_WOW64_64KEY)
        .and_then(|k| k.get_value("MachineGuid"));
    known.unwrap_or_else(|_| super::computer())
}

/// The user's folder for downloads, wherever they have put it.
pub fn downloads() -> Option<PathBuf> {
    let mut text = null_mut();
    // SAFETY: Windows gives a text that ends with a zero, and it is released after it was read, also if there is none.
    unsafe {
        let got = SHGetKnownFolderPath(&FOLDERID_Downloads, 0, null_mut(), &mut text);
        let path = (got >= 0 && !text.is_null()).then(|| {
            let end = (0..).take_while(|i| *text.add(*i) != 0).count();
            PathBuf::from(read(std::slice::from_raw_parts(text, end)))
        });
        CoTaskMemFree(text.cast());
        path
    }
}

/// Windows lets only this user into the folder of their programs' notes as it is.
pub fn only_mine(_: &Path) -> io::Result<()> {
    Ok(())
}

fn folder(name: &str) -> Option<PathBuf> {
    std::env::var_os(name).map(PathBuf::from).filter(|p| !p.as_os_str().is_empty())
}

/// The system, its programs or everything of the user is in there. Nobody wants such a folder on another computer.
pub fn holds_the_system(path: &Path) -> bool {
    let windows = folder("SystemRoot").unwrap_or_else(|| r"C:\Windows".into());
    let whole = [folder("USERPROFILE"), folder("ProgramData")];
    let programs = [Some(windows.clone()), folder("ProgramFiles"), folder("ProgramFiles(x86)")];
    whole.iter().flatten().any(|p| super::is_within(p, path))
        || super::is_within(&windows, path)
        || programs.iter().flatten().any(|p| super::is_within(path, p))
}

/// The program that keeps this folder the same on several computers already, if one does.
pub fn cloud(path: &Path) -> Option<String> {
    let all = ["OneDrive", "OneDriveConsumer", "OneDriveCommercial"];
    all.into_iter().filter_map(folder).any(|p| super::is_within(path, &p)).then(|| "OneDrive".into())
}

/// Whether the other end of a pipe was made by this user, by an administrator or by the system itself.
pub fn is_mine(pipe: &impl AsRawHandle) -> io::Result<bool> {
    let (mut owner, mut description) = (null_mut(), null_mut());
    // SAFETY: the handle is open as long as it is borrowed; the owner stands inside the description, which is released last.
    let name = unsafe {
        let (none, all) = (null_mut(), OWNER_SECURITY_INFORMATION);
        let e = GetSecurityInfo(
            pipe.as_raw_handle(),
            SE_KERNEL_OBJECT,
            all,
            &mut owner,
            none,
            null_mut(),
            null_mut(),
            &mut description,
        );
        if e != 0 {
            return Err(io::Error::from_raw_os_error(e as i32));
        }
        let name = name_of(owner);
        LocalFree(description);
        name?
    };
    Ok(name == user()? || name == "S-1-5-32-544" || name == "S-1-5-18")
}

/// Starts a program that goes on when this one ends, and that keeps nothing of it open.
pub fn start_apart(program: &Path, args: &[&str]) -> io::Result<()> {
    const DETACHED: u32 = 0x8;
    const GROUP: u32 = 0x200;
    const OUT_OF_THE_JOB: u32 = 0x0100_0000;
    for std in [STD_INPUT_HANDLE, STD_OUTPUT_HANDLE, STD_ERROR_HANDLE] {
        // Otherwise a script that reads what this program says would wait for the other one too.
        // SAFETY: only a mark on handles of this program. If there is none, nothing happens.
        unsafe { SetHandleInformation(GetStdHandle(std), HANDLE_FLAG_INHERIT, 0) };
    }
    let start = |flags: u32| {
        let mut command = Command::new(program);
        command.args(args).creation_flags(flags).current_dir(program.parent().unwrap_or(Path::new(".")));
        command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map(drop)
    };
    // Some terminals end everything that was started in them. Not all of them let a program out.
    start(DETACHED | GROUP | OUT_OF_THE_JOB).or_else(|_| start(DETACHED | GROUP))
}

/// For a program without a console: what goes wrong is written to this file. It starts afresh when it is larger than 1 MB.
pub fn errors_to(file: &Path) -> io::Result<()> {
    let old = std::fs::metadata(file).is_ok_and(|m| m.len() > 1 << 20);
    let log = std::fs::OpenOptions::new().create(true).append(!old).write(true).truncate(old).open(file)?;
    // SAFETY: the handle stays open until the end of the program, because nobody closes it.
    worked(unsafe { SetStdHandle(STD_ERROR_HANDLE, log.into_raw_handle()) })
}

/// Lets only this user and the system itself through a door, whatever Windows would allow by default.
pub struct OnlyMe {
    attributes: SECURITY_ATTRIBUTES,
}

// SAFETY: the description is made once and only read afterwards.
unsafe impl Send for OnlyMe {}
// SAFETY: as above.
unsafe impl Sync for OnlyMe {}

impl OnlyMe {
    pub fn new() -> io::Result<OnlyMe> {
        let rule = letters(&format!("D:P(A;;GA;;;{})(A;;GA;;;SY)", user()?));
        let mut description = null_mut();
        // SAFETY: the text ends with a zero; `drop` releases what comes back.
        worked(unsafe {
            ConvertStringSecurityDescriptorToSecurityDescriptorW(
                rule.as_ptr(),
                SDDL_REVISION_1,
                &mut description,
                null_mut(),
            )
        })?;
        let long = size_of::<SECURITY_ATTRIBUTES>() as u32;
        let attributes = SECURITY_ATTRIBUTES { nLength: long, lpSecurityDescriptor: description, bInheritHandle: 0 };
        Ok(OnlyMe { attributes })
    }

    /// For functions that make something and ask who may use it.
    pub fn raw(&self) -> *mut c_void {
        (&raw const self.attributes).cast_mut().cast()
    }
}

impl Drop for OnlyMe {
    fn drop(&mut self) {
        // SAFETY: it came from the function in `new`, and nobody else has it.
        unsafe { LocalFree(self.attributes.lpSecurityDescriptor) };
    }
}

/// True for the first program that asks for this name, until it ends.
pub fn first_one(name: &str) -> bool {
    // SAFETY: the text ends with a zero. The handle of the first one stays open on purpose, Windows closes it at the end of the
    // program. Another one lets go of it, or the name would never be free again for as long as it asks.
    unsafe {
        let name = CreateMutexW(null_mut(), 1, letters(&format!(r"Local\{name}")).as_ptr());
        let first = !name.is_null() && GetLastError() != ERROR_ALREADY_EXISTS;
        if !first && !name.is_null() {
            CloseHandle(name);
        }
        first
    }
}

/// As long as this thread lives, or until it says no, the computer does not fall asleep by itself. The screen may.
pub fn stay_awake(yes: bool) {
    // SAFETY: only a wish, about this thread alone.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | if yes { ES_SYSTEM_REQUIRED } else { 0 }) };
}

/// How many dots wide the icons beside the clock are.
pub fn small_icon() -> usize {
    // SAFETY: a question about a number.
    usize::try_from(unsafe { GetSystemMetrics(SM_CXSMICON) }).unwrap_or(16)
}

/// Shows a message at the icon beside the clock that belongs to this window of ours. False: there is none.
pub fn say_beside_the_clock(window: isize, title: &str, text: &str) -> bool {
    let mut what =
        NOTIFYICONDATAW { cbSize: size_of::<NOTIFYICONDATAW>() as u32, hWnd: window as _, ..Default::default() };
    (what.uFlags, what.dwInfoFlags) = (NIF_INFO, NIIF_USER | NIIF_LARGE_ICON);
    let fill = |room: &mut [u16], text: &str| {
        // The last place stays zero.
        let room = room.split_last_mut().expect("it has places").1;
        room.iter_mut().zip(text.encode_utf16()).for_each(|(to, from)| *to = from);
    };
    fill(&mut what.szInfoTitle, title);
    fill(&mut what.szInfo, text);
    // Whoever made the icon gave it a small number, and does not say which.
    (0..16).any(|id| {
        what.uID = id;
        // SAFETY: the structure is as large as it says and is only read.
        unsafe { Shell_NotifyIconW(NIM_MODIFY, &what) != 0 }
    })
}

struct Notices {
    before: isize,
    clicked: Box<dyn Fn() + Send + Sync>,
}
static NOTICES: OnceLock<Notices> = OnceLock::new();

/// Calls this when the user clicks on a message that `say_beside_the_clock` has shown. For one window of ours, from the
/// thread that made it, as long as the program runs. False: somebody else was first, or it is no window of ours.
pub fn hear_notices(window: isize, clicked: impl Fn() + Send + Sync + 'static) -> bool {
    unsafe extern "system" fn hear(window: HWND, what: u32, w: usize, l: isize) -> isize {
        let notices = NOTICES.get();
        // Whoever made the icon chose the number of its message. What happened is in the lower half of the last word.
        if what >= WM_USER && l as u32 & 0xffff == NIN_BALLOONUSERCLICK {
            notices.inspect(|n| (n.clicked)());
        }
        // SAFETY: the function that Windows had there before, or none in the moment before it is known.
        unsafe {
            match notices {
                Some(n) => CallWindowProcW(std::mem::transmute::<isize, WNDPROC>(n.before), window, what, w, l),
                None => DefWindowProcW(window, what, w, l),
            }
        }
    }
    // SAFETY: the function stays as long as the program, and the one before it is kept and still called.
    unsafe {
        let before = GetWindowLongPtrW(window as _, GWLP_WNDPROC);
        before != 0
            && NOTICES.set(Notices { before, clicked: Box::new(clicked) }).is_ok()
            && SetWindowLongPtrW(window as _, GWLP_WNDPROC, hear as *const () as isize) != 0
    }
}

/// Where Windows looks for what starts together with it, for this user only.
pub const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Starts a program quietly together with Windows, or no longer. `below` is `RUN`, except in tests.
pub fn autostart(below: &str, name: &str, command: Option<&str>) -> io::Result<()> {
    let (run, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(below)?;
    match command {
        Some(command) => run.set_value(name, &command),
        None => gone(run.delete_value(name)),
    }
}

pub fn autostarts(below: &str, name: &str) -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(below).ok()?.get_value(name).ok()
}

fn gone(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Where Explorer looks for the entries of its menu, for this user only.
pub const CLASSES: &str = r"Software\Classes";

/// What was clicked with the right mouse button: a folder, the empty place inside one, or a drive.
pub const FOLDERS: &[&str] = &["Directory", r"Directory\Background", "Drive"];
/// Any file.
pub const FILES: &[&str] = &["*"];

/// An entry in the menu of these things, or no longer. `below` is `CLASSES`, except in tests.
pub fn menu(below: &str, places: &[&str], id: &str, entry: Option<(&str, &Path, &str)>) -> io::Result<()> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    // Explorer puts the path in the place of %V, whichever of them was clicked.
    for place in places {
        let key = format!(r"{below}\{place}\shell\{id}");
        match entry {
            Some((title, program, argument)) => {
                let (menu, _) = user.create_subkey(&key)?;
                menu.set_value("", &title)?;
                menu.set_value("Icon", &format!("\"{}\"", program.display()))?;
                let (command, _) = user.create_subkey(format!(r"{key}\command"))?;
                command.set_value("", &format!("\"{}\" {argument} \"%V\"", program.display()))?;
            }
            None => gone(user.delete_subkey_all(&key))?,
        }
    }
    Ok(())
}

/// The program that this entry starts, if all these things have it.
pub fn menu_program(below: &str, places: &[&str], id: &str) -> Option<PathBuf> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    let mut found = places.iter().map(|place| {
        let command = user.open_subkey(format!(r"{below}\{place}\shell\{id}\command")).ok()?;
        program_in(&command.get_value::<String, _>("").ok()?)
    });
    let first = found.next()??;
    found.all(|p| p.as_ref() == Some(&first)).then_some(first)
}

/// The program in a line such as `"C:\a b\Kaeru.exe" --background`.
pub fn program_in(command: &str) -> Option<PathBuf> {
    command.strip_prefix('"')?.split_once('"').map(|(program, _)| program.into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn who_and_first() {
        assert!(user().unwrap().starts_with("S-1-"));
        assert!(!OnlyMe::new().unwrap().raw().is_null());
        let name = format!("kaeru-test-{}", std::process::id());
        assert!(first_one(&name) && !first_one(&name));
    }

    #[test]
    fn portable_is_a_folder_beside_the_program() {
        let dir = tempfile::tempdir().unwrap();
        let (window, line) = (dir.path().join("Kaeru.exe"), dir.path().join("bin").join("kaeru.exe"));
        std::fs::write(&window, "").unwrap();
        assert_eq!((portable_at(&window), portable_at(&line)), (None, None));
        std::fs::create_dir(dir.path().join("data")).unwrap();
        let data = Some(dir.path().join("data"));
        assert_eq!((portable_at(&window), portable_at(&line)), (data.clone(), data.clone()));
        assert_eq!(portable_at(&dir.path().join("kaeru-service.exe")), data);
        std::fs::remove_file(&window).unwrap();
        assert_eq!(portable_at(&line), None, "some other folder that is called data");
        assert!(portable().is_none() && this_computer().len() > 8);
    }

    /// Below a key of its own, so that the real menu and the real start of this user never change.
    #[test]
    fn what_is_put_into_windows_comes_and_goes_without_a_trace() {
        let below = format!(r"Software\KaeruTest{}", std::process::id());
        let run = format!(r"{below}\Run");
        assert_eq!(autostarts(&run, "Kaeru"), None);
        autostart(&run, "Kaeru", Some("\"C:\\a b\\Kaeru.exe\" --background")).unwrap();
        assert_eq!(autostarts(&run, "Kaeru").as_deref(), Some("\"C:\\a b\\Kaeru.exe\" --background"));
        autostart(&run, "Kaeru", None).unwrap();
        autostart(&run, "Kaeru", None).unwrap();
        assert_eq!(autostarts(&run, "Kaeru"), None);
        let program = Path::new(r"C:\Program Files\Kaeru\Kaeru.exe");
        menu(&below, FOLDERS, "KaeruPaste", Some(("Paste with Kaeru", program, "--paste"))).unwrap();
        menu(&below, FILES, "KaeruCheck", Some(("Check with Kaeru", program, "--check"))).unwrap();
        assert_eq!(menu_program(&below, FOLDERS, "KaeruPaste").as_deref(), Some(program));
        assert_eq!(menu_program(&below, FILES, "KaeruCheck").as_deref(), Some(program));
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let command = |key: &str| -> String {
            user.open_subkey(format!(r"{below}\{key}\command")).unwrap().get_value("").unwrap()
        };
        assert_eq!(
            command(r"Directory\Background\shell\KaeruPaste"),
            r#""C:\Program Files\Kaeru\Kaeru.exe" --paste "%V""#
        );
        assert_eq!(command(r"*\shell\KaeruCheck"), r#""C:\Program Files\Kaeru\Kaeru.exe" --check "%V""#);
        for _ in 0..2 {
            menu(&below, FOLDERS, "KaeruPaste", None).unwrap();
            menu(&below, FILES, "KaeruCheck", None).unwrap();
        }
        assert!(menu_program(&below, FOLDERS, "KaeruPaste").or(menu_program(&below, FILES, "KaeruCheck")).is_none());
        user.delete_subkey_all(&below).unwrap();
    }
}
