//! The files that somebody copied or cut in Explorer or another file manager.

use super::letters;
use std::ffi::OsString;
use std::io;
use std::os::windows::ffi::OsStringExt;
use std::path::PathBuf;
use std::ptr::null_mut;
use windows_sys::Win32::Foundation::HWND;
use windows_sys::Win32::System::DataExchange::{
    CloseClipboard, GetClipboardData, OpenClipboard, RegisterClipboardFormatW,
};
use windows_sys::Win32::System::Memory::{GlobalLock, GlobalSize, GlobalUnlock};
use windows_sys::Win32::System::Ole::{CF_HDROP, DROPEFFECT_MOVE};
use windows_sys::Win32::UI::Shell::DragQueryFileW;

pub(super) struct Open;

impl Open {
    pub(super) fn new() -> io::Result<Open> {
        Open::of(null_mut())
    }

    /// For a window that wants to put something in. None is needed only to read.
    pub(super) fn of(window: HWND) -> io::Result<Open> {
        // Another program may have it open for a moment.
        for _ in 0..20 {
            // SAFETY: Windows checks the window itself, and `drop` closes the clipboard.
            if unsafe { OpenClipboard(window) } != 0 {
                return Ok(Open);
            }
            std::thread::sleep(std::time::Duration::from_millis(25));
        }
        Err(io::Error::last_os_error())
    }
}

impl Drop for Open {
    fn drop(&mut self) {
        // SAFETY: `new` opened it.
        unsafe { CloseClipboard() };
    }
}

/// The files, and whether they were cut instead of copied. Empty: there is something else in the clipboard, or nothing.
pub fn clipboard_files() -> io::Result<(Vec<PathBuf>, bool)> {
    let _open = Open::new()?;
    let files = files_in_it();
    // SAFETY: the clipboard is open, so what it hands out stays valid until it is closed, and is only read.
    unsafe {
        let effect = GetClipboardData(RegisterClipboardFormatW(letters("Preferred DropEffect").as_ptr()));
        let mut cut = false;
        if !files.is_empty() && !effect.is_null() && GlobalSize(effect) >= 4 {
            let value = GlobalLock(effect).cast::<u32>();
            if !value.is_null() {
                cut = value.read_unaligned() & DROPEFFECT_MOVE != 0;
                GlobalUnlock(effect);
            }
        }
        Ok((files, cut))
    }
}

/// The names of the files. The clipboard has to be open.
pub(super) fn files_in_it() -> Vec<PathBuf> {
    let mut files = Vec::new();
    // SAFETY: as above.
    unsafe {
        let drop = GetClipboardData(u32::from(CF_HDROP));
        if drop.is_null() {
            return files;
        }
        for i in 0..DragQueryFileW(drop, u32::MAX, null_mut(), 0) {
            let long = DragQueryFileW(drop, i, null_mut(), 0) as usize;
            let mut name = vec![0u16; long + 1];
            let got = DragQueryFileW(drop, i, name.as_mut_ptr(), name.len() as u32) as usize;
            files.push(PathBuf::from(OsString::from_wide(&name[..got])));
        }
    }
    files
}
