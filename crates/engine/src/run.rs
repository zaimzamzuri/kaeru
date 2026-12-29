//! Does one job, from looking for its files to the last of them. It can end at any moment and begin again: what is in the
//! notes and what is on the disk together say what is left.

mod backup;

use crate::breaks;
use crate::check::{hex, unhex};
use crate::copy::{self, BLOCK, Buffers, Control, Flow, SEGMENT, Side, Sum, Task, Trouble, Wish};
use crate::leave::Leave;
use crate::model::*;
use crate::scan::{Against, Scan, decide};
use crate::store::Store;
use platform::{Kind, STEP, Stamp, Way, long, look};
use serde::Serialize;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, Instant};

/// Files up to this size are copied in groups: their data at once, then their names at once.
const SMALL: u64 = 4 << 20;
const GROUP: usize = 64;
const GROUP_BYTES: u64 = 64 << 20;

/// How it ended, or why it cannot go on now.
#[derive(Debug, PartialEq, Eq)]
pub enum End {
    Done,
    /// Some files did not work.
    Problems,
    Questions,
    Stopped,
    /// This drive is gone.
    Device(String),
    /// So many bytes are missing on the target.
    Space(u64),
    Broken(String),
}

impl From<String> for End {
    fn from(why: String) -> End {
        End::Broken(why)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Phase {
    Looking,
    Copying,
    Checking,
    /// A backup is put together: what did not change gets its name in the new date.
    Arranging,
}

/// The file that is being worked on.
#[derive(Debug, Clone, Serialize)]
pub struct Now {
    pub name: String,
    pub size: u64,
    pub at: u64,
    pub phase: Phase,
}

/// A job at work, as others can see it.
pub struct Live {
    pub control: Control,
    pub tally: Mutex<Tally>,
    pub now: Mutex<Option<Now>>,
    /// Bytes given to the target since it began.
    pub written: AtomicU64,
    /// Bytes that an interruption did not cost.
    pub kept: AtomicU64,
}

impl Live {
    pub fn new(tally: Tally, kept: u64, limit: u32) -> Live {
        let control = Control::default();
        control.limit.store(u64::from(limit) << 20, Ordering::Relaxed);
        Live {
            control,
            tally: Mutex::new(tally),
            now: Mutex::new(None),
            written: AtomicU64::new(0),
            kept: AtomicU64::new(kept),
        }
    }
    fn at(&self, at: u64) {
        if let Some(now) = self.now.lock().unwrap().as_mut() {
            now.at = at;
        }
    }
    fn show(&self, name: &str, size: u64, phase: Phase) {
        *self.now.lock().unwrap() = Some(Now { name: name.into(), size, at: 0, phase });
    }
}

/// What an error of the system means for the job.
#[derive(Debug)]
enum Fate {
    Lost(Side),
    Full,
    Note(Note, Option<String>),
}

fn note(note: Note) -> Fate {
    Fate::Note(note, None)
}

fn is(e: &io::Error, codes: &[i32]) -> bool {
    e.raw_os_error().is_some_and(|c| codes.contains(&c))
}

/// Direct reading or writing does not work on this drive.
pub fn no_direct(e: &io::Error) -> bool {
    is(e, &[87, 50])
}

/// Opens a file to read all of it. Somebody else may be writing to it: then it is read all the same.
pub fn open_to_read(path: &Path, way: Way) -> io::Result<(File, Way)> {
    let open = |way| match platform::open_source(path, way, true) {
        Err(e) if is(&e, &[32]) => platform::open_source(path, way, false),
        other => other,
    };
    match open(way) {
        Err(e) if way == Way::Direct && no_direct(&e) => open(Way::Usual).map(|f| (f, Way::Usual)),
        other => other.map(|f| (f, way)),
    }
}

/// What an error of Windows means for people. None: the target is full.
pub fn known(side: Side, e: &io::Error) -> Option<Note> {
    Some(match e.raw_os_error().unwrap_or(0) {
        112 | 39 | 1295 if side == Side::Target => return None,
        32 | 33 => Note::Busy,
        5 | 19 | 1314 | 1920 => Note::Denied,
        2 | 3 if side == Side::Source => Note::Missing,
        // The folder is there and the file cannot be made: that is how Windows' own protection looks from inside.
        2 => Note::Protected,
        123 | 161 | 206 | 1113 => Note::Name,
        223 => Note::TooBig,
        358..=404 => Note::Online,
        23 | 27 | 31 | 483 | 1117 if side == Side::Source => Note::Unreadable,
        23 | 27 | 29 | 31 | 483 | 1117 => Note::Damaged,
        _ => Note::Other,
    })
}

/// The way in which a drive that was pulled out answers.
const GONE: [i32; 20] = [3, 6, 21, 22, 31, 51, 53, 55, 59, 64, 67, 121, 433, 1006, 1117, 1167, 1231, 1232, 1617, 2404];

/// What an extra stream says is seldom more than a line. Larger ones than this are not copied.
const MOST_EXTRA: u64 = 64 << 20;

/// The stream that says that something came from the internet.
const MARK: &str = ":Zone.Identifier";

/// A copy of a small file that is whole, but has no name yet.
struct Ready {
    data: Vec<u8>,
    extra: Vec<(String, Vec<u8>)>,
    stamp: Stamp,
    source_key: String,
    file: Option<File>,
    part_key: String,
    sum: Option<Sum>,
}

struct Slot {
    item: Item,
    ready: Option<Ready>,
    fate: Option<Fate>,
}

/// Does the same with all of them, some at a time.
fn side_by_side<T: Send>(workers: usize, list: &mut [T], work: impl Fn(&mut T) + Sync) {
    if workers < 2 || list.len() < 2 {
        return list.iter_mut().for_each(work);
    }
    let next = Mutex::new(list.iter_mut());
    std::thread::scope(|threads| {
        for _ in 0..workers {
            threads.spawn(|| {
                loop {
                    let one = next.lock().unwrap().next();
                    let Some(one) = one else { return };
                    work(one);
                }
            });
        }
    });
}

/// "film (2).mkv", the first of these that is free.
pub fn free_name(taken: &Path) -> PathBuf {
    let stem = taken.file_stem().unwrap_or_default().to_string_lossy().into_owned();
    let ending = taken.extension().map(|e| format!(".{}", e.to_string_lossy())).unwrap_or_default();
    (2..)
        .map(|n| taken.with_file_name(format!("{stem} ({n}){ending}")))
        .find(|p| look(p).is_err_and(|e| e.kind() == io::ErrorKind::NotFound))
        .unwrap_or_else(|| taken.into())
}

pub struct Runner<'a> {
    store: &'a Store,
    live: &'a Live,
    job: Job,
    target: PathBuf,
    roots: Vec<PathBuf>,
    memory: usize,
    direct: bool,
    buffers: Buffers,
    /// Only of a backup and a restore.
    shelf: Option<backup::Shelving>,
    /// Folders that are there for certain.
    made: HashSet<PathBuf>,
}

/// How a large file ended.
enum Large {
    Settled,
    /// The original changed, or something was wrong with the copy: from the beginning.
    Again(Note),
}

impl<'a> Runner<'a> {
    /// `memory`: how much of it the buffers may take.
    pub fn new(store: &'a Store, live: &'a Live, job: Job, memory: usize) -> Result<Runner<'a>, End> {
        let gone = |place: &Place| End::Device(place.drive());
        let target = job.target.now().ok_or_else(|| gone(&job.target))?;
        let roots =
            job.roots.iter().map(|r| r.from.now().ok_or_else(|| gone(&r.from))).collect::<Result<Vec<_>, End>>()?;
        let shelf = backup::Shelving::of(&job, &target, &roots);
        let (buffers, made) = (Buffers::default(), HashSet::new());
        Ok(Runner { store, live, job, target, roots, memory, direct: true, buffers, shelf, made })
    }

    pub fn run(mut self) -> End {
        let end = self.work().unwrap_or_else(|end| end);
        *self.live.now.lock().unwrap() = None;
        end
    }

    fn work(&mut self) -> Result<End, End> {
        if self.shelf.is_some() && !self.begin_with_backup()? {
            return Ok(End::Done);
        }
        if !self.job.scanned {
            let now = |name: &str| self.live.show(name, 0, Phase::Looking);
            let mut scan = Scan::new(self.store, &self.job, &self.target, &self.live.control, &self.live.tally, &now);
            let base = self.shelf.as_ref().and_then(|s| s.base.as_deref());
            let whole = match (self.job.work, base) {
                (Work::Restore, Some(base)) => scan.take_out(base)?,
                (Work::Restore, None) => return Err(End::Broken("This date is not there any more.".into())),
                (Work::Backup, base) => {
                    scan.against = Some(Against::new(base, Leave::new(&self.job.plan.leave_out)));
                    scan.run(&self.roots)?
                }
                _ => scan.run(&self.roots)?,
            };
            if !whole {
                return Ok(End::Stopped);
            }
            self.job.scanned = true;
            breaks::here("scanned");
        }
        std::fs::create_dir_all(long(&self.target)).map_err(|e| match self.judge(Side::Target, None, &e) {
            Fate::Lost(side) => self.lost(side, None),
            Fate::Full => End::Space(1),
            Fate::Note(note, _) => End::Broken(format!("The target folder cannot be made. {}", note.explain())),
        })?;
        self.look_after_named()?;
        let mut whole = false;
        for _ in 0..4 {
            self.has_room()?;
            for round in 0..3 {
                self.all_waiting()?;
                // Files that another program had open get a second and a third chance.
                if self.live.tally.lock().unwrap().busy.files == 0 || round == 2 {
                    break;
                }
                if !self.live.control.sleep(Duration::from_secs(4)) {
                    return Ok(End::Stopped);
                }
                self.store.turn(self.job.id, ItemState::Busy, ItemState::Waiting, None, &[])?;
                *self.live.tally.lock().unwrap() = self.store.tally(self.job.id)?;
            }
            if self.job.work != Work::Backup {
                self.tidy_folders()?;
                whole = true;
            } else {
                // No: something of the last date was not there any more, and has to be copied after all.
                whole = self.put_together()?;
            }
            if whole {
                break;
            }
        }
        if !whole {
            return Err(End::Broken("Something takes files out of the new backup while it is made.".into()));
        }
        let tally = self.live.tally.lock().unwrap();
        Ok(if tally.question.files > 0 {
            End::Questions
        } else if tally.busy.files + tally.failed.files > 0 {
            End::Problems
        } else {
            End::Done
        })
    }

    fn all_waiting(&mut self) -> Result<(), End> {
        loop {
            let list = self.store.next(self.job.id, 256)?;
            if list.is_empty() {
                return Ok(());
            }
            let mut group: Vec<Item> = Vec::new();
            for mut item in list {
                let small = item.kind == ItemKind::File && item.stamp.size <= SMALL && !self.same_drive(&item);
                if !small || group.len() == GROUP || group.iter().map(|i| i.stamp.size).sum::<u64>() > GROUP_BYTES {
                    self.group(std::mem::take(&mut group))?;
                }
                if self.live.control.stopped() {
                    return Err(End::Stopped);
                }
                if self.shelf.is_some() && item.kind == ItemKind::File {
                    self.make_way(&item)?;
                }
                match item.kind {
                    ItemKind::Folder => self.folder(&mut item)?,
                    _ if self.same_drive(&item) => self.rename(&mut item)?,
                    _ if small => group.push(item),
                    _ => self.large(&mut item)?,
                }
            }
            self.group(group)?;
        }
    }

    // Where things are

    fn from(&self, item: &Item) -> PathBuf {
        let root = &self.roots[item.root];
        if let (Work::Restore, Some(origin)) = (self.job.work, &item.origin) {
            return root.join(origin);
        }
        if item.path.is_empty() { root.clone() } else { root.join(&item.path) }
    }

    fn to(&self, item: &Item) -> PathBuf {
        let root = self.target.join(&self.job.roots[item.root].name);
        if item.path.is_empty() { root } else { root.join(&item.path) }
    }

    /// The unfinished copy is beside the place where it belongs, so that its name can be given in one step.
    fn part(&self, item: &Item) -> PathBuf {
        self.to(item).with_file_name(format!(".{}-{}.kaeru", self.job.token, item.id))
    }

    fn name(&self, item: &Item) -> String {
        if item.path.is_empty() { self.job.roots[item.root].name.clone() } else { item.path.clone() }
    }

    fn same_drive(&self, item: &Item) -> bool {
        self.job.work == Work::Move && self.job.roots[item.root].from.volume.id == self.job.target.volume.id
    }

    fn coarse(&self, item: &Item) -> bool {
        self.job.target.volume.coarse_times() || self.job.roots[item.root].from.volume.coarse_times()
    }

    /// Every copy is read again before its original goes.
    fn verifies(&self) -> bool {
        self.job.options.verify || self.job.work != Work::Copy
    }

    /// What the copy is to look like. A file in a backup may be there with other times: its list knows the right ones.
    fn like(&self, item: &Item, source: Stamp) -> Stamp {
        if self.job.work == Work::Restore { Stamp { size: source.size, ..item.stamp } } else { source }
    }

    fn flow(&self, item: &Item) -> Flow {
        let (from, to) = (&self.job.roots[item.root].from.volume, &self.job.target.volume);
        let way = |v: &platform::Volume| if self.direct && v.kind != Kind::Network { Way::Direct } else { Way::Usual };
        let one_head =
            from.disks.iter().any(|d| to.disks.contains(d)) && (from.spins != Some(false) || to.spins != Some(false));
        // One head that goes back and forth: seldom, and with a lot each time.
        let buffers = if one_head { self.memory.max(128 << 20) } else { self.memory } / BLOCK;
        Flow { from: way(from), to: way(to), buffers: buffers.clamp(2, 64), turns: one_head }
    }

    fn workers(&self) -> usize {
        let quick = |v: &platform::Volume| v.spins == Some(false) || v.kind == Kind::Network;
        if quick(&self.job.target.volume) && self.job.roots.iter().all(|r| quick(&r.from.volume)) { 8 } else { 1 }
    }

    // What went wrong

    fn place(&self, side: Side, item: Option<&Item>) -> &Place {
        match (side, item) {
            (Side::Source, Some(item)) => &self.job.roots[item.root].from,
            (Side::Source, None) => &self.job.roots[0].from,
            (Side::Target, _) => &self.job.target,
        }
    }

    fn lost(&self, side: Side, item: Option<&Item>) -> End {
        End::Device(self.place(side, item).drive())
    }

    fn judge(&self, side: Side, item: Option<&Item>, e: &io::Error) -> Fate {
        let place = self.place(side, item);
        if place.now().is_none() {
            return Fate::Lost(side);
        }
        if is(e, &GONE) {
            // Windows needs a moment until it knows that a drive was pulled out.
            for _ in 0..8 {
                std::thread::sleep(Duration::from_millis(250));
                if place.now().is_none() {
                    return Fate::Lost(side);
                }
            }
        }
        known(side, e).map_or(Fate::Full, |known| Fate::Note(known, Some(e.to_string())))
    }

    /// Writes down what became of a file. A drive that is gone or full ends the job for now instead, and the file waits.
    fn meet_fate(&self, item: &mut Item, fate: Fate) -> Result<(), End> {
        match fate {
            Fate::Lost(side) => Err(self.lost(side, Some(item))),
            Fate::Full => Err(End::Space(item.stamp.size.saturating_sub(item.durable).max(1))),
            Fate::Note(note, detail) => {
                (item.note, item.detail) = (Some(note), detail);
                self.settle(item, if note == Note::Busy { ItemState::Busy } else { ItemState::Failed })
            }
        }
    }

    fn went_wrong(&self, item: &mut Item, side: Side, e: &io::Error) -> Result<(), End> {
        let fate = self.judge(side, Some(item), e);
        self.meet_fate(item, fate)
    }

    fn settle(&self, item: &mut Item, state: ItemState) -> Result<(), End> {
        let was = item.state;
        item.state = state;
        if matches!(state, ItemState::Failed | ItemState::Skipped | ItemState::Same) && item.kind == ItemKind::File {
            // What cannot be finished does not stay behind.
            let part = self.part(item);
            if look(&part).is_ok() {
                let _ = platform::unlock(&part);
                let _ = std::fs::remove_file(long(&part));
            }
            item.durable = 0;
        }
        self.store.save(&[item])?;
        if item.kind != ItemKind::Folder {
            self.live.tally.lock().unwrap().shift((was, item.stamp.size), (state, item.stamp.size));
        } else if state == ItemState::Failed {
            self.live.tally.lock().unwrap().found(state, 0);
        }
        Ok(())
    }

    // The beginning

    /// The program ended in the middle of giving names. The files themselves say how far it came.
    fn look_after_named(&mut self) -> Result<(), End> {
        loop {
            let list = self.store.in_state(self.job.id, ItemState::Committing, 0, 256)?;
            if list.is_empty() {
                break;
            }
            for mut item in list {
                let last = self.to(&item).with_file_name(item.last.clone().unwrap_or_default());
                let named =
                    item.last.is_some() && platform::key_of(&last).ok() == item.part_key && item.part_key.is_some();
                if named && self.same_drive(&item) {
                    self.settle(&mut item, ItemState::Done)?;
                } else if named {
                    self.after_name(&mut item)?;
                } else {
                    // Its copy is there still, or it is made again.
                    self.settle(&mut item, ItemState::Waiting)?;
                }
            }
        }
        loop {
            let list = self.store.in_state(self.job.id, ItemState::Removing, 0, 256)?;
            if list.is_empty() {
                return Ok(());
            }
            for mut item in list {
                self.remove_original(&mut item)?;
            }
        }
    }

    fn has_room(&self) -> Result<(), End> {
        if self.job.work == Work::Move && self.job.roots.iter().any(|r| r.from.volume.id == self.job.target.volume.id) {
            return Ok(());
        }
        let begun: u64 =
            self.store.in_state(self.job.id, ItemState::Copying, 0, 1_000)?.iter().map(|i| i.durable).sum();
        let need = self.live.tally.lock().unwrap().left.bytes.saturating_sub(begun);
        let free = platform::free_space(&self.target).unwrap_or(u64::MAX);
        if need > free { Err(End::Space(need - free)) } else { Ok(()) }
    }

    fn folder(&self, item: &mut Item) -> Result<(), End> {
        let to = self.to(item);
        // `last` remembers that it is ours, so that it gets the times of its original in the end.
        let new = look(&to).is_err();
        match std::fs::create_dir_all(long(&to)) {
            Ok(()) => {
                item.last = new.then(|| "made".into());
                self.settle(item, ItemState::Done)
            }
            Err(e) if e.kind() == io::ErrorKind::AlreadyExists => self.meet_fate(item, note(Note::There)),
            Err(e) => self.went_wrong(item, Side::Target, &e),
        }
    }

    // One large file

    fn large(&mut self, item: &mut Item) -> Result<(), End> {
        let mut why = Note::Changing;
        for _ in 0..3 {
            match self.large_once(item)? {
                Large::Settled => return Ok(()),
                Large::Again(note) => {
                    why = note;
                    self.tell(
                        "again",
                        &format!(
                            "{}: {} It starts again.",
                            self.name(item),
                            match note {
                                Note::Damaged => "what the drive gave back was not what was written.",
                                _ => "the original changed while it was copied.",
                            }
                        ),
                    )?;
                    self.start_over(item)?;
                }
            }
        }
        self.meet_fate(item, note(why))
    }

    fn tell(&self, kind: &str, text: &str) -> Result<(), End> {
        Ok(self.store.tell(self.job.id, kind, text)?)
    }

    fn start_over(&self, item: &mut Item) -> Result<(), End> {
        item.durable = 0;
        self.store.forget_sums(item.id)?;
        Ok(self.store.save(&[item])?)
    }

    /// The end of what is on the disk already is read once more. Then the rest of it can be believed.
    fn can_go_on(&mut self, item: &Item, part: &Path) -> Result<bool, End> {
        let sums = self.store.sums(item.id)?;
        let from = item.durable.saturating_sub(1) / SEGMENT * SEGMENT;
        let from = from.saturating_sub(SEGMENT);
        let _ = platform::unlock(part);
        let Ok(file) =
            platform::open_source(part, Way::Direct, false).or_else(|_| platform::open_source(part, Way::Usual, false))
        else {
            return Ok(false);
        };
        let long_enough = file.metadata().is_ok_and(|m| m.len() >= item.durable);
        if !long_enough {
            return Ok(false);
        }
        self.live.show(&self.name(item), item.stamp.size, Phase::Checking);
        let read = |n| sums.get(&n).copied();
        match copy::check(
            &file,
            Way::Direct,
            (from, item.durable),
            &read,
            &mut self.buffers,
            &self.live.control,
            &|_| {},
        ) {
            Ok(fine) => Ok(fine),
            Err(Trouble::Stopped) => Err(End::Stopped),
            Err(_) => Ok(false),
        }
    }

    fn large_once(&mut self, item: &mut Item) -> Result<Large, End> {
        let (from, to, part) = (self.from(item), self.to(item), self.part(item));
        let settled = |end: Result<(), End>| end.map(|()| Large::Settled);
        if item.decision.is_none()
            && let Ok(there) = look(&to)
            && !self.may_go_on(item, &there)?
        {
            return Ok(Large::Settled);
        }
        if platform::is_online_only(look(&from).map_or(0, |s| s.attributes)) && !self.job.options.online {
            return settled(self.meet_fate(item, note(Note::Online)));
        }
        let mut flow = self.flow(item);
        let opened = open_to_read(&from, flow.from).and_then(|(file, way)| {
            let (stamp, key) = (platform::stamp(&file.metadata()?), platform::key(&file)?);
            Ok((file, way, stamp, key))
        });
        let (source, way, seen_as, key) = match opened {
            Ok(opened) => opened,
            Err(e) => return settled(self.went_wrong(item, Side::Source, &e)),
        };
        let restores = self.job.work == Work::Restore;
        if restores && seen_as.size != item.stamp.size {
            return settled(self.meet_fate(item, note(Note::Spoiled)));
        }
        let stamp = self.like(item, seen_as);
        flow.from = way;
        let same = item.source_key.as_ref() == Some(&key) && item.stamp.same_content(&stamp, false);
        if item.durable > 0 && !same {
            self.tell(
                "again",
                &format!("{}: the original is not the same any more. It starts again.", self.name(item)),
            )?;
            self.start_over(item)?;
        }
        if item.durable > 0 && !self.can_go_on(item, &part)? {
            self.tell(
                "again",
                &format!("{}: its unfinished copy could not be used. It starts again.", self.name(item)),
            )?;
            self.start_over(item)?;
        }
        if item.durable > 0 {
            self.live.kept.fetch_add(item.durable, Ordering::Relaxed);
            self.store.kept(self.job.id, item.durable)?;
            let (at, all) = (size(item.durable), size(stamp.size));
            self.tell("goes_on", &format!("{} goes on at {at} of {all}.", self.name(item)))?;
        }
        let was = (item.state, item.stamp.size);
        (item.stamp, item.source_key, item.state) = (stamp, Some(key.clone()), ItemState::Copying);
        self.store.save(&[item])?;
        self.live.tally.lock().unwrap().shift(was, (item.state, item.stamp.size));
        self.live.show(&self.name(item), stamp.size, Phase::Copying);
        self.live.at(item.durable);

        let new = item.durable == 0;
        let opened = platform::open_part(&part, Way::Usual, new).and_then(|tail| {
            tail.set_len(item.durable)?;
            let direct = match flow.to {
                Way::Direct => platform::open_part(&part, Way::Direct, false).ok(),
                Way::Usual => None,
            };
            let file = match direct {
                Some(file) => file,
                None => {
                    flow.to = Way::Usual;
                    platform::open_part(&part, Way::Usual, false)?
                }
            };
            breaks::fails("room")?;
            platform::reserve(&file, stamp.size)?;
            Ok((tail, file))
        });
        let (tail, file) = match opened {
            Ok(opened) => opened,
            Err(e) => return settled(self.went_wrong(item, Side::Target, &e)),
        };
        let (live, store, id, begun) = (self.live, self.store, item.id, AtomicU64::new(item.durable));
        let task = Task { source: &source, part: &file, tail: &tail, size: stamp.size, from: item.durable };
        let seen = |at: u64| {
            live.written.fetch_add(at - begun.swap(at, Ordering::Relaxed), Ordering::Relaxed);
            live.at(at);
        };
        let mut durable = item.durable;
        let end = copy::copy(&task, flow, &mut self.buffers, &live.control, &seen, &mut |at, sums| {
            durable = at;
            store.point(id, at, sums)
        });
        item.durable = durable;
        match end {
            Ok(()) => {}
            Err(Trouble::Stopped) => return Err(End::Stopped),
            Err(Trouble::Notes(why)) => return Err(End::Broken(why)),
            Err(Trouble::Changed) => return Ok(Large::Again(Note::Changing)),
            Err(Trouble::Io(_, e)) if self.direct && no_direct(&e) => {
                // A drive that says it can, and then cannot.
                self.direct = false;
                return self.large_once(item);
            }
            Err(Trouble::Io(side, e)) => return settled(self.went_wrong(item, side, &e)),
        }
        breaks::here("copied");
        let after = source.metadata().map(|m| platform::stamp(&m));
        let unchanged =
            after.is_ok_and(|a| a.same_content(&seen_as, false)) && platform::key_of(&from).is_ok_and(|k| k == key);
        if !unchanged {
            return Ok(Large::Again(Note::Changing));
        }
        if self.verifies() {
            live.show(&self.name(item), stamp.size, Phase::Checking);
            let sums = store.sums(id)?;
            let read = |n| sums.get(&n).copied();
            let way = flow.to;
            let checked =
                platform::open_source(&part, way, false).map_err(|e| Trouble::Io(Side::Target, e)).and_then(|f| {
                    copy::check_whole(&f, way, stamp.size, &read, &mut self.buffers, &live.control, &|at| live.at(at))
                });
            match checked {
                // The copy is what was read, but what was read is not what was put into the backup.
                Ok(Some(sum)) if restores && item.sum.is_some_and(|s| s != sum) => {
                    return settled(self.meet_fate(item, note(Note::Spoiled)));
                }
                Ok(Some(sum)) => item.sum = Some(sum),
                Ok(None) => return Ok(Large::Again(Note::Damaged)),
                Err(Trouble::Stopped) => return Err(End::Stopped),
                Err(Trouble::Io(side, e)) => return settled(self.went_wrong(item, side, &e)),
                Err(_) => return Ok(Large::Again(Note::Damaged)),
            }
            breaks::here("checked");
        }
        let dressed = self
            .extra(&from)
            .and_then(|extra| self.dress(&part, &tail, &extra, &stamp))
            .and_then(|()| platform::key(&tail));
        let part_key = match dressed {
            Ok(key) => key,
            Err(e) => return settled(self.went_wrong(item, Side::Target, &e)),
        };
        // Nobody but the disk may hold it when it gets its name.
        drop((file, tail, source));
        settled(self.give_name(item, &part, part_key))
    }

    /// The extra streams of a file, if the target can hold them.
    fn extra(&self, from: &Path) -> io::Result<Vec<(String, Vec<u8>)>> {
        if !self.job.target.volume.streams {
            return Ok(Vec::new());
        }
        // A drive that knows no streams, or a file that is just being replaced: then there are none.
        let list = platform::streams(from).unwrap_or_default();
        let read = |(name, _): (String, u64)| {
            let mut path = long(from).into_os_string();
            path.push(&name);
            std::fs::read(path).map(|data| (name, data))
        };
        list.into_iter().filter(|(_, size)| *size <= MOST_EXTRA).map(read).collect()
    }

    /// Something in the extra streams of the original is not in the copy. The mark that a file came from the internet does
    /// not count: it says nothing about the file itself.
    fn lacks_extra(&self, from: &Path) -> bool {
        let list = platform::streams(from).unwrap_or_default();
        let holds = self.job.target.volume.streams;
        list.iter().any(|(name, size)| *size > MOST_EXTRA || !holds && *size > 0 && name != MARK)
    }

    /// Gives the copy everything that is not its content, and lets the disk store it.
    fn dress(&self, part: &Path, file: &File, extra: &[(String, Vec<u8>)], like: &Stamp) -> io::Result<()> {
        for (name, data) in extra {
            let mut path = long(part).into_os_string();
            path.push(name);
            std::fs::write(path, data)?;
        }
        platform::set_times(file, like)?;
        file.sync_all()?;
        // Nobody should change a file in a backup by accident: other dates may share it.
        let locked = if self.job.work == Work::Backup { 1 } else { 0 };
        platform::set_attributes(part, &Stamp { attributes: like.attributes | locked, ..*like })
    }

    // The name

    /// The name is taken. True: it can go on all the same.
    fn may_go_on(&self, item: &mut Item, there: &Stamp) -> Result<bool, End> {
        const FOLDER: u32 = 0x10;
        if there.attributes & FOLDER != 0 {
            self.meet_fate(item, note(Note::FolderThere))?;
            return Ok(false);
        }
        let how = self.job.options.if_exists;
        let (state, decision) = decide(self.job.work, how, &item.stamp, there, self.coarse(item));
        item.decision = decision;
        if state == ItemState::Waiting {
            return Ok(true);
        }
        item.note = (state != ItemState::Same).then_some(Note::There);
        self.settle(item, state)?;
        Ok(false)
    }

    fn give_name(&self, item: &mut Item, part: &Path, key: String) -> Result<(), End> {
        let to = self.to(item);
        item.part_key = Some(key);
        loop {
            let last = if item.decision == Some(Decision::Both) { free_name(&to) } else { to.clone() };
            item.last = last.file_name().map(|n| n.to_string_lossy().into_owned());
            item.state = ItemState::Committing;
            self.store.save(&[item])?;
            breaks::here("committing");
            match self.publish(item, part, &last) {
                Ok(()) => break,
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    if item.decision != Some(Decision::Both) {
                        let Ok(there) = look(&to) else { continue };
                        if !self.may_go_on(item, &there)? {
                            return Ok(());
                        }
                    }
                }
                Err(e) => {
                    let fate = self.name_fate(item, &e);
                    return self.meet_fate(item, fate);
                }
            }
        }
        breaks::here("named");
        if self.same_drive(item) { self.settle(item, ItemState::Done) } else { self.after_name(item) }
    }

    fn publish(&self, item: &Item, part: &Path, last: &Path) -> io::Result<()> {
        let replace = item.decision == Some(Decision::Replace);
        if replace {
            let _ = platform::unlock(last);
        }
        platform::publish(part, last, replace)
    }

    fn name_fate(&self, item: &Item, e: &io::Error) -> Fate {
        // The old file is open somewhere. Windows then says that this is not allowed.
        if is(e, &[5]) && item.decision == Some(Decision::Replace) {
            return Fate::Note(Note::Busy, Some(e.to_string()));
        }
        self.judge(Side::Target, Some(item), e)
    }

    /// The copy is where it belongs. For a move the original goes now, and not a moment earlier.
    fn after_name(&self, item: &mut Item) -> Result<(), End> {
        if self.job.work != Work::Move {
            return self.settle(item, ItemState::Done);
        }
        self.settle(item, ItemState::Removing)?;
        breaks::here("removing");
        self.remove_original(item)
    }

    fn remove_original(&self, item: &mut Item) -> Result<(), End> {
        let from = self.from(item);
        let now = match look(&from) {
            Ok(now) => now,
            // It went before the program ended.
            Err(e) if e.kind() == io::ErrorKind::NotFound && self.place(Side::Source, Some(item)).now().is_some() => {
                return self.settle(item, ItemState::Done);
            }
            Err(e) => {
                return self.went_wrong(item, Side::Source, &e);
            }
        };
        let same = now.same_content(&item.stamp, false) && platform::key_of(&from).ok() == item.source_key;
        if self.lacks_extra(&from) {
            return self.meet_fate(item, note(Note::Extra));
        }
        let gone = if same {
            let _ = platform::unlock(&from);
            std::fs::remove_file(long(&from)).map_err(|e| e.to_string())
        } else {
            Err("It changed after it was copied.".into())
        };
        breaks::here("removed");
        match gone {
            Ok(()) => self.settle(item, ItemState::Done),
            Err(why) => self.meet_fate(item, Fate::Note(Note::Stays, Some(why))),
        }
    }

    /// Another place on the same drive: nothing has to be copied.
    fn rename(&self, item: &mut Item) -> Result<(), End> {
        let (from, to) = (self.from(item), self.to(item));
        self.live.show(&self.name(item), item.stamp.size, Phase::Copying);
        if item.decision.is_none()
            && let Ok(there) = look(&to)
            && !self.may_go_on(item, &there)?
        {
            return Ok(());
        }
        match platform::key_of(&from) {
            Ok(key) => self.give_name(item, &from, key),
            Err(e) => self.went_wrong(item, Side::Source, &e),
        }
    }

    // Many small files

    fn group(&mut self, items: Vec<Item>) -> Result<(), End> {
        if items.is_empty() {
            return Ok(());
        }
        let began = Instant::now();
        let bytes: u64 = items.iter().map(|i| i.stamp.size).sum();
        self.live.show(&self.name(&items[0]), bytes, Phase::Copying);
        let mut slots: Vec<Slot> = items.into_iter().map(|item| Slot { item, ready: None, fate: None }).collect();
        let (workers, done, me) = (self.workers(), AtomicU64::new(0), &*self);
        let step = |slot: &mut Slot, work: &dyn Fn(&Item, &mut Option<Ready>) -> Result<(), Fate>| {
            if slot.fate.is_none()
                && let Err(fate) = work(&slot.item, &mut slot.ready)
            {
                (slot.fate, slot.ready) = (Some(fate), None);
            }
        };
        side_by_side(workers, &mut slots, |s| {
            step(s, &|item, ready| {
                *ready = Some(me.read_small(item)?);
                Ok(())
            })
        });
        side_by_side(workers, &mut slots, |s| {
            step(s, &|item, ready| {
                let Some(ready) = ready else { return Ok(()) };
                me.write_small(item, ready)?;
                let long = ready.data.len() as u64;
                me.live.written.fetch_add(long, Ordering::Relaxed);
                me.live.at(done.fetch_add(long, Ordering::Relaxed) + long);
                Ok(())
            });
        });
        breaks::here("group written");
        side_by_side(workers, &mut slots, |s| step(s, &|item, ready| me.store_small(item, ready.as_mut())));
        breaks::here("group stored");
        self.name_group(slots)?;
        let limit = self.live.control.limit.load(Ordering::Relaxed);
        if limit > 0 {
            let due = Duration::from_secs_f64(bytes as f64 / limit as f64);
            self.live.control.sleep(due.saturating_sub(began.elapsed()));
        }
        Ok(())
    }

    fn read_small(&self, item: &Item) -> Result<Ready, Fate> {
        let from = self.from(item);
        let bad = |e: io::Error| self.judge(Side::Source, Some(item), &e);
        if platform::is_online_only(item.stamp.attributes) && !self.job.options.online {
            return Err(note(Note::Online));
        }
        let (file, _) = open_to_read(&from, Way::Usual).map_err(bad)?;
        for _ in 0..3 {
            let stamp = platform::stamp(&file.metadata().map_err(bad)?);
            if stamp.size > 16 * SMALL {
                break;
            }
            let mut data = vec![0u8; stamp.size as usize + 1];
            let got = platform::read_at(&file, Way::Usual, &mut data, 0).map_err(bad)?;
            data.truncate(got);
            let after = platform::stamp(&file.metadata().map_err(bad)?);
            if got as u64 == stamp.size && after.same_content(&stamp, false) {
                let (extra, source_key) = (self.extra(&from).map_err(bad)?, platform::key(&file).map_err(bad)?);
                let sum = self.shelf.is_some().then(|| *blake3::hash(&data).as_bytes());
                if self.job.work == Work::Restore && item.sum != sum {
                    return Err(note(Note::Spoiled));
                }
                let stamp = self.like(item, stamp);
                return Ok(Ready { data, extra, stamp, source_key, file: None, part_key: String::new(), sum });
            }
        }
        Err(note(Note::Changing))
    }

    fn write_small(&self, item: &Item, ready: &mut Ready) -> Result<(), Fate> {
        let part = self.part(item);
        let bad = |e: io::Error| self.judge(Side::Target, Some(item), &e);
        // One may be there from before a crash, and it may even be locked already.
        let _ = platform::unlock(&part);
        let file = platform::open_part(&part, Way::Usual, true).map_err(bad)?;
        platform::write_at(&file, &ready.data, 0).map_err(bad)?;
        ready.part_key = platform::key(&file).map_err(bad)?;
        ready.file = Some(file);
        Ok(())
    }

    fn store_small(&self, item: &Item, ready: Option<&mut Ready>) -> Result<(), Fate> {
        let Some(ready) = ready else { return Ok(()) };
        let Some(file) = ready.file.take() else { return Ok(()) };
        let part = self.part(item);
        let bad = |e: io::Error| self.judge(Side::Target, Some(item), &e);
        self.dress(&part, &file, &ready.extra, &ready.stamp).map_err(bad)?;
        drop(file);
        if self.verifies() && !copy::is_on_disk(&part, &ready.data).map_err(bad)? {
            return Err(note(Note::Damaged));
        }
        Ok(())
    }

    /// One note for all names, then all names, then one note that all of them are there.
    fn name_group(&self, slots: Vec<Slot>) -> Result<(), End> {
        let mut named: Vec<Item> = Vec::new();
        let mut end = None;
        for Slot { mut item, ready, fate } in slots {
            match (ready, fate) {
                (Some(ready), None) => {
                    let was = item.stamp.size;
                    (item.stamp, item.source_key, item.part_key) =
                        (ready.stamp, Some(ready.source_key), Some(ready.part_key));
                    item.sum = ready.sum.or(item.sum);
                    self.live.tally.lock().unwrap().shift((item.state, was), (ItemState::Committing, item.stamp.size));
                    let to = self.to(&item);
                    let last = if item.decision == Some(Decision::Both) { free_name(&to) } else { to };
                    item.last = last.file_name().map(|n| n.to_string_lossy().into_owned());
                    item.state = ItemState::Committing;
                    named.push(item);
                }
                (_, Some(fate)) => {
                    // The others of the group are fine and get their names first.
                    if let Err(e) = self.meet_fate(&mut item, fate) {
                        end = Some(e);
                    }
                }
                (None, None) => {}
            }
        }
        self.store.save(&named.iter().collect::<Vec<_>>())?;
        breaks::here("committing");
        let mut fine: Vec<Item> = Vec::new();
        for mut item in named {
            let part = self.part(&item);
            let last = self.to(&item).with_file_name(item.last.clone().unwrap_or_default());
            match self.publish(&item, &part, &last) {
                Ok(()) => fine.push(item),
                Err(e) if e.kind() == io::ErrorKind::AlreadyExists => {
                    // Somebody was quicker. This one is looked at by itself.
                    let there = look(&self.to(&item));
                    if item.decision == Some(Decision::Both)
                        || there.is_ok_and(|t| self.may_go_on(&mut item, &t).unwrap_or(false))
                    {
                        let key = item.part_key.clone().unwrap_or_default();
                        self.give_name(&mut item, &part, key)?;
                    }
                }
                Err(e) => {
                    let fate = self.name_fate(&item, &e);
                    if let Err(e) = self.meet_fate(&mut item, fate) {
                        end = Some(e);
                    }
                }
            }
            breaks::here("named");
        }
        let next = if self.job.work == Work::Move { ItemState::Removing } else { ItemState::Done };
        {
            let mut tally = self.live.tally.lock().unwrap();
            for item in &mut fine {
                tally.shift((item.state, item.stamp.size), (next, item.stamp.size));
                item.state = next;
            }
        }
        self.store.save(&fine.iter().collect::<Vec<_>>())?;
        if next == ItemState::Removing {
            breaks::here("removing");
            for item in &mut fine {
                self.remove_original(item)?;
            }
        }
        end.map_or(Ok(()), Err)
    }

    // The end

    fn tidy_folders(&self) -> Result<(), End> {
        for item in self.store.folders(self.job.id)? {
            if item.last.as_deref() == Some("made") {
                // A folder's time says when something in it last changed. Not a reason for a failure.
                let _ = platform::set_folder_times(&self.to(&item), &item.stamp);
            }
            if self.job.work == Work::Move && item.state == ItemState::Done {
                let from = self.from(&item);
                // The extra streams of a folder are never copied.
                if platform::streams(&from).is_ok_and(|list| list.iter().any(|(name, _)| name != MARK)) {
                    let text = format!("{} stays: it has extra data that could not be copied along.", self.name(&item));
                    self.tell("extra", &text)?;
                    continue;
                }
                // Only if nothing is left in it.
                let _ = std::fs::remove_dir(long(&from));
            }
        }
        Ok(())
    }

    /// The user does not want the rest. What is finished stays.
    pub fn drop_parts(&self) -> Result<(), String> {
        let mut begun: HashMap<i64, Item> = HashMap::new();
        for state in
            [ItemState::Copying, ItemState::Committing, ItemState::Question, ItemState::Busy, ItemState::Waiting]
        {
            // Whatever was begun is among the first that are left.
            begun.extend(self.store.in_state(self.job.id, state, 0, 1_000)?.into_iter().map(|i| (i.id, i)));
        }
        for item in begun.values().filter(|i| i.kind == ItemKind::File) {
            let part = self.part(item);
            if look(&part).is_ok() {
                let _ = platform::unlock(&part);
                let _ = std::fs::remove_file(long(&part));
            }
        }
        Ok(())
    }

    pub fn control(&self) -> &Control {
        &self.live.control
    }

    pub fn was_cancelled(&self) -> bool {
        self.live.control.wish() == Wish::Cancel
    }
}

/// "3.4 GB", as Windows counts.
pub fn size(bytes: u64) -> String {
    const NAMES: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut name = 0;
    while value >= 999.5 && name < NAMES.len() - 1 {
        value /= 1024.0;
        name += 1;
    }
    if name == 0 || value >= 99.5 {
        format!("{value:.0} {}", NAMES[name])
    } else {
        format!("{value:.1} {}", NAMES[name])
    }
}

const _: () =
    assert!(BLOCK.is_multiple_of(STEP) && SEGMENT.is_multiple_of(BLOCK as u64) && std::mem::size_of::<Sum>() == 32);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_for_people() {
        for (bytes, text) in [
            (0, "0 B"),
            (999, "999 B"),
            (1536, "1.5 KB"),
            (10 << 30, "10.0 GB"),
            (512 << 20, "512 MB"),
            (3 << 40, "3.0 TB"),
        ] {
            assert_eq!(size(bytes), text);
        }
    }

    #[test]
    fn a_second_one_beside_the_first() {
        let dir = tempfile::tempdir().unwrap();
        let film = dir.path().join("film.mkv");
        assert_eq!(free_name(&film), dir.path().join("film (2).mkv"));
        std::fs::write(dir.path().join("film (2).mkv"), "").unwrap();
        assert_eq!(free_name(&film), dir.path().join("film (3).mkv"));
    }
}
