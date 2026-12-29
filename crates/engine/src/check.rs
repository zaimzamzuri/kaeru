//! Looks at files that are there already, and never changes one: what their checksums are, whether they are what somebody
//! promised, and whether two folders hold the same.

use crate::copy::{self, Buffers, Control, Side, Sum, Trouble, Wish as Stop};
use crate::model::{Count, Note, Place};
use crate::run::{known, no_direct, open_to_read};
use crate::shelf::{Entry, Shelf};
use crate::speed::Speed;
use crate::twins::{self, Group, Total};
use platform::{Kind as Drive, Stamp, Volume, Way, long};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use std::io;
use std::path::{Component, Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::channel;

/// What somebody wants to know.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "what", rename_all = "snake_case")]
pub enum Question {
    /// The checksums of these files, and of all files in these folders. A list such as SHA256SUMS stands for the files in it.
    Files {
        files: Vec<PathBuf>,
        /// What the sums should be, as it was copied from somewhere: one sum, or a list with names.
        #[serde(default)]
        sum: String,
    },
    Folders {
        first: PathBuf,
        second: PathBuf,
        /// Read everything. Otherwise size and time have to do.
        #[serde(default)]
        content: bool,
    },
    /// Whether everything of one date of a backup is still what was put into it.
    Backup { folder: PathBuf, date: String },
    /// Files in these places that are there more than once.
    Twins {
        places: Vec<PathBuf>,
        /// Only files that have at least so many bytes.
        #[serde(default)]
        least: u64,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Queued,
    /// It finds out how much there is.
    Looking,
    Running,
    Stopped,
    Done,
    Failed,
}

impl State {
    pub fn is_over(self) -> bool {
        matches!(self, State::Stopped | State::Done | State::Failed)
    }
}

/// What came out for one file.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// Its sums are known, and there was nothing to compare them with.
    Sum,
    Match,
    Wrong,
    /// It is in the list, but not there.
    Missing,
    /// It could not be read.
    Unread,
    Same,
    Different,
    OnlyFirst,
    OnlySecond,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Found {
    pub name: String,
    pub kind: Kind,
    pub size: u64,
    pub modified: i64,
    /// The one of the second folder.
    pub other: Option<Other>,
    pub sha256: Option<String>,
    pub blake3: Option<String>,
    /// What its sum should have been.
    pub wanted: Option<String>,
    pub text: Option<String>,
    /// What Windows said.
    pub detail: Option<String>,
    #[serde(skip)]
    sums: Option<(Sum, Sum)>,
    /// From the list that named it.
    #[serde(skip)]
    listed: Option<Sum>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Other {
    pub size: u64,
    pub modified: i64,
}

impl Found {
    fn new(name: &str, kind: Kind, stamp: Stamp) -> Found {
        Found {
            name: name.into(),
            kind,
            size: stamp.size,
            modified: crate::engine::people(stamp.modified),
            other: None,
            sha256: None,
            blake3: None,
            wanted: None,
            text: None,
            detail: None,
            sums: None,
            listed: None,
        }
    }

    pub(crate) fn unread(name: &str, stamp: Stamp, note: Note, detail: Option<String>) -> Found {
        let kind = if note == Note::Missing { Kind::Missing } else { Kind::Unread };
        Found { text: Some(note.explain().into()), detail, ..Found::new(name, kind, stamp) }
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub id: i64,
    #[serde(flatten)]
    pub question: Question,
    pub state: State,
    pub reason: String,
    pub all: Count,
    pub done: Count,
    pub now: Option<String>,
    pub speed: u64,
    /// Milliseconds. None: nobody can know yet.
    pub remaining: Option<i64>,
    pub active: i64,
    pub counts: BTreeMap<Kind, u64>,
    /// How many sums were promised, and how many of them no file has.
    pub promised: usize,
    pub unmet: usize,
    /// Of files that are there more than once: what was found up to now.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub twins: Option<Total>,
    pub finished: Option<i64>,
}

// Sums that somebody promised

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Promise {
    pub sum: Sum,
    pub name: Option<String>,
}

pub fn hex(sum: &Sum) -> String {
    sum.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Option<Sum> {
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    let mut out = [0; 32];
    for (i, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(text.get(2 * i..2 * i + 2)?, 16).ok()?;
    }
    Some(out)
}

/// Finds the sums in what was copied from a page or a list. `sha256sum`, `b3sum` and PowerShell write them, and people.
pub fn promises(text: &str) -> Result<Vec<Promise>, String> {
    let (mut out, mut other) = (Vec::new(), None);
    for line in text.lines().map(str::trim).filter(|l| !l.is_empty()) {
        let words = || line.split(|c: char| !c.is_ascii_alphanumeric()).filter(|w| !w.is_empty());
        let Some(word) = words().find(|w| unhex(w).is_some()) else {
            let hex = |w: &&str| w.bytes().all(|b| b.is_ascii_hexdigit());
            other = other.or(words().filter(hex).find_map(|w| match w.len() {
                32 => Some("an MD5"),
                40 => Some("a SHA-1"),
                128 => Some("a SHA-512"),
                _ => None,
            }));
            continue;
        };
        let at = line.find(word).unwrap_or(0);
        let (before, after) = (&line[..at], &line[at + word.len()..]);
        // "sum  name" or "sum *name", and "SHA256 (name) = sum" as BSD writes it.
        let name = if before.trim_start_matches('\\').is_empty() && after.starts_with([' ', '\t']) {
            after.trim_start().trim_start_matches('*')
        } else {
            before.split_once('(').and_then(|(_, b)| b.rsplit_once(')')).map_or("", |(name, _)| name)
        };
        let name = (!name.is_empty()).then(|| name.replace('/', "\\").trim_start_matches(".\\").to_string());
        out.push(Promise { sum: unhex(word).unwrap_or_default(), name });
    }
    match other {
        _ if !out.is_empty() || text.trim().is_empty() => Ok(out),
        Some(what) => Err(format!("This is {what} sum. Kaeru compares SHA-256 and BLAKE3.")),
        None => Err("There is no sum in this text. A SHA-256 or BLAKE3 sum has 64 letters and digits.".into()),
    }
}

/// Reads a list of sums. None: this file is something else.
fn list(path: &Path, size: u64) -> Option<Vec<Promise>> {
    let name = path.file_name()?.to_string_lossy().to_lowercase();
    let ending = [".sha256", ".sha256sum", ".sha256sums", ".b3", ".b3sum", ".b3sums", ".blake3"];
    let known = ending.iter().any(|e| name.ends_with(e))
        || ["sha256sum", "b3sum", "checksums"].iter().any(|b| name.starts_with(b));
    if !known || size > 16 << 20 {
        return None;
    }
    let bytes = std::fs::read(long(path)).ok()?;
    let text = match bytes.as_slice() {
        // PowerShell of Windows writes text like this.
        [0xff, 0xfe, rest @ ..] => {
            let letters: Vec<u16> = rest.as_chunks().0.iter().map(|c| u16::from_le_bytes(*c)).collect();
            String::from_utf16_lossy(&letters)
        }
        [0xef, 0xbb, 0xbf, rest @ ..] => String::from_utf8_lossy(rest).into_owned(),
        all => String::from_utf8_lossy(all).into_owned(),
    };
    let mut found = promises(&text).ok().filter(|p| !p.is_empty())?;
    if let [Promise { name: name @ None, .. }] = found.as_mut_slice() {
        // Only a sum: then the list has the name of its file, and an ending of its own.
        *name = path.file_stem().map(|s| s.to_string_lossy().into_owned());
    }
    found.retain(|p| p.name.is_some());
    (!found.is_empty()).then_some(found)
}

// What there is

struct Leaf {
    name: String,
    path: PathBuf,
    stamp: Stamp,
    note: Option<(Note, Option<String>)>,
    listed: Option<Sum>,
    folder: bool,
}

pub(crate) const NOTHING: Stamp = Stamp { size: 0, modified: 0, created: 0, attributes: 0 };

/// Windows' own folders on every drive. No two are ever the same, and nobody means them.
pub(crate) const OF_WINDOWS: [&str; 2] = ["$recycle.bin", "system volume information"];

/// Everything below a folder, by its path from there. None: it was stopped. Folders are only named when nothing is in them.
fn below(root: &Path, control: &Control, now: &dyn Fn(&str)) -> Option<Vec<Leaf>> {
    let (mut out, mut folders) = (Vec::new(), vec![String::new()]);
    while let Some(folder) = folders.pop() {
        if control.stopped() {
            return None;
        }
        now(&folder);
        let at = if folder.is_empty() { root.to_path_buf() } else { root.join(&folder) };
        let bad = |name: String, path: PathBuf, note, e: String| Leaf {
            name,
            path,
            stamp: NOTHING,
            note: Some((note, Some(e))),
            listed: None,
            folder: false,
        };
        let list = match std::fs::read_dir(long(&at)) {
            Ok(list) => list,
            Err(e) => {
                let name = if folder.is_empty() { ".".into() } else { folder };
                out.push(bad(name, at, known(Side::Source, &e).unwrap_or(Note::Denied), e.to_string()));
                continue;
            }
        };
        let (mut within, mut any) = (Vec::new(), false);
        for entry in list {
            any = true;
            let (meta, name) = match entry.and_then(|e| Ok((e.metadata()?, e.file_name()))) {
                Ok(found) => found,
                Err(e) => {
                    out.push(bad(folder.clone(), at.clone(), Note::Unreadable, e.to_string()));
                    continue;
                }
            };
            let shown = name.to_string_lossy().into_owned();
            if folder.is_empty() && root.parent().is_none() && OF_WINDOWS.contains(&shown.to_lowercase().as_str()) {
                continue;
            }
            let path = if folder.is_empty() { shown } else { format!("{folder}\\{shown}") };
            if meta.is_dir() && !platform::is_link(&meta) {
                within.push(path);
                continue;
            }
            let note = platform::is_link(&meta).then_some((Note::Link, None));
            let stamp = platform::stamp(&meta);
            out.push(Leaf { name: path, path: at.join(&name), stamp, note, listed: None, folder: false });
        }
        if !any && !folder.is_empty() {
            let (name, stamp) = (format!("{folder}\\"), platform::look(&at).unwrap_or(NOTHING));
            out.push(Leaf {
                name,
                path: at,
                stamp: Stamp { size: 0, ..stamp },
                note: None,
                listed: None,
                folder: true,
            });
        }
        within.sort_by_key(|p| std::cmp::Reverse(p.to_lowercase()));
        folders.extend(within);
    }
    Some(out)
}

// The check itself

struct Inner {
    question: Question,
    state: State,
    reason: String,
    all: Count,
    done: Count,
    now: Option<String>,
    found: Vec<Found>,
    twins: Vec<Group>,
    counts: BTreeMap<Kind, u64>,
    promises: Vec<Promise>,
    /// Which of them a file has.
    met: Vec<bool>,
    finished: Option<i64>,
    speed: Speed,
    active: i64,
}

pub struct Check {
    pub id: i64,
    pub control: Control,
    pub places: Vec<Place>,
    read: AtomicU64,
    inner: Mutex<Inner>,
}

/// Why it ends before its end.
pub(crate) enum End {
    Stopped,
    Failed(String),
}

impl Check {
    pub fn new(id: i64, question: Question) -> Result<Check, String> {
        let whole = |p: &Path| std::path::absolute(platform::plain(p)).map_err(|e| format!("{}: {e}", p.display()));
        let place = |p: &Path| match (Place::of(p), platform::look(p)) {
            (Ok(place), Ok(_)) => Ok(place),
            _ => Err(format!("{} is not there.", p.display())),
        };
        let mut told = Vec::new();
        let (question, places) = match question {
            Question::Files { files, sum } => {
                if files.is_empty() {
                    return Err("Choose what to check first.".into());
                }
                told = promises(&sum)?;
                let files = files.iter().map(|f| whole(f)).collect::<Result<Vec<_>, _>>()?;
                let places = files.iter().map(|f| place(f)).collect::<Result<Vec<_>, _>>()?;
                (Question::Files { files, sum }, places)
            }
            Question::Folders { first, second, content } => {
                if first.as_os_str().is_empty() || second.as_os_str().is_empty() {
                    return Err("Choose two folders first.".into());
                }
                let (first, second) = (whole(&first)?, whole(&second)?);
                let places = vec![place(&first)?, place(&second)?];
                if let Some(file) = [&first, &second].into_iter().find(|p| !long(p).is_dir()) {
                    return Err(format!("{} is a file. Choose a folder.", file.display()));
                }
                let key = |p: &Path| platform::key_of(p).ok();
                if key(&first).is_some() && key(&first) == key(&second) {
                    return Err("These are one and the same folder.".into());
                }
                (Question::Folders { first, second, content }, places)
            }
            Question::Backup { folder, date } => {
                let folder = whole(&folder)?;
                let places = vec![place(&folder)?];
                (Question::Backup { folder, date }, places)
            }
            Question::Twins { places, least } => {
                if places.is_empty() {
                    return Err("Choose a folder or a drive first.".into());
                }
                let places = places.iter().map(|p| whole(p)).collect::<Result<Vec<_>, _>>()?;
                if let Some(file) = places.iter().find(|p| platform::look(p).is_ok() && !long(p).is_dir()) {
                    return Err(format!("{} is a file. Choose a folder.", file.display()));
                }
                let places = twins::apart(places);
                let known = places.iter().map(|p| place(p)).collect::<Result<Vec<_>, _>>()?;
                (Question::Twins { places, least }, known)
            }
        };
        Ok(Check {
            id,
            control: Control::default(),
            places,
            read: AtomicU64::new(0),
            inner: Mutex::new(Inner {
                question,
                state: State::Queued,
                reason: String::new(),
                all: Count::default(),
                done: Count::default(),
                now: None,
                found: Vec::new(),
                twins: Vec::new(),
                counts: BTreeMap::new(),
                met: vec![false; told.len()],
                promises: told,
                finished: None,
                speed: Speed::new(0, Vec::new()),
                active: 0,
            }),
        })
    }

    pub fn volumes(&self) -> impl Iterator<Item = &Volume> {
        self.places.iter().map(|p| &p.volume)
    }

    pub fn state(&self) -> State {
        self.inner.lock().unwrap().state
    }

    /// Ends one that has not begun.
    pub fn never(&self) {
        let mut inner = self.inner.lock().unwrap();
        if inner.state == State::Queued {
            (inner.state, inner.finished) = (State::Stopped, Some(crate::store::now()));
        }
    }

    /// Has to be called every now and then while it runs, or nobody knows how fast it is.
    pub fn look(&self) {
        let read = self.read.load(Ordering::Relaxed);
        let mut inner = self.inner.lock().unwrap();
        inner.speed.look(read);
        inner.active = inner.speed.active();
    }

    pub fn view(&self) -> View {
        let inner = self.inner.lock().unwrap();
        let read = self.read.load(Ordering::Relaxed).min(inner.all.bytes);
        let runs = inner.state == State::Running;
        let average = if inner.active > 0 { (read as f64 / inner.active as f64 * 1000.0) as u64 } else { 0 };
        let speed = if runs { inner.speed.now() } else { average };
        let pace = if speed > 0 { speed } else { average };
        View {
            id: self.id,
            question: inner.question.clone(),
            state: inner.state,
            reason: inner.reason.clone(),
            all: inner.all,
            done: Count { files: inner.done.files, bytes: read },
            now: inner.now.clone(),
            speed,
            remaining: (runs && pace > 0).then(|| ((inner.all.bytes - read) as f64 / pace as f64 * 1000.0) as i64),
            active: inner.active,
            counts: inner.counts.clone(),
            promised: inner.promises.len() + inner.found.iter().filter(|f| f.listed.is_some()).count(),
            unmet: inner.met.iter().filter(|m| !**m).count(),
            twins: matches!(inner.question, Question::Twins { .. }).then(|| Total::of(&inner.twins)),
            finished: inner.finished,
        }
    }

    /// What came out, a page at a time.
    pub fn found(&self, kind: Option<Kind>, from: usize, most: usize) -> Vec<Found> {
        let inner = self.inner.lock().unwrap();
        let wanted = |f: &&Found| kind.is_none_or(|k| f.kind == k);
        inner.found.iter().filter(wanted).skip(from).take(most).cloned().collect()
    }

    /// Files that are there more than once, a page at a time.
    pub fn groups(&self, from: usize, most: usize) -> Vec<Group> {
        self.inner.lock().unwrap().twins.iter().skip(from).take(most).cloned().collect()
    }

    /// Compares with these sums from now on, also what was read already.
    pub fn promise(&self, text: &str) -> Result<(), String> {
        let told = promises(text)?;
        let mut inner = self.inner.lock().unwrap();
        let Question::Files { sum, .. } = &mut inner.question else {
            return Err("There is no sum to compare two folders with.".into());
        };
        *sum = text.into();
        (inner.met, inner.promises) = (vec![false; told.len()], told);
        let mut all = std::mem::take(&mut inner.found);
        inner.counts.clear();
        for found in &mut all {
            inner.judge(found);
            *inner.counts.entry(found.kind).or_default() += 1;
        }
        inner.found = all;
        Ok(())
    }

    /// How many bytes were read.
    pub(crate) fn so_far(&self) -> u64 {
        self.read.load(Ordering::Relaxed)
    }

    pub(crate) fn is_at(&self, bytes: u64) {
        self.read.store(bytes, Ordering::Relaxed);
    }

    pub(crate) fn one_more(&self) {
        self.inner.lock().unwrap().done.files += 1;
    }

    pub(crate) fn found_twins(&self, groups: impl Iterator<Item = Group>) {
        self.inner.lock().unwrap().twins.extend(groups);
    }

    pub(crate) fn show(&self, name: &str) {
        self.inner.lock().unwrap().now = Some(name.into());
    }

    pub(crate) fn add(&self, found: Found) {
        let mut found = found;
        let mut inner = self.inner.lock().unwrap();
        inner.judge(&mut found);
        *inner.counts.entry(found.kind).or_default() += 1;
        // How many are the same is enough to know, and there can be a great many.
        if found.kind != Kind::Same {
            inner.found.push(found);
        }
    }

    pub(crate) fn begins(&self, files: u64, bytes: u64) {
        let mut inner = self.inner.lock().unwrap();
        inner.all = Count { files, bytes };
        inner.speed = Speed::new(0, Vec::new());
        inner.state = State::Running;
    }

    /// Does all of it, and comes back when it is over.
    pub fn run(&self) {
        {
            let mut inner = self.inner.lock().unwrap();
            if inner.state != State::Queued {
                return;
            }
            inner.state = State::Looking;
        }
        let question = self.inner.lock().unwrap().question.clone();
        let mut buffers = (Buffers::default(), Buffers::default());
        let end = match &question {
            Question::Files { files, .. } => self.leaves(files).and_then(|l| self.files(l, &mut buffers.0)),
            Question::Backup { folder, date } => self.stored(folder, date).and_then(|l| self.files(l, &mut buffers.0)),
            Question::Folders { first, second, content } => self.folders(first, second, *content, &mut buffers),
            Question::Twins { places, least } => self.twins(places, *least, &mut buffers.0),
        };
        self.look();
        let mut inner = self.inner.lock().unwrap();
        (inner.now, inner.finished) = (None, Some(crate::store::now()));
        twins::sort(&mut inner.twins);
        if let Question::Folders { .. } = question {
            // Those that had to be read came last.
            inner.found.sort_by_cached_key(|f| f.name.to_lowercase());
        }
        (inner.state, inner.reason) = match end {
            Ok(()) => (State::Done, String::new()),
            Err(End::Stopped) => (State::Stopped, String::new()),
            Err(End::Failed(why)) => (State::Failed, why),
        };
    }

    /// Something could not be read. Either that is all that is wrong, or its drive is gone.
    pub(crate) fn wrong(&self, place: usize, e: &io::Error) -> Result<(Note, Option<String>), End> {
        let place = &self.places[place];
        if place.now().is_none() {
            return Err(End::Failed(format!("{} is not connected any more.", place.drive())));
        }
        Ok((known(Side::Source, e).unwrap_or(Note::Other), Some(e.to_string())))
    }

    fn way(&self, place: usize) -> Way {
        if self.places[place].volume.kind == Drive::Network { Way::Usual } else { Way::Direct }
    }

    /// Reads a file with `read`, and once more the usual way if its drive does not like the direct one.
    pub(crate) fn reads<T>(
        &self,
        path: &Path,
        place: usize,
        read: &mut dyn FnMut(&std::fs::File, Way) -> Result<T, Trouble>,
    ) -> Result<Result<T, (Note, Option<String>)>, End> {
        let before = self.read.load(Ordering::Relaxed);
        let mut way = self.way(place);
        loop {
            let end = match open_to_read(path, way) {
                Ok((file, open)) => {
                    way = open;
                    read(&file, open)
                }
                Err(e) => Err(Trouble::Io(Side::Source, e)),
            };
            return Ok(match end {
                Ok(done) => Ok(done),
                Err(Trouble::Io(_, e)) if way == Way::Direct && no_direct(&e) => {
                    way = Way::Usual;
                    self.read.store(before, Ordering::Relaxed);
                    continue;
                }
                Err(Trouble::Io(_, e)) => Err(self.wrong(place, &e)?),
                Err(Trouble::Stopped | Trouble::Notes(_)) => return Err(End::Stopped),
                Err(Trouble::Changed) => Err((Note::Changing, None)),
            });
        }
    }

    // Sums

    fn leaves(&self, files: &[PathBuf]) -> Result<Vec<(usize, Leaf)>, End> {
        let mut out: Vec<(usize, Leaf)> = Vec::new();
        for (place, path) in files.iter().enumerate() {
            let name = path.file_name().map_or(path.to_string_lossy(), |n| n.to_string_lossy()).into_owned();
            let leaf =
                |stamp, note| Leaf { name: name.clone(), path: path.clone(), stamp, note, listed: None, folder: false };
            let meta = match std::fs::symlink_metadata(long(path)) {
                Ok(meta) => meta,
                Err(e) => {
                    out.push((place, leaf(NOTHING, Some(self.wrong(place, &e)?))));
                    continue;
                }
            };
            let stamp = platform::stamp(&meta);
            if platform::is_link(&meta) {
                out.push((place, leaf(stamp, Some((Note::Link, None)))));
            } else if meta.is_dir() {
                let now = |folder: &str| self.show(if folder.is_empty() { &name } else { folder });
                let found = below(path, &self.control, &now).ok_or(End::Stopped)?;
                let found = found.into_iter().filter(|l| !l.folder);
                out.extend(found.map(|l| (place, Leaf { name: format!("{name}\\{}", l.name), ..l })));
            } else if let Some(list) = list(path, stamp.size) {
                let beside = path.parent().unwrap_or(path);
                out.extend(list.into_iter().map(|p| (place, promised(beside, p))));
            } else {
                out.push((place, leaf(stamp, None)));
            }
        }
        Ok(out)
    }

    /// What the list of a date promises.
    fn stored(&self, folder: &Path, date: &str) -> Result<Vec<(usize, Leaf)>, End> {
        self.show(date);
        let shelf = Shelf::at(folder);
        let (_, entries) = shelf.read(date).map_err(|e| End::Failed(e.to_string()))?;
        let leaf = |e: Entry| {
            let path = shelf.place(date, &e);
            let sum = e.sum?;
            let there = platform::look(&path);
            let note =
                there.as_ref().err().map(|e| (known(Side::Source, e).unwrap_or(Note::Missing), Some(e.to_string())));
            // A file of another size cannot have the right sum. It is read all the same, and then that is certain.
            let stamp = Stamp { size: there.map_or(0, |t| t.size), ..e.stamp() };
            Some((0, Leaf { name: e.path, path, stamp, note, listed: Some(sum), folder: false }))
        };
        Ok(entries.into_iter().filter_map(leaf).collect())
    }

    fn files(&self, leaves: Vec<(usize, Leaf)>, buffers: &mut Buffers) -> Result<(), End> {
        let bytes = leaves.iter().filter(|(_, l)| l.note.is_none()).map(|(_, l)| l.stamp.size).sum();
        self.begins(leaves.len() as u64, bytes);
        for (place, leaf) in leaves {
            if self.control.stopped() {
                return Err(End::Stopped);
            }
            self.show(&leaf.name);
            let before = self.read.load(Ordering::Relaxed);
            let note =
                if platform::is_online_only(leaf.stamp.attributes) { Some((Note::Online, None)) } else { leaf.note };
            let sums = match note {
                Some(note) => Err(note),
                None => self.reads(&leaf.path, place, &mut |file, way| {
                    // Its size may be another one by now.
                    let size = file.metadata().map_err(|e| Trouble::Io(Side::Source, e))?.len();
                    let seen = |at: u64| self.read.store(before + at.min(leaf.stamp.size), Ordering::Relaxed);
                    copy::sums(file, way, size, buffers, &self.control, &seen)
                })?,
            };
            let listed = leaf.listed;
            let found = match sums {
                Ok((sha256, blake3)) => Found {
                    sha256: Some(hex(&sha256)),
                    blake3: Some(hex(&blake3)),
                    sums: Some((sha256, blake3)),
                    listed,
                    ..Found::new(&leaf.name, Kind::Sum, leaf.stamp)
                },
                Err((note, detail)) => Found { listed, ..Found::unread(&leaf.name, leaf.stamp, note, detail) },
            };
            if leaf.stamp.size > 0 && found.kind != Kind::Missing {
                self.read.store(before + leaf.stamp.size, Ordering::Relaxed);
            }
            self.inner.lock().unwrap().done.files += 1;
            self.add(found);
        }
        Ok(())
    }

    // Two folders

    fn folders(&self, first: &Path, second: &Path, content: bool, buffers: &mut (Buffers, Buffers)) -> Result<(), End> {
        let mut both: BTreeMap<String, (Option<Leaf>, Option<Leaf>)> = BTreeMap::new();
        for (n, root) in [first, second].into_iter().enumerate() {
            let now = |folder: &str| self.show(&root.join(folder).to_string_lossy());
            for leaf in below(root, &self.control, &now).ok_or(End::Stopped)? {
                let pair = both.entry(leaf.name.trim_end_matches('\\').to_lowercase()).or_default();
                *(if n == 0 { &mut pair.0 } else { &mut pair.1 }) = Some(leaf);
            }
            if self.places[n].now().is_none() {
                return Err(End::Failed(format!("{} is not connected any more.", self.places[n].drive())));
            }
        }
        let coarse = self.volumes().any(Volume::coarse_times);
        let inside = |name: &str, all: &BTreeMap<String, (Option<Leaf>, Option<Leaf>)>, second: bool| {
            // An empty folder here can be a full one there. Then its files are named already, and it is no news itself.
            let start = format!("{name}\\");
            let mut after = all.range(start.clone()..).take_while(|(k, _)| k.starts_with(&start));
            after.any(|(_, pair)| if second { pair.1.is_some() } else { pair.0.is_some() })
        };
        let mut to_read = Vec::new();
        let mut same = 0u64;
        for (key, pair) in &both {
            let found = match pair {
                (Some(a), Some(b)) => {
                    let other = Some(Other { size: b.stamp.size, modified: crate::engine::people(b.stamp.modified) });
                    let online = [a, b].iter().any(|l| platform::is_online_only(l.stamp.attributes));
                    let note = a.note.as_ref().or(b.note.as_ref()).cloned();
                    let note = note.or((content && online).then_some((Note::Online, None)));
                    if let Some((note, detail)) = note {
                        Found { other, ..Found::unread(&a.name, a.stamp, note, detail) }
                    } else if a.folder != b.folder || a.stamp.size != b.stamp.size {
                        let text = if a.folder != b.folder {
                            "One is a folder, the other a file."
                        } else {
                            "Not the same size."
                        };
                        Found { other, text: Some(text.into()), ..Found::new(&a.name, Kind::Different, a.stamp) }
                    } else if a.folder
                        || content && a.stamp.size == 0
                        || !content && a.stamp.same_content(&b.stamp, coarse)
                    {
                        same += 1;
                        continue;
                    } else if content {
                        to_read.push((a, b, other));
                        continue;
                    } else {
                        let text = "The same size, but another time. Compare every byte to be certain.";
                        Found { other, text: Some(text.into()), ..Found::new(&a.name, Kind::Different, a.stamp) }
                    }
                }
                (Some(a), None) if !(a.folder && inside(key, &both, true)) => {
                    Found::new(&a.name, Kind::OnlyFirst, a.stamp)
                }
                (None, Some(b)) if !(b.folder && inside(key, &both, false)) => {
                    Found::new(&b.name, Kind::OnlySecond, b.stamp)
                }
                _ => continue,
            };
            self.add(found);
        }
        self.inner.lock().unwrap().counts.extend((same > 0).then_some((Kind::Same, same)));
        let settled = both.len() - to_read.len();
        self.begins(both.len() as u64, to_read.iter().map(|(a, ..)| 2 * a.stamp.size).sum());
        self.inner.lock().unwrap().done.files = settled as u64;
        let turns = {
            let mut volumes = self.volumes();
            let (a, b) = (volumes.next(), volumes.next());
            a.zip(b).is_some_and(|(a, b)| {
                let one = a.id == b.id || a.disks.iter().any(|d| b.disks.contains(d));
                one && (a.spins != Some(false) || b.spins != Some(false))
            })
        };
        for (a, b, other) in to_read {
            if self.control.stopped() {
                return Err(End::Stopped);
            }
            self.show(&a.name);
            let before = self.read.load(Ordering::Relaxed);
            let found = match self.same_bytes(a, b, turns, buffers)? {
                Ok(true) => Found::new(&a.name, Kind::Same, a.stamp),
                Ok(false) => Found {
                    other,
                    text: Some("The same size, but not the same content.".into()),
                    ..Found::new(&a.name, Kind::Different, a.stamp)
                },
                Err((note, detail)) => Found { other, ..Found::unread(&a.name, a.stamp, note, detail) },
            };
            self.read.store(before + 2 * a.stamp.size, Ordering::Relaxed);
            self.inner.lock().unwrap().done.files += 1;
            self.add(found);
        }
        Ok(())
    }

    /// Reads both and compares them part by part. `turns`: one after the other, for one disk with a moving head.
    fn same_bytes(
        &self,
        a: &Leaf,
        b: &Leaf,
        turns: bool,
        buffers: &mut (Buffers, Buffers),
    ) -> Result<Result<bool, (Note, Option<String>)>, End> {
        let size = a.stamp.size;
        let before = self.read.load(Ordering::Relaxed);
        let (at_a, at_b) = (AtomicU64::new(0), AtomicU64::new(0));
        let seen = |mine: &AtomicU64, at: u64| {
            mine.store(at, Ordering::Relaxed);
            self.read.store(before + at_a.load(Ordering::Relaxed) + at_b.load(Ordering::Relaxed), Ordering::Relaxed);
        };
        let (tell, hear) = channel::<Sum>();
        std::thread::scope(|threads| {
            let (room_a, room_b) = (&mut buffers.0, &mut buffers.1);
            let one = threads.spawn(|| {
                let tell = tell;
                let mut told = 0;
                self.reads(&a.path, 0, &mut |file, way| {
                    // After a second beginning the first sums are known already.
                    copy::segments(file, way, size, room_a, &self.control, &|at| seen(&at_a, at), &mut |n, sum| {
                        if n < told {
                            return true;
                        }
                        told = n + 1;
                        tell.send(sum).is_ok()
                    })
                })
            });
            if turns {
                while !one.is_finished() {
                    std::thread::sleep(std::time::Duration::from_millis(2));
                }
            }
            let heard = std::cell::RefCell::new(Vec::new());
            let sum_of = |n: u64| {
                let mut heard = heard.borrow_mut();
                while heard.len() as u64 <= n {
                    heard.push(hear.recv().ok()?);
                }
                heard.get(n as usize).copied()
            };
            let two = self.reads(&b.path, 1, &mut |file, way| {
                copy::check(file, way, (0, size), &sum_of, room_b, &self.control, &|at| seen(&at_b, at))
            });
            // Nobody listens any more, so the other one stops too.
            drop(hear);
            let one = one.join().unwrap_or(Ok(Err((Note::Other, None))))?;
            Ok(match (one, two?) {
                // The first one ends early when a difference was found.
                (Ok(_), two) => two,
                (Err(note), _) => Err(note),
            })
        })
    }
}

/// A file as a list names it.
fn promised(beside: &Path, promise: Promise) -> Leaf {
    let name = promise.name.unwrap_or_default();
    let path = beside.join(&name);
    // A list speaks of what is beside it and below, and of nothing else.
    let strange = Path::new(&name).components().any(|c| !matches!(c, Component::Normal(_)));
    let found = std::fs::metadata(long(&path));
    let (stamp, note) = match found {
        _ if strange => (NOTHING, Some((Note::Name, Some("The list names a place outside of its folder.".into())))),
        Ok(meta) if meta.is_dir() => (NOTHING, Some((Note::FolderThere, None))),
        Ok(meta) => (platform::stamp(&meta), None),
        Err(e) => (NOTHING, Some((known(Side::Source, &e).unwrap_or(Note::Other), Some(e.to_string())))),
    };
    Leaf { name, path, stamp, note, listed: Some(promise.sum), folder: false }
}

impl Inner {
    /// Compares the sums of a file with what was promised.
    fn judge(&mut self, found: &mut Found) {
        let Some((sha256, blake3)) = found.sums else { return };
        let last = |name: &str| name.rsplit('\\').next().unwrap_or(name).to_lowercase();
        // One file and one sum belong together, whatever the file is called by now.
        let one = self.all.files <= 1 && self.promises.len() == 1;
        let name = last(&found.name);
        let is = |sum: &Sum| *sum == sha256 || *sum == blake3;
        let (mut wanted, mut fits) = (found.listed, found.listed.is_some_and(|s| is(&s)));
        for (promise, met) in self.promises.iter().zip(&mut self.met) {
            let mine = one || promise.name.as_ref().is_some_and(|n| last(n) == name);
            if is(&promise.sum) && (mine || promise.name.is_none()) {
                (*met, fits, wanted) = (true, true, Some(promise.sum));
            } else if mine && !fits {
                wanted = Some(promise.sum);
            }
        }
        found.kind = match wanted {
            _ if fits => Kind::Match,
            Some(_) => Kind::Wrong,
            None => Kind::Sum,
        };
        found.wanted = wanted.map(|s| hex(&s));
    }
}

/// Stops it as soon as it can.
pub fn stop(check: &Check) {
    check.control.want(Stop::Cancel);
    check.never();
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    fn bytes(seed: u64, size: usize) -> Vec<u8> {
        let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
        let step = |_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x.to_le_bytes()
        };
        (0..size / 8 + 1).flat_map(step).take(size).collect()
    }

    #[test]
    fn sums_as_pages_and_programs_write_them() {
        let one = |text: &str| {
            let found = promises(text).unwrap();
            assert_eq!((found.len(), hex(&found[0].sum).as_str()), (1, ABC), "{text}");
            found[0].name.clone()
        };
        let upper = ABC.to_uppercase();
        for text in [ABC, &upper, &format!("  sha256:{ABC}\r\n"), &format!("SHA-256: {ABC} (4.7 GB)")] {
            assert_eq!(one(text), None, "{text}");
        }
        for text in [
            format!("{ABC}  a b/film.mkv"),
            format!("{ABC} *a b\\film.mkv"),
            format!("{ABC}  ./a b/film.mkv"),
            format!("SHA256 (a b/film.mkv) = {ABC}"),
        ] {
            assert_eq!(one(&text).as_deref(), Some("a b\\film.mkv"), "{text}");
        }
        assert_eq!(promises(&format!("{ABC}  a\n\n# a note\n{ABC}  b")).unwrap().len(), 2);
        assert_eq!(promises(" \n").unwrap(), []);
        assert!(promises("900150983cd24fb0d6963f7d28e17f72").unwrap_err().contains("MD5"));
        assert!(promises("hello").unwrap_err().contains("64"));
        assert!(promises(&ABC[1..]).is_err());
    }

    /// On one disk with a moving head the two are read one after the other. The answer has to be the same.
    #[test]
    fn two_files_side_by_side_and_one_after_the_other() {
        let dir = tempfile::tempdir().unwrap();
        for side in ["a", "b"] {
            std::fs::create_dir(dir.path().join(side)).unwrap();
        }
        let whole = bytes(1, 2 * copy::SEGMENT as usize + 12_345);
        let leaf = |side: &str, data: &[u8]| {
            let path = dir.path().join(side).join("x");
            std::fs::write(&path, data).unwrap();
            let stamp = platform::look(&path).unwrap();
            Leaf { name: "x".into(), path, stamp, note: None, listed: None, folder: false }
        };
        let a = leaf("a", &whole);
        let question = Question::Folders { first: dir.path().join("a"), second: dir.path().join("b"), content: true };
        let check = Check::new(1, question).unwrap();
        let mut buffers = Default::default();
        for at in [None, Some(0), Some(copy::SEGMENT as usize + 1), Some(whole.len() - 1)] {
            let mut other = whole.clone();
            if let Some(at) = at {
                other[at] ^= 1;
            }
            let b = leaf("b", &other);
            for turns in [false, true] {
                let same = check.same_bytes(&a, &b, turns, &mut buffers).unwrap_or(Ok(false));
                assert_eq!(same, Ok(at.is_none()), "{at:?} {turns}");
            }
        }
        std::fs::remove_file(&a.path).unwrap();
        let b = leaf("b", &whole);
        let gone = check.same_bytes(&a, &b, false, &mut buffers).unwrap_or(Ok(true));
        assert_eq!(gone.unwrap_err().0, Note::Missing);
    }
}
