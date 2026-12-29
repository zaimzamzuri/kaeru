//! Hears what changes in a folder and everything below it.

use super::worked;
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::zeroed;
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::AsRawHandle;
use std::path::Path;
use std::ptr::{null, null_mut};
use std::thread::JoinHandle;
use windows_sys::Win32::Foundation::{CloseHandle, HANDLE, WAIT_OBJECT_0};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OVERLAPPED, FILE_LIST_DIRECTORY, FILE_NOTIFY_CHANGE_ATTRIBUTES,
    FILE_NOTIFY_CHANGE_CREATION, FILE_NOTIFY_CHANGE_DIR_NAME, FILE_NOTIFY_CHANGE_FILE_NAME,
    FILE_NOTIFY_CHANGE_LAST_WRITE, FILE_NOTIFY_CHANGE_SIZE, FILE_SHARE_DELETE, FILE_SHARE_READ, FILE_SHARE_WRITE,
    ReadDirectoryChangesW,
};
use windows_sys::Win32::System::IO::{CancelIo, GetOverlappedResult, OVERLAPPED};
use windows_sys::Win32::System::Threading::{CreateEventW, INFINITE, SetEvent, WaitForMultipleObjects};

/// 64 KB is the most that Windows takes for drives in the network.
const ROOM: usize = 16 * 1024;

struct Event(HANDLE);
// SAFETY: an event may be used from every thread.
unsafe impl Send for Event {}
unsafe impl Sync for Event {}

impl Event {
    fn new() -> io::Result<Event> {
        // SAFETY: no name and no particular rights are wanted, so all pointers may be null.
        let event = unsafe { CreateEventW(null(), 1, 0, null()) };
        if event.is_null() { Err(io::Error::last_os_error()) } else { Ok(Event(event)) }
    }
}

impl Drop for Event {
    fn drop(&mut self) {
        // SAFETY: it was made by `new`, and nobody else has it.
        unsafe { CloseHandle(self.0) };
    }
}

/// Says that it listens now, or why it cannot.
type Tell = std::sync::mpsc::Sender<io::Result<()>>;

/// Listens until it is dropped.
pub struct FolderWatch {
    stop: std::sync::Arc<Event>,
    thread: Option<JoinHandle<()>>,
}

impl FolderWatch {
    /// `hear` gets the paths below the folder that have changed. None: some were missed, so anything can have changed. When
    /// the folder is gone it gets None once more, and that is the last time.
    pub fn start(folder: &Path, hear: impl Fn(Option<Vec<String>>) + Send + 'static) -> io::Result<FolderWatch> {
        let open = OpenOptions::new()
            .access_mode(FILE_LIST_DIRECTORY)
            .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
            .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | FILE_FLAG_OVERLAPPED)
            .open(super::long(folder))?;
        let (stop, changed) = (std::sync::Arc::new(Event::new()?), Event::new()?);
        let end = stop.clone();
        // Whoever looks at everything next must not miss what happens meanwhile, so this comes back when Windows listens.
        let (tell, listens) = std::sync::mpsc::channel();
        let mut tell = Some(tell);
        let thread = std::thread::Builder::new().name("folder".into()).spawn(move || {
            loop {
                match once(&open, &changed, &end, &mut tell) {
                    Ok(Some(paths)) => hear(Some(paths).filter(|p| !p.is_empty())),
                    Ok(None) => return,
                    Err(e) => {
                        return match tell.take() {
                            Some(tell) => drop(tell.send(Err(e))),
                            None => hear(None),
                        };
                    }
                }
            }
        })?;
        listens.recv().unwrap_or_else(|_| Err(io::ErrorKind::BrokenPipe.into()))?;
        Ok(FolderWatch { stop, thread: Some(thread) })
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        // SAFETY: the event is there as long as this is.
        unsafe { SetEvent(self.stop.0) };
        if let Some(thread) = self.thread.take() {
            let _ = thread.join();
        }
    }
}

/// Waits for the next changes. None: nobody wants to know any more. No paths: there were too many.
fn once(folder: &File, changed: &Event, stop: &Event, tell: &mut Option<Tell>) -> io::Result<Option<Vec<String>>> {
    let mut room = vec![0u32; ROOM];
    let what = FILE_NOTIFY_CHANGE_FILE_NAME
        | FILE_NOTIFY_CHANGE_DIR_NAME
        | FILE_NOTIFY_CHANGE_ATTRIBUTES
        | FILE_NOTIFY_CHANGE_SIZE
        | FILE_NOTIFY_CHANGE_LAST_WRITE
        | FILE_NOTIFY_CHANGE_CREATION;
    // SAFETY: the room is as large as it says and is aligned for numbers. It and the structure stay where they are until
    // Windows is done with them: either the wait says so, or the call is taken back and waited for.
    unsafe {
        let mut over: OVERLAPPED = zeroed();
        over.hEvent = changed.0;
        let handle = folder.as_raw_handle();
        let size = (room.len() * 4) as u32;
        worked(ReadDirectoryChangesW(handle, room.as_mut_ptr().cast(), size, 1, what, null_mut(), &mut over, None))?;
        if let Some(tell) = tell.take() {
            let _ = tell.send(Ok(()));
        }
        let both = [changed.0, stop.0];
        let which = WaitForMultipleObjects(2, both.as_ptr(), 0, INFINITE);
        let mut got = 0u32;
        if which != WAIT_OBJECT_0 {
            CancelIo(handle);
            GetOverlappedResult(handle, &over, &mut got, 1);
            return Ok(None);
        }
        worked(GetOverlappedResult(handle, &over, &mut got, 1))?;
        Ok(Some(names(&room, got as usize)))
    }
}

/// Each entry says where the next one begins: its place, what happened, how long the name is, the name.
fn names(room: &[u32], got: usize) -> Vec<String> {
    let mut out = Vec::new();
    let mut at = 0usize;
    while at + 12 <= got {
        let (next, size) = (room[at / 4] as usize, room[at / 4 + 2] as usize);
        let letters: Vec<u16> = (0..size / 2)
            .filter_map(|n| room.get((at + 12 + n * 2) / 4).map(|two| (two >> (16 * ((at / 2 + 6 + n) % 2))) as u16))
            .collect();
        out.push(String::from_utf16_lossy(&letters));
        if next == 0 {
            break;
        }
        at += next;
    }
    out.sort();
    out.dedup();
    out
}

/// So many random bytes, from the system.
pub fn random(size: usize) -> Vec<u8> {
    use windows_sys::Win32::Security::Cryptography::{BCRYPT_USE_SYSTEM_PREFERRED_RNG, BCryptGenRandom};
    let mut out = vec![0u8; size];
    // SAFETY: the room is as large as it says. Without a handle the system's own source is used.
    let status = unsafe { BCryptGenRandom(null_mut(), out.as_mut_ptr(), size as u32, BCRYPT_USE_SYSTEM_PREFERRED_RNG) };
    assert!(status == 0, "the system has no random numbers: {status:#x}");
    out
}

#[test]
fn changes_are_heard() {
    use std::sync::mpsc::channel;
    use std::time::Duration;
    let dir = tempfile::tempdir().unwrap();
    std::fs::create_dir(dir.path().join("deep")).unwrap();
    let (tell, heard) = channel();
    let watch = FolderWatch::start(dir.path(), move |p| drop(tell.send(p))).unwrap();
    let until = |name: &str| {
        for _ in 0..50 {
            if heard.recv_timeout(Duration::from_secs(5)).expect("nothing was heard").unwrap().iter().any(|p| p == name)
            {
                return;
            }
        }
        panic!("{name} was not heard");
    };
    std::fs::write(dir.path().join("deep").join("ä odd.txt"), "x").unwrap();
    until("deep\\ä odd.txt");
    std::fs::rename(dir.path().join("deep/ä odd.txt"), dir.path().join("b.txt")).unwrap();
    until("b.txt");
    drop(watch);
    std::fs::write(dir.path().join("late.txt"), "x").unwrap();
    assert!(heard.iter().flatten().flatten().all(|p| p != "late.txt"));
    assert!(random(32) != random(32));
}
