//! Which programs hold a file, a folder or a whole drive. It only looks. Closing a program is another question, and only the
//! user can answer it.

use platform::{Names, Program, ProgramKind, is_within, long};
use serde::Serialize;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{SyncSender, sync_channel};

/// So many of the files of one program are named.
const NAMED: usize = 50;
/// So many files are asked about with one question, and so many questions are on their way at the same time.
const AT_ONCE: usize = 128;
const SIDE_BY_SIDE: usize = 6;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Looking,
    Done,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Holder {
    pub pid: u32,
    /// When it started, as Windows counts. A text, because it has more digits than some languages can hold.
    pub began: String,
    pub name: String,
    pub path: Option<PathBuf>,
    pub kind: ProgramKind,
    pub window: bool,
    pub can_end: bool,
    /// The first of its files, and how many there are.
    pub files: Vec<PathBuf>,
    pub count: usize,
}

#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub id: i64,
    pub paths: Vec<PathBuf>,
    pub state: State,
    pub reason: String,
    /// So many files were asked about one by one.
    pub looked: u64,
    pub now: Option<PathBuf>,
    /// Programs that do not let this user look. They were only seen with files that were asked about one by one.
    pub hidden: usize,
    pub holders: Vec<Holder>,
}

#[derive(Default)]
struct Inside {
    now: Option<PathBuf>,
    hidden: usize,
    holders: BTreeMap<u32, Holder>,
}

pub struct Search {
    pub id: i64,
    paths: Vec<PathBuf>,
    state: Mutex<(State, String)>,
    stop: AtomicBool,
    looked: AtomicU64,
    inside: Mutex<Inside>,
}

impl Search {
    pub fn new(id: i64, paths: Vec<PathBuf>) -> Result<Search, String> {
        if paths.is_empty() {
            return Err("Choose a file, a folder or a drive first.".into());
        }
        let whole = |p: PathBuf| std::path::absolute(platform::plain(&p)).map_err(|e| format!("{}: {e}", p.display()));
        let paths = paths.into_iter().map(whole).collect::<Result<Vec<_>, _>>()?;
        if let Some(none) = paths.iter().find(|p| std::fs::symlink_metadata(long(p)).is_err()) {
            return Err(format!("{} is not there.", none.display()));
        }
        Ok(Search {
            id,
            paths,
            state: Mutex::new((State::Looking, String::new())),
            stop: AtomicBool::new(false),
            looked: AtomicU64::new(0),
            inside: Mutex::default(),
        })
    }

    pub fn stop(&self) {
        self.stop.store(true, Ordering::Relaxed);
    }

    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    pub fn is_over(&self) -> bool {
        self.state.lock().unwrap().0 != State::Looking
    }

    pub fn view(&self) -> View {
        let (state, reason) = self.state.lock().unwrap().clone();
        let inside = self.inside.lock().unwrap();
        let mut holders: Vec<Holder> = inside.holders.values().cloned().collect();
        // First those about which something can be done.
        holders.sort_by_key(|h| (!h.window, h.kind != ProgramKind::Explorer, !h.can_end, h.kind as u8, h.pid));
        View {
            id: self.id,
            paths: self.paths.clone(),
            state,
            reason,
            looked: self.looked.load(Ordering::Relaxed),
            now: inside.now.clone().filter(|_| state == State::Looking),
            hidden: inside.hidden,
            holders,
        }
    }

    pub fn holder(&self, pid: u32) -> Option<Holder> {
        self.inside.lock().unwrap().holders.get(&pid).cloned()
    }

    /// Looks, until it has seen everything or is stopped.
    pub fn run(&self) {
        let end = match self.look() {
            _ if self.stopped() => (State::Stopped, String::new()),
            Ok(()) => (State::Done, String::new()),
            Err(e) => (State::Failed, e.to_string()),
        };
        *self.state.lock().unwrap() = end;
    }

    fn look(&self) -> std::io::Result<()> {
        let names = Names::now();
        // What this user's programs have open: at once, however large the folder or drive is.
        let roots: Vec<PathBuf> =
            self.paths.iter().map(|p| platform::true_path(p).unwrap_or_else(|_| p.clone())).collect();
        let open = platform::open_files()?;
        for (pid, file) in &open.files {
            if let Some(n) = roots.iter().position(|r| is_within(file, r)) {
                self.add(*pid, &as_named(file, &roots[n], &self.paths[n]), &names);
            }
        }
        // Parts of Windows itself hide nothing that could be closed.
        self.inside.lock().unwrap().hidden = open.hidden.len();
        for path in &self.paths {
            for pid in platform::users_of(path).unwrap_or_default() {
                self.add(pid, path, &names);
            }
        }
        // Services and programs of others only show with each file.
        let (tell, hear) = sync_channel::<Vec<PathBuf>>(SIDE_BY_SIDE);
        let hear = Mutex::new(hear);
        std::thread::scope(|threads| {
            for _ in 0..SIDE_BY_SIDE {
                threads.spawn(|| {
                    loop {
                        let next = hear.lock().unwrap().recv();
                        let Ok(files) = next else { return };
                        self.ask(&files, &names);
                    }
                });
            }
            self.walk(&tell);
            drop(tell);
        });
        Ok(())
    }

    /// Hands on every file in the places that were named.
    fn walk(&self, tell: &SyncSender<Vec<PathBuf>>) {
        let (mut some, mut folders) = (Vec::with_capacity(AT_ONCE), Vec::new());
        for path in self.paths.iter().rev() {
            match std::fs::symlink_metadata(long(path)) {
                Ok(meta) if meta.is_dir() && !platform::is_link(&meta) => folders.push(path.clone()),
                Ok(_) => some.push(path.clone()),
                Err(_) => {}
            }
        }
        while let Some(folder) = folders.pop() {
            self.inside.lock().unwrap().now = Some(folder.clone());
            let Ok(list) = std::fs::read_dir(long(&folder)) else { continue };
            for entry in list.flatten() {
                if self.stopped() {
                    return;
                }
                let Ok(meta) = entry.metadata() else { continue };
                if platform::is_link(&meta) || platform::is_online_only(platform::stamp(&meta).attributes) {
                    continue;
                }
                let path = folder.join(entry.file_name());
                if meta.is_dir() {
                    folders.push(path);
                    continue;
                }
                some.push(path);
                if some.len() == AT_ONCE {
                    let _ = tell.send(std::mem::replace(&mut some, Vec::with_capacity(AT_ONCE)));
                }
            }
        }
        let _ = tell.send(some);
    }

    /// Asks about many files with one question. Only where somebody new is among them, each half is asked about again.
    fn ask(&self, files: &[PathBuf], names: &Names) {
        self.narrow(files, names);
        self.looked.fetch_add(files.len() as u64, Ordering::Relaxed);
    }

    fn narrow(&self, files: &[PathBuf], names: &Names) {
        if files.is_empty() || self.stopped() {
            return;
        }
        let users = platform::programs_using(files).unwrap_or_default();
        let unknown = |pid: &u32| self.holder(*pid).is_none_or(|h| h.count < 5);
        if let [file] = files {
            users.iter().for_each(|pid| self.add(*pid, file, names));
        } else if users.iter().any(unknown) {
            let (a, b) = files.split_at(files.len() / 2);
            self.narrow(a, names);
            self.narrow(b, names);
        }
    }

    fn add(&self, pid: u32, file: &Path, names: &Names) {
        // Whoever asks runs too, and that is no news.
        if pid == std::process::id()
            && std::env::current_exe().is_ok_and(|me| platform::key_of(&me).ok() == platform::key_of(file).ok())
        {
            return;
        }
        let mut inside = self.inside.lock().unwrap();
        if let Some(holder) = inside.holders.get_mut(&pid) {
            let same = |f: &PathBuf| f.to_string_lossy().eq_ignore_ascii_case(&file.to_string_lossy());
            if !holder.files.iter().any(same) {
                holder.count += 1;
                if holder.files.len() < NAMED {
                    holder.files.push(file.into());
                }
            }
            return;
        }
        // It may have ended in the meantime.
        let Some(Program { pid, began, path, name, kind, window, can_end }) = platform::program(pid, names) else {
            return;
        };
        let holder = Holder {
            pid,
            began: began.to_string(),
            name,
            path,
            kind,
            window,
            can_end,
            files: vec![file.into()],
            count: 1,
        };
        inside.holders.insert(pid, holder);
    }
}

/// The same file, named from the place where the user looks. The system may write the way there with other names: long ones
/// for short ones, or another letter.
fn as_named(file: &Path, root: &Path, place: &Path) -> PathBuf {
    let rest: PathBuf = file.components().skip(root.components().count()).collect();
    if rest.as_os_str().is_empty() { place.into() } else { place.join(rest) }
}

#[cfg(all(test, windows))]
#[test]
fn a_file_has_one_name() {
    let named = |file: &str, root: &str, place: &str| as_named(Path::new(file), Path::new(root), Path::new(place));
    assert_eq!(
        named(r"C:\Users\someone long\films\a\b.mov", r"C:\Users\someone long\films", r"C:\Users\SOMEON~1\films"),
        Path::new(r"C:\Users\SOMEON~1\films\a\b.mov")
    );
    assert_eq!(named(r"C:\work\b.mov", r"C:\work", r"S:\"), Path::new(r"S:\b.mov"));
    assert_eq!(named(r"C:\b.mov", r"C:\", r"C:\"), Path::new(r"C:\b.mov"));
    assert_eq!(named(r"C:\b.mov", r"C:\B.mov", r"C:\b.mov").as_os_str(), r"C:\b.mov");
}
