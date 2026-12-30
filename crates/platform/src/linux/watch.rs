//! Hears what changes in a folder and everything below it. Linux only tells it of single folders, so every folder is asked for, and
//! those that are made later as well.

use super::{told, true_path};
use crate::unix::{text, worked};
use std::collections::{BTreeSet, HashMap};
use std::io;
use std::os::fd::{AsRawFd, FromRawFd, OwnedFd};
use std::os::unix::ffi::OsStrExt;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Everything that can change something in a folder, and that the folder itself goes.
const WHAT: u32 = libc::IN_CREATE
    | libc::IN_MODIFY
    | libc::IN_ATTRIB
    | libc::IN_CLOSE_WRITE
    | libc::IN_DELETE
    | libc::IN_MOVED_FROM
    | libc::IN_MOVED_TO
    | libc::IN_DELETE_SELF
    | libc::IN_MOVE_SELF
    | libc::IN_ONLYDIR
    | libc::IN_DONT_FOLLOW
    | libc::IN_EXCL_UNLINK;
/// The folder that is listened to is not there any more, or its drive.
const WENT: u32 = libc::IN_DELETE_SELF | libc::IN_MOVE_SELF | libc::IN_UNMOUNT;
/// So long changes are gathered, so that a hundred small ones are one message.
const GATHER: Duration = Duration::from_millis(100);
/// So many at once at the most.
const MANY: usize = 10_000;

/// Turns the number that a function of the system gives into something that is closed by itself.
fn opened(number: i32) -> io::Result<OwnedFd> {
    worked(number)?;
    // SAFETY: it was opened just now, and nobody else knows it.
    Ok(unsafe { OwnedFd::from_raw_fd(number) })
}

/// The system only listens to so many. What it says then sounds like a full disk.
fn no_more(e: io::Error, code: i32, name: &str) -> io::Error {
    if e.raw_os_error() != Some(code) {
        return e;
    }
    io::Error::new(io::ErrorKind::QuotaExceeded, format!("Linux listens to no more folders for this user ({name})."))
}

/// Waits until one of them has something to say. True: the first one has.
fn wait(first: &OwnedFd, second: Option<&OwnedFd>, most: i32) -> io::Result<bool> {
    let one = |fd: &OwnedFd| libc::pollfd { fd: fd.as_raw_fd(), events: libc::POLLIN, revents: 0 };
    let mut both = [one(first), one(second.unwrap_or(first))];
    // SAFETY: there are as many as is said, and both stay open.
    match worked(unsafe { libc::poll(both.as_mut_ptr(), if second.is_some() { 2 } else { 1 }, most) }) {
        Err(e) if e.kind() != io::ErrorKind::Interrupted => Err(e),
        _ => Ok(both[0].revents != 0),
    }
}

/// The folders that are listened to.
struct Tree {
    ear: OwnedFd,
    /// The folder as the system writes it.
    root: PathBuf,
    top: i32,
    /// By the number that the system gave each of them: where it is below the root.
    folders: HashMap<i32, PathBuf>,
}

impl Tree {
    fn new(root: PathBuf) -> io::Result<Tree> {
        // SAFETY: only numbers go in.
        let ear = opened(unsafe { libc::inotify_init1(libc::IN_CLOEXEC | libc::IN_NONBLOCK) })
            .map_err(|e| no_more(e, libc::EMFILE, "fs.inotify.max_user_instances"))?;
        let mut tree = Tree { ear, root, top: -1, folders: HashMap::new() };
        tree.top = tree.ask(Path::new(""))?;
        tree.add(PathBuf::new(), None)?;
        Ok(tree)
    }

    fn ask(&mut self, folder: &Path) -> io::Result<i32> {
        let full = text(&self.root.join(folder))?;
        // SAFETY: the path ends with a zero and lives as long as the call.
        let number = unsafe { libc::inotify_add_watch(self.ear.as_raw_fd(), full.as_ptr(), WHAT) };
        worked(number).map_err(|e| no_more(e, libc::ENOSPC, "fs.inotify.max_user_watches"))?;
        // One that was moved keeps its number and has a new place now.
        self.folders.insert(number, folder.into());
        Ok(number)
    }

    /// Listens to a folder and all below it. What is in there already can have come before anybody listened, so it is news.
    fn add(&mut self, folder: PathBuf, mut news: Option<&mut BTreeSet<String>>) -> io::Result<()> {
        let mut open = vec![folder];
        while let Some(folder) = open.pop() {
            match self.ask(&folder) {
                Ok(_) => {}
                // There are only so many. Without all of them this would be a lie.
                Err(e) if e.kind() == io::ErrorKind::QuotaExceeded => return Err(e),
                // It is gone again, or nobody may look into it.
                Err(_) => continue,
            }
            for entry in std::fs::read_dir(self.root.join(&folder)).into_iter().flatten().flatten() {
                let path = folder.join(entry.file_name());
                if let Some(news) = news.as_mut() {
                    news.extend(told(&path));
                }
                if entry.file_type().is_ok_and(|t| t.is_dir()) {
                    open.push(path);
                }
            }
        }
        Ok(())
    }

    /// It is not here any more. If it is only somewhere else, it is added there.
    fn forget(&mut self, folder: &Path) {
        let ear = self.ear.as_raw_fd();
        self.folders.retain(|number, path| {
            let stays = !path.starts_with(folder);
            if !stays {
                // SAFETY: only numbers go in. Whether the system knew it still does not matter.
                unsafe { libc::inotify_rm_watch(ear, *number) };
            }
            stays
        });
    }

    /// Reads what has happened. Err: the folder is gone.
    fn hear(&mut self, room: &mut [u8]) -> Result<Option<BTreeSet<String>>, ()> {
        let (mut news, mut missed, until) = (BTreeSet::new(), false, Instant::now() + GATHER);
        while news.len() < MANY && Instant::now() < until {
            // SAFETY: there is as much room as is said.
            let got = unsafe { libc::read(self.ear.as_raw_fd(), room.as_mut_ptr().cast(), room.len()) };
            if got <= 0 {
                break;
            }
            let mut rest = &room[..got as usize];
            // Four numbers, the last of which says how long the name after them is.
            while let Some((head, after)) = rest.split_first_chunk::<16>() {
                let number = |at: usize| u32::from_ne_bytes([head[at], head[at + 1], head[at + 2], head[at + 3]]);
                let (folder, what) = (number(0) as i32, number(4));
                let (name, next) = after.split_at((number(12) as usize).min(after.len()));
                rest = next;
                if what & libc::IN_Q_OVERFLOW != 0 {
                    missed = true;
                } else if folder == self.top && what & WENT != 0 {
                    return Err(());
                } else if what & libc::IN_IGNORED != 0 {
                    self.folders.remove(&folder);
                } else if let Some(at) = self.folders.get(&folder) {
                    let name = name.split(|b| *b == 0).next().unwrap_or_default();
                    let path = if name.is_empty() { at.clone() } else { at.join(std::ffi::OsStr::from_bytes(name)) };
                    news.extend(told(&path).filter(|p| !p.is_empty()));
                    if what & libc::IN_ISDIR != 0 && !name.is_empty() {
                        if what & libc::IN_MOVED_FROM != 0 {
                            self.forget(&path);
                        } else if what & (libc::IN_CREATE | libc::IN_MOVED_TO) != 0 {
                            // If there are too many now, the look at everything that comes from time to time finds the rest.
                            let _ = self.add(path, Some(&mut news));
                        }
                    }
                }
            }
        }
        if missed {
            // Folders can have been among them.
            let _ = self.add(PathBuf::new(), None);
            return Ok(None);
        }
        Ok(Some(news))
    }
}

/// Listens until it is dropped.
pub struct FolderWatch {
    over: Arc<OwnedFd>,
    listens: Option<JoinHandle<()>>,
}

impl FolderWatch {
    /// `hear` gets the paths below the folder that have changed. None: some were missed, so anything can have changed. When
    /// the folder is gone it gets None once more, and that is the last time.
    pub fn start(folder: &Path, hear: impl Fn(Option<Vec<String>>) + Send + 'static) -> io::Result<FolderWatch> {
        let root = true_path(folder)?;
        if !root.is_dir() {
            return Err(io::ErrorKind::NotADirectory.into());
        }
        let mut tree = Tree::new(root)?;
        // SAFETY: only numbers go in.
        let over = Arc::new(opened(unsafe { libc::eventfd(0, libc::EFD_CLOEXEC | libc::EFD_NONBLOCK) })?);
        let ends = over.clone();
        let listens = std::thread::Builder::new().name("folder".into()).spawn(move || {
            let mut room = vec![0u8; 64 << 10];
            // Something happens, and then some more of it is waited for.
            while !matches!(wait(&ends, Some(&tree.ear), -1), Ok(true) | Err(_)) {
                if wait(&ends, None, GATHER.as_millis() as i32).unwrap_or(true) {
                    return;
                }
                match tree.hear(&mut room) {
                    Ok(Some(news)) if news.is_empty() => {}
                    Ok(news) => hear(news.map(|n| n.into_iter().collect())),
                    Err(()) => return hear(None),
                }
            }
        })?;
        Ok(FolderWatch { over, listens: Some(listens) })
    }
}

impl Drop for FolderWatch {
    fn drop(&mut self) {
        let one = 1u64.to_ne_bytes();
        // SAFETY: it is open, and eight bytes are what it takes.
        unsafe { libc::write(self.over.as_raw_fd(), one.as_ptr().cast(), one.len()) };
        if let Some(listens) = self.listens.take() {
            let _ = listens.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{Receiver, channel};

    fn until(heard: &Receiver<Option<Vec<String>>>, name: &str) {
        for _ in 0..50 {
            let some =
                heard.recv_timeout(Duration::from_secs(5)).unwrap_or_else(|_| panic!("{name}: silence")).unwrap();
            if some.iter().any(|p| p == name) {
                return;
            }
        }
        panic!("{name} was not heard");
    }

    #[test]
    fn changes_are_heard() {
        let dir = tempfile::tempdir().unwrap();
        let at = |p: &str| dir.path().join(p);
        std::fs::create_dir(at("deep")).unwrap();
        let (tell, heard) = channel();
        let watch = FolderWatch::start(dir.path(), move |p| drop(tell.send(p))).unwrap();
        std::fs::write(at("deep/\u{e4} odd.txt"), "x").unwrap();
        until(&heard, "deep\\\u{e4} odd.txt");
        // Folders that are made later, and what is in them before anybody can listen.
        std::fs::create_dir_all(at("new/a/b/c")).unwrap();
        std::fs::write(at("new/a/b/c/at once.txt"), "x").unwrap();
        until(&heard, "new\\a\\b\\c\\at once.txt");
        std::fs::write(at("new/a/b/later.txt"), "x").unwrap();
        until(&heard, "new\\a\\b\\later.txt");
        // A folder with another name is heard under the new one, also what happens in it from now on.
        std::fs::rename(at("new/a"), at("moved")).unwrap();
        until(&heard, "moved\\b\\later.txt");
        std::fs::write(at("moved/b/c/last.txt"), "x").unwrap();
        until(&heard, "moved\\b\\c\\last.txt");
        // One that went away is not listened to any more.
        let away = tempfile::tempdir().unwrap();
        std::fs::rename(at("moved"), away.path().join("moved")).unwrap();
        until(&heard, "moved");
        std::fs::write(away.path().join("moved/b/not mine.txt"), "x").unwrap();
        std::fs::remove_file(at("deep/\u{e4} odd.txt")).unwrap();
        until(&heard, "deep\\\u{e4} odd.txt");
        drop(watch);
        std::fs::write(at("late.txt"), "x").unwrap();
        assert!(heard.iter().flatten().flatten().all(|p| p != "late.txt" && !p.contains("not mine")));
    }

    #[test]
    fn many_at_once() {
        let dir = tempfile::tempdir().unwrap();
        let (tell, heard) = channel();
        let _watch = FolderWatch::start(dir.path(), move |p| drop(tell.send(p))).unwrap();
        let name = |i: i32| format!("d{}/{}/f{i}", i % 40, i % 7);
        for i in 0..4000 {
            std::fs::create_dir_all(dir.path().join(name(i)).parent().unwrap()).unwrap();
            std::fs::write(dir.path().join(name(i)), "x").unwrap();
        }
        let (mut left, began) =
            ((0..4000).map(|i| name(i).replace('/', "\\")).collect::<BTreeSet<_>>(), Instant::now());
        while !left.is_empty() {
            assert!(began.elapsed() < Duration::from_secs(10), "{} were not heard", left.len());
            match heard.recv_timeout(Duration::from_secs(5)).expect("silence") {
                Some(some) => left.retain(|p| !some.contains(p)),
                // Too many for the system. Then everything is looked at, which is fine too.
                None => return,
            }
        }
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
