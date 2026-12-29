//! Hears what changes in a folder and everything below it.

use super::{told, true_path};
use std::ffi::{CStr, OsStr, c_char, c_void};
use std::io;
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::ptr::null;
use std::sync::atomic::{AtomicBool, Ordering};

type Ref = *const c_void;
type Hears = extern "C" fn(Ref, *mut c_void, usize, *const *const c_char, *const u32, *const u64);

#[repr(C)]
struct Context {
    version: isize,
    info: *mut c_void,
    retain: Ref,
    release: Ref,
    describe: Ref,
}

#[link(name = "CoreServices", kind = "framework")]
unsafe extern "C" {
    fn FSEventStreamCreate(
        memory: Ref,
        hears: Hears,
        context: *const Context,
        paths: Ref,
        since: u64,
        wait: f64,
        how: u32,
    ) -> Ref;
    fn FSEventStreamSetDispatchQueue(stream: Ref, queue: Ref);
    fn FSEventStreamStart(stream: Ref) -> u8;
    fn FSEventStreamStop(stream: Ref);
    fn FSEventStreamInvalidate(stream: Ref);
    fn FSEventStreamRelease(stream: Ref);
}

#[link(name = "CoreFoundation", kind = "framework")]
unsafe extern "C" {
    static kCFTypeArrayCallBacks: c_void;
    fn CFStringCreateWithBytes(memory: Ref, bytes: *const u8, size: isize, letters: u32, mark: u8) -> Ref;
    fn CFArrayCreate(memory: Ref, all: *const Ref, count: isize, what: *const c_void) -> Ref;
    fn CFRelease(what: Ref);
}

unsafe extern "C" {
    fn dispatch_queue_create(name: *const c_char, how: Ref) -> Ref;
    fn dispatch_sync_f(queue: Ref, context: *mut c_void, work: extern "C" fn(*mut c_void));
    fn dispatch_release(queue: Ref);
}

const UTF8: u32 = 0x0800_0100;
const FROM_NOW: u64 = u64::MAX;
/// At once instead of at the end of the wait, also when the folder itself goes, and for files and not only for folders.
const HOW: u32 = 0x2 | 0x4 | 0x10;
/// Some were missed: the system says so in three ways.
const MISSED: u32 = 0x1 | 0x2 | 0x4;
const FOLDER_WENT: u32 = 0x20;

struct Inside {
    /// The folder as the system writes it.
    root: PathBuf,
    hear: Box<dyn Fn(Option<Vec<String>>) + Send>,
    over: AtomicBool,
}

extern "C" fn heard(
    _: Ref,
    inside: *mut c_void,
    count: usize,
    paths: *const *const c_char,
    what: *const u32,
    _: *const u64,
) {
    // SAFETY: `inside` lives longer than the stream, and there are as many paths and numbers as is said.
    let (inside, paths, what) = unsafe {
        let inside = &*inside.cast::<Inside>();
        (inside, std::slice::from_raw_parts(paths, count), std::slice::from_raw_parts(what, count))
    };
    if inside.over.load(Ordering::Acquire) {
        return;
    }
    if what.iter().any(|w| w & FOLDER_WENT != 0) {
        inside.over.store(true, Ordering::Release);
        return (inside.hear)(None);
    }
    if what.iter().any(|w| w & MISSED != 0) {
        return (inside.hear)(None);
    }
    let one = |path: &*const c_char| {
        // SAFETY: the system ends each path with a zero.
        let path = Path::new(OsStr::from_bytes(unsafe { CStr::from_ptr(*path) }.to_bytes()));
        told(path.strip_prefix(&inside.root).ok()?).filter(|p| !p.is_empty())
    };
    let mut all: Vec<String> = paths.iter().filter_map(one).collect();
    all.sort();
    all.dedup();
    if !all.is_empty() {
        (inside.hear)(Some(all));
    }
}

/// Listens until it is dropped.
pub struct FolderWatch {
    stream: Ref,
    queue: Ref,
    inside: *mut Inside,
}

// SAFETY: the three belong to this alone, and the system lets every thread use them.
unsafe impl Send for FolderWatch {}
// SAFETY: nothing can be done with it but dropping it.
unsafe impl Sync for FolderWatch {}

impl FolderWatch {
    /// `hear` gets the paths below the folder that have changed. None: some were missed, so anything can have changed. When
    /// the folder is gone it gets None once more, and that is the last time.
    pub fn start(folder: &Path, hear: impl Fn(Option<Vec<String>>) + Send + 'static) -> io::Result<FolderWatch> {
        let root = true_path(folder)?;
        if !root.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        let name = root.as_os_str().as_bytes().to_vec();
        let inside = Box::into_raw(Box::new(Inside { root, hear: Box::new(hear), over: AtomicBool::new(false) }));
        let context = Context { version: 0, info: inside.cast(), retain: null(), release: null(), describe: null() };
        // SAFETY: what is made here is released here, or belongs to what is returned. `inside` goes last of all.
        unsafe {
            let text = CFStringCreateWithBytes(null(), name.as_ptr(), name.len() as isize, UTF8, 0);
            if text.is_null() {
                drop(Box::from_raw(inside));
                return Err(io::ErrorKind::InvalidInput.into());
            }
            let paths = CFArrayCreate(null(), &text, 1, &raw const kCFTypeArrayCallBacks);
            let stream = FSEventStreamCreate(null(), heard, &context, paths, FROM_NOW, 0.1, HOW);
            CFRelease(paths);
            CFRelease(text);
            if stream.is_null() {
                drop(Box::from_raw(inside));
                return Err(io::Error::other("The system does not tell what changes in this folder."));
            }
            let queue = dispatch_queue_create(c"kaeru.folder".as_ptr(), null());
            FSEventStreamSetDispatchQueue(stream, queue);
            let watch = FolderWatch { stream, queue, inside };
            if FSEventStreamStart(stream) == 0 {
                return Err(io::Error::other("The system does not tell what changes in this folder."));
            }
            Ok(watch)
        }
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        extern "C" fn nothing(_: *mut c_void) {}
        // SAFETY: after `Invalidate` nothing new begins, and the queue does one thing after the other: when `nothing` is
        // done, nobody uses `inside` any more.
        unsafe {
            (*self.inside).over.store(true, Ordering::Release);
            FSEventStreamStop(self.stream);
            FSEventStreamInvalidate(self.stream);
            FSEventStreamRelease(self.stream);
            dispatch_sync_f(self.queue, std::ptr::null_mut(), nothing);
            dispatch_release(self.queue);
            drop(Box::from_raw(self.inside));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::channel;
    use std::time::Duration;

    #[test]
    fn changes_are_heard() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("deep")).unwrap();
        let (tell, heard) = channel();
        let watch = FolderWatch::start(dir.path(), move |p| drop(tell.send(p))).unwrap();
        let until = |name: &str| {
            for _ in 0..50 {
                let some = heard.recv_timeout(Duration::from_secs(5)).expect("nothing was heard").unwrap();
                if some.iter().any(|p| p == name) {
                    return;
                }
            }
            panic!("{name} was not heard");
        };
        std::fs::write(dir.path().join("deep").join("a\u{308} odd.txt"), "x").unwrap();
        until("deep\\\u{e4} odd.txt");
        std::fs::rename(dir.path().join("deep/a\u{308} odd.txt"), dir.path().join("b.txt")).unwrap();
        until("b.txt");
        drop(watch);
        std::fs::write(dir.path().join("late.txt"), "x").unwrap();
        assert!(heard.iter().flatten().flatten().all(|p| p != "late.txt"));
    }

    #[test]
    fn the_folder_goes() {
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("a");
        std::fs::create_dir(&folder).unwrap();
        let (tell, heard) = channel();
        let _watch = FolderWatch::start(&folder, move |p| drop(tell.send(p))).unwrap();
        std::fs::rename(&folder, dir.path().join("b")).unwrap();
        let last = std::iter::from_fn(|| heard.recv_timeout(Duration::from_secs(5)).ok()).find(Option::is_none);
        assert_eq!(last, Some(None));
        assert!(FolderWatch::start(&folder, |_| {}).is_err());
    }
}
