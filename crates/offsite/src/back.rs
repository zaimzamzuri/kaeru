//! Brings something back. Every pack is fetched once and every part of it goes to where it belongs. A file gets its name when all
//! of it is there and its checksum is right.

use crate::cut::{self, Spot, Sum};
use crate::list::{Date, Head, Item};
use crate::notes::{Backup, Notes};
use crate::run::{Phase, Show, date_file, patiently};
use crate::seal::Key;
use crate::store::{Flow, Store, Trouble};
use crate::{locked, name_of};
use platform::long;
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

type Result<T> = std::result::Result<T, Trouble>;

/// Nothing at the place is larger than this. Packs have about 16 MB.
const LARGEST: u64 = 64 << 20;

/// Fetches what lies there, checks it, and opens it. The last ones stay in memory.
pub struct Safe<'a> {
    pub store: &'a dyn Store,
    pub key: &'a Key,
    pub flow: &'a Flow,
    held: Mutex<VecDeque<(String, Arc<Vec<u8>>)>>,
}

impl<'a> Safe<'a> {
    pub fn new(store: &'a dyn Store, key: &'a Key, flow: &'a Flow) -> Safe<'a> {
        Safe { store, key, flow, held: Mutex::default() }
    }

    /// The parts of a pack, one after the other.
    pub fn pack(&self, name: &str) -> Result<Vec<u8>> {
        let data = fetch_pack(self.store, self.flow, name)?;
        Ok(self.key.unseal(&data)?)
    }

    pub fn head(&self, date: &str, backup: &str) -> Result<Head> {
        let file = patiently(self.flow, || self.store.get(&date_file(date), LARGEST));
        let file = file.map_err(|e| {
            if e == Trouble::Gone { Trouble::Other(format!("The date {date} is not there any more.")) } else { e }
        })?;
        let head = Head::read(&self.key.unseal(&file)?, &self.key.marker(), backup)?;
        // The owner of the place could give one date for another.
        if head.date == date {
            Ok(head)
        } else {
            Err(Trouble::Other(format!("The file of {date} is the one of {}.", head.date)))
        }
    }

    pub fn date(&self, date: &str, backup: &str) -> Result<Date> {
        let head = self.head(date, backup)?;
        let mut trouble = None;
        let read = head.items(|part| {
            let one = || -> Result<Vec<u8>> {
                let held = locked(&self.held).iter().find(|h| h.0 == part.0).map(|h| h.1.clone());
                let pack = match held {
                    Some(pack) => pack,
                    None => {
                        let pack = Arc::new(self.pack(&part.0)?);
                        let mut held = locked(&self.held);
                        held.push_front((part.0.clone(), pack.clone()));
                        held.truncate(4);
                        pack
                    }
                };
                Ok(cut::take(&pack, Spot { at: part.1, size: part.2, raw: part.3 })?)
            };
            one().map_err(|e| {
                let text = e.to_string();
                trouble = Some(e);
                text
            })
        });
        read.map_err(|text| trouble.unwrap_or(Trouble::Other(text)))
    }
}

/// A pack as it lies there. Its name says what has to be in it, so nobody needs a password for this.
fn fetch_pack(store: &dyn Store, flow: &Flow, name: &str) -> Result<Vec<u8>> {
    let data = match patiently(flow, || store.get(&cut::place_of(name), LARGEST)) {
        Err(Trouble::Gone) => return Err(Trouble::Other(format!("The pack {} is missing at the place.", &name[..12]))),
        other => other?,
    };
    if name_of(&data) == name { Ok(data) } else { Err(Trouble::Other(format!("The pack {} is damaged.", &name[..12]))) }
}

/// What happens when something else is where a file belongs.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum IfThere {
    /// What is there stays, and the old version is put beside it.
    #[default]
    Both,
    Skip,
    Replace,
}

#[derive(Debug, Clone, PartialEq)]
pub enum To {
    /// Below this folder.
    Folder(PathBuf),
    /// Where it was: the place of every source, by its name.
    Original(HashMap<String, PathBuf>),
}

/// How it would be, before anything is written.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Plan {
    pub files: u64,
    pub bytes: u64,
    /// The same file is there already.
    pub there: u64,
    /// Another file is where these belong.
    pub other: u64,
    /// So much has to be fetched.
    pub fetch: u64,
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Back {
    pub files: u64,
    pub bytes: u64,
    pub there: u64,
    pub skipped: u64,
    pub failed: u64,
    /// Some of those that failed, and why.
    pub named: Vec<(String, String)>,
}

struct Open {
    /// Its number in the list.
    item: usize,
    to: PathBuf,
    part: PathBuf,
    left: AtomicU32,
    why: Mutex<Option<String>>,
}

pub struct Restore<'a> {
    pub safe: &'a Safe<'a>,
    pub date: &'a Date,
    pub show: &'a Show,
    pub to: To,
    pub if_there: IfThere,
    pub lines: usize,
}

/// Whether something was chosen: itself, or a folder that it is in. Nothing chosen means everything.
pub fn is_chosen(path: &str, chosen: &[String]) -> bool {
    chosen.is_empty()
        || chosen.iter().any(|c| path.strip_prefix(c.as_str()).is_some_and(|r| r.is_empty() || r.starts_with('\\')))
}

/// Whether this system can have a file of this name. The backup can come from another one.
fn fits(path: &str) -> bool {
    let name = |name: &str| !name.chars().any(|c| c < ' ' || r#"<>:"/|?*"#.contains(c)) && !name.ends_with(['.', ' ']);
    !cfg!(windows) || path.split('\\').all(name)
}

fn bad(at: &Path, e: &io::Error) -> Trouble {
    if e.raw_os_error().is_some_and(|c| platform::NO_ROOM.contains(&c)) {
        Trouble::Full(format!("There is no room left at {}.", at.display()))
    } else {
        Trouble::Other(format!("{}: {e}", at.display()))
    }
}

/// The BLAKE3 of a file.
fn sum_of(at: &Path, flow: &Flow) -> io::Result<Sum> {
    let mut file = platform::open_source(at, platform::Way::Usual, false)?;
    let (mut whole, mut room) = (blake3::Hasher::new(), vec![0; 1 << 20]);
    loop {
        if flow.is_over() {
            return Err(io::Error::other("stopped"));
        }
        match file.read(&mut room)? {
            0 => return Ok(*whole.finalize().as_bytes()),
            n => drop(whole.update(&room[..n])),
        }
    }
}

/// `letter (2026-12-30_14-30-05).txt`
fn beside(at: &Path, date: &str) -> PathBuf {
    let name = at.file_name().unwrap_or_default().to_string_lossy().into_owned();
    let (stem, end) = name.rfind('.').filter(|n| *n > 0).map_or((name.as_str(), ""), |n| name.split_at(n));
    let mut to = at.with_file_name(format!("{stem} ({date}){end}"));
    for n in 2.. {
        if std::fs::symlink_metadata(long(&to)).is_err() {
            break;
        }
        to.set_file_name(format!("{stem} ({date}, {n}){end}"));
    }
    to
}

impl Restore<'_> {
    fn target(&self, path: &str, chosen: &[String]) -> Option<PathBuf> {
        match &self.to {
            To::Folder(to) => {
                // What was chosen lies directly in the folder, without the folders that it was in.
                let of = chosen.iter().filter(|c| is_chosen(path, std::slice::from_ref(c))).min_by_key(|c| c.len());
                let above = of.and_then(|c| c.rfind('\\')).map_or(0, |at| at + 1);
                Some(to.join(platform::from_told(&path[above..])))
            }
            To::Original(places) => {
                let (root, rest) = path.split_once('\\').unwrap_or((path, ""));
                let at = places.get(root)?;
                Some(if rest.is_empty() { at.clone() } else { at.join(platform::from_told(rest)) })
            }
        }
    }

    fn chosen(&self, chosen: &[String]) -> Result<Vec<(usize, PathBuf)>> {
        let mut out = Vec::new();
        for (n, item) in self.date.items.iter().enumerate().filter(|(_, i)| is_chosen(&i.path, chosen)) {
            let to = self.target(&item.path, chosen);
            let to =
                to.ok_or_else(|| Trouble::Other(format!("Where {} was is not known on this computer.", item.path)))?;
            out.push((n, to));
        }
        if out.is_empty() { Err(Trouble::Other("There is nothing of this name in this date.".into())) } else { Ok(out) }
    }

    /// Looks what there is to do. Nothing is written.
    pub fn plan(&self, chosen: &[String]) -> Result<Plan> {
        self.show.phase(Phase::Looking);
        let (mut out, mut parts) = (Plan::default(), HashSet::new());
        for (n, to) in self.chosen(chosen)? {
            let item = &self.date.items[n];
            if item.folder {
                continue;
            }
            self.show.files.fetch_add(1, Ordering::Relaxed);
            (out.files, out.bytes) = (out.files + 1, out.bytes + item.stamp.size);
            match self.is_there(item, &to)? {
                Some(true) => {
                    out.there += 1;
                    continue;
                }
                Some(false) => out.other += 1,
                None => {}
            }
            for (pack, spot, _) in &item.parts {
                if parts.insert((*pack, spot.at)) {
                    out.fetch += u64::from(spot.size);
                }
            }
        }
        Ok(out)
    }

    /// Some(true): the same file. Some(false): another one. None: nothing.
    fn is_there(&self, item: &Item, to: &Path) -> Result<Option<bool>> {
        let Ok(meta) = std::fs::symlink_metadata(long(to)) else { return Ok(None) };
        if !item.link.is_empty() {
            return Ok(Some(platform::leads_to(to).as_ref() == Some(&item.link)));
        }
        if !meta.is_file() || meta.len() != item.stamp.size {
            return Ok(Some(false));
        }
        let sum = sum_of(to, self.safe.flow);
        if self.safe.flow.is_over() {
            return Err(Trouble::Stopped);
        }
        Ok(Some(sum.is_ok_and(|s| s == item.sum)))
    }

    pub fn run(&self, chosen: &[String]) -> Result<Back> {
        let (mut out, mut open) = (Back::default(), Vec::<Open>::new());
        let (mut folders, mut links) = (Vec::new(), Vec::new());
        self.show.phase(Phase::Looking);
        let fail = |out: &mut Back, path: &str, why: String| {
            out.failed += 1;
            if out.named.len() < 200 {
                out.named.push((path.into(), why));
            }
        };
        let mut need = 0;
        for (n, mut to) in self.chosen(chosen)? {
            let item = &self.date.items[n];
            if !fits(&item.path) {
                fail(&mut out, &item.path, "This system does not allow a name like this.".into());
                continue;
            }
            if item.folder {
                folders.push((n, to));
                continue;
            }
            self.show.files.fetch_add(1, Ordering::Relaxed);
            match (self.is_there(item, &to)?, self.if_there) {
                (Some(true), _) => {
                    out.there += 1;
                    continue;
                }
                (Some(false), IfThere::Skip) => {
                    out.skipped += 1;
                    continue;
                }
                (Some(false), IfThere::Both) => to = beside(&to, &self.date.head.date),
                (Some(false), IfThere::Replace) | (None, _) => {}
            }
            if !item.link.is_empty() {
                links.push((n, to));
                continue;
            }
            let mut part = to.clone().into_os_string();
            part.push(".kaeru-part");
            let left = AtomicU32::new(item.parts.len() as u32);
            need += item.stamp.size;
            open.push(Open { item: n, to, part: part.into(), left, why: Mutex::default() });
        }
        self.show.all.store(need, Ordering::Relaxed);
        self.make_ready(&folders, &open, need)?;
        self.show.phase(Phase::Fetching);

        // Which parts of which pack belong where.
        let mut wanted: HashMap<u32, Vec<(Spot, Sum, usize, u64)>> = HashMap::new();
        let mut order = Vec::new();
        for (n, file) in open.iter().enumerate() {
            let mut at = 0;
            for (pack, spot, sum) in &self.date.items[file.item].parts {
                let of = wanted.entry(*pack).or_default();
                if of.is_empty() {
                    order.push(*pack);
                }
                of.push((*spot, *sum, n, at));
                at += u64::from(spot.raw);
            }
        }
        let done = Mutex::new(&mut out);
        let queue = Mutex::new(order.into_iter());
        let trouble = Mutex::new(None::<Trouble>);
        let end = |file: &Open| {
            let item = &self.date.items[file.item];
            let why = locked(&file.why).take().map_or_else(|| self.finish(item, file).err(), Some);
            let mut out = locked(&done);
            match why {
                None => (out.files, out.bytes) = (out.files + 1, out.bytes + item.stamp.size),
                Some(why) => {
                    let _ = std::fs::remove_file(long(&file.part));
                    fail(&mut out, &item.path, why);
                }
            }
        };
        open.iter().filter(|f| f.left.load(Ordering::SeqCst) == 0).for_each(end);
        std::thread::scope(|s| {
            for _ in 0..self.lines.max(1) {
                s.spawn(|| {
                    while !self.safe.flow.is_over() && locked(&trouble).is_none() {
                        let Some(pack) = locked(&queue).next() else { return };
                        if let Err(e) = self.unpack(pack, &wanted[&pack], &open, &end) {
                            locked(&trouble).get_or_insert(e);
                        }
                    }
                });
            }
        });
        let stopped = self.safe.flow.is_over().then_some(Trouble::Stopped);
        if let Some(trouble) = stopped.or(trouble.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner)) {
            for file in open.iter().filter(|f| f.left.load(Ordering::SeqCst) > 0) {
                let _ = std::fs::remove_file(long(&file.part));
            }
            return Err(trouble);
        }
        // Links come after everything else, so that no file goes through one of them.
        for (n, to) in &links {
            let item = &self.date.items[*n];
            let made = to.parent().map_or(Ok(()), |folder| std::fs::create_dir_all(long(folder)));
            match made.and_then(|()| platform::lead(to, &item.link, self.if_there == IfThere::Replace)) {
                Ok(()) => out.files += 1,
                Err(e) => fail(&mut out, &item.path, e.to_string()),
            }
        }
        // The innermost first, because every change in a folder gives it another time, and in some nothing may be changed.
        for (n, to) in folders.iter().rev() {
            let item = &self.date.items[*n];
            let _ = platform::set_folder_times(to, &item.stamp);
            let _ = platform::set_mode(to, item.mode);
        }
        Ok(out)
    }

    /// Folders, room, and unfinished files.
    fn make_ready(&self, folders: &[(usize, PathBuf)], open: &[Open], need: u64) -> Result<()> {
        for (_, to) in folders {
            std::fs::create_dir_all(long(to)).map_err(|e| bad(to, &e))?;
        }
        let mut made = HashSet::new();
        for file in open {
            let Some(folder) = file.to.parent().filter(|f| !made.contains(*f)) else { continue };
            std::fs::create_dir_all(long(folder)).map_err(|e| bad(folder, &e))?;
            made.insert(folder);
        }
        let Some(first) = open.first().and_then(|f| f.to.parent()) else { return Ok(()) };
        if platform::free_space(first).is_ok_and(|free| free < need) {
            let size = engine::speed::size(need);
            return Err(Trouble::Full(format!(
                "It needs {size}, and there is not so much room at {}.",
                first.display()
            )));
        }
        for file in open {
            let item = &self.date.items[file.item];
            let new = platform::open_part(&file.part, platform::Way::Usual, true);
            // What only its owner may read is not open to others while it comes.
            let mode = if item.mode == 0 { 0 } else { 0o600 };
            let new = new.and_then(|f| platform::set_mode(&file.part, mode).map(|()| f));
            if let Err(e) = new.and_then(|f| f.set_len(item.stamp.size)) {
                *locked(&file.why) = Some(e.to_string());
            }
        }
        Ok(())
    }

    /// Fetches a pack and puts its parts where they belong. An error means that nothing more can come.
    fn unpack(&self, pack: u32, wanted: &[(Spot, Sum, usize, u64)], open: &[Open], end: &impl Fn(&Open)) -> Result<()> {
        let data = match self.safe.pack(&self.date.packs[pack as usize]) {
            Ok(data) => Ok(data),
            // This one is lost. Everything that does not need it can still come.
            Err(Trouble::Other(why)) => Err(why),
            Err(e) => return Err(e),
        };
        let mut last: Option<(usize, std::fs::File)> = None;
        for (spot, sum, n, at) in wanted {
            let file = &open[*n];
            if locked(&file.why).is_none() {
                let mut put = || -> std::result::Result<(), String> {
                    let part = cut::take(data.as_ref().map_err(Clone::clone)?, *spot)?;
                    if blake3::hash(&part).as_bytes() != sum {
                        return Err("A part of it is damaged.".into());
                    }
                    if last.as_ref().is_none_or(|l| l.0 != *n) {
                        let open = platform::open_part(&file.part, platform::Way::Usual, false);
                        last = Some((*n, open.map_err(|e| e.to_string())?));
                    }
                    let (_, to) = last.as_ref().ok_or("it is not open")?;
                    platform::write_at(to, &part, *at).map_err(|e| e.to_string())?;
                    self.show.done.fetch_add(part.len() as u64, Ordering::Relaxed);
                    Ok(())
                };
                if let Err(why) = put() {
                    *locked(&file.why) = Some(why);
                }
            }
            if file.left.fetch_sub(1, Ordering::SeqCst) == 1 {
                last = None;
                (*locked(&self.show.name)).clone_from(&self.date.items[file.item].path);
                end(file);
            }
        }
        Ok(())
    }

    /// All parts are there. Reads the file once more as a whole, and gives it its name.
    fn finish(&self, item: &Item, file: &Open) -> std::result::Result<(), String> {
        let text = |e: io::Error| e.to_string();
        if sum_of(&file.part, self.safe.flow).map_err(text)? != item.sum {
            return Err("It is not the same as it was.".into());
        }
        let part = platform::open_part(&file.part, platform::Way::Usual, false).map_err(text)?;
        platform::settle(&part).map_err(text)?;
        platform::finish(&part, &item.stamp).map_err(text)?;
        drop(part);
        platform::set_mode(&file.part, item.mode).map_err(text)?;
        let replace = self.if_there == IfThere::Replace;
        if replace && let Ok(meta) = std::fs::symlink_metadata(long(&file.to)) {
            if meta.is_dir() {
                return Err("A folder is where it belongs.".into());
            }
            let _ = platform::unlock(&file.to);
        }
        platform::publish(&file.part, &file.to, replace).map_err(text)
    }
}

/// What was found when everything at the place was read.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Checked {
    pub packs: u64,
    pub bytes: u64,
    /// So many packs are missing or damaged. What is still here of them goes again with the next run.
    pub lost: u64,
}

/// Reads every pack and compares it with its name. No password is needed for that.
pub fn check(notes: &Notes, b: &Backup, store: &dyn Store, flow: &Flow, show: &Show, lines: usize) -> Result<Checked> {
    show.phase(Phase::Checking);
    let packs = notes.packs(b.id)?;
    show.all.store(packs.iter().map(|p| p.2).sum(), Ordering::Relaxed);
    let (queue, lost, trouble) = (Mutex::new(packs.iter()), Mutex::new(HashSet::new()), Mutex::new(None));
    std::thread::scope(|s| {
        for _ in 0..lines.max(1) {
            s.spawn(|| {
                while !flow.is_over() && locked(&trouble).is_none() {
                    let Some((n, name, size, _)) = locked(&queue).next() else { return };
                    match fetch_pack(store, flow, name) {
                        Ok(_) => {}
                        Err(Trouble::Other(_)) => drop(locked(&lost).insert(*n)),
                        Err(e) => drop(locked(&trouble).insert(e)),
                    }
                    show.files.fetch_add(1, Ordering::Relaxed);
                    show.done.fetch_add(*size, Ordering::Relaxed);
                }
            });
        }
    });
    if flow.is_over() {
        return Err(Trouble::Stopped);
    }
    if let Some(e) = trouble.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner) {
        return Err(e);
    }
    let lost = lost.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner);
    notes.lost(b.id, &lost)?;
    Ok(Checked { packs: packs.len() as u64, bytes: packs.iter().map(|p| p.2).sum(), lost: lost.len() as u64 })
}
