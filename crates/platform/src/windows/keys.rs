//! Keys that open something from everywhere, and the window that was in front before.

use std::io;
use std::mem::zeroed;
use std::ptr::null_mut;
use std::sync::mpsc::channel;
use std::thread::JoinHandle;
use windows_sys::Win32::Foundation::{ERROR_HOTKEY_ALREADY_REGISTERED, HWND};
use windows_sys::Win32::System::Threading::GetCurrentThreadId;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{
    MOD_ALT, MOD_CONTROL, MOD_NOREPEAT, MOD_SHIFT, MOD_WIN, RegisterHotKey, UnregisterHotKey, VK_DELETE, VK_END, VK_F1,
    VK_HOME, VK_INSERT, VK_NEXT, VK_PRIOR, VK_SPACE,
};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    GetForegroundWindow, GetMessageW, IsWindow, MSG, PostThreadMessageW, SetForegroundWindow, WM_HOTKEY, WM_QUIT,
};

/// "Win+Shift+V" as Windows wants it. None: Kaeru cannot use these keys, for example because a single letter would be taken
/// away from everybody who types it.
fn numbers(text: &str) -> Option<(u32, u32)> {
    let mut words: Vec<&str> = text.split('+').map(str::trim).collect();
    let last = words.pop()?.to_ascii_uppercase();
    let mut with = 0;
    for word in words {
        with |= match word.to_ascii_lowercase().as_str() {
            "win" => MOD_WIN,
            "ctrl" => MOD_CONTROL,
            "alt" => MOD_ALT,
            "shift" => MOD_SHIFT,
            _ => return None,
        };
    }
    let function = last.strip_prefix('F').and_then(|n| n.parse::<u16>().ok()).filter(|n| (1..=24).contains(n));
    let key = match (last.as_str(), last.as_bytes(), function) {
        (_, _, Some(n)) => VK_F1 + n - 1,
        // Letters and digits have the number of the letter itself.
        (_, [c @ (b'A'..=b'Z' | b'0'..=b'9')], _) => u16::from(*c),
        ("SPACE", ..) => VK_SPACE,
        ("INSERT", ..) => VK_INSERT,
        ("DELETE", ..) => VK_DELETE,
        ("HOME", ..) => VK_HOME,
        ("END", ..) => VK_END,
        ("PAGEUP", ..) => VK_PRIOR,
        ("PAGEDOWN", ..) => VK_NEXT,
        _ => return None,
    };
    let enough = with & (MOD_WIN | MOD_CONTROL | MOD_ALT) != 0 || function.is_some();
    enough.then_some((with, key.into()))
}

/// Hears these keys as long as it lives, whatever program is in front.
pub struct Keys {
    id: u32,
    thread: Option<JoinHandle<()>>,
}

impl Keys {
    pub fn start(text: &str, hear: impl Fn() + Send + 'static) -> io::Result<Keys> {
        let (with, key) = numbers(text).ok_or_else(|| {
            io::Error::other(format!("\"{text}\" cannot be used. Take Win, Ctrl or Alt together with a letter."))
        })?;
        let (tell, told) = channel();
        let thread = std::thread::Builder::new().name("keys".into()).spawn(move || {
            // SAFETY: the keys belong to this thread, are heard on it and are given back on it. Windows fills the message
            // before it is looked at.
            unsafe {
                let fine = super::worked(RegisterHotKey(null_mut(), 1, with | MOD_NOREPEAT, key));
                let ready = fine.is_ok();
                let _ = tell.send(fine.map(|()| GetCurrentThreadId()));
                let mut message: MSG = zeroed();
                while ready && GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    if message.message == WM_HOTKEY {
                        hear();
                    }
                }
                UnregisterHotKey(null_mut(), 1);
            }
        })?;
        let id = told.recv().map_err(io::Error::other)?.map_err(|e| match e.raw_os_error() {
            Some(n) if n as u32 == ERROR_HOTKEY_ALREADY_REGISTERED => {
                io::Error::other(format!("Windows or another program already uses {text}. Choose other keys."))
            }
            _ => e,
        })?;
        Ok(Keys { id, thread: Some(thread) })
    }
}

impl Drop for Keys {
    fn drop(&mut self) {
        // SAFETY: a message without anything in it, to a thread that ends only because of it.
        unsafe { PostThreadMessageW(self.id, WM_QUIT, 0, 0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// The window that gets what is typed right now, as a number. 0: there is none.
pub fn front() -> isize {
    // SAFETY: only a question.
    unsafe { GetForegroundWindow() as isize }
}

/// Gives the keyboard back to a window that had it before, if it is still there.
pub fn to_front(window: isize) {
    // SAFETY: Windows looks itself whether there is such a window.
    unsafe {
        if IsWindow(window as HWND) != 0 {
            SetForegroundWindow(window as HWND);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn keys_as_people_write_them() {
        assert_eq!(numbers("Win+Shift+V"), Some((MOD_WIN | MOD_SHIFT, 0x56)));
        assert_eq!(numbers("ctrl + alt + 7"), Some((MOD_CONTROL | MOD_ALT, 0x37)));
        assert_eq!(numbers("F13"), Some((0, 0x7C)));
        assert_eq!(numbers("Alt+PageDown"), Some((MOD_ALT, 0x22)));
        for no in ["", "V", "Shift+V", "Win+", "Win+Ä", "Ctrl+F25", "Hyper+V", "Win+V+Shift"] {
            assert_eq!(numbers(no), None, "{no}");
        }
    }

    #[test]
    fn keys_that_are_taken_are_not_taken_away() {
        // Keys that no keyboard has, for a moment.
        let wanted = "Ctrl+Alt+Shift+F23";
        let first = Keys::start(wanted, || {}).unwrap();
        let second = Keys::start(wanted, || {}).err().unwrap().to_string();
        assert!(second.contains(wanted) && second.contains("already"), "{second}");
        drop(first);
        drop(Keys::start(wanted, || {}).unwrap());
        assert!(Keys::start("V", || {}).is_err());
    }
}
