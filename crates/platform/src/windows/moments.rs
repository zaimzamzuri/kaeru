//! Moments in which nobody sits at the computer any more: it is locked, Windows ends, or nothing was touched for a while.

use super::{letters, worked};
use std::io;
use std::mem::{size_of, zeroed};
use std::ptr::{null, null_mut};
use std::sync::mpsc::channel;
use std::thread::JoinHandle;
use std::time::Duration;
use windows_sys::Win32::Foundation::{HWND, LPARAM, LRESULT, WPARAM};
use windows_sys::Win32::System::LibraryLoader::GetModuleHandleW;
use windows_sys::Win32::System::RemoteDesktop::{
    NOTIFY_FOR_THIS_SESSION, WTSRegisterSessionNotification, WTSUnRegisterSessionNotification,
};
use windows_sys::Win32::System::SystemInformation::GetTickCount;
use windows_sys::Win32::UI::Input::KeyboardAndMouse::{GetLastInputInfo, LASTINPUTINFO};
use windows_sys::Win32::UI::WindowsAndMessaging::{
    CreateWindowExW, DefWindowProcW, DestroyWindow, DispatchMessageW, GWLP_USERDATA, GetMessageW, GetWindowLongPtrW,
    MSG, PostMessageW, PostQuitMessage, RegisterClassW, SetTimer, SetWindowLongPtrW, WM_APP, WM_ENDSESSION, WM_TIMER,
    WM_WTSSESSION_CHANGE, WNDCLASSW, WTS_SESSION_LOCK,
};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Moment {
    Locked,
    /// Windows ends, or the user signs out.
    Ends,
    /// Nobody touched a key or the mouse for as long as was wanted.
    Idle,
}

const STOP: u32 = WM_APP + 1;
/// How often it is looked whether somebody is there.
const LOOK: u32 = 10_000;

struct Inside {
    hear: Box<dyn Fn(Moment)>,
    idle: Option<Duration>,
    /// It was said already, and nobody came back since.
    said: bool,
}

/// How long nobody has touched a key or the mouse.
fn quiet() -> Duration {
    let mut last = LASTINPUTINFO { cbSize: size_of::<LASTINPUTINFO>() as u32, dwTime: 0 };
    // SAFETY: the structure is as large as it says. Both numbers begin again at 0 after 49 days, and so does their difference.
    let ticks = unsafe { if GetLastInputInfo(&mut last) == 0 { 0 } else { GetTickCount().wrapping_sub(last.dwTime) } };
    Duration::from_millis(ticks.into())
}

unsafe extern "system" fn answer(window: HWND, message: u32, w: WPARAM, l: LPARAM) -> LRESULT {
    // SAFETY: the number is 0, or leads to what the thread of this window keeps as long as the window is there. Messages come
    // on that thread only, and `hear` does not come back here.
    let inside = unsafe { (GetWindowLongPtrW(window, GWLP_USERDATA) as *mut Inside).as_mut() };
    if let Some(inside) = inside {
        match message {
            WM_WTSSESSION_CHANGE if w as u32 == WTS_SESSION_LOCK => (inside.hear)(Moment::Locked),
            // Windows waits a few seconds for whoever is not done here.
            WM_ENDSESSION if w != 0 => (inside.hear)(Moment::Ends),
            WM_TIMER => {
                let away = inside.idle.is_some_and(|i| quiet() >= i);
                if away && !inside.said {
                    (inside.hear)(Moment::Idle);
                }
                inside.said = away;
            }
            STOP => {
                // SAFETY: only the end of the loop below.
                unsafe { PostQuitMessage(0) };
                return 0;
            }
            _ => {}
        }
    }
    // SAFETY: what Windows gave is handed on as it is.
    unsafe { DefWindowProcW(window, message, w, l) }
}

/// Hears of these moments as long as it lives.
pub struct Moments {
    window: isize,
    thread: Option<JoinHandle<()>>,
}

impl Moments {
    pub fn start(idle: Option<Duration>, hear: impl Fn(Moment) + Send + 'static) -> io::Result<Moments> {
        let (tell, told) = channel();
        let work = move || {
            let mut inside = Inside { hear: Box::new(hear), idle, said: false };
            // SAFETY: the names end with a zero and live long enough. The window is used on this thread and taken down on it,
            // before `inside` goes away. It is a usual window that is never shown, because only those hear that Windows ends.
            unsafe {
                let (name, own) = (letters("KaeruMoments"), GetModuleHandleW(null()));
                let class =
                    WNDCLASSW { lpfnWndProc: Some(answer), hInstance: own, lpszClassName: name.as_ptr(), ..zeroed() };
                // The second time it is there already, and that is fine.
                RegisterClassW(&class);
                let none = null_mut();
                let window = CreateWindowExW(0, name.as_ptr(), null(), 0, 0, 0, 0, 0, none, none, own, null());
                if window.is_null() {
                    let _ = tell.send(Err(io::Error::last_os_error()));
                    return;
                }
                SetWindowLongPtrW(window, GWLP_USERDATA, (&raw mut inside) as isize);
                let fine = worked(WTSRegisterSessionNotification(window, NOTIFY_FOR_THIS_SESSION));
                if idle.is_some() {
                    SetTimer(window, 1, LOOK, None);
                }
                let ready = fine.is_ok();
                let _ = tell.send(fine.map(|()| window as isize));
                let mut message: MSG = zeroed();
                while ready && GetMessageW(&mut message, null_mut(), 0, 0) > 0 {
                    DispatchMessageW(&message);
                }
                SetWindowLongPtrW(window, GWLP_USERDATA, 0);
                WTSUnRegisterSessionNotification(window);
                DestroyWindow(window);
            }
        };
        let thread = std::thread::Builder::new().name("moments".into()).spawn(work)?;
        let window = told.recv().map_err(io::Error::other)??;
        Ok(Moments { window, thread: Some(thread) })
    }
}

impl Drop for Moments {
    fn drop(&mut self) {
        // SAFETY: a message without anything in it, to a window that lives as long as this.
        unsafe { PostMessageW(self.window as HWND, STOP, 0, 0) };
        // Whoever hears of a moment may be the last one who needs this.
        if let Some(thread) = self.thread.take().filter(|t| t.thread().id() != std::thread::current().id()) {
            let _ = thread.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows_sys::Win32::UI::WindowsAndMessaging::SendMessageW;

    #[test]
    fn it_says_when_nobody_is_there() {
        let (tell, hear) = channel();
        let watch = Moments::start(Some(Duration::ZERO), move |m| {
            let _ = tell.send(m);
        })
        .unwrap();
        // As Windows says it, to this window only.
        let say = |message, w| unsafe { SendMessageW(watch.window as HWND, message, w, 0) };
        say(WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize);
        say(WM_WTSSESSION_CHANGE, WTS_SESSION_LOCK as usize + 1);
        say(WM_ENDSESSION, 0);
        say(WM_ENDSESSION, 1);
        say(WM_TIMER, 1);
        say(WM_TIMER, 1);
        drop(watch);
        assert_eq!(hear.iter().collect::<Vec<_>>(), [Moment::Locked, Moment::Ends, Moment::Idle]);
    }
}
