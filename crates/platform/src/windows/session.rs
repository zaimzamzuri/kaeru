//! The user's session: who they are, what starts with Windows, the entry in Explorer's menu.

use super::{letters, read, worked};
use std::ffi::c_void;
use std::io;
use std::path::Path;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::{CloseHandle, ERROR_ALREADY_EXISTS, GetLastError, HANDLE, LocalFree};
use windows_sys::Win32::Security::Authorization::{
    ConvertSidToStringSidW, ConvertStringSecurityDescriptorToSecurityDescriptorW, SDDL_REVISION_1,
};
use windows_sys::Win32::Security::{GetTokenInformation, SECURITY_ATTRIBUTES, TOKEN_QUERY, TOKEN_USER, TokenUser};
use windows_sys::Win32::System::Power::{ES_CONTINUOUS, ES_SYSTEM_REQUIRED, SetThreadExecutionState};
use windows_sys::Win32::System::Threading::{CreateMutexW, GetCurrentProcess, OpenProcessToken};
use winreg::RegKey;
use winreg::enums::HKEY_CURRENT_USER;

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
        let mut text = null_mut();
        worked(ConvertSidToStringSidW((*room.as_ptr().cast::<TOKEN_USER>()).User.Sid, &mut text))?;
        let end = (0..).take_while(|i| *text.add(*i) != 0).count();
        let out = read(std::slice::from_raw_parts(text, end));
        LocalFree(text.cast());
        Ok(out)
    }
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
    // SAFETY: the text ends with a zero. The handle stays open on purpose, Windows closes it at the end of the program.
    unsafe {
        !CreateMutexW(null_mut(), 1, letters(&format!(r"Local\{name}")).as_ptr()).is_null()
            && GetLastError() != ERROR_ALREADY_EXISTS
    }
}

/// As long as this thread lives, or until it says no, the computer does not fall asleep by itself. The screen may.
pub fn stay_awake(yes: bool) {
    // SAFETY: only a wish, about this thread alone.
    unsafe { SetThreadExecutionState(ES_CONTINUOUS | if yes { ES_SYSTEM_REQUIRED } else { 0 }) };
}

const RUN: &str = r"Software\Microsoft\Windows\CurrentVersion\Run";

/// Starts a program quietly together with Windows, or no longer.
pub fn autostart(name: &str, command: Option<&str>) -> io::Result<()> {
    let (run, _) = RegKey::predef(HKEY_CURRENT_USER).create_subkey(RUN)?;
    match command {
        Some(command) => run.set_value(name, &command),
        None => gone(run.delete_value(name)),
    }
}

pub fn autostarts(name: &str) -> Option<String> {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(RUN).ok()?.get_value(name).ok()
}

fn gone(result: io::Result<()>) -> io::Result<()> {
    match result {
        Err(e) if e.kind() != io::ErrorKind::NotFound => Err(e),
        _ => Ok(()),
    }
}

/// Where Explorer looks for the entries of its menu, for this user only.
pub const CLASSES: &str = r"Software\Classes";

/// An entry in the menu of a folder and of the empty place inside one, or no longer. `below` is `CLASSES`, except in tests.
pub fn folder_menu(below: &str, id: &str, entry: Option<(&str, &Path, &str)>) -> io::Result<()> {
    let user = RegKey::predef(HKEY_CURRENT_USER);
    // Explorer puts the folder in the place of %V, whichever of the two was clicked.
    for place in [r"Directory\shell", r"Directory\Background\shell", r"Drive\shell"] {
        let key = format!(r"{below}\{place}\{id}");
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

pub fn has_folder_menu(below: &str, id: &str) -> bool {
    RegKey::predef(HKEY_CURRENT_USER).open_subkey(format!(r"{below}\Directory\Background\shell\{id}")).is_ok()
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

    /// Below a key of its own, so that the real menu of this user never changes.
    #[test]
    fn the_entry_in_explorers_menu_comes_and_goes_without_a_trace() {
        let below = format!(r"Software\KaeruTest{}", std::process::id());
        let program = Path::new(r"C:\Program Files\Kaeru\Kaeru.exe");
        folder_menu(&below, "KaeruPaste", Some(("Paste with Kaeru", program, "--paste"))).unwrap();
        assert!(has_folder_menu(&below, "KaeruPaste"));
        let user = RegKey::predef(HKEY_CURRENT_USER);
        let command: String = user
            .open_subkey(format!(r"{below}\Directory\Background\shell\KaeruPaste\command"))
            .unwrap()
            .get_value("")
            .unwrap();
        assert_eq!(command, r#""C:\Program Files\Kaeru\Kaeru.exe" --paste "%V""#);
        folder_menu(&below, "KaeruPaste", None).unwrap();
        folder_menu(&below, "KaeruPaste", None).unwrap();
        assert!(!has_folder_menu(&below, "KaeruPaste"));
        user.delete_subkey_all(&below).unwrap();
    }
}
