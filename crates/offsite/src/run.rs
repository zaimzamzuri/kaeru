//! Makes a date: looks what is new, sends what the place does not have yet, and then the list. Only when the file of the date is
//! there it counts, and only after that old dates go.

use crate::cut::{self, Pack, Sealed, Sum};
use crate::list::{self, Head, Part};
use crate::notes::{Backup, Dated, Known, Last, Notes, Root, Since, Way};
use crate::seal::{Lock, Marker};
use crate::store::{Flow, Store, Trouble};
use crate::{hex, locked};
use engine::breaks;
use engine::leave::Leave;
use platform::{Stamp, long};
use std::collections::{HashMap, HashSet};
use std::fs::Metadata;
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, SyncSender, sync_channel};
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, Trouble>;

/// All packs are looked for again after so many days.
const LOOK: i64 = 7 * 86_400_000;
/// If the line breaks it is tried again after these times. Later the whole run is, by the timetable.
const PATIENCE: [Duration; 3] = if cfg!(debug_assertions) {
    [Duration::from_millis(50); 3]
} else {
    [Duration::from_secs(3), Duration::from_secs(15), Duration::from_secs(45)]
};
/// So many of those that could not be read are named.
const NAMED: usize = 200;

/// What it does right now.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, serde::Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    /// Asks the place, and looks what is new here.
    #[default]
    Looking,
    Sending,
    /// All files are there, now their list goes.
    Listing,
    /// Old dates go.
    Tidying,
    Fetching,
    Checking,
}

/// How far it is, for whoever wants to show it.
#[derive(Default)]
pub struct Show {
    pub phase: Mutex<Phase>,
    pub name: Mutex<String>,
    /// Files that were looked at.
    pub files: AtomicU64,
    /// Bytes that have to be read, and that were.
    pub all: AtomicU64,
    pub done: AtomicU64,
}

impl Show {
    pub fn phase(&self, phase: Phase) {
        *locked(&self.phase) = phase;
        locked(&self.name).clear();
    }
}

/// How it ended.
#[derive(Debug, Default)]
pub struct Done {
    /// The new date. None: nothing had changed.
    pub date: Option<String>,
    pub last: Last,
    /// All packs were looked for.
    pub looked: bool,
}

pub struct Run<'a> {
    pub notes: &'a Notes,
    pub b: &'a Backup,
    pub store: &'a dyn Store,
    pub lock: Lock,
    pub marker: Marker,
    pub flow: &'a Flow,
    pub show: &'a Show,
    /// How many packs may be on their way at the same time.
    pub lines: usize,
}

/// A file that has to be read.
struct Fresh {
    root: usize,
    path: String,
}

/// What came of reading a file.
enum Got {
    File(Box<Known>),
    Gone,
    Not(String),
}

#[derive(Default)]
struct Walk {
    /// Every path that is there, as a number.
    seen: HashSet<u64>,
    /// What could not be read, and why. Nothing below it is taken for gone.
    unread: HashMap<String, String>,
    fresh: Vec<Fresh>,
    online: u64,
    /// Links that cannot be taken along.
    links: u64,
}

/// What is counted and written while several read.
struct Desk {
    batch: Vec<Known>,
    /// Files that are gone.
    gone: Vec<String>,
    written: Instant,
    since: Since,
    changed: bool,
    missed: u64,
    older: u64,
    named: Vec<(String, String)>,
}

fn number(path: &str) -> u64 {
    u64::from_be_bytes(blake3::hash(path.as_bytes()).as_bytes()[..8].try_into().unwrap_or_default())
}

fn is_gone(e: &io::Error) -> bool {
    e.raw_os_error().is_some_and(|c| platform::NOT_THERE.contains(&c))
}

/// `2026-12-30_14-30-05`
pub fn date_name(ms: i64) -> String {
    let t = platform::local(ms);
    format!("{:04}-{:02}-{:02}_{:02}-{:02}-{:02}", t.year, t.month, t.day, t.hour, t.minute, t.second)
}

pub fn date_file(date: &str) -> String {
    format!("dates/{date}.age")
}

/// The dates that a place has.
pub fn dates_there(store: &dyn Store) -> Result<HashSet<String>> {
    let name = |(file, _): (String, u64)| {
        let name = file.strip_prefix("dates/")?.strip_suffix(".age")?;
        list::is_date(name).then(|| name.to_string())
    };
    Ok(store.list("dates")?.into_iter().filter_map(name).collect())
}

/// Tries it again when the place is away for a moment.
pub fn patiently<T>(flow: &Flow, mut work: impl FnMut() -> Result<T>) -> Result<T> {
    let mut left = PATIENCE.iter();
    loop {
        match work() {
            Err(Trouble::Away(why)) => {
                let Some(wait) = left.next() else { return Err(Trouble::Away(why)) };
                let until = Instant::now() + *wait;
                while Instant::now() < until && !flow.is_over() {
                    std::thread::sleep(Duration::from_millis(50));
                }
                if flow.is_over() {
                    return Err(Trouble::Stopped);
                }
            }
            other => return other,
        }
    }
}

/// `kaeru.json` at the place: which backup it is. Anybody can read it.
#[derive(Debug, Clone, PartialEq, serde::Serialize, serde::Deserialize)]
pub struct About {
    pub about: String,
    pub format: u32,
    pub backup: String,
    pub public: String,
}

pub fn about(store: &dyn Store) -> Result<Option<About>> {
    match store.get("kaeru.json", 64 << 10) {
        Err(Trouble::Gone) => Ok(None),
        text => serde_json::from_slice(&text?)
            .map(Some)
            .map_err(|e| Trouble::Other(format!("kaeru.json at the place is damaged: {e}"))),
    }
}

impl Run<'_> {
    pub fn run(self) -> Result<Done> {
        self.show.phase(Phase::Looking);
        let mut out = Done::default();
        self.is_ours()?;
        let theirs = self.settle()?;
        if self.b.looked.is_none_or(|at| (platform::now() - at).abs() > LOOK) {
            let lost = self.look(theirs.is_empty())?;
            out.looked = true;
            if lost > 0 {
                out.last.note =
                    "Something was missing at the place. It was sent again as far as it is still here.".into();
            }
        }
        let dates = self.notes.heads(self.b.id)?;
        // Asked again, because a date that had arrived without anybody knowing it has all of that.
        let since = self.notes.backup(self.b.id)?.since;
        let newest = dates.first();
        let made = platform::now();
        let old = newest.map_or_else(|| date_name(made), |d| d.head.date.clone());
        let desk = Mutex::new(Desk {
            batch: Vec::new(),
            gone: Vec::new(),
            written: Instant::now(),
            since: since.unwrap_or_default(),
            changed: since.is_some() || newest.is_none_or(|d| d.broken),
            missed: 0,
            older: 0,
            named: Vec::new(),
        });
        let mut walk = self.walk(&desk)?;
        (out.last.online, out.last.links) = (walk.online, walk.links);
        self.show.phase(Phase::Sending);
        breaks::here("walked");
        let fresh = std::mem::take(&mut walk.fresh);
        self.pipe(|send| self.read_all(fresh, &desk, send, &old))?;
        self.sort_out(&walk, &desk, &old)?;
        let desk = desk.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
        out.last.missed = desk.named;
        if desk.changed {
            self.show.phase(Phase::Listing);
            let mut head = Head {
                format: list::FORMAT,
                backup: self.b.token.clone(),
                made,
                computer: platform::computer(),
                name: self.b.name.clone(),
                sources: self.b.sources(),
                new_files: desk.since.files,
                new_bytes: desk.since.bytes,
                gone: desk.since.gone,
                missed: desk.missed,
                older: desk.older,
                ..Head::default()
            };
            let mut names: HashSet<String> = dates.iter().map(|d| d.head.date.clone()).collect();
            names.extend(theirs.iter().cloned());
            head.date = date_name(made);
            for n in 2.. {
                if !names.contains(&head.date) {
                    break;
                }
                head.date = format!("{}-{n}", date_name(made));
            }
            self.write_list(&mut head)?;
            out.date = Some(head.date);
        }
        self.show.phase(Phase::Tidying);
        // The new date is there. What goes wrong now is no reason to call it failed.
        match self.tidy(&theirs) {
            Ok(note) if !note.is_empty() => out.last.note = note,
            Err(Trouble::Stopped) | Ok(_) => {}
            Err(e) => out.last.note = format!("Old dates could not be removed: {e}"),
        }
        Ok(out)
    }

    fn stopped(&self) -> bool {
        self.flow.is_over()
    }

    // The place

    /// Another backup, or none where there was one: then nothing is touched.
    fn is_ours(&self) -> Result<()> {
        let place = self.b.place.name();
        match patiently(self.flow, || about(self.store))? {
            Some(about) if about.backup == self.b.token => {}
            Some(_) => return Err(Trouble::Other(format!("Another backup is at {place}. Nothing was changed there."))),
            None => return Err(Trouble::Other(format!("The backup is not at {place} any more."))),
        }
        // Without it nobody could ever open the backup.
        match patiently(self.flow, || self.store.get("key.age", 64 << 10)) {
            Err(Trouble::Gone) => patiently(self.flow, || self.store.put("key.age", &self.b.key, self.flow)),
            other => other.map(drop),
        }
    }

    /// Brings to an end what was on its way when a run was interrupted. Gives the dates that somebody else has made there.
    fn settle(&self) -> Result<HashSet<String>> {
        let id = self.b.id;
        let mut there = patiently(self.flow, || dates_there(self.store))?;
        for date in self.notes.heads(id)? {
            match (there.remove(&date.head.date), date.there) {
                (true, false) => self.notes.date_arrived(id, &date.head.date)?,
                (true, true) => {}
                (false, _) => self.notes.drop_date(id, &date.head.date)?,
            }
        }
        let mut seen: HashMap<String, HashMap<String, u64>> = HashMap::new();
        for (n, name, size, way) in self.notes.packs(id)? {
            match way {
                Way::There => {}
                Way::Going => self.remove_pack(n, &name)?,
                Way::Sent => {
                    let folder = format!("packs/{}", &name[..2]);
                    if !seen.contains_key(&folder) {
                        let all = patiently(self.flow, || self.store.list(&folder))?;
                        seen.insert(folder.clone(), all.into_iter().collect());
                    }
                    match seen[&folder].get(&cut::place_of(&name)) {
                        Some(there) if *there == size => self.notes.arrived(n)?,
                        _ => self.remove_pack(n, &name)?,
                    }
                }
            }
        }
        Ok(there)
    }

    fn remove_pack(&self, n: u32, name: &str) -> Result<()> {
        patiently(self.flow, || self.store.remove(&cut::place_of(name)))?;
        Ok(self.notes.drop_pack(n)?)
    }

    /// Looks whether all packs are there. `alone`: nobody else writes here, so what nobody knows was left over and goes.
    fn look(&self, alone: bool) -> Result<usize> {
        let mut there: HashMap<String, u64> = patiently(self.flow, || self.store.list("packs"))?.into_iter().collect();
        let mut lost = HashSet::new();
        for (n, name, size, _) in self.notes.packs(self.b.id)? {
            if there.remove(&cut::place_of(&name)) != Some(size) {
                lost.insert(n);
            }
        }
        self.notes.lost(self.b.id, &lost)?;
        if alone {
            for name in there.keys() {
                patiently(self.flow, || self.store.remove(name))?;
            }
        }
        Ok(lost.len())
    }

    // What is here

    fn full(&self, root: usize, path: &str) -> Option<PathBuf> {
        let root = &self.b.roots[root];
        let rest = path.strip_prefix(&root.name)?.trim_start_matches('\\');
        let at = root.from.now()?;
        Some(if rest.is_empty() { at } else { at.join(platform::from_told(rest)) })
    }

    fn walk(&self, desk: &Mutex<Desk>) -> Result<Walk> {
        let mut walk = Walk::default();
        let leave = Leave::new(&self.b.wishes.leave_out);
        let mut here = 0;
        for (n, root) in self.b.roots.iter().enumerate() {
            let at = root.from.now().and_then(|at| Some((std::fs::symlink_metadata(long(&at)).ok()?, at)));
            let Some((meta, at)) = at else {
                let why = format!("{} is not there right now.", root.from.shown().display());
                walk.unread.insert(root.name.clone(), why);
                continue;
            };
            here += 1;
            if meta.is_dir() {
                self.walk_folder(n, &root.name, &at, &leave, &mut walk, desk)?;
            } else {
                self.one(n, root.name.clone(), &meta, &mut walk, desk)?;
            }
        }
        if here == 0 {
            return Err(Trouble::Away(walk.unread.into_values().next().unwrap_or_default()));
        }
        Ok(walk)
    }

    fn walk_folder(
        &self,
        n: usize,
        name: &str,
        at: &Path,
        leave: &Leave,
        walk: &mut Walk,
        desk: &Mutex<Desk>,
    ) -> Result<()> {
        let whole_drive = self.b.roots[n].from.rest.as_os_str().is_empty();
        let mut open = vec![(name.to_string(), at.to_path_buf())];
        while let Some((path, at)) = open.pop() {
            if self.stopped() {
                return Err(Trouble::Stopped);
            }
            let list = std::fs::read_dir(long(&at)).and_then(Iterator::collect::<io::Result<Vec<_>>>);
            let list = match list {
                Ok(list) => list,
                Err(e) => {
                    self.is_there(n)?;
                    if !(is_gone(&e) && path != name) {
                        walk.unread.insert(path, e.to_string());
                    }
                    continue;
                }
            };
            self.folder(&path, std::fs::symlink_metadata(long(&at)).ok(), desk)?;
            walk.seen.insert(number(&path));
            for entry in list {
                let file = entry.file_name();
                let shown = file.to_string_lossy();
                let of_system = whole_drive && path == name;
                let full = at.join(&file);
                if of_system && platform::OF_THE_SYSTEM.contains(&shown.to_lowercase().as_str()) || leave.takes(&full) {
                    continue;
                }
                let Some(told) = platform::told(Path::new(&file)) else {
                    self.missed(desk, format!("{path}\\{shown}"), "Its name cannot be written in a list.".into());
                    continue;
                };
                let path = format!("{path}\\{told}");
                let meta = match entry.metadata() {
                    Ok(meta) => meta,
                    Err(e) if is_gone(&e) => continue,
                    Err(e) => {
                        walk.unread.insert(path, e.to_string());
                        continue;
                    }
                };
                if platform::is_link(&meta) {
                    self.link(path, &full, &meta, walk, desk)?;
                } else if meta.is_dir() {
                    open.push((path, full));
                } else if meta.is_file() {
                    self.one(n, path, &meta, walk, desk)?;
                }
            }
        }
        Ok(())
    }

    fn folder(&self, path: &str, meta: Option<Metadata>, desk: &Mutex<Desk>) -> Result<()> {
        let known = self.notes.file(self.b.id, path)?;
        let looks = meta.map(|m| (platform::stamp(&m), platform::mode_of(&m)));
        let (stamp, mode) = looks.or(known.as_ref().map(|k| (k.stamp, k.mode))).unwrap_or((NO_STAMP, 0));
        let stamp = Stamp { size: 0, ..stamp };
        if known.as_ref().is_some_and(|k| k.folder && (k.stamp, k.mode) == (stamp, mode)) {
            return Ok(());
        }
        // Its time changes with everything in it. That alone is no reason for a new date.
        let new = known.is_none_or(|k| !k.folder);
        let known = Known { folder: true, sum: None, ..plain(path, stamp, mode) };
        self.write_down(desk, known, new.then(Since::default))
    }

    /// It is noted where it leads. Nobody goes there.
    fn link(&self, path: String, at: &Path, meta: &Metadata, walk: &mut Walk, desk: &Mutex<Desk>) -> Result<()> {
        let Some(link) = platform::leads_to(at) else {
            // Pipes and sockets are nothing that could be kept.
            walk.links += u64::from(meta.file_type().is_symlink());
            return Ok(());
        };
        self.show.files.fetch_add(1, Ordering::Relaxed);
        walk.seen.insert(number(&path));
        let known = self.notes.file(self.b.id, &path)?.filter(|k| !k.folder);
        if known.is_some_and(|k| k.link == link) {
            return Ok(());
        }
        let known = Known { link, ..plain(&path, Stamp { size: 0, ..platform::stamp(meta) }, 0) };
        self.write_down(desk, known, Some(Since { files: 1, ..Since::default() }))
    }

    /// A file as the walk finds it.
    fn one(&self, root: usize, path: String, meta: &Metadata, walk: &mut Walk, desk: &Mutex<Desk>) -> Result<()> {
        self.show.files.fetch_add(1, Ordering::Relaxed);
        let (stamp, mode) = (platform::stamp(meta), platform::mode_of(meta));
        let known = self.notes.file(self.b.id, &path)?.filter(|k| !k.folder && k.link.is_empty());
        let same = known.as_ref().is_some_and(|k| k.stamp.same_content(&stamp, false))
            && known.as_ref().is_some_and(|k| k.old.is_empty());
        if same && self.notes.has_all(self.b.id, &known.as_ref().map_or(Vec::new(), |k| k.parts.clone()))? {
            walk.seen.insert(number(&path));
            if let Some(known) = known.filter(|k| (k.stamp, k.mode) != (stamp, mode)) {
                self.write_down(desk, Known { stamp, mode, ..known }, None)?;
            }
            return Ok(());
        }
        if platform::is_online_only(stamp.attributes) && !self.b.wishes.online {
            walk.online += 1;
            if known.is_some() {
                walk.unread.insert(path, "It is only in the cloud.".into());
            }
            return Ok(());
        }
        walk.seen.insert(number(&path));
        self.show.all.fetch_add(stamp.size, Ordering::Relaxed);
        walk.fresh.push(Fresh { root, path });
        Ok(())
    }

    /// The drive of a source went away while it was read. That says nothing about its files.
    fn is_there(&self, root: usize) -> Result<()> {
        let root = &self.b.roots[root];
        let there = root.from.now().is_some_and(|at| std::fs::symlink_metadata(long(&at)).is_ok());
        if there {
            Ok(())
        } else {
            Err(Trouble::Away(format!("{} is not there any more.", root.from.shown().display())))
        }
    }

    fn missed(&self, desk: &Mutex<Desk>, path: String, why: String) {
        let mut desk = locked(desk);
        desk.missed += 1;
        if desk.named.len() < NAMED {
            desk.named.push((path, why));
        }
    }

    /// `since`: this is different from the last date.
    fn write_down(&self, desk: &Mutex<Desk>, known: Known, since: Option<Since>) -> Result<()> {
        let mut desk = locked(desk);
        if let Some(more) = since {
            let s = &mut desk.since;
            (s.files, s.bytes, desk.changed) = (s.files + more.files, s.bytes + more.bytes, true);
        }
        desk.batch.push(known);
        self.flush(&mut desk, false)
    }

    /// Something was deleted.
    fn is_away(&self, known: &Known, desk: &Mutex<Desk>) -> Result<()> {
        let mut desk = locked(desk);
        (desk.since.gone, desk.changed) = (desk.since.gone + u64::from(!known.folder), true);
        desk.gone.push(known.path.clone());
        self.flush(&mut desk, false)
    }

    /// Many are written at once, because every time the disk has to be waited for. If this run ends early, the next one knows
    /// from `since` that no date has all of it.
    fn flush(&self, desk: &mut Desk, now: bool) -> Result<()> {
        let many = desk.batch.len() + desk.gone.len();
        if many > 0 && (now || many >= 500 || desk.written.elapsed() > Duration::from_secs(1)) {
            let (put, drop) = (std::mem::take(&mut desk.batch), std::mem::take(&mut desk.gone));
            self.notes.write_files(self.b.id, &put, &drop, desk.changed.then_some(desk.since))?;
            desk.written = Instant::now();
        }
        Ok(())
    }

    // Reading and sending

    /// Lets something give packs, and sends them meanwhile. When it comes back all of them have arrived.
    fn pipe(&self, work: impl FnOnce(&Send) -> Result<()>) -> Result<()> {
        let (to, from) = sync_channel::<Sealed>(1);
        let (from, trouble) = (Mutex::new(from), Mutex::new(None::<Trouble>));
        let halt = AtomicBool::new(false);
        let done = std::thread::scope(|s| {
            for _ in 0..self.lines.max(1) {
                s.spawn(|| self.send_all(&from, &trouble, &halt));
            }
            let send = Send { run: self, to, halt: &halt, open: Mutex::default(), mine: Mutex::default() };
            work(&send).and_then(|()| send.end())
        });
        match trouble.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner) {
            Some(trouble) => Err(trouble),
            None => done,
        }
    }

    fn send_all(&self, from: &Mutex<Receiver<Sealed>>, trouble: &Mutex<Option<Trouble>>, halt: &AtomicBool) {
        loop {
            let next = locked(from).recv();
            let Ok(pack) = next else { return };
            // After a trouble the others are only taken, so that nobody waits for a place in the queue.
            if halt.load(Ordering::SeqCst) {
                continue;
            }
            if let Err(e) = self.send(&pack) {
                halt.store(true, Ordering::SeqCst);
                locked(trouble).get_or_insert(e);
            }
        }
    }

    fn send(&self, pack: &Sealed) -> Result<()> {
        let n = self.notes.going_out(self.b.id, &pack.name, pack.data.len() as u64, &pack.parts)?;
        breaks::here("pack noted");
        patiently(self.flow, || self.store.put(&cut::place_of(&pack.name), &pack.data, self.flow))?;
        breaks::here("pack sent");
        self.notes.arrived(n)?;
        breaks::here("pack there");
        Ok(())
    }

    fn read_all(&self, fresh: Vec<Fresh>, desk: &Mutex<Desk>, send: &Send, old: &str) -> Result<()> {
        let spins = self.b.roots.iter().any(|r| r.from.volume.spins == Some(true));
        let cores = std::thread::available_parallelism().map_or(2, usize::from);
        let threads = if spins { 1 } else { (cores / 2).clamp(1, 4).min(fresh.len()) };
        let (queue, trouble) = (Mutex::new(fresh.into_iter()), Mutex::new(Ok(())));
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    while !send.is_over() && locked(&trouble).is_ok() {
                        let Some(one) = locked(&queue).next() else { return };
                        if let Err(e) = self.take(&one, desk, send, old) {
                            let mut trouble = locked(&trouble);
                            if trouble.is_ok() {
                                *trouble = Err(e);
                            }
                        }
                    }
                });
            }
        });
        self.flush(&mut locked(desk), true)?;
        trouble.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner)?;
        if send.is_over() { Err(Trouble::Stopped) } else { Ok(()) }
    }

    fn take(&self, one: &Fresh, desk: &Mutex<Desk>, send: &Send, old: &str) -> Result<()> {
        locked(&self.show.name).clone_from(&one.path);
        let id = self.b.id;
        match self.read(one, send)? {
            Got::File(new) => {
                let before = self.notes.file(id, &one.path)?;
                let same =
                    before.is_some_and(|b| !b.folder && b.link.is_empty() && b.sum == new.sum && b.old.is_empty());
                let more = Since { files: 1, bytes: new.stamp.size, gone: 0 };
                self.write_down(desk, *new, (!same).then_some(more))
            }
            Got::Gone => {
                self.is_there(one.root)?;
                self.notes.file(id, &one.path)?.map_or(Ok(()), |known| self.is_away(&known, desk))
            }
            Got::Not(why) => {
                self.is_there(one.root)?;
                self.keep_old(&one.path, why, desk, old)
            }
        }
    }

    /// It cannot be read right now. The version from before stays, if there is one.
    fn keep_old(&self, path: &str, why: String, desk: &Mutex<Desk>, old: &str) -> Result<()> {
        let known = self.notes.file(self.b.id, path)?.filter(|k| !k.folder);
        self.missed(desk, path.into(), why);
        match known {
            Some(k) if self.notes.has_all(self.b.id, &k.parts)? => {
                {
                    let mut desk = locked(desk);
                    (desk.missed, desk.older) = (desk.missed - 1, desk.older + 1);
                }
                if k.old.is_empty() { self.write_down(desk, Known { old: old.into(), ..k }, None) } else { Ok(()) }
            }
            Some(k) => self.is_away(&k, desk),
            None => Ok(()),
        }
    }

    fn read(&self, one: &Fresh, send: &Send) -> Result<Got> {
        for _ in 0..3 {
            let Some(full) = self.full(one.root, &one.path) else { return Ok(Got::Gone) };
            let (before, mode) = match std::fs::symlink_metadata(long(&full)) {
                Ok(meta) => (platform::stamp(&meta), platform::mode_of(&meta)),
                Err(e) if is_gone(&e) => return Ok(Got::Gone),
                Err(e) => return Ok(Got::Not(e.to_string())),
            };
            let file = match platform::open_source(&full, platform::Way::Usual, false) {
                Ok(file) => file,
                Err(e) if is_gone(&e) => return Ok(Got::Gone),
                Err(e) => return Ok(Got::Not(e.to_string())),
            };
            let (mut whole, mut sums, mut size) = (blake3::Hasher::new(), Vec::new(), 0u64);
            let read = Counted { file, show: self.show, send };
            let done = cut::parts::<Stop>(read, before.size, |part| {
                let sum = *blake3::hash(part).as_bytes();
                whole.update(part);
                size += part.len() as u64;
                sums.push(sum);
                send.part(sum, part).map_err(Stop::Run)
            });
            match done {
                Ok(()) => {}
                Err(Stop::Run(trouble)) => return Err(trouble),
                Err(Stop::File(_)) if send.is_over() => return Err(Trouble::Stopped),
                Err(Stop::File(e)) => return Ok(Got::Not(e.to_string())),
            }
            let after = platform::look(&full);
            if size == before.size && after.is_ok_and(|a| a.size == before.size && a.modified == before.modified) {
                let sum = Some(*whole.finalize().as_bytes());
                return Ok(Got::File(Box::new(Known { sum, parts: sums, ..plain(&one.path, before, mode) })));
            }
        }
        Ok(Got::Not("It was changed again and again while it was read.".into()))
    }

    /// What was there at the last run and was not seen now.
    fn sort_out(&self, walk: &Walk, desk: &Mutex<Desk>, old: &str) -> Result<()> {
        // A folder of which nothing is known yet is only named.
        for (path, why) in &walk.unread {
            if self.notes.file(self.b.id, path)?.is_none() {
                self.missed(desk, path.clone(), why.clone());
            }
        }
        let mut last: Option<String> = None;
        loop {
            let page = self.notes.files_after(self.b.id, last.as_deref(), 2000)?;
            let Some(end) = page.last() else { return self.flush(&mut locked(desk), true) };
            last = Some(end.path.clone());
            for known in page.iter().filter(|k| !walk.seen.contains(&number(&k.path))) {
                if self.stopped() {
                    return Err(Trouble::Stopped);
                }
                let ends = known.path.match_indices('\\').map(|(at, _)| at).chain([known.path.len()]);
                match ends.filter_map(|at| walk.unread.get(&known.path[..at])).next() {
                    Some(_) if known.folder => {}
                    Some(why) => self.keep_old(&known.path, why.clone(), desk, old)?,
                    None => self.is_away(known, desk)?,
                }
            }
        }
    }

    // The list and the date

    fn write_list(&self, head: &mut Head) -> Result<()> {
        let id = self.b.id;
        let mut sums = Vec::new();
        let mut lines = Lines {
            run: self,
            last: None,
            line: Vec::new(),
            at: 0,
            packs: HashSet::new(),
            head,
            whole: blake3::Hasher::new(),
            trouble: None,
        };
        self.pipe(|send| {
            let done = cut::parts::<Stop>(&mut lines, u64::MAX, |part| {
                let sum = *blake3::hash(part).as_bytes();
                sums.push(sum);
                send.part(sum, part).map_err(Stop::Run)
            });
            match (lines.trouble.take(), done) {
                (Some(trouble), _) | (None, Err(Stop::Run(trouble))) => Err(trouble),
                (None, Err(Stop::File(e))) => Err(Trouble::Other(e.to_string())),
                (None, Ok(())) => Ok(()),
            }
        })?;
        let (mut packs, sum) = (lines.packs, hex(lines.whole.finalize().as_bytes()));
        let spots =
            self.notes.spots(id, &sums)?.ok_or_else(|| Trouble::Other("A part of the list is not there.".into()))?;
        head.sum = sum;
        head.parts = spots.iter().zip(&sums).map(|((_, pack, spot), sum)| Part::new(pack, *spot, sum)).collect();
        packs.extend(spots.iter().map(|s| s.0));
        let mut packs: Vec<u32> = packs.into_iter().collect();
        packs.sort_unstable();
        breaks::here("list there");
        let file = self.lock.seal(&head.write(&self.marker))?;
        // Known before it goes, so that it is never taken for one that somebody else has made.
        self.notes.put_date(id, &Dated { head: head.clone(), pinned: false, there: false, broken: false, packs })?;
        breaks::here("date noted");
        patiently(self.flow, || self.store.put(&date_file(&head.date), &file, self.flow))?;
        breaks::here("date sent");
        self.notes.date_arrived(id, &head.date)?;
        breaks::here("date there");
        Ok(())
    }

    /// Old dates go, and then the packs that no date needs. Something to tell comes back.
    fn tidy(&self, theirs: &HashSet<String>) -> Result<String> {
        if !theirs.is_empty() {
            return Ok("Another computer has made dates in this backup as well, so no old ones are removed.".into());
        }
        let dates = self.notes.heads(self.b.id)?;
        let times: Vec<platform::Local> = dates.iter().map(|d| platform::local(d.head.made)).collect();
        let stays = self.b.wishes.keep.stays(&times);
        let old = dates.iter().zip(stays).filter(|(d, stays)| !stays && !d.pinned).map(|(d, _)| d.head.date.clone());
        // The oldest first.
        let old: Vec<String> = old.rev().collect();
        self.remove(&old, |_| true)?;
        Ok(String::new())
    }

    /// Removes dates, and the packs that only they needed. `also`: whether a pack that no date needs goes as well.
    pub fn remove(&self, dates: &[String], also: impl Fn(u32) -> bool) -> Result<()> {
        let id = self.b.id;
        let before: HashSet<u32> = self.notes.needless(id)?.into_iter().filter(|n| !also(*n)).collect();
        for date in dates {
            patiently(self.flow, || self.store.remove(&date_file(date)))?;
            breaks::here("date removed");
            self.notes.drop_date(id, date)?;
        }
        let needless: Vec<u32> = self.notes.needless(id)?.into_iter().filter(|n| !before.contains(n)).collect();
        let names: HashMap<u32, String> = self.notes.packs(id)?.into_iter().map(|p| (p.0, p.1)).collect();
        for some in needless.chunks(500) {
            self.notes.may_go(some)?;
            for n in some {
                if self.stopped() {
                    return Err(Trouble::Stopped);
                }
                self.remove_pack(*n, &names[n])?;
                breaks::here("pack removed");
            }
        }
        Ok(())
    }
}

/// A file of which only this is known so far.
fn plain(path: &str, stamp: Stamp, mode: u32) -> Known {
    let (path, sum) = (path.into(), Some(*blake3::hash(b"").as_bytes()));
    Known { path, folder: false, stamp, sum, parts: Vec::new(), mode, link: String::new(), old: String::new() }
}

const NO_STAMP: Stamp = Stamp { size: 0, modified: 0, created: 0, attributes: 16 };

/// Why a file is not read to its end.
enum Stop {
    File(io::Error),
    /// The whole run has to end.
    Run(Trouble),
}

impl From<io::Error> for Stop {
    fn from(e: io::Error) -> Stop {
        Stop::File(e)
    }
}

/// Takes parts from several readers and makes packs of them.
struct Send<'a> {
    run: &'a Run<'a>,
    to: SyncSender<Sealed>,
    halt: &'a AtomicBool,
    open: Mutex<Pack>,
    /// Parts of this run. Until their pack is noted nobody else knows of them.
    mine: Mutex<HashSet<Sum>>,
}

impl Send<'_> {
    fn is_over(&self) -> bool {
        self.halt.load(Ordering::SeqCst) || self.run.stopped()
    }

    fn part(&self, sum: Sum, data: &[u8]) -> Result<()> {
        if self.is_over() {
            return Err(Trouble::Stopped);
        }
        if !locked(&self.mine).insert(sum) || self.run.notes.has(self.run.b.id, &sum)? {
            return Ok(());
        }
        let small = cut::squeeze(data).map_err(|e| Trouble::Other(e.to_string()))?;
        let full = {
            let mut open = locked(&self.open);
            open.add(sum, &small, data.len());
            if open.is_full() { std::mem::take(&mut *open) } else { return Ok(()) }
        };
        self.give(full)
    }

    fn give(&self, pack: Pack) -> Result<()> {
        // Whoever takes them only ends after this one, so an error means that it is over.
        self.to.send(pack.seal(&self.run.lock)?).map_err(|_| Trouble::Stopped)
    }

    fn end(self) -> Result<()> {
        let last = std::mem::take(&mut *locked(&self.open));
        if last.is_empty() { Ok(()) } else { self.give(last) }
    }
}

/// Reads a file and counts it.
struct Counted<'a> {
    file: std::fs::File,
    show: &'a Show,
    send: &'a Send<'a>,
}

impl Read for Counted<'_> {
    fn read(&mut self, room: &mut [u8]) -> io::Result<usize> {
        if self.send.is_over() {
            return Err(io::Error::other("stopped"));
        }
        let most = room.len().min(1 << 20);
        let n = self.file.read(&mut room[..most])?;
        self.show.done.fetch_add(n as u64, Ordering::Relaxed);
        Ok(n)
    }
}

/// The lines of the list, written while they are read.
struct Lines<'a> {
    run: &'a Run<'a>,
    last: Option<String>,
    line: Vec<u8>,
    at: usize,
    packs: HashSet<u32>,
    head: &'a mut Head,
    whole: blake3::Hasher,
    trouble: Option<Trouble>,
}

impl Lines<'_> {
    fn more(&mut self) -> Result<()> {
        let (id, notes) = (self.run.b.id, self.run.notes);
        self.line.clear();
        self.at = 0;
        let page = notes.files_after(id, self.last.as_deref(), 1000)?;
        let Some(end) = page.last() else { return Ok(()) };
        self.last = Some(end.path.clone());
        for known in &page {
            let Some(spots) = notes.spots(id, &known.parts)? else {
                // It is read again at the next run.
                notes.write_files(id, &[], std::slice::from_ref(&known.path), None)?;
                return Err(Trouble::Other(format!("A part of {} is not there. The next run sends it.", known.path)));
            };
            self.packs.extend(spots.iter().map(|s| s.0));
            let parts =
                spots.iter().zip(&known.parts).map(|((_, pack, spot), sum)| Part::new(pack, *spot, sum)).collect();
            self.line.extend(list::line(known, parts));
            if !known.folder {
                (self.head.files, self.head.bytes) = (self.head.files + 1, self.head.bytes + known.stamp.size);
            }
        }
        self.whole.update(&self.line);
        self.head.size += self.line.len() as u64;
        Ok(())
    }
}

impl Read for Lines<'_> {
    fn read(&mut self, room: &mut [u8]) -> io::Result<usize> {
        if self.at == self.line.len()
            && let Err(e) = self.more()
        {
            self.trouble = Some(e);
            return Err(io::Error::other("the list cannot be written"));
        }
        let n = room.len().min(self.line.len() - self.at);
        room[..n].copy_from_slice(&self.line[self.at..self.at + n]);
        self.at += n;
        Ok(n)
    }
}

/// For whoever only wants to know how much there is.
pub fn count(roots: &[Root], leave_out: &[String], stop: &AtomicBool, files: &AtomicU64, bytes: &AtomicU64) -> u64 {
    let leave = Leave::new(leave_out);
    let mut online = 0;
    for root in roots {
        let Some(at) = root.from.now() else { continue };
        let top = root.from.rest.as_os_str().is_empty().then(|| at.clone());
        let mut open = vec![at];
        while let Some(at) = open.pop().filter(|_| !stop.load(Ordering::Relaxed)) {
            let Ok(meta) = std::fs::symlink_metadata(long(&at)) else { continue };
            let stamp = platform::stamp(&meta);
            if platform::is_link(&meta) {
                continue;
            } else if meta.is_file() {
                if platform::is_online_only(stamp.attributes) {
                    online += 1;
                    continue;
                }
                files.fetch_add(1, Ordering::Relaxed);
                bytes.fetch_add(stamp.size, Ordering::Relaxed);
                continue;
            }
            for entry in std::fs::read_dir(long(&at)).into_iter().flatten().flatten() {
                let (name, full) = (entry.file_name().to_string_lossy().to_lowercase(), at.join(entry.file_name()));
                let of_system = top.as_ref() == Some(&at) && platform::OF_THE_SYSTEM.contains(&name.as_str());
                if !of_system && !leave.takes(&full) {
                    open.push(full);
                }
            }
        }
    }
    online
}
