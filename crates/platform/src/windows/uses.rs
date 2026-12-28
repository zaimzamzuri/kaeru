//! Which programs use a file or a folder. Windows has three ways to ask, and none of them alone is enough:
//! the number of one file says it exactly, but takes long; the Restart Manager is quick and knows services too, but no
//! folders; and the list of everything that is open knows folders and whole drives, but only programs of this user.

use super::{plain, read, wide};
use std::collections::HashSet;
use std::fs::{File, OpenOptions};
use std::io;
use std::mem::{size_of, zeroed};
use std::os::windows::fs::OpenOptionsExt;
use std::os::windows::io::{AsRawHandle, FromRawHandle};
use std::path::{Path, PathBuf};
use std::ptr::{null, null_mut};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use windows_sys::Wdk::Storage::FileSystem::{FileProcessIdsUsingFileInformation, NtQueryInformationFile};
use windows_sys::Wdk::System::SystemInformation::NtQuerySystemInformation;
use windows_sys::Win32::Foundation::{
    DuplicateHandle, ERROR_MORE_DATA, HANDLE, STATUS_BUFFER_TOO_SMALL, STATUS_INFO_LENGTH_MISMATCH,
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_FLAG_BACKUP_SEMANTICS, FILE_FLAG_OPEN_REPARSE_POINT, FILE_READ_ATTRIBUTES, FILE_SHARE_DELETE, FILE_SHARE_READ,
    FILE_SHARE_WRITE, FILE_TYPE_DISK, GetFileType, GetFinalPathNameByHandleW,
};
use windows_sys::Win32::System::IO::IO_STATUS_BLOCK;
use windows_sys::Win32::System::RestartManager::{
    CCH_RM_SESSION_KEY, RM_PROCESS_INFO, RmEndSession, RmGetList, RmRegisterResources, RmStartSession,
};
use windows_sys::Win32::System::Threading::{GetCurrentProcess, OpenProcess, PROCESS_DUP_HANDLE};

/// Opens something only to ask about it. That stands in nobody's way.
fn only_ask(path: &Path, more: u32) -> io::Result<File> {
    OpenOptions::new()
        .access_mode(FILE_READ_ATTRIBUTES)
        .share_mode(FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE)
        .custom_flags(FILE_FLAG_BACKUP_SEMANTICS | more)
        .open(super::long(path))
}

/// The numbers of all programs that have this very file or folder open, or stand in this folder. What is in a folder does
/// not count for the folder. Windows takes some hundredths of a second for each question.
pub fn users_of(path: &Path) -> io::Result<Vec<u32>> {
    let file = only_ask(path, FILE_FLAG_OPEN_REPARSE_POINT)?;
    // How many there are, and then their numbers.
    let mut room = vec![0usize; 64];
    loop {
        // SAFETY: the handle is open, and the system is told how much room there is.
        let status = unsafe {
            let mut done: IO_STATUS_BLOCK = zeroed();
            NtQueryInformationFile(
                file.as_raw_handle(),
                &mut done,
                room.as_mut_ptr().cast(),
                (room.len() * size_of::<usize>()) as u32,
                FileProcessIdsUsingFileInformation,
            )
        };
        if status == STATUS_INFO_LENGTH_MISMATCH && room.len() < 1 << 16 {
            room.resize(room.len() * 4, 0);
            continue;
        }
        if status != 0 {
            return Err(io::Error::other(format!("Windows does not say who uses it ({status:08x}).")));
        }
        let count = room[0] as u32 as usize;
        return Ok(room[1..].iter().take(count).map(|pid| *pid as u32).collect());
    }
}

/// Which programs use any of these files, services and parts of Windows too. No folders.
pub fn programs_using(files: &[PathBuf]) -> io::Result<Vec<u32>> {
    struct Session(u32);
    impl Drop for Session {
        fn drop(&mut self) {
            // SAFETY: it was begun below, and ends here once.
            unsafe { RmEndSession(self.0) };
        }
    }
    let fine = |e: u32| if e == 0 { Ok(()) } else { Err(io::Error::from_raw_os_error(e as i32)) };
    let names: Vec<Vec<u16>> = files.iter().map(|f| wide(f)).collect();
    let list: Vec<*const u16> = names.iter().map(|n| n.as_ptr()).collect();
    let (mut number, mut key) = (0, [0u16; CCH_RM_SESSION_KEY as usize + 1]);
    // SAFETY: the key has the room that Windows wants, and all names end with a zero and live until the end.
    unsafe {
        fine(RmStartSession(&mut number, 0, key.as_mut_ptr()))?;
        let session = Session(number);
        fine(RmRegisterResources(session.0, list.len() as u32, list.as_ptr(), 0, null(), 0, null()))?;
        let mut found: Vec<RM_PROCESS_INFO> = Vec::new();
        loop {
            let (mut need, mut have, mut why) = (0, found.len() as u32, 0);
            match RmGetList(session.0, &mut need, &mut have, found.as_mut_ptr(), &mut why) {
                ERROR_MORE_DATA => found.resize_with(need as usize + 8, || zeroed()),
                e => {
                    fine(e)?;
                    found.truncate(have as usize);
                    return Ok(found.iter().map(|p| p.Process.dwProcessId).collect());
                }
            }
        }
    }
}

/// The path as programs see it that have it open: without links and drive letters that only stand for something else.
pub fn true_path(path: &Path) -> io::Result<PathBuf> {
    name_of(&only_ask(path, 0)?)
}

fn name_of(file: &File) -> io::Result<PathBuf> {
    let mut room = vec![0u16; 1024];
    loop {
        // SAFETY: the handle is open, and the system is told how much room there is.
        let long = unsafe { GetFinalPathNameByHandleW(file.as_raw_handle(), room.as_mut_ptr(), room.len() as u32, 0) }
            as usize;
        match long {
            0 => return Err(io::Error::last_os_error()),
            n if n > room.len() => room.resize(n + 1, 0),
            _ => return Ok(plain(Path::new(&read(&room)))),
        }
    }
}

/// Whether something is this folder or in it. Both as `true_path` writes them.
pub fn is_within(path: &Path, folder: &Path) -> bool {
    let small = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let (path, folder) = (small(path), small(folder));
    path.strip_prefix(&folder).is_some_and(|rest| rest.is_empty() || rest.starts_with('\\'))
}

#[derive(Debug, Default, Clone)]
pub struct Open {
    pub files: Vec<(u32, PathBuf)>,
    /// Programs that this user may not look into: those of Windows, of administrators and of other users.
    pub hidden: Vec<u32>,
}

/// One line in the list of everything that is open.
#[repr(C)]
#[derive(Clone, Copy)]
struct Line {
    object: usize,
    pid: usize,
    handle: usize,
    access: u32,
    trace: u16,
    kind: u16,
    marks: u32,
    empty: u32,
}

/// Windows' number for the question about everything that is open, with program numbers above 65,535.
const EVERYTHING_OPEN: i32 = 64;

fn everything_open() -> io::Result<Vec<Line>> {
    // Two numbers, and then the lines.
    let mut room: Vec<usize> = vec![0; 1 << 20];
    loop {
        let mut need = 0;
        let bytes = u32::try_from(room.len() * size_of::<usize>()).map_err(io::Error::other)?;
        // SAFETY: the system is told how much room there is.
        let status = unsafe { NtQuerySystemInformation(EVERYTHING_OPEN, room.as_mut_ptr().cast(), bytes, &mut need) };
        if status == STATUS_INFO_LENGTH_MISMATCH || status == STATUS_BUFFER_TOO_SMALL {
            // More can be opened until the next question.
            room = vec![0; (need as usize / size_of::<usize>()).max(room.len()) * 5 / 4];
            continue;
        }
        if status != 0 {
            return Err(io::Error::other(format!("Windows does not say what is open ({status:08x}).")));
        }
        let count = room[0].min((bytes as usize - 2 * size_of::<usize>()) / size_of::<Line>());
        // SAFETY: that many lines were written behind the two numbers, and the buffer stands where such lines may stand.
        return Ok(unsafe { std::slice::from_raw_parts(room.as_ptr().add(2).cast::<Line>(), count) }.to_vec());
    }
}

/// Asks for the name of one file after the other. Some of them keep whoever asks waiting for as long as their program reads
/// from them, so this happens on a thread that can be left alone.
struct Names {
    lines: Vec<Line>,
    next: AtomicUsize,
    /// Which thread is the one that counts. The others were left alone.
    turn: AtomicU64,
    found: Mutex<Open>,
}

impl Names {
    fn work(&self, turn: u64) {
        let mut program: Option<(usize, Option<File>)> = None;
        while self.turn.load(Ordering::SeqCst) == turn {
            let Some(line) = self.lines.get(self.next.fetch_add(1, Ordering::SeqCst)) else { return };
            if program.as_ref().is_none_or(|p| p.0 != line.pid) {
                // SAFETY: a question with numbers. The handle is closed as every file is.
                let handle = unsafe { OpenProcess(PROCESS_DUP_HANDLE, 0, line.pid as u32) };
                // SAFETY: nobody else has it.
                let handle = (!handle.is_null()).then(|| unsafe { File::from_raw_handle(handle) });
                if handle.is_none() {
                    self.found.lock().unwrap().hidden.push(line.pid as u32);
                }
                program = Some((line.pid, handle));
            }
            let Some((_, Some(from))) = &program else { continue };
            let mut copy: HANDLE = null_mut();
            // SAFETY: the program is open for this. Its own handle stays as it is, and the copy may do nothing
            // but be asked what it is.
            let fine = unsafe {
                let me = GetCurrentProcess();
                DuplicateHandle(from.as_raw_handle(), line.handle as HANDLE, me, &mut copy, 0, 0, 0) != 0
            };
            if !fine {
                continue;
            }
            // SAFETY: the copy belongs to nobody else, and is closed at the end of this round.
            let file = unsafe { File::from_raw_handle(copy) };
            // SAFETY: the handle is open.
            if unsafe { GetFileType(copy) } != FILE_TYPE_DISK {
                continue;
            }
            if let Ok(path) = name_of(&file)
                && self.turn.load(Ordering::SeqCst) == turn
            {
                self.found.lock().unwrap().files.push((line.pid as u32, path));
            }
        }
    }
}

/// Files that kept a thread waiting. They are left out the next time.
static STUCK: Mutex<Vec<(usize, usize)>> = Mutex::new(Vec::new());

/// Every file and folder that programs of this user have open. Takes about as long as a blink.
pub fn open_files() -> io::Result<Open> {
    let mine = only_ask(&std::env::temp_dir(), 0)?;
    let all = everything_open()?;
    let me = std::process::id() as usize;
    let file = all.iter().find(|l| l.pid == me && l.handle == mine.as_raw_handle() as usize).map(|l| l.kind);
    let file = file.ok_or(io::Error::other("Windows does not say what is open."))?;
    drop(mine);
    let mut stuck: HashSet<(usize, usize)> = STUCK.lock().unwrap().iter().copied().collect();
    let mut lines: Vec<Line> =
        all.into_iter().filter(|l| l.kind == file && l.pid != me && !stuck.contains(&(l.pid, l.handle))).collect();
    lines.sort_unstable_by_key(|l| l.pid);
    let names = Arc::new(Names { lines, next: AtomicUsize::new(0), turn: AtomicU64::new(0), found: Mutex::default() });
    let start = |turn: u64| {
        let names = names.clone();
        std::thread::Builder::new().name("what is open".into()).spawn(move || names.work(turn))
    };
    let mut thread = start(0)?;
    let (mut at, mut since) = (0, Instant::now());
    while !thread.is_finished() {
        std::thread::sleep(Duration::from_millis(2));
        let now = names.next.load(Ordering::SeqCst);
        if now != at {
            (at, since) = (now, Instant::now());
        } else if since.elapsed() > Duration::from_millis(150) {
            // It waits for this one. Another thread goes on behind it.
            if let Some(line) = at.checked_sub(1).and_then(|i| names.lines.get(i)) {
                stuck.insert((line.pid, line.handle));
                STUCK.lock().unwrap().push((line.pid, line.handle));
            }
            let turn = names.turn.fetch_add(1, Ordering::SeqCst) + 1;
            if turn > 200 {
                break;
            }
            thread = start(turn)?;
            since = Instant::now();
        }
    }
    let mut found = std::mem::take(&mut *names.found.lock().unwrap());
    found.hidden.dedup();
    found.files.sort_unstable();
    found.files.dedup();
    Ok(found)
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

    fn stands_in(dir: &Path) -> Ends {
        let mut command = Command::new(r"C:\Windows\System32\ping.exe");
        Ends(command.args(["-n", "60", "127.0.0.1"]).current_dir(dir).stdout(Stdio::null()).spawn().unwrap())
    }

    #[test]
    fn who_holds_a_file_and_who_stands_in_a_folder() {
        let dir = tempfile::tempdir().unwrap();
        let (file, free) = (dir.path().join("held"), dir.path().join("free"));
        std::fs::write(&free, "").unwrap();
        let _held = File::create(&file).unwrap();
        let me = std::process::id();
        assert_eq!(users_of(&file).unwrap(), [me]);
        assert_eq!(users_of(&free).unwrap(), []);
        assert!(users_of(&dir.path().join("none")).is_err());
        assert_eq!(programs_using(&[free.clone(), file.clone()]).unwrap(), [me]);
        assert_eq!(programs_using(&[free]).unwrap(), []);
        let sub = dir.path().join("Sub ü");
        std::fs::create_dir(&sub).unwrap();
        let ping = stands_in(&sub);
        let root = true_path(dir.path()).unwrap();
        let began = Instant::now();
        loop {
            let open = open_files().unwrap();
            let inside: Vec<_> = open.files.iter().filter(|f| is_within(&f.1, &root)).collect();
            if let [(pid, path)] = inside[..] {
                assert_eq!((*pid, path.file_name().unwrap()), (ping.0.id(), sub.file_name().unwrap()));
                break;
            }
            assert!(began.elapsed() < Duration::from_secs(20), "{inside:?}");
        }
        assert_eq!(users_of(&sub).unwrap(), [ping.0.id()]);
    }

    /// Seen with --nocapture: how much is open on this computer, and how long it takes to ask.
    #[test]
    fn everything_that_is_open_is_known_soon() {
        for _ in 0..2 {
            let began = Instant::now();
            let open = open_files().unwrap();
            let stuck = STUCK.lock().unwrap().len();
            println!("{} files, {} hidden, {stuck} stuck, {:?}", open.files.len(), open.hidden.len(), began.elapsed());
            assert!(!open.files.is_empty());
        }
    }

    #[test]
    fn inside_and_beside() {
        let within = |a: &str, b: &str| is_within(Path::new(a), Path::new(b));
        assert!(within(r"E:\a\b", r"e:\A") && within(r"E:\a", r"E:\a\") && within(r"E:\a", r"E:\"));
        assert!(!within(r"E:\ab", r"E:\a") && !within(r"E:\", r"E:\a"));
    }
}
