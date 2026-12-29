//! Makes this computer's folder like that of the others: fetches files, makes folders, and moves away what was removed.
//!
//! Nothing is ever overwritten or deleted. What has to go is moved into `.kaeru/old`, with the date of that day.

use crate::index::{Index, Row, block_size, sum_of};
use crate::names::{self, OURS};
use crate::scan::{End, Ground, is_as_known, is_not_there};
use crate::talk::{Answer, Conn, Limit};
use crate::tally::{Step, decide};
use crate::words::{Item, Want};
use crate::{hex, locked};
use engine::breaks;
use platform::{Stamp, Way as Reading, long};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs::File;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::mpsc::Receiver;
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Larger files come one after the other, next to the small ones.
const LARGE: u64 = 64 << 20;
/// So many small files come at the same time.
const MANY: usize = 16;
const MANY_SPINNING: usize = 8;
/// So much is asked for in one go, and so many questions are on their way for one file.
const PIECE: u64 = 2 << 20;
const AHEAD: usize = 4;
/// So much room stays free on the drive.
const SPARE: u64 = 200 << 20;
const PATIENCE: Duration = Duration::from_secs(90);

/// What Explorer and the Finder leave in a folder for themselves, in small letters.
const LOOKS: [&str; 2] = ["thumbs.db", ".ds_store"];

/// Why a file is not here yet.
#[derive(Debug)]
enum Why {
    Stopped,
    /// Nobody who is connected has it.
    NoOne,
    /// Something else has to happen before, or it was decided on old news.
    Again,
    /// Its content is still needed under another name.
    Wait,
    /// Here it is not as it was known. It has to be looked at first.
    Look(String),
    NoRoom,
    Trouble(String),
}

fn in_use() -> Why {
    Why::Trouble("It is open in another program.".into())
}

impl From<io::Error> for Why {
    fn from(e: io::Error) -> Why {
        match e.raw_os_error() {
            Some(c) if platform::IN_USE.contains(&c) => in_use(),
            Some(c) if platform::NO_ROOM.contains(&c) => Why::NoRoom,
            _ => Why::Trouble(e.to_string()),
        }
    }
}
impl From<String> for Why {
    fn from(e: String) -> Why {
        Why::Trouble(e)
    }
}

#[derive(Debug, Clone, Copy)]
struct Later {
    from: Instant,
    tries: u32,
}

#[derive(Default)]
struct Wants {
    small: BTreeMap<String, Later>,
    large: BTreeMap<String, Later>,
    busy: HashSet<String>,
    /// Something new was heard of these while they were busy.
    again: HashSet<String>,
}

pub struct Puller {
    pub ground: Arc<Ground>,
    /// Those from whom something may be taken right now.
    pub peers: Box<dyn Fn() -> Vec<Arc<Conn>> + Send + Sync>,
    /// Bytes that came over the network for this folder.
    pub got: Arc<AtomicU64>,
    pub files: AtomicU64,
    /// How much is here of the files that are on their way.
    pub flying: Mutex<HashMap<String, u64>>,
    pub limit: Arc<Limit>,
    /// What does not work, and why: the path and the reason, by name.
    pub problems: Mutex<BTreeMap<String, (String, String)>>,
    /// The file that is on its way right now, one of them.
    pub now: Mutex<String>,
    wants: Mutex<Wants>,
    bell: Condvar,
    /// When the folder was seen to be ours the last time.
    seen: Mutex<Option<Instant>>,
}

impl Puller {
    pub fn new(
        ground: Arc<Ground>,
        peers: Box<dyn Fn() -> Vec<Arc<Conn>> + Send + Sync>,
        got: Arc<AtomicU64>,
        limit: Arc<Limit>,
    ) -> Puller {
        Puller {
            ground,
            peers,
            got,
            files: AtomicU64::new(0),
            flying: Mutex::default(),
            limit,
            problems: Mutex::default(),
            now: Mutex::default(),
            wants: Mutex::default(),
            bell: Condvar::new(),
            seen: Mutex::default(),
        }
    }

    fn index(&self) -> &Index {
        &self.ground.index
    }
    fn share(&self) -> i64 {
        self.ground.share.n
    }

    /// Something may have to happen with these names.
    pub fn want(&self, keys: impl IntoIterator<Item = String>) {
        let mut wants = locked(&self.wants);
        let now = Later { from: Instant::now(), tries: 0 };
        for key in keys {
            if wants.busy.contains(&key) {
                wants.again.insert(key);
            } else if !wants.large.contains_key(&key) {
                wants.small.insert(key, now);
            }
        }
        self.bell.notify_all();
    }

    /// The same after everything was compared. Those that did not work a moment ago keep their time.
    pub fn remind(&self, keys: &[String]) {
        let mut wants = locked(&self.wants);
        let now = Later { from: Instant::now(), tries: 0 };
        for key in keys {
            if !wants.busy.contains(key) && !wants.large.contains_key(key) && !wants.small.contains_key(key) {
                wants.small.insert(key.clone(), now);
            }
        }
        self.bell.notify_all();
    }

    pub fn wake(&self) {
        self.bell.notify_all();
    }

    pub fn is_idle(&self) -> bool {
        let wants = locked(&self.wants);
        wants.small.is_empty() && wants.large.is_empty() && wants.busy.is_empty()
    }

    fn done(&self, key: &str, result: Result<(), Why>, path: &str) {
        let tries = {
            let mut wants = locked(&self.wants);
            wants.busy.remove(key);
            let before = wants.large.remove(key).or(wants.small.remove(key));
            if wants.again.remove(key) && !matches!(result, Err(Why::Stopped)) {
                wants.small.insert(key.into(), Later { from: Instant::now(), tries: 0 });
            }
            before.map_or(0, |l| l.tries)
        };
        locked(&self.flying).remove(key);
        let problem = |why: &str| drop(locked(&self.problems).insert(key.into(), (path.into(), why.into())));
        let after = |wait: u64| {
            let later = Later { from: Instant::now() + Duration::from_millis(wait), tries: tries + 1 };
            locked(&self.wants).small.entry(key.into()).or_insert(later);
        };
        let slower = (500u64 << tries.min(10)).min(300_000);
        match result {
            Ok(()) => drop(locked(&self.problems).remove(key)),
            Err(Why::Stopped) => {}
            Err(Why::NoOne) => after(slower.min(20_000)),
            Err(Why::Again) => {
                // It does not go away by itself any more, so the user should know.
                if tries > 6 {
                    problem("Something with this name is in the way here.");
                }
                after(slower);
            }
            Err(Why::Wait) => {
                let later = Later { from: Instant::now() + Duration::from_secs(1), tries: 0 };
                locked(&self.wants).small.entry(key.into()).or_insert(later);
            }
            Err(Why::Look(what)) => match self.ground.look_at(&[what]) {
                Ok(out) => {
                    if let Some(why) = out.missed.values().next() {
                        problem(why);
                    } else if tries > 6 {
                        problem("It changes all the time.");
                    }
                    after(if tries < 3 && out.later.is_empty() { 0 } else { slower.max(2_000) });
                }
                Err(_) => after(slower.max(2_000)),
            },
            Err(Why::NoRoom) => {
                problem("There is not enough room for it on the drive.");
                after(slower.clamp(10_000, 60_000));
            }
            Err(Why::Trouble(why)) => {
                problem(&why);
                after(slower.max(3_000));
            }
        }
    }

    /// Waits for the next names of one kind that are ready.
    fn ready(&self, large: bool, most: usize) -> Vec<String> {
        let mut wants = locked(&self.wants);
        for _ in 0..2 {
            let now = Instant::now();
            let list = if large { &wants.large } else { &wants.small };
            let some: Vec<String> =
                list.iter().filter(|(_, l)| l.from <= now).take(most).map(|(k, _)| k.clone()).collect();
            if !some.is_empty() {
                return some;
            }
            if self.ground.stopped() {
                break;
            }
            wants = self.bell.wait_timeout(wants, Duration::from_millis(300)).unwrap_or_else(|e| e.into_inner()).0;
        }
        Vec::new()
    }

    fn step(&self, key: &str) -> Result<(Option<Row>, Option<Step>), Why> {
        let from: Vec<i64> = (self.peers)().iter().map(|c| c.device).collect();
        let away = self.index().away(self.share(), key)?;
        let row = self.index().row(self.share(), key)?;
        let some = away.iter().filter(|(d, _)| from.contains(d)).map(|(_, i)| i);
        let step = decide(self.ground.share.way, row.as_ref(), some);
        Ok((row, step))
    }

    /// Everything that is small, in the right order: folders, files, and at the end what has to go.
    pub fn small_ones(&self) {
        while !self.ground.stopped() {
            let ready = self.ready(false, 20_000);
            if ready.is_empty() {
                continue;
            }
            if (self.peers)().is_empty() {
                std::thread::sleep(Duration::from_millis(300));
                continue;
            }
            let (mut folders, mut files, mut gone) = (Vec::new(), Vec::new(), Vec::new());
            for key in ready {
                if self.ground.stopped() {
                    return;
                }
                match self.step(&key) {
                    Err(why) => self.done(&key, Err(why), &key),
                    Ok((_, None)) => self.done(&key, Ok(()), &key),
                    Ok((_, Some(Step::Adopt(item)))) => {
                        let done = self.adopt(&key);
                        self.done(&key, done, &item.path);
                    }
                    Ok((row, Some(Step::Get { item, .. }))) => {
                        if item.folder {
                            folders.push((key, item));
                        } else if item.gone {
                            gone.push((key, item, row.is_some_and(|r| r.item.folder)));
                        } else if item.size > LARGE {
                            let mut wants = locked(&self.wants);
                            if let Some(later) = wants.small.remove(&key) {
                                wants.large.insert(key, later);
                            }
                            self.bell.notify_all();
                        } else {
                            files.push((key, item));
                        }
                    }
                }
            }
            // A folder comes before what is in it, and goes after it.
            folders.sort_by_key(|(k, _)| k.len());
            for (key, item) in folders {
                self.now_with(&key, || self.make(&key), &item.path);
            }
            let many = if self.ground.share.place.volume.spins == Some(true) { MANY_SPINNING } else { MANY };
            let queue = Mutex::new(files.into_iter());
            std::thread::scope(|s| {
                for _ in 0..many {
                    s.spawn(|| {
                        while !self.ground.stopped() {
                            let Some((key, item)) = locked(&queue).next() else { return };
                            self.now_with(&key, || self.bring(&key), &item.path);
                        }
                    });
                }
            });
            gone.sort_by(|a, b| a.2.cmp(&b.2).then(b.0.len().cmp(&a.0.len())));
            for (key, item, _) in gone {
                self.now_with(&key, || self.remove(&key), &item.path);
            }
        }
    }

    pub fn large_ones(&self) {
        while !self.ground.stopped() {
            for key in self.ready(true, 1) {
                self.now_with(&key, || self.bring(&key), &key);
            }
        }
    }

    fn now_with(&self, key: &str, work: impl FnOnce() -> Result<(), Why>, path: &str) {
        if self.ground.stopped() {
            return;
        }
        locked(&self.wants).busy.insert(key.into());
        let done = work();
        self.done(key, done, path);
    }

    /// Only what is known of it changes.
    fn adopt(&self, key: &str) -> Result<(), Why> {
        let g = &*self.ground;
        let hand = locked(&g.hand);
        let (row, step) = self.step(key)?;
        let item = match step {
            Some(Step::Adopt(item)) => item,
            Some(_) => return Err(Why::Again),
            None => return Ok(()),
        };
        let (mut disk, mut inside) = (0, None);
        if let Some(row) = row.filter(|r| !r.item.gone) {
            let new = names::below(&g.root, &item.path)?;
            let mut path = names::below(&g.root, &row.item.path)?;
            if path != new && platform::look(&path).is_err_and(|e| is_not_there(&e)) {
                // The folder that it is in is written in the new way already.
                path = new.clone();
            }
            let stamp = platform::look(&path).map_err(|_| Why::Look(row.item.path.clone()))?;
            if !row.item.folder && !is_as_known(&row, &row.item.path, &stamp) {
                return Err(Why::Look(row.item.path));
            }
            let mut now = stamp;
            if path != new {
                self.folders_to(&item.path)?;
                platform::publish(&path, &new, false)?;
            }
            inside = (item.folder && row.item.path != item.path).then(|| item.path.clone());
            if !item.folder && item.modified != row.item.modified {
                platform::set_folder_times(&new, &Stamp { modified: item.modified, ..stamp })?;
                now = platform::look(&new)?;
            }
            disk = now.modified;
        }
        self.index().put(self.share(), &[Row { item, disk, own: false }])?;
        drop(hand);
        (g.news)();
        if let Some(folder) = inside {
            // What does not work now is found when everything is looked at the next time.
            let _ = g.look_inside(&folder);
        }
        Ok(())
    }

    /// A folder.
    fn make(&self, key: &str) -> Result<(), Why> {
        let g = &*self.ground;
        let mut second = None;
        {
            let _hand = locked(&g.hand);
            let (row, step) = self.step(key)?;
            let Some((item, keep)) = wanted(step)? else { return Ok(()) };
            self.there()?;
            let path = names::below(&g.root, &item.path)?;
            match std::fs::symlink_metadata(long(&path)) {
                Ok(meta) if meta.is_dir() && !platform::is_link(&meta) => {}
                Ok(_) => second = self.away_with(&item.path, &path, row.as_ref(), keep)?,
                Err(e) if is_not_there(&e) => self.no_other_way(&item.path)?,
                Err(e) => return Err(e.into()),
            }
            self.folders_to(&item.path)?;
            std::fs::create_dir_all(long(&path))?;
            self.index().put(self.share(), &[Row { disk: item.modified, item, own: false }])?;
        }
        (g.news)();
        self.known(second)
    }

    /// Something is moved away so that something else can have its name, or because it was removed. Returns its second name
    /// if it stays next to the new one.
    fn away_with(&self, name: &str, path: &Path, row: Option<&Row>, keep: bool) -> Result<Option<String>, Why> {
        let g = &*self.ground;
        let stamp = platform::look(path)?;
        if !row.is_some_and(|r| is_as_known(r, &r.item.path, &stamp)) {
            return Err(Why::Look(name.into()));
        }
        if !keep {
            self.to_old(name, path)?;
            return Ok(None);
        }
        let second = names::second(name, &g.computer, &platform::local(platform::now()));
        platform::publish(path, &names::below(&g.root, &second)?, false)?;
        Ok(Some(second))
    }

    /// The second name is a new file for everybody.
    fn known(&self, second: Option<String>) -> Result<(), Why> {
        if let Some(second) = second {
            let _ = self.ground.look_at(&[second]);
        }
        Ok(())
    }

    /// For Windows an ä that is one letter and an ä that is two are different names. What is there in the other way gets the
    /// new one first, otherwise there would be two of it.
    fn no_other_way(&self, name: &str) -> Result<(), Why> {
        if !cfg!(windows) || name.is_ascii() {
            return Ok(());
        }
        let is_there = |p: &str| {
            std::fs::symlink_metadata(long(&names::at(&self.ground.root, p))).is_ok_and(|m| !platform::is_link(&m))
        };
        let (folder, last) = name.rsplit_once('\\').map_or(("", name), |(f, n)| (f, n));
        for other in [platform::composed(last), platform::decomposed(last)] {
            let other = if folder.is_empty() { other.into_owned() } else { format!("{folder}\\{other}") };
            if other == name || !is_there(&other) || is_there(name) {
                continue;
            }
            let known = self.index().row(self.share(), &names::key(name))?;
            let known = known.is_some_and(|r| !r.item.gone && r.item.path == other);
            return Err(if known { Why::Again } else { Why::Look(other) });
        }
        Ok(())
    }

    /// The folders on the way to something. A file that has the name of one of them has to be looked at first.
    fn folders_to(&self, name: &str) -> Result<(), Why> {
        let root = &self.ground.root;
        let Some((folder, _)) = name.rsplit_once('\\') else { return Ok(()) };
        for (at, _) in name.match_indices('\\') {
            self.no_other_way(&name[..at])?;
        }
        let Err(e) = std::fs::create_dir_all(long(&names::at(root, folder))) else { return Ok(()) };
        for (at, _) in name.match_indices('\\') {
            if std::fs::symlink_metadata(long(&names::at(root, &name[..at]))).is_ok_and(|m| !m.is_dir()) {
                return Err(Why::Look(name[..at].into()));
            }
        }
        Err(e.into())
    }

    fn there(&self) -> Result<(), Why> {
        if !self.ground.is_there() {
            return Err(Why::Stopped);
        }
        *locked(&self.seen) = Some(Instant::now());
        Ok(())
    }

    /// For what does no harm if the drive went a moment ago: with thousands of small files, looking each time takes long.
    fn there_lately(&self) -> Result<(), Why> {
        let lately = locked(&self.seen).is_some_and(|s| s.elapsed() < Duration::from_millis(500));
        if lately { Ok(()) } else { self.there() }
    }

    /// The place among the old versions for something that goes.
    fn old_place(&self, name: &str) -> io::Result<PathBuf> {
        let at = platform::local(platform::now());
        let date = format!("{:04}-{:02}-{:02} {:02}-{:02}", at.year, at.month, at.day, at.hour, at.minute);
        let old = self.ground.root.join(OURS).join("old");
        let mut place = names::at(&old.join(&date), name);
        for n in 2.. {
            match std::fs::create_dir_all(long(place.parent().unwrap_or(&old))) {
                Ok(()) => break,
                // In the same minute a file went there that has the name of a folder of this one.
                Err(e) if n > 20 => return Err(e),
                Err(_) => place = names::at(&old.join(format!("{date} ({n})")), name),
            }
        }
        let file = place.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        let mut free = place;
        for n in 2.. {
            if std::fs::symlink_metadata(long(&free)).is_err() {
                break;
            }
            free.set_file_name(format!("{file} ({n})"));
        }
        Ok(free)
    }

    fn to_old(&self, name: &str, path: &Path) -> io::Result<()> {
        platform::publish(path, &self.old_place(name)?, false)
    }

    /// Removes an empty folder. False: something is in it. What Explorer or the Finder has put there for itself does not count
    /// and goes to the old versions.
    fn remove_folder(&self, name: &str, path: &Path) -> Result<bool, Why> {
        let remove = || match std::fs::remove_dir(long(path)) {
            Err(e) if e.raw_os_error().is_some_and(|c| platform::NOT_EMPTY.contains(&c)) => Ok(false),
            done => done.map(|()| true),
        };
        if remove()? {
            return Ok(true);
        }
        let left = std::fs::read_dir(long(path))?.collect::<io::Result<Vec<_>>>()?;
        let left: Vec<String> = left.iter().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        if !left.iter().all(|n| LOOKS.contains(&&*n.to_lowercase())) {
            return Ok(false);
        }
        for one in left {
            self.to_old(&format!("{name}\\{one}"), &path.join(one))?;
        }
        Ok(remove()?)
    }

    /// What was removed somewhere else goes here as well.
    fn remove(&self, key: &str) -> Result<(), Why> {
        let g = &*self.ground;
        let _hand = locked(&g.hand);
        let (row, step) = self.step(key)?;
        let Some((item, _)) = wanted(step)? else { return Ok(()) };
        let Some(row) = row else { return Err(Why::Again) };
        self.there()?;
        let path = names::below(&g.root, &row.item.path)?;
        let mut own = false;
        match std::fs::symlink_metadata(long(&path)) {
            Err(e) if is_not_there(&e) => {}
            Err(e) => return Err(e.into()),
            Ok(meta) if meta.is_dir() && row.item.folder => {
                if !self.index().paths(self.share(), Some(key))?.is_empty() {
                    return self.folder_stays(key, row, item);
                }
                own = !self.remove_folder(&row.item.path, &path)?;
            }
            Ok(_) => {
                // It was only moved, and its content is still needed under the new name.
                let new = self.index().awaited(self.share(), &row.item.sum)?;
                let wants = locked(&self.wants);
                let waits =
                    |k: &String| wants.small.contains_key(k) || wants.large.contains_key(k) || wants.busy.contains(k);
                if new.iter().any(waits) {
                    return Err(Why::Wait);
                }
                drop(wants);
                self.away_with(&row.item.path, &path, Some(&row), false)?;
            }
        }
        breaks::here("removed");
        self.index().put(self.share(), &[Row { item, disk: 0, own }])?;
        self.files.fetch_add(1, Ordering::Relaxed);
        (g.news)();
        Ok(())
    }

    /// It was removed somewhere, and meanwhile something new came into it. If nothing in it has to go any more it stays, and
    /// the others get it back.
    fn folder_stays(&self, key: &str, mut row: Row, item: Item) -> Result<(), Why> {
        for path in self.index().paths(self.share(), Some(key))? {
            if matches!(self.step(&names::key(&path))?.1, Some(Step::Get { .. })) {
                return Err(Why::Again);
            }
        }
        if !self.ground.share.way.gives() {
            return Err(Why::Again);
        }
        row.item.versions.join(&item.versions);
        row.item.versions.change(self.ground.me, (platform::now() / 1000) as u64);
        self.index().put(self.share(), &[row])?;
        (self.ground.news)();
        Ok(())
    }

    /// Fetches a file and puts it in its place.
    fn bring(&self, key: &str) -> Result<(), Why> {
        let (row, step) = self.step(key)?;
        let Some((item, _)) = wanted(step)? else { return Ok(()) };
        if item.gone || item.folder {
            return Err(Why::Again);
        }
        // What lies here and is not known yet may be the same already. Then nothing has to come over the network.
        let there = std::fs::symlink_metadata(long(&names::below(&self.ground.root, &item.path)?));
        if there.is_ok_and(|m| m.is_file() && !row.is_some_and(|r| is_as_known(&r, &r.item.path, &platform::stamp(&m))))
        {
            return Err(Why::Look(item.path));
        }
        *locked(&self.now) = item.path.clone();
        if self.move_here(key, &item)? {
            return Ok(());
        }
        let part = self.fetch(key, &item)?;
        breaks::here("fetched");
        // Some drives keep times less exactly than others, so it is asked what became of it.
        let disk = platform::look(&part)?.modified;
        self.place(key, &item, &part, disk)
    }

    /// The same content lies under a name that has to go anyway: then nothing is copied.
    fn move_here(&self, key: &str, item: &Item) -> Result<bool, Why> {
        let g = &*self.ground;
        for (share, from) in self.index().with_sum(&item.sum)? {
            let old = names::key(&from.item.path);
            if share != self.share() || old == key || from.own {
                continue;
            }
            let hand = locked(&g.hand);
            let (Some(row), Some(Step::Get { item: gone, .. })) = self.step(&old)? else { continue };
            if !gone.gone || row.item.sum != item.sum {
                continue;
            }
            // Only where the name is free. Otherwise the usual way takes care of what is there.
            let (Ok(source), Ok(target)) = (names::below(&g.root, &row.item.path), names::below(&g.root, &item.path))
            else {
                continue;
            };
            let free = std::fs::symlink_metadata(long(&target)).is_err_and(|e| is_not_there(&e));
            let known = platform::look(&source).is_ok_and(|s| is_as_known(&row, &row.item.path, &s));
            let here = self.index().row(self.share(), key)?;
            if !free || !known || here.is_some_and(|r| !r.item.gone) {
                continue;
            }
            self.there()?;
            self.folders_to(&item.path)?;
            platform::publish(&source, &target, false)?;
            breaks::here("moved");
            let _ = platform::set_folder_times(&target, &stamp_of(item));
            let disk = platform::look(&target)?.modified;
            let new = Row { item: item.clone(), disk, own: false };
            self.index().put(self.share(), &[new, Row { item: gone, disk: 0, own: false }])?;
            drop(hand);
            self.files.fetch_add(1, Ordering::Relaxed);
            (g.news)();
            return Ok(true);
        }
        Ok(false)
    }

    /// Puts a finished file under its name. What had the name before goes to the old versions, or gets a second name.
    fn place(&self, key: &str, item: &Item, part: &Path, disk: u64) -> Result<(), Why> {
        let g = &*self.ground;
        let second;
        {
            // One after the other: Windows is several times slower when many files of a folder get their names at the same time.
            let _hand = locked(&g.hand);
            let (row, step) = self.step(key)?;
            let Some((now, keep)) = wanted(step)? else { return Ok(()) };
            if now.sum != item.sum || now.gone || now.folder {
                return Err(Why::Again);
            }
            // The finished part lies in the same folder, so nothing can get to another drive.
            self.there_lately()?;
            let path = names::below(&g.root, &now.path)?;
            // Most files are new, their folder is there, and nothing has their name. Everything else is looked at closely.
            let new = !keep && row.as_ref().is_none_or(|r| r.item.gone);
            if new {
                self.no_other_way(&now.path)?;
            }
            second = if new && platform::publish(part, &path, false).is_ok() {
                None
            } else {
                self.folders_to(&now.path)?;
                self.put_there(&now, part, &path, row, keep)?
            };
            breaks::here("placed");
            self.index().put(self.share(), &[Row { item: now, disk, own: false }])?;
        }
        self.files.fetch_add(1, Ordering::Relaxed);
        (g.news)();
        self.known(second)
    }

    fn put_there(
        &self,
        item: &Item,
        part: &Path,
        path: &Path,
        row: Option<Row>,
        keep: bool,
    ) -> Result<Option<String>, Why> {
        let meta = match std::fs::symlink_metadata(long(path)) {
            Ok(meta) => meta,
            Err(e) if is_not_there(&e) => {
                if let Some(row) = row.filter(|r| !r.item.gone) {
                    let before = names::below(&self.ground.root, &row.item.path)?;
                    if before == path || !platform::look(&before).is_ok_and(|s| is_as_known(&row, &row.item.path, &s)) {
                        // It was removed here a moment ago, and that is not known yet.
                        return Err(Why::Look(item.path.clone()));
                    }
                    // Here it is written in another way, and for this drive that is another name.
                    let second = self.away_with(&row.item.path, &before, Some(&row), keep)?;
                    platform::publish(part, path, false)?;
                    return Ok(second);
                }
                return Ok(platform::publish(part, path, false).map(|()| None)?);
            }
            Err(e) => return Err(e.into()),
        };
        if meta.is_dir() {
            if !row.is_some_and(|r| r.item.folder && !r.item.gone) {
                return Err(Why::Look(item.path.clone()));
            }
            if !self.remove_folder(&item.path, path)? {
                return Err(Why::Again);
            }
            return Ok(platform::publish(part, path, false).map(|()| None)?);
        }
        let stamp = platform::stamp(&meta);
        let Some(row) = row.filter(|r| is_as_known(r, &r.item.path, &stamp)) else {
            return Err(Why::Look(item.path.clone()));
        };
        if keep {
            let second = self.away_with(&item.path, path, Some(&row), true)?;
            breaks::here("second");
            platform::publish(part, path, false)?;
            return Ok(second);
        }
        // The name is never without a file, not even for a moment: a crash in between would look as if it had been removed.
        let old = self.old_place(&row.item.path)?;
        if breaks::fails("second_name").and_then(|()| std::fs::hard_link(long(path), long(&old))).is_ok() {
            platform::unlock(path)?;
            if let Err(e) = platform::publish(part, path, true) {
                let _ = platform::set_attributes(path, &stamp);
                let _ = std::fs::remove_file(long(&old));
                return Err(if platform::is_in_use(path) { in_use() } else { e.into() });
            }
            let _ = platform::set_attributes(&old, &stamp);
            return Ok(None);
        }
        // This drive knows no second names. So it is noted first that the file is missing here and has to be fetched.
        let missing =
            Row { item: Item { gone: true, sum: String::new(), size: 0, ..row.item.clone() }, disk: 0, own: true };
        self.index().put_surely(self.share(), &missing)?;
        if let Err(e) = platform::publish(path, &old, false) {
            self.index().put(self.share(), &[row])?;
            return Err(e.into());
        }
        breaks::here("between");
        platform::publish(part, path, false)?;
        Ok(None)
    }

    /// Those who have a content under this name.
    fn who_has(&self, key: &str, sum: &str) -> Result<Vec<(Arc<Conn>, String)>, Why> {
        let away = self.index().away(self.share(), key)?;
        let of = |c: Arc<Conn>| {
            let (_, item) = away.iter().find(|(d, i)| *d == c.device && i.sum == sum && !i.gone)?;
            Some((c, item.path.clone()))
        };
        Ok((self.peers)().into_iter().filter_map(of).collect())
    }

    /// Gets the content of a file into a file of its own. What came before a break is used again, and so is every block that
    /// is already in a file here.
    fn fetch(&self, key: &str, item: &Item) -> Result<PathBuf, Why> {
        let g = &*self.ground;
        self.there_lately()?;
        let folder = g.root.join(OURS).join("in");
        // Named after the name and not after the content: if it changes on the way, what is still right stays.
        let part = folder.join(hex(&blake3::hash(key.as_bytes()).as_bytes()[..16]));
        let block = block_size(item.size);
        let count = item.size.div_ceil(block);
        let list = if count > 1 { self.list(key, item, count)? } else { Vec::new() };
        let is_right = |n: u64, data: &[u8]| {
            let sum = blake3::hash(data);
            match nth(&list, n) {
                Some(want) => sum.as_bytes() == want,
                None => count == 1 && sum_of(item.size, sum.as_bytes()) == item.sum,
            }
        };
        let size_of = |n: u64| (item.size - n * block).min(block);

        let there = std::fs::symlink_metadata(long(&part)).ok().map(|m| m.len());
        breaks::fails("room")?;
        let need = item.size.saturating_sub(there.unwrap_or(0));
        if platform::free_space(&g.root).is_ok_and(|free| free < need + SPARE.min(free / 20)) {
            return Err(Why::NoRoom);
        }
        let open = || platform::open_part(&part, Reading::Usual, there.is_none());
        let file = open().or_else(|e| match there {
            // It can have been finished already, as a file that nobody may write to.
            Some(_) => platform::unlock(&part).and_then(|()| open()),
            None if is_not_there(&e) => std::fs::create_dir_all(long(&folder)).and_then(|()| open()),
            None => Err(e),
        })?;
        // Everything is written in order, so what is right at the beginning can stay.
        let mut next = 0;
        let mut buffer = vec![0; block.min(item.size) as usize];
        while next < count && (next * block + size_of(next)) <= there.unwrap_or(0) {
            let size = size_of(next) as usize;
            let got = platform::read_at(&file, Reading::Usual, &mut buffer[..size], next * block)?;
            if got < size || !is_right(next, &buffer[..size]) || g.stopped() {
                break;
            }
            next += 1;
        }
        if there.is_some() {
            file.set_len((next * block).min(item.size))?;
        }
        let done = |next: u64| {
            locked(&self.flying).insert(key.into(), (next * block).min(item.size));
        };
        done(next);

        let here = self.blocks_here(key, item, &list, block)?;
        let mut coming: VecDeque<(u64, u64, Coming)> = VecDeque::new();
        let (mut asked, mut turn) = (next, 0usize);
        while next < count {
            if g.stopped() {
                return Err(Why::Stopped);
            }
            while asked < count && coming.len() < AHEAD {
                let at_hand = here.find(&list, asked, item);
                if let Some((file, at)) = at_hand {
                    coming.push_back((asked, 1, Coming::Here(file, at)));
                    asked += 1;
                    continue;
                }
                let mut n = 1;
                while n * block < PIECE && asked + n < count && here.find(&list, asked + n, item).is_none() {
                    n += 1;
                }
                let bytes = (item.size - asked * block).min(n * block);
                self.limit.wait(bytes, &g.stop);
                let answer = self.ask(key, item, asked * block, bytes, &mut turn)?;
                coming.push_back((asked, n, answer));
                asked += n;
            }
            let Some((from, n, what)) = coming.pop_front() else { return Err(Why::Again) };
            let bytes = (item.size - from * block).min(n * block);
            let good = |data: &[u8]| {
                data.len() as u64 == bytes && data.chunks(block as usize).zip(from..).all(|(one, n)| is_right(n, one))
            };
            let far = matches!(what, Coming::There(_));
            let mut data = match what {
                Coming::Here(file, at) => {
                    let mut data = vec![0; bytes as usize];
                    let got = platform::read_at(file, Reading::Usual, &mut data, at).unwrap_or(0);
                    if got as u64 == bytes { data } else { Vec::new() }
                }
                Coming::There(answer) => answer.recv_timeout(PATIENCE).ok().and_then(Answer::ok).unwrap_or_default(),
            };
            // It was not right, or whoever was asked is gone: once from each of the others.
            let mut more = self.who_has(key, &item.sum)?.len();
            while !good(&data) {
                if more == 0 || g.stopped() {
                    return Err(if g.stopped() { Why::Stopped } else { Why::NoOne });
                }
                more -= 1;
                let Coming::There(answer) = self.ask(key, item, from * block, bytes, &mut turn)? else { continue };
                data = answer.recv_timeout(PATIENCE).ok().and_then(Answer::ok).unwrap_or_default();
            }
            platform::write_at(&file, &data, from * block)?;
            self.got.fetch_add(if far { bytes } else { 0 }, Ordering::Relaxed);
            next = from + n;
            done(next);
            breaks::here("block");
        }
        self.index().put_blocks(&item.sum, &list)?;
        if item.size == 0 && sum_of(0, &[]) != item.sum {
            return Err(Why::Trouble("The other computer has sent something that cannot be right.".into()));
        }
        platform::finish(&file, &stamp_of(item))?;
        platform::settle(&file)?;
        Ok(part)
    }

    fn ask(&self, key: &str, item: &Item, at: u64, size: u64, turn: &mut usize) -> Result<Coming<'_>, Why> {
        let who = self.who_has(key, &item.sum)?;
        if who.is_empty() {
            return Err(Why::NoOne);
        }
        // Each in turn, so that two that have it are twice as fast.
        *turn += 1;
        let (conn, path) = &who[*turn % who.len()];
        let folder = self.ground.share.id.clone();
        let want = Want::Data { folder, path: path.clone(), sum: item.sum.clone(), at, size: size as u32 };
        Ok(Coming::There(conn.ask(want)))
    }

    /// The checksums of the blocks. The sum of the file says whether it is the right list.
    fn list(&self, key: &str, item: &Item, count: u64) -> Result<Vec<u8>, Why> {
        let right = |list: &[u8]| list.len() as u64 == count * 32 && sum_of(item.size, list) == item.sum;
        if let Some(list) = self.index().blocks(&item.sum)?.filter(|l| right(l)) {
            return Ok(list);
        }
        for (conn, path) in self.who_has(key, &item.sum)? {
            let folder = self.ground.share.id.clone();
            let answer = conn.ask(Want::Blocks { folder, path, sum: item.sum.clone() });
            if let Ok(Ok(list)) = answer.recv_timeout(PATIENCE)
                && right(&list)
            {
                return Ok(list);
            }
        }
        Err(Why::NoOne)
    }

    /// The files here that have something of the wanted one: a file with the same content, or the version before.
    fn blocks_here(&self, key: &str, item: &Item, list: &[u8], block: u64) -> Result<Here, Why> {
        let g = &*self.ground;
        for (share, row) in self.index().with_sum(&item.sum)? {
            let root = if share == self.share() {
                Some(g.root.clone())
            } else {
                self.index().share(share).ok().and_then(|s| s.place.now())
            };
            let Some(root) = root else { continue };
            if let Ok(path) = names::below(&root, &row.item.path)
                && platform::look(&path).is_ok_and(|s| is_as_known(&row, &row.item.path, &s))
                && let Ok(file) = platform::open_source(&path, Reading::Usual, false)
            {
                return Ok(Here { same: Some(file), block, ..Here::default() });
            }
        }
        let Some(old) = self.index().row(self.share(), key)?.filter(|r| !r.item.gone && !r.item.folder) else {
            return Ok(Here::default());
        };
        if list.is_empty() || block_size(old.item.size) != block {
            return Ok(Here::default());
        }
        let (Some(before), Ok(path)) = (self.index().blocks(&old.item.sum)?, names::below(&g.root, &old.item.path))
        else {
            return Ok(Here::default());
        };
        let Ok(file) = platform::open_source(&path, Reading::Usual, false) else { return Ok(Here::default()) };
        let sums = before.as_chunks::<32>().0.iter().zip(0..).filter_map(|(sum, n)| {
            // The last block may be shorter, and then it is only right in the same place.
            let full = (n + 1) * block <= old.item.size;
            (full || old.item.size == item.size).then_some((*sum, n * block))
        });
        let sums = sums.collect();
        Ok(Here { old: Some(file), sums, block, ..Here::default() })
    }
}

/// What has to be fetched. Nothing: it has settled by itself meanwhile.
fn wanted(step: Option<Step>) -> Result<Option<(Item, bool)>, Why> {
    match step {
        Some(Step::Get { item, keep }) => Ok(Some((item, keep))),
        Some(Step::Adopt(_)) => Err(Why::Again),
        None => Ok(None),
    }
}

/// The checksum of one block, out of the list of a file.
fn nth(list: &[u8], n: u64) -> Option<&[u8; 32]> {
    list.as_chunks::<32>().0.get(n as usize)
}

enum Coming<'a> {
    Here(&'a File, u64),
    There(Receiver<Answer>),
}

#[derive(Default)]
struct Here {
    same: Option<File>,
    old: Option<File>,
    sums: HashMap<[u8; 32], u64>,
    block: u64,
}

impl Here {
    fn find(&self, list: &[u8], n: u64, item: &Item) -> Option<(&File, u64)> {
        if let Some(file) = &self.same {
            return Some((file, n * self.block));
        }
        let file = self.old.as_ref()?;
        let at = *self.sums.get(nth(list, n)?)?;
        // A short block at the end was only noted if both files are equally long.
        let short = (n + 1) * self.block > item.size;
        (!short || at == n * self.block).then_some((file, at))
    }
}

fn stamp_of(item: &Item) -> Stamp {
    Stamp { size: item.size, modified: item.modified, created: item.created, attributes: item.attributes }
}

/// Removes old versions that were kept long enough, and parts that nobody asked for in a month.
pub fn tidy_up(ground: &Ground) -> Result<(), End> {
    let ours = ground.root.join(OURS);
    let today = platform::local(platform::now()).days();
    let list = |of: &str| std::fs::read_dir(long(&ours.join(of))).into_iter().flatten().flatten();
    if ground.share.days > 0 {
        for entry in list("old") {
            let name = entry.file_name().to_string_lossy().into_owned();
            let name = name.split(" (").next().unwrap_or_default();
            let numbers: Vec<u32> = name.split(['-', ' ']).filter_map(|n| n.parse().ok()).collect();
            // Only folders that carry a date of Kaeru's own.
            let [year, month @ 1..=12, day @ 1..=31, hour, minute] = numbers[..] else { continue };
            let date = platform::Local { year, month, day, hour, minute, second: 0 };
            let ours = name == format!("{year:04}-{month:02}-{day:02} {hour:02}-{minute:02}");
            if ours && year >= 2020 && date.days() + ground.share.days < today && ground.is_there() {
                clear(&entry.path());
            }
        }
    }
    let month = Duration::from_secs(30 * 86_400);
    for entry in list("in") {
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|m| m.elapsed().is_ok_and(|e| e > month));
        // The time of a finished part is that of the file, but then it does not lie here for long.
        if old
            && std::fs::metadata(long(&entry.path()))
                .is_ok_and(|m| m.created().is_ok_and(|c| c.elapsed().is_ok_and(|e| e > month)))
        {
            let _ = std::fs::remove_file(long(&entry.path()));
        }
    }
    Ok(())
}

/// A whole folder of old versions, without following links.
fn clear(folder: &Path) {
    for entry in std::fs::read_dir(long(folder)).into_iter().flatten().flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() && !platform::is_link(&meta) {
            clear(&entry.path());
        } else {
            let _ = platform::unlock(&entry.path());
            let _ = std::fs::remove_file(long(&entry.path()));
        }
    }
    let _ = std::fs::remove_dir(long(folder));
}

#[test]
fn old_versions_go_after_a_while() {
    use crate::index::Share;
    use crate::words::Way;
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("files");
    std::fs::create_dir(&root).unwrap();
    crate::scan::set_mark(&root, "id").unwrap();
    let old = root.join(OURS).join("old");
    let day = |back: i64| {
        let at = platform::local(platform::now() - back * 86_400_000);
        format!("{:04}-{:02}-{:02} {:02}-{:02}", at.year, at.month, at.day, at.hour, at.minute)
    };
    let names = [day(1), day(29), day(32), format!("{} (2)", day(40)), "my own".into(), "2020-13-45 10-10".into()];
    for name in &names {
        std::fs::create_dir_all(old.join(name).join("deep")).unwrap();
        std::fs::write(old.join(name).join("deep/a.txt"), "a").unwrap();
    }
    let mut only = std::fs::metadata(old.join(&names[2]).join("deep/a.txt")).unwrap().permissions();
    only.set_readonly(true);
    std::fs::set_permissions(old.join(&names[2]).join("deep/a.txt"), only).unwrap();
    let ground = |days| Ground {
        share: Share {
            n: 1,
            id: "id".into(),
            label: String::new(),
            place: engine::place::Place::of(&root).unwrap(),
            way: Way::Both,
            leave_out: Vec::new(),
            days,
            paused: false,
            started: true,
            looked: true,
            maker: true,
            epoch: 1,
            created: 0,
            same: None,
        },
        root: root.clone(),
        real: root.clone(),
        me: 1,
        computer: "A".into(),
        leave: engine::leave::Leave::default(),
        index: Arc::new(Index::open(&dir.path().join(format!("{days}.db"))).unwrap()),
        hand: Mutex::default(),
        stop: false.into(),
        show: crate::scan::Show::default(),
        news: Box::new(|| {}),
    };
    let left = || {
        let mut all: Vec<_> =
            std::fs::read_dir(&old).unwrap().flatten().map(|e| e.file_name().to_string_lossy().into_owned()).collect();
        all.sort();
        all.len()
    };
    tidy_up(&ground(0)).unwrap();
    assert_eq!(left(), 6);
    tidy_up(&ground(30)).unwrap();
    assert_eq!(left(), 4);
    assert!(old.join(&names[1]).join("deep/a.txt").exists() && old.join("my own/deep/a.txt").exists());
}
