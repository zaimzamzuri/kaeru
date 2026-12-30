//! Looks at a shared folder on this computer: what is new, what was changed, what is gone.

use crate::index::{Index, Row, Share, block_size, sum_of};
use crate::names::{self, OURS};
use crate::versions::Than;
use crate::words::Item;
use crate::{Mutex, locked};
use engine::breaks;
use engine::leave::Leave;
use platform::{Stamp, long};
use std::collections::{BTreeMap, HashSet};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

/// How far it is, for whoever wants to show it.
#[derive(Default)]
pub struct Show {
    /// Something is looked at right now.
    pub looking: AtomicBool,
    pub files: AtomicU64,
    /// So many bytes have to be read, and so many were.
    pub to_read: AtomicU64,
    pub read: AtomicU64,
}

/// A shared folder as it is on this computer, for those who work in it.
pub struct Ground {
    pub share: Share,
    pub root: PathBuf,
    /// The same as the system calls it, without short names and other ways to it.
    pub real: PathBuf,
    /// This computer, in the versions of the files.
    pub me: u64,
    pub computer: String,
    pub leave: Leave,
    pub index: Arc<Index>,
    /// Whoever changes something in the folder together with the list of it has this meanwhile.
    pub hand: Mutex<()>,
    pub stop: AtomicBool,
    pub show: Show,
    /// The list has something new for the others.
    pub news: Box<dyn Fn() + Send + Sync>,
}

#[derive(Debug)]
pub enum End {
    /// The folder is not there any more, or it is another one.
    Gone,
    Stopped,
    Broken(String),
}

impl From<String> for End {
    fn from(e: String) -> End {
        End::Broken(e)
    }
}

#[derive(Debug, Default)]
pub struct Outcome {
    /// These were changed while they were read.
    pub later: Vec<String>,
    /// These cannot be read, and why.
    pub missed: BTreeMap<String, String>,
}

/// A file whose content has to be read.
struct Fresh {
    path: String,
    stamp: Stamp,
}

struct Seen {
    path: String,
    stamp: Stamp,
    sum: String,
    list: Vec<u8>,
}

const ODD_NAME: &str = "Its name does not work on every computer.";
const TWO_NAMES: &str = "There are two of this name here, written in different ways. Other computers know only one.";

fn seconds() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

pub fn is_not_there(e: &io::Error) -> bool {
    e.raw_os_error().is_some_and(|c| platform::NOT_THERE.contains(&c))
}

fn number(key: &str) -> u64 {
    u64::from_be_bytes(blake3::hash(key.as_bytes()).as_bytes()[..8].try_into().unwrap_or_default())
}

/// The file by which a shared folder is known again.
fn mark(root: &Path) -> PathBuf {
    root.join(OURS).join("folder.json")
}

/// Which shared folder this is, if it is one.
pub fn marked(root: &Path) -> Option<String> {
    let text = std::fs::read(long(&mark(root))).ok()?;
    let json: serde_json::Value = serde_json::from_slice(&text).ok()?;
    Some(json.get("folder")?.as_str()?.into())
}

pub fn set_mark(root: &Path, id: &str) -> io::Result<()> {
    let ours = root.join(OURS);
    std::fs::create_dir_all(long(&ours))?;
    let _ = platform::set_hidden(&ours, true);
    let text = serde_json::json!({
        "folder": id,
        "about": "Kaeru keeps this folder the same on several computers and knows it by this file. In 'old' is what was replaced or removed."
    });
    let mut file = File::create(long(&mark(root)))?;
    io::Write::write_all(&mut file, format!("{text:#}\n").as_bytes())?;
    file.sync_all()
}

impl Ground {
    pub fn is_there(&self) -> bool {
        breaks::fails("folder").is_ok() && marked(&self.root).is_some_and(|id| id == self.share.id)
    }

    pub fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }

    fn leaves_out(&self, path: &str) -> bool {
        self.leave.takes(&names::at(&self.root, path))
    }

    /// Everything in the folder.
    pub fn look_at_all(&self) -> Result<Outcome, End> {
        self.looking(|| {
            let mut out = Outcome::default();
            let mut walk = Walk::default();
            self.walk(String::new(), &mut walk, &mut out)?;
            self.read_all(std::mem::take(&mut walk.fresh), &mut out)?;
            // Only now what is gone: a file that was moved is known under its new name before the old one goes.
            for path in self.index.paths(self.share.n, None)? {
                let key = names::key(&path);
                if walk.seen.contains(&number(&key)) || walk.unread.iter().any(|f| key.starts_with(f.as_str())) {
                    continue;
                }
                self.is_gone(&path)?;
            }
            Ok(out)
        })
    }

    /// Only these, because something was heard of them.
    pub fn look_at(&self, paths: &[String]) -> Result<Outcome, End> {
        if !self.is_there() {
            return Err(End::Gone);
        }
        let mut out = Outcome::default();
        let (mut walk, mut gone) = (Walk::default(), Vec::new());
        for path in paths {
            if self.is_left_out(path) {
                continue;
            }
            if !names::is_sound(path) {
                let meta = std::fs::symlink_metadata(long(&names::at(&self.root, path)));
                if !self.is_ours(path) && meta.is_ok_and(|m| !platform::is_link(&m) && (m.is_file() || m.is_dir())) {
                    out.missed.insert(path.clone(), ODD_NAME.into());
                }
                continue;
            }
            let Ok(full) = names::below(&self.root, path) else { continue };
            match std::fs::symlink_metadata(long(&full)) {
                Ok(meta) if platform::is_link(&meta) || platform::is_online_only(platform::stamp(&meta).attributes) => {
                }
                Ok(meta) => {
                    // An event tells the name as it was used. What counts is how it is written on the drive.
                    let path = self.spelled(self.written(path, &full))?;
                    if !names::is_sound(&path) || self.is_left_out(&path) {
                        continue;
                    }
                    let folders = path.match_indices('\\').map(|(at, _)| at).chain(meta.is_dir().then_some(path.len()));
                    let mut second = None;
                    for at in folders {
                        if second.is_none() && self.is_second(&path[..at])? {
                            second = Some(path[..at].to_string());
                        }
                    }
                    if let Some(second) = second {
                        out.missed.insert(second, TWO_NAMES.into());
                        continue;
                    }
                    if meta.is_dir() {
                        let new = self.index.row(self.share.n, &names::key(&path))?;
                        // One whose name is written in a new way takes along everything that is in it.
                        if new.is_none_or(|r| r.item.gone || !r.item.folder || r.item.path != path) {
                            self.walk(path, &mut walk, &mut out)?;
                        }
                    } else {
                        self.parents(&path)?;
                        let row = self.index.row(self.share.n, &names::key(&path))?;
                        if row.is_some_and(|r| r.item.folder && !r.item.gone) {
                            // It was a folder. Not every system says one by one what went with it.
                            gone.push(path.clone());
                        }
                        self.one(path, platform::stamp(&meta), &mut walk, &mut out)?;
                    }
                }
                Err(e) if is_not_there(&e) => gone.push(path.clone()),
                Err(e) => drop(out.missed.insert(path.clone(), e.to_string())),
            }
        }
        self.read_all(std::mem::take(&mut walk.fresh), &mut out)?;
        for path in gone {
            for inside in self.index.paths(self.share.n, Some(&names::key(&path)))? {
                self.is_gone(&inside)?;
            }
            self.is_gone(&path)?;
        }
        Ok(out)
    }

    /// Everything in one folder, after its name was written in a new way.
    pub fn look_inside(&self, path: &str) -> Result<Outcome, End> {
        let (mut out, mut walk) = (Outcome::default(), Walk::default());
        self.walk(path.into(), &mut walk, &mut out)?;
        self.read_all(std::mem::take(&mut walk.fresh), &mut out)?;
        Ok(out)
    }

    fn looking<T>(&self, work: impl FnOnce() -> Result<T, End>) -> Result<T, End> {
        if !self.is_there() {
            return Err(End::Gone);
        }
        let show = &self.show;
        for number in [&show.files, &show.to_read, &show.read] {
            number.store(0, Ordering::Relaxed);
        }
        show.looking.store(true, Ordering::Relaxed);
        let out = work();
        show.looking.store(false, Ordering::Relaxed);
        out
    }

    /// Whether it, or a folder that it is in, is left out.
    fn is_left_out(&self, path: &str) -> bool {
        let mut ends = path.match_indices('\\').map(|(at, _)| at).chain([path.len()]);
        let first = path.split('\\').next().unwrap_or_default().to_lowercase();
        self.is_of_the_system(&first) || ends.any(|at| self.leaves_out(&path[..at]))
    }

    fn is_ours(&self, path: &str) -> bool {
        path.split('\\').any(|name| name.eq_ignore_ascii_case(OURS))
    }

    /// Something at the top of a drive that the system keeps there for itself.
    fn is_of_the_system(&self, name: &str) -> bool {
        self.share.place.rest.as_os_str().is_empty() && platform::OF_THE_SYSTEM.contains(&name)
    }

    /// How a path is really written: events tell it as it was used, sometimes with short names.
    fn written(&self, path: &str, full: &Path) -> String {
        let real = platform::true_path(full).ok();
        let below = real.as_deref().and_then(|p| p.strip_prefix(&self.real).ok()).and_then(platform::told);
        below.filter(|p| !p.is_empty()).unwrap_or_else(|| path.into())
    }

    /// For the Mac it is the same name whether an ä is one letter or two, so there it is told as it is known already. For
    /// the others a second way to write it is a second name.
    fn spelled(&self, path: String) -> Result<String, End> {
        if platform::TWO_WAYS { Ok(path) } else { self.as_known(&path) }
    }

    /// The same path with every name in it written as it is known here.
    fn as_known(&self, path: &str) -> Result<String, End> {
        if path.is_ascii() {
            return Ok(path.into());
        }
        let mut out = String::with_capacity(path.len());
        for name in path.split('\\') {
            let start = if out.is_empty() { 0 } else { out.len() + 1 };
            out += if start == 0 { "" } else { "\\" };
            out += name;
            if name.is_ascii() {
                continue;
            }
            let known = self.index.row(self.share.n, &names::key(&out))?.filter(|r| !r.item.gone);
            let known = known.and_then(|r| r.item.path.rsplit('\\').next().map(String::from));
            if let Some(known) = known.filter(|k| platform::composed(k) == platform::composed(name)) {
                out.replace_range(start.., &known);
            }
        }
        Ok(out)
    }

    /// The folders on the way to something are there as well.
    fn parents(&self, path: &str) -> Result<(), End> {
        for (at, _) in path.match_indices('\\') {
            self.folder(&path[..at])?;
        }
        Ok(())
    }

    /// Goes through a folder and everything below. What has to be read comes later.
    fn walk(&self, from: String, walk: &mut Walk, out: &mut Outcome) -> Result<(), End> {
        let mut folders = vec![from];
        while let Some(folder) = folders.pop() {
            if self.stopped() {
                return Err(End::Stopped);
            }
            let list = std::fs::read_dir(long(&names::at(&self.root, &folder)))
                .and_then(Iterator::collect::<io::Result<Vec<_>>>);
            let list = match list {
                Ok(list) => list,
                Err(e) => {
                    if folder.is_empty() || !self.is_there() {
                        return Err(End::Gone);
                    }
                    walk.unread.push(names::key(&folder));
                    out.missed.insert(folder, e.to_string());
                    continue;
                }
            };
            let mut shared = false;
            // By these it is seen that something is here twice, written in different ways.
            let mut here = HashSet::new();
            for entry in list {
                let name = entry.file_name();
                let Some(name) = name.to_str() else {
                    out.missed.insert(folder.clone(), "a name in it cannot be read".into());
                    continue;
                };
                if name.eq_ignore_ascii_case(OURS) || (folder.is_empty() && self.is_of_the_system(&name.to_lowercase()))
                {
                    continue;
                }
                let in_folder = |name: &str| {
                    if folder.is_empty() { name.to_string() } else { format!("{folder}\\{name}") }
                };
                let Some(told) = platform::told(Path::new(name)) else {
                    out.missed.insert(in_folder(name), ODD_NAME.into());
                    continue;
                };
                let path = self.spelled(in_folder(&told))?;
                if self.leaves_out(&path) {
                    continue;
                }
                let Ok(meta) = entry.metadata() else {
                    walk.unread.push(names::key(&path));
                    continue;
                };
                let stamp = platform::stamp(&meta);
                if platform::is_link(&meta) || platform::is_online_only(stamp.attributes) {
                    walk.seen.insert(number(&names::key(&path)));
                    continue;
                }
                if !names::is_sound(&path) {
                    out.missed.insert(path, ODD_NAME.into());
                    continue;
                }
                let id = number(&names::key(&path));
                if here.contains(&id) || (meta.is_dir() && self.is_second(&path)?) {
                    out.missed.insert(path, TWO_NAMES.into());
                } else if meta.is_dir() {
                    here.insert(id);
                    shared |= !self.is_only_left(&path)?;
                    folders.push(path);
                } else {
                    shared = true;
                    if self.one(path, stamp, walk, out)? {
                        here.insert(id);
                    }
                }
            }
            if !folder.is_empty() {
                walk.seen.insert(number(&names::key(&folder)));
                if shared || !self.is_only_left(&folder)? {
                    self.folder(&folder)?;
                }
            }
        }
        Ok(())
    }

    /// The folder was removed on another computer, and here only what is not shared was left in it.
    fn is_only_left(&self, path: &str) -> Result<bool, End> {
        Ok(self.index.row(self.share.n, &names::key(path))?.is_some_and(|r| r.item.gone && r.own))
    }

    /// Something else is known by this name, and both are here. Other computers can only have one of them.
    fn is_second(&self, path: &str) -> Result<bool, End> {
        if !platform::TWO_WAYS || (path.is_ascii() && !platform::TWO_CASES) {
            return Ok(false);
        }
        let row = self.index.row(self.share.n, &names::key(path))?;
        Ok(row.is_some_and(|r| !r.item.gone && r.item.path != path && self.are_two(&r.item.path, path)))
    }

    /// False: it is the second one of its name, and stays out.
    fn one(&self, path: String, stamp: Stamp, walk: &mut Walk, out: &mut Outcome) -> Result<bool, End> {
        let key = names::key(&path);
        self.show.files.fetch_add(1, Ordering::Relaxed);
        walk.seen.insert(number(&key));
        let row = self.index.row(self.share.n, &key)?;
        if !row.as_ref().is_some_and(|r| is_as_known(r, &path, &stamp)) {
            if row.is_some_and(|r| !r.item.gone && r.item.path != path && self.are_two(&r.item.path, &path)) {
                out.missed.insert(path, TWO_NAMES.into());
                return Ok(false);
            }
            self.show.to_read.fetch_add(stamp.size, Ordering::Relaxed);
            walk.fresh.push(Fresh { path, stamp });
        }
        Ok(true)
    }

    /// Some drives tell names apart that are one name for others: an ä as one letter or as two, or small and large letters.
    fn are_two(&self, a: &str, b: &str) -> bool {
        let key = |p: &str| platform::key_of(&names::at(&self.root, p)).ok();
        key(a).is_some_and(|a| key(b).is_some_and(|b| a != b))
    }

    fn folder(&self, path: &str) -> Result<(), End> {
        let known =
            |row: &Option<Row>| row.as_ref().is_some_and(|r| !r.item.gone && r.item.folder && r.item.path == path);
        let key = names::key(path);
        if known(&self.index.row(self.share.n, &key)?) {
            return Ok(());
        }
        if let Some((parent, _)) = path.rsplit_once('\\') {
            self.folder(parent)?;
        }
        let _hand = locked(&self.hand);
        let row = self.index.row(self.share.n, &key)?;
        if known(&row) {
            return Ok(());
        }
        let Ok(stamp) = platform::look(&names::at(&self.root, path)) else { return Ok(()) };
        let item = Item {
            path: path.into(),
            folder: true,
            modified: stamp.modified,
            created: stamp.created,
            ..Item::default()
        };
        let row = self.changed(item, stamp.modified, row)?;
        self.index.put(self.share.n, &[row])?;
        (self.news)();
        Ok(())
    }

    /// The next version of something that was changed here. If somebody else made the same change it is theirs.
    fn changed(&self, mut item: Item, disk: u64, before: Option<Row>) -> Result<Row, End> {
        item.versions = before.as_ref().map(|r| r.item.versions.clone()).unwrap_or_default();
        for (_, theirs) in self.index.away(self.share.n, &names::key(&item.path))? {
            let than = theirs.versions.than(&item.versions);
            let same = theirs.same_content(&item) && theirs.path == item.path;
            if same && (than == Than::Newer || (than == Than::Same && before.as_ref().is_some_and(|r| r.own))) {
                return Ok(Row { item: theirs, disk, own: false });
            }
        }
        let own = !self.share.way.gives();
        if !own {
            item.versions.change(self.me, seconds());
        }
        Ok(Row { item, disk, own })
    }

    fn is_gone(&self, path: &str) -> Result<(), End> {
        if self.stopped() {
            return Err(End::Stopped);
        }
        if self.is_left_out(path) {
            return Ok(());
        }
        let _hand = locked(&self.hand);
        let row = self.index.row(self.share.n, &names::key(path))?;
        let Some(row) = row.filter(|r| !r.item.gone) else { return Ok(()) };
        // Not under the name that was heard: it can have got another way to write it.
        // The same goes for the folders that it is in.
        for path in [&row.item.path, &self.as_known(&row.item.path)?] {
            match platform::look(&names::at(&self.root, path)) {
                Err(e) if is_not_there(&e) => {}
                _ => return Ok(()),
            }
        }
        // A drive that was pulled out has no files either.
        if !self.is_there() {
            return Err(End::Gone);
        }
        let item = Item { path: row.item.path.clone(), gone: true, modified: now_ticks(), ..Item::default() };
        let row = self.changed(item, 0, Some(row))?;
        self.index.put(self.share.n, &[row])?;
        (self.news)();
        Ok(())
    }

    /// Reads what is new or changed. A disk that has to move its head reads one file after the other.
    fn read_all(&self, fresh: Vec<Fresh>, out: &mut Outcome) -> Result<(), End> {
        let threads = if self.share.place.volume.spins == Some(true) { 1 } else { fresh.len().clamp(1, 8) };
        let queue = Mutex::new(fresh.into_iter());
        let (seen, trouble) = (Mutex::new((Vec::<Seen>::new(), Instant::now())), Mutex::new(Ok::<(), End>(())));
        let left = Mutex::new(out);
        let write = |some: Vec<Seen>| {
            let done = self.write_down(some, &mut locked(&left));
            if let Err(e) = done {
                *locked(&trouble) = Err(e);
            }
        };
        std::thread::scope(|s| {
            for _ in 0..threads {
                s.spawn(|| {
                    while locked(&trouble).is_ok() && !self.stopped() {
                        let Some(Fresh { path, stamp }) = locked(&queue).next() else { return };
                        let full = names::at(&self.root, &path);
                        match sum(&full, stamp.size, &self.stop, &self.show.read) {
                            Ok((sum, list)) => {
                                let mut seen = locked(&seen);
                                seen.0.push(Seen { path, stamp, sum, list });
                                if seen.0.len() >= 200 || seen.1.elapsed() > Duration::from_millis(500) {
                                    let some = std::mem::take(&mut seen.0);
                                    seen.1 = Instant::now();
                                    drop(seen);
                                    write(some);
                                }
                            }
                            Err(e) if is_not_there(&e) || e.kind() == io::ErrorKind::UnexpectedEof => {
                                locked(&left).later.push(path);
                            }
                            Err(e) => drop(locked(&left).missed.insert(path, e.to_string())),
                        }
                    }
                });
            }
        });
        write(std::mem::take(&mut locked(&seen).0));
        let trouble = std::mem::replace(&mut *locked(&trouble), Ok(()));
        trouble?;
        if self.stopped() { Err(End::Stopped) } else { Ok(()) }
    }

    fn write_down(&self, some: Vec<Seen>, out: &mut Outcome) -> Result<(), End> {
        if some.is_empty() {
            return Ok(());
        }
        let _hand = locked(&self.hand);
        let mut rows = Vec::new();
        for Seen { path, stamp, sum, list } in some {
            let now = platform::look(&names::at(&self.root, &path));
            if !now.is_ok_and(|n| n.size == stamp.size && n.modified == stamp.modified) {
                out.later.push(path);
                continue;
            }
            let key = names::key(&path);
            let row = self.index.row(self.share.n, &key)?;
            match &row {
                Some(r) if is_as_known(r, &path, &stamp) => continue,
                // Only its time is another one: some drives and programs change it without touching the content.
                Some(r) if !r.item.gone && r.item.sum == sum && r.item.path == path => {
                    self.index.set_disk(self.share.n, &key, stamp.modified)?;
                    continue;
                }
                _ => {}
            }
            self.index.put_blocks(&sum, &list)?;
            let item = Item {
                path,
                size: stamp.size,
                modified: stamp.modified,
                created: stamp.created,
                attributes: stamp.attributes,
                sum,
                ..Item::default()
            };
            rows.push(self.changed(item, stamp.modified, row)?);
        }
        if !rows.is_empty() {
            self.index.put(self.share.n, &rows)?;
            (self.news)();
        }
        Ok(())
    }
}

#[derive(Default)]
struct Walk {
    /// Every name that is there, as a number.
    seen: HashSet<u64>,
    /// Folders that could not be read. Nothing below them is taken for gone.
    unread: Vec<String>,
    fresh: Vec<Fresh>,
}

pub fn is_as_known(row: &Row, path: &str, stamp: &Stamp) -> bool {
    let i = &row.item;
    !i.gone && !i.folder && i.path == path && i.size == stamp.size && row.disk == stamp.modified
}

/// Now, as the file system counts it.
pub fn now_ticks() -> u64 {
    let since = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default();
    116_444_736_000_000_000 + since.as_nanos() as u64 / 100
}

/// Reads a file and returns its checksum and the list of its blocks.
fn sum(path: &Path, size: u64, stop: &AtomicBool, read: &AtomicU64) -> io::Result<(String, Vec<u8>)> {
    let file = platform::open_source(path, platform::Way::Usual, false)?;
    let block = block_size(size) as usize;
    let mut buffer = vec![0; (block.max(4 << 20) as u64).min(size) as usize];
    let (mut at, mut list) = (0, Vec::with_capacity(size.div_ceil(block as u64) as usize * 32));
    while at < size {
        if stop.load(Ordering::Relaxed) {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let want = (size - at).min(buffer.len() as u64) as usize;
        if platform::read_at(&file, platform::Way::Usual, &mut buffer[..want], at)? < want {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        for one in buffer[..want].chunks(block) {
            list.extend(blake3::hash(one).as_bytes());
        }
        at += want as u64;
        read.fetch_add(want as u64, Ordering::Relaxed);
    }
    Ok((sum_of(size, &list), list))
}
