//! Opens a file in the program that belongs to it, as a double click does.

use super::com::apart;
use super::letters;
use std::io;
use std::mem::size_of;
use std::path::Path;
use std::ptr::null;
use windows_sys::Win32::Foundation::ERROR_NO_ASSOCIATION;
use windows_sys::Win32::UI::Shell::{
    AssocIsDangerous, SEE_MASK_FLAG_NO_UI, SEE_MASK_NOASYNC, SHELLEXECUTEINFOW, ShellExecuteExW,
};
use windows_sys::Win32::UI::WindowsAndMessaging::SW_SHOWNORMAL;

/// What Windows itself does not count, and what still leads somewhere else or runs.
const ALSO: [&str; 6] = ["lnk", "url", "pif", "library-ms", "search-ms", "appref-ms"];

/// Whether a file like this would run as a program, or could do harm only by being opened.
pub fn can_run(path: &Path) -> bool {
    let Some(end) = path.extension().map(|e| e.to_string_lossy().trim_end().to_lowercase()) else { return false };
    // SAFETY: the text ends with a zero.
    ALSO.contains(&&*end) || unsafe { AssocIsDangerous(letters(&format!(".{end}")).as_ptr()) } != 0
}

pub fn open_in_its_program(path: &Path) -> io::Result<()> {
    if can_run(path) {
        let why = "This is a program, or something that starts one. Take it out if you want to run it.";
        return Err(io::Error::other(why));
    }
    // Most programs do not understand the long way to write a path.
    let path = letters(&path.to_string_lossy());
    apart(move || {
        let go = |verb: *const u16| {
            let mut wish = SHELLEXECUTEINFOW {
                cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
                // This thread ends right after it, so Windows has to be done by then. What goes wrong is said by Kaeru.
                fMask: SEE_MASK_NOASYNC | SEE_MASK_FLAG_NO_UI,
                lpVerb: verb,
                lpFile: path.as_ptr(),
                nShow: SW_SHOWNORMAL,
                ..Default::default()
            };
            // SAFETY: the structure has the size that it says, and both texts end with a zero and live longer than the call.
            if unsafe { ShellExecuteExW(&mut wish) } != 0 { Ok(()) } else { Err(io::Error::last_os_error()) }
        };
        match go(null()) {
            // Nothing belongs to it: Windows lets the user choose.
            Err(e) if e.raw_os_error() == Some(ERROR_NO_ASSOCIATION as i32) => go(letters("openas").as_ptr()),
            done => done,
        }
    })
}

#[test]
fn programs_are_known() {
    for bad in ["a.exe", "a.BAT", "b.vbs", "c.lnk", "d.url", "e.msi", "f.ps1", "g.hta", "h.reg"] {
        assert!(can_run(Path::new(bad)), "{bad}");
    }
    for good in ["a.docx", "b.pdf", "c.jpg", "d", "e.txt"] {
        assert!(!can_run(Path::new(good)), "{good}");
    }
}
