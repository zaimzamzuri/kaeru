//! A backup as it lies on its drive. Every date is a folder with ordinary files, and beside them is a hidden folder with one
//! list for each date. A date counts only when its list is there and whole, and the list comes last.
//!
//! ```text
//! E:\Backup\Documents\
//!     Read me.txt
//!     2026-12-29 14.30\Documents\...      files as they were then
//!     .kaeru\backup.json                  what this backup is
//!     .kaeru\2026-12-29 14.30.list.gz     every file of that date, with its checksum
//!     .kaeru\new\                         the one that is being made
//! ```
//!
//! A file that did not change is one file on the disk with a name in every date. Drives that cannot do that (exFAT, FAT32)
//! hold in each date only what was new then, and the list says where the rest is.

use crate::breaks;
use crate::check::hex;
use crate::copy::Sum;
use crate::model::Note;
use flate2::Compression;
use flate2::read::GzDecoder;
use flate2::write::GzEncoder;
use platform::{Stamp, local, long, look};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{self, BufRead, BufReader, BufWriter, Write};
use std::path::{Path, PathBuf};
use std::time::Duration;

/// The hidden folder of a backup.
pub const OWN: &str = ".kaeru";
const FORMAT: u32 = 1;
const LIST: &str = ".list.gz";

/// One of the folders that are backed up, and its name in every date.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    pub name: String,
    pub path: PathBuf,
}

/// What this backup is. Any Kaeru on any computer can open it from this.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct About {
    pub kaeru: u32,
    pub token: String,
    pub name: String,
    pub computer: String,
    pub sources: Vec<Source>,
    pub made: i64,
    /// Dates that stay forever.
    #[serde(default)]
    pub pinned: Vec<String>,
    /// The checksums of files that a check has found damaged on this drive. The next run copies them again.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub damaged: Vec<String>,
}

/// The first line of a list.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Head {
    pub kaeru: u32,
    pub token: String,
    /// The name of its folder.
    pub date: String,
    pub at: i64,
    /// The job that made it.
    pub run: String,
    pub computer: String,
    pub sources: Vec<Source>,
    pub files: u64,
    pub bytes: u64,
    /// New or changed since the date before.
    pub new_files: u64,
    pub new_bytes: u64,
    pub gone: u64,
    /// Files that could not be read. Of some of them an older version is there.
    pub missed: u64,
    pub older: u64,
}

mod hexed {
    use super::{Sum, hex};
    use serde::{Deserialize, Deserializer, Serializer, de::Error};
    pub fn serialize<S: Serializer>(sum: &Option<Sum>, to: S) -> Result<S::Ok, S::Error> {
        to.serialize_str(&sum.as_ref().map(hex).unwrap_or_default())
    }
    pub fn deserialize<'d, D: Deserializer<'d>>(from: D) -> Result<Option<Sum>, D::Error> {
        let text = String::deserialize(from)?;
        crate::check::unhex(&text).map(Some).ok_or_else(|| D::Error::custom("not a checksum"))
    }
}

fn no(v: &bool) -> bool {
    !*v
}
fn zero(v: &u64) -> bool {
    *v == 0
}

/// One file or folder of a date.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Entry {
    /// From the name of its source on.
    #[serde(rename = "p")]
    pub path: String,
    #[serde(rename = "d", default, skip_serializing_if = "no")]
    pub folder: bool,
    #[serde(rename = "s", default, skip_serializing_if = "zero")]
    pub size: u64,
    #[serde(rename = "m", default)]
    pub modified: u64,
    #[serde(rename = "c", default)]
    pub created: u64,
    #[serde(rename = "a", default)]
    pub attributes: u32,
    /// Its BLAKE3. None: there is nothing of it in this backup.
    #[serde(rename = "b", default, with = "hexed", skip_serializing_if = "Option::is_none")]
    pub sum: Option<Sum>,
    /// Which file it was on its own drive, whatever its name.
    #[serde(rename = "i", default, skip_serializing_if = "Option::is_none")]
    pub key: Option<String>,
    /// The date and the path at which its bytes are, if not at its own.
    #[serde(rename = "w", default, skip_serializing_if = "Option::is_none")]
    pub held: Option<(String, String)>,
    /// It could not be read then. What is here is from that date.
    #[serde(rename = "o", default, skip_serializing_if = "Option::is_none")]
    pub old: Option<String>,
    #[serde(rename = "x", default, skip_serializing_if = "Option::is_none")]
    pub note: Option<Note>,
}

impl Entry {
    pub fn new(path: String, folder: bool, stamp: &Stamp) -> Entry {
        Entry {
            path,
            folder,
            size: if folder { 0 } else { stamp.size },
            modified: stamp.modified,
            created: stamp.created,
            attributes: stamp.attributes,
            ..Entry::default()
        }
    }
    pub fn stamp(&self) -> Stamp {
        Stamp { size: self.size, modified: self.modified, created: self.created, attributes: self.attributes }
    }
    /// It can be taken out of the backup.
    pub fn is_there(&self) -> bool {
        self.folder || self.sum.is_some()
    }
}

#[derive(Serialize, Deserialize)]
struct Last {
    end: String,
}

/// A file that went to another date, because its own was removed. Only on drives without second names.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Moved {
    from: (String, String),
    to: (String, String),
}

fn bad(why: impl Into<String>) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, why.into())
}

fn small(text: &str) -> String {
    text.to_lowercase()
}

/// Reads the lines of a list and makes sure that nothing in it is different from what was written.
struct Lines {
    from: BufReader<GzDecoder<BufReader<File>>>,
    sum: blake3::Hasher,
    line: Vec<u8>,
}

impl Lines {
    fn open(path: &Path) -> io::Result<Lines> {
        let file = BufReader::with_capacity(1 << 20, File::open(long(path))?);
        Ok(Lines {
            from: BufReader::with_capacity(1 << 18, GzDecoder::new(file)),
            sum: blake3::Hasher::new(),
            line: Vec::new(),
        })
    }
    /// None: the end, and all of it was right.
    fn next(&mut self) -> io::Result<Option<&[u8]>> {
        self.line.clear();
        self.from.read_until(b'\n', &mut self.line)?;
        if self.line.starts_with(b"{\"end\":") {
            let last: Last = serde_json::from_slice(&self.line).map_err(|e| bad(e.to_string()))?;
            return if last.end == self.sum.finalize().to_hex().as_str() {
                Ok(None)
            } else {
                Err(bad("This list is damaged."))
            };
        }
        if self.line.last() != Some(&b'\n') {
            return Err(bad("This list has no end."));
        }
        self.sum.update(&self.line);
        Ok(Some(&self.line))
    }
    fn head(&mut self) -> io::Result<Head> {
        let line = self.next()?.ok_or_else(|| bad("This list is empty."))?;
        let head: Head = serde_json::from_slice(line).map_err(|e| bad(e.to_string()))?;
        if head.kaeru > FORMAT {
            return Err(bad("A newer version of Kaeru made this backup. Please use that one."));
        }
        Ok(head)
    }
}

/// A folder that holds a backup.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Shelf {
    pub folder: PathBuf,
}

impl Shelf {
    pub fn at(folder: &Path) -> Shelf {
        Shelf { folder: folder.into() }
    }
    pub fn own(&self) -> PathBuf {
        self.folder.join(OWN)
    }
    /// The date that is being made.
    pub fn new_one(&self) -> PathBuf {
        self.own().join("new")
    }
    fn list(&self, date: &str) -> PathBuf {
        self.own().join(format!("{date}{LIST}"))
    }
    pub fn date(&self, date: &str) -> PathBuf {
        self.folder.join(date)
    }
    /// Where the bytes of a file are.
    pub fn place(&self, date: &str, entry: &Entry) -> PathBuf {
        let (date, path) = entry.held.as_ref().map_or((date, entry.path.as_str()), |(d, p)| (d, p));
        self.folder.join(date).join(path)
    }

    // What this backup is

    /// None: there is no backup here.
    pub fn about(&self) -> io::Result<Option<About>> {
        match std::fs::read(long(&self.own().join("backup.json"))) {
            Ok(text) => {
                let about: About =
                    serde_json::from_slice(&text).map_err(|e| bad(format!("backup.json is damaged: {e}")))?;
                if about.kaeru > FORMAT {
                    return Err(bad("A newer version of Kaeru made this backup. Please use that one."));
                }
                Ok(Some(about))
            }
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(None),
            Err(e) => Err(e),
        }
    }

    pub fn set_about(&self, about: &About) -> io::Result<()> {
        let text = serde_json::to_vec_pretty(&About { kaeru: FORMAT, ..about.clone() })?;
        let (part, name) = (self.own().join("backup.json.part"), self.own().join("backup.json"));
        let mut file = File::create(long(&part))?;
        file.write_all(&text)?;
        file.sync_all()?;
        drop(file);
        platform::publish(&part, &name, true)
    }

    /// Makes the folders, and says to people what this is.
    pub fn begin(&self) -> io::Result<()> {
        std::fs::create_dir_all(long(&self.own()))?;
        // It is no loss if it can be seen.
        let _ = platform::set_hidden(&self.own(), true);
        let readme = self.folder.join("Read me.txt");
        if look(&readme).is_err() {
            std::fs::write(long(&readme), README.replace('\n', "\r\n"))?;
        }
        Ok(())
    }

    /// Whether one file can have a name in every date here.
    pub fn links(&self) -> bool {
        let (one, two) = (self.own().join("one"), self.own().join("two"));
        let clean = || [&one, &two].map(|p| std::fs::remove_file(long(p)));
        let _ = clean();
        let works = breaks::fails("links").is_ok()
            && std::fs::write(long(&one), b"x").is_ok()
            && std::fs::hard_link(long(&one), long(&two)).is_ok();
        let _ = clean();
        works
    }

    // Dates

    /// All dates that count, the newest first. Only the beginnings of the lists are read.
    pub fn dates(&self) -> io::Result<Vec<Head>> {
        let list = match std::fs::read_dir(long(&self.own())) {
            Ok(list) => list,
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(Vec::new()),
            Err(e) => return Err(e),
        };
        let mut out = Vec::new();
        for entry in list {
            let name = entry?.file_name().to_string_lossy().into_owned();
            let Some(date) = name.strip_suffix(LIST).filter(|d| *d != "new" && !d.starts_with("old-")) else {
                continue;
            };
            if !long(&self.date(date)).is_dir() {
                continue;
            }
            if let Ok(head) = Lines::open(&self.own().join(&name)).and_then(|mut l| l.head()) {
                out.push(Head { date: date.into(), ..head });
            }
        }
        out.sort_by(|a, b| (b.at, &b.date).cmp(&(a.at, &a.date)));
        Ok(out)
    }

    /// Everything of one date. An error if anything in its list is not as it was written.
    pub fn read(&self, date: &str) -> io::Result<(Head, Vec<Entry>)> {
        let moved = self.moved()?;
        let (head, mut entries) = Self::read_list(&self.list(date))?;
        if !moved.is_empty() {
            for held in entries.iter_mut().filter_map(|e| e.held.as_mut()) {
                follow(held, &moved);
            }
        }
        Ok((Head { date: date.into(), ..head }, entries))
    }

    fn read_list(path: &Path) -> io::Result<(Head, Vec<Entry>)> {
        let mut lines = Lines::open(path)?;
        let head = lines.head()?;
        let mut out = Vec::with_capacity(head.files.min(1 << 20) as usize);
        while let Some(line) = lines.next()? {
            out.push(serde_json::from_slice(line).map_err(|e| bad(e.to_string()))?);
        }
        Ok((head, out))
    }

    /// The name for a new date. Two within a minute get different ones.
    pub fn free_date(&self, at: i64) -> String {
        let t = local(at);
        let plain = format!("{:04}-{:02}-{:02} {:02}.{:02}", t.year, t.month, t.day, t.hour, t.minute);
        let free = |d: &str| {
            look(&self.date(d)).is_err()
                && look(&self.list(d)).is_err()
                && look(&self.list(&format!("old-{d}"))).is_err()
                && look(&self.own().join(format!("old-{d}"))).is_err()
        };
        std::iter::once(plain.clone()).chain((2..).map(|n| format!("{plain} ({n})"))).find(|d| free(d)).unwrap_or(plain)
    }

    /// Writes the list of the new date. It has no name yet that anybody looks for.
    pub fn write(&self, head: &Head, entries: &[Entry]) -> io::Result<()> {
        let file = File::create(long(&self.list("new")))?;
        let mut to = GzEncoder::new(BufWriter::with_capacity(1 << 20, file), Compression::fast());
        let mut sum = blake3::Hasher::new();
        let mut line = Vec::new();
        let mut put = |line: &mut Vec<u8>| {
            line.push(b'\n');
            sum.update(line);
            let done = to.write_all(line);
            line.clear();
            done
        };
        serde_json::to_writer(&mut line, &Head { kaeru: FORMAT, ..head.clone() })?;
        put(&mut line)?;
        for entry in entries {
            serde_json::to_writer(&mut line, entry)?;
            put(&mut line)?;
        }
        serde_json::to_writer(&mut line, &Last { end: sum.finalize().to_hex().to_string() })?;
        to.write_all(&line)?;
        let file = to.finish()?.into_inner().map_err(io::IntoInnerError::into_error)?;
        file.sync_all()
    }

    /// Gives the new date its name, and then its list. From then on it counts.
    pub fn publish(&self, date: &str) -> io::Result<()> {
        patient(|| platform::publish(&self.new_one(), &self.date(date), false))?;
        breaks::here("date named");
        patient(|| platform::publish(&self.list("new"), &self.list(date), false))
    }

    /// The program ended while a date got its name. If its list is whole, the rest is done now.
    pub fn finish_half(&self) -> io::Result<()> {
        let part = self.list("new");
        if look(&part).is_err() {
            return Ok(());
        }
        let whole = Self::read_list(&part).ok().map(|(head, _)| head.date).filter(|d| !d.is_empty());
        if let Some(date) = whole {
            let (new, named) = (look(&self.new_one()).is_ok(), look(&self.date(&date)).is_ok());
            if new && !named {
                return self.publish(&date);
            }
            if named && !new && look(&self.list(&date)).is_err() {
                return patient(|| platform::publish(&part, &self.list(&date), false));
            }
        }
        std::fs::remove_file(long(&part))
    }

    /// Does what an end in the middle left undone. Has to come before anything else is done with a backup.
    pub fn settle(&self) -> io::Result<()> {
        self.finish_half()?;
        // The last ones of the log may still be at their old places.
        for one in self.log()?.into_iter().rev() {
            let path = |(date, path): &(String, String)| self.folder.join(date).join(path);
            let (from, to) = (path(&one.from), path(&one.to));
            if look(&to).is_ok() {
                break;
            }
            if look(&from).is_ok() {
                if let Some(folder) = to.parent() {
                    std::fs::create_dir_all(long(folder))?;
                }
                platform::publish(&from, &to, false)?;
            }
        }
        Ok(())
    }

    // Removing dates

    fn log(&self) -> io::Result<Vec<Moved>> {
        match std::fs::read_to_string(long(&self.own().join("moved.log"))) {
            // A last line that was cut off belongs to a file that is still at its old place.
            Ok(text) => Ok(text.lines().filter_map(|l| serde_json::from_str::<Moved>(l).ok()).collect()),
            Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(Vec::new()),
            Err(e) => Err(e),
        }
    }

    fn moved(&self) -> io::Result<HashMap<(String, String), (String, String)>> {
        Ok(self.log()?.into_iter().map(|m| (m.from, m.to)).collect())
    }

    /// Before dates go on a drive without second names: files in them that the next kept date still needs move there.
    fn rescue(&self, going: &[String], next: &str) -> io::Result<()> {
        let (_, entries) = self.read(next)?;
        let mut log =
            std::fs::OpenOptions::new().create(true).append(true).open(long(&self.own().join("moved.log")))?;
        let mut moves: Vec<((String, String), String)> = Vec::new();
        let mut gone: HashMap<(String, String), String> = HashMap::new();
        for entry in entries {
            let Some(held) = entry.held.filter(|(date, _)| going.contains(date)) else { continue };
            // Two names for the same bytes: the second one finds them where the first one took them.
            if !gone.contains_key(&held) {
                gone.insert(held.clone(), entry.path.clone());
                moves.push((held, entry.path));
            }
        }
        let mut text = Vec::new();
        for (from, path) in &moves {
            let one = Moved { from: from.clone(), to: (next.into(), path.clone()) };
            serde_json::to_writer(&mut text, &one)?;
            text.push(b'\n');
        }
        // First the note, then the files. Whoever reads a list looks at both places.
        log.write_all(&text)?;
        log.sync_all()?;
        breaks::here("rescue noted");
        for ((date, old), path) in &moves {
            let (from, to) = (self.folder.join(date).join(old), self.folder.join(next).join(path));
            if look(&from).is_err() {
                continue;
            }
            if let Some(folder) = to.parent() {
                std::fs::create_dir_all(long(folder))?;
            }
            platform::publish(&from, &to, false)?;
            breaks::here("rescued");
        }
        Ok(())
    }

    /// Removes these dates. What other dates need of them stays. `dates`: all of them, the newest first.
    pub fn remove(&self, dates: &[Head], going: &[String], go_on: &dyn Fn() -> bool) -> io::Result<()> {
        if !self.links() {
            let mut before: Vec<String> = Vec::new();
            for head in dates.iter().rev() {
                if going.contains(&head.date) {
                    before.push(head.date.clone());
                } else if !before.is_empty() {
                    self.rescue(&before, &head.date)?;
                    before.clear();
                }
            }
        }
        for date in going {
            // Without its list it does not count any more, whatever happens now.
            let old = format!("old-{date}");
            patient(|| platform::publish(&self.list(date), &self.list(&old), true))?;
            breaks::here("date unlisted");
            patient(|| platform::publish(&self.date(date), &self.own().join(&old), false))?;
        }
        self.clean(go_on)
    }

    /// Deletes what was removed. It can end at any moment and begin again.
    pub fn clean(&self, go_on: &dyn Fn() -> bool) -> io::Result<()> {
        let mut lists = Vec::new();
        for entry in std::fs::read_dir(long(&self.own()))? {
            let name = entry?.file_name().to_string_lossy().into_owned();
            if let Some(date) = name.strip_prefix("old-") {
                match date.strip_suffix(LIST) {
                    Some(date) => lists.push(date.to_string()),
                    None if !remove_tree(&self.own().join(&name), go_on)? => return Ok(()),
                    None => {}
                }
            }
        }
        for date in lists {
            // The program ended between the list and its folder.
            let there = look(&self.date(&date)).is_ok() && look(&self.list(&date)).is_err();
            if there {
                let old = self.own().join(format!("old-{date}"));
                patient(|| platform::publish(&self.date(&date), &old, false))?;
                if !remove_tree(&old, go_on)? {
                    return Ok(());
                }
            }
            std::fs::remove_file(long(&self.list(&format!("old-{date}"))))?;
        }
        Ok(())
    }
}

/// A file may have moved more than once.
fn follow(held: &mut (String, String), moved: &HashMap<(String, String), (String, String)>) {
    for _ in 0..moved.len() {
        match moved.get(held) {
            Some(next) if next != held => *held = next.clone(),
            _ => return,
        }
    }
}

/// Windows Search or a virus scanner looks into new files for a moment. Then their folder cannot get another name.
fn patient(what: impl Fn() -> io::Result<()>) -> io::Result<()> {
    let mut wait = Duration::from_millis(20);
    loop {
        match what() {
            Err(e) if matches!(e.raw_os_error(), Some(5 | 32 | 33)) && wait < Duration::from_secs(8) => {
                std::thread::sleep(wait);
                wait *= 2;
            }
            other => return other,
        }
    }
}

/// Removes a folder and everything in it, also what is locked against changes. Links are removed, not what they lead to.
/// False: it was told to stop.
pub fn remove_tree(folder: &Path, go_on: &dyn Fn() -> bool) -> io::Result<bool> {
    let list = match std::fs::read_dir(long(folder)) {
        Ok(list) => list,
        Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(true),
        Err(e) => return Err(e),
    };
    for entry in list {
        if !go_on() {
            return Ok(false);
        }
        let entry = entry?;
        let (path, meta) = (folder.join(entry.file_name()), entry.metadata()?);
        if meta.is_dir() && !platform::is_link(&meta) {
            if !remove_tree(&path, go_on)? {
                return Ok(false);
            }
        } else if meta.file_type().is_dir()
            || platform::is_link(&meta) && std::fs::metadata(long(&path)).is_ok_and(|m| m.is_dir())
        {
            std::fs::remove_dir(long(&path))?;
        } else {
            std::fs::remove_file(long(&path)).or_else(|_| {
                platform::unlock(&path)?;
                patient(|| std::fs::remove_file(long(&path)))
            })?;
        }
    }
    patient(|| std::fs::remove_dir(long(folder)))?;
    Ok(true)
}

/// A date that was read, for looking things up in it.
pub struct Base {
    pub head: Head,
    pub entries: Vec<Entry>,
    by_path: HashMap<String, u32>,
    by_key: HashMap<String, u32>,
    /// What is on the drive with these checksums is not what it was.
    pub damaged: HashSet<[u8; 32]>,
}

impl Base {
    pub fn new(head: Head, entries: Vec<Entry>) -> Base {
        let by_path = entries.iter().enumerate().map(|(n, e)| (small(&e.path), n as u32)).collect();
        let key = |(n, e): (usize, &Entry)| Some((e.key.clone().filter(|_| e.sum.is_some())?, n as u32));
        let by_key = entries.iter().enumerate().filter_map(key).collect();
        Base { head, entries, by_path, by_key, damaged: HashSet::new() }
    }
    pub fn find(&self, path: &str) -> Option<(usize, &Entry)> {
        self.by_path.get(&small(path)).map(|n| (*n as usize, &self.entries[*n as usize]))
    }
    /// The same file under another name, as far as its key, its size and its time tell.
    pub fn renamed(&self, key: &str, stamp: &Stamp) -> Option<&Entry> {
        let entry = &self.entries[*self.by_key.get(key)? as usize];
        (entry.stamp().same_content(stamp, false) && self.is_sound(entry)).then_some(entry)
    }
    pub fn is_sound(&self, entry: &Entry) -> bool {
        entry.sum.is_some_and(|sum| !self.damaged.contains(&sum))
    }
    pub fn knows_keys(&self) -> bool {
        !self.by_key.is_empty()
    }
    /// What is directly in a folder. An empty path stands for the sources themselves.
    pub fn within(&self, folder: &str) -> Vec<&Entry> {
        let start = if folder.is_empty() { String::new() } else { format!("{}\\", small(folder)) };
        let inside = |e: &&Entry| {
            let path = small(&e.path);
            path.strip_prefix(&start).is_some_and(|rest| !rest.is_empty() && !rest.contains('\\'))
        };
        let mut out: Vec<&Entry> = self.entries.iter().filter(inside).collect();
        out.sort_by_cached_key(|e| (!e.folder, small(&e.path)));
        out
    }
    /// Whether a path is one of these or lies below one of them. An empty list means everything.
    pub fn below<'a>(&'a self, paths: &'a [String]) -> impl Iterator<Item = &'a Entry> {
        let wanted: Vec<String> = paths.iter().map(|p| small(p)).collect();
        self.entries.iter().filter(move |e| {
            let path = small(&e.path);
            wanted.is_empty()
                || wanted
                    .iter()
                    .any(|w| path == *w || path.strip_prefix(w.as_str()).is_some_and(|r| r.starts_with('\\')))
        })
    }
}

const README: &str = "This is a backup made by Kaeru.

Every folder with a date holds your files as they were at that time. You can open them here and copy out what you need. \
You do not need Kaeru for that.

Please do not change or delete anything in here by hand: a file that did not change is shared by all dates. Old dates can \
be removed in Kaeru.

On drives with exFAT or FAT32 each date holds only what was new or changed then. The rest is in older dates, and Kaeru puts \
it together when you restore.

The hidden folder .kaeru holds a list for each date, with the checksum of every file.
";

#[cfg(test)]
mod tests {
    use super::*;

    fn shelf() -> (tempfile::TempDir, Shelf) {
        let dir = tempfile::tempdir().unwrap();
        let shelf = Shelf::at(&dir.path().join("Backup"));
        shelf.begin().unwrap();
        (dir, shelf)
    }

    fn entry(path: &str, held: Option<(&str, &str)>) -> Entry {
        let held = held.map(|(d, p)| (d.to_string(), p.to_string()));
        Entry { path: path.into(), size: 3, modified: 7, sum: Some([5; 32]), held, ..Entry::default() }
    }

    fn put(shelf: &Shelf, date: &str, at: i64, entries: &[Entry]) {
        for e in entries.iter().filter(|e| e.held.is_none() && !e.folder) {
            let path = shelf.new_one().join(&e.path);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, format!("{date} {}", e.path)).unwrap();
        }
        std::fs::create_dir_all(shelf.new_one()).unwrap();
        let head = Head { date: date.into(), at, files: entries.len() as u64, ..Head::default() };
        shelf.write(&head, entries).unwrap();
        shelf.publish(date).unwrap();
    }

    #[test]
    fn a_list_comes_back_as_it_was_and_a_damaged_one_is_noticed() {
        let (_dir, shelf) = shelf();
        let folder = Entry { path: "Docs".into(), folder: true, modified: 9, ..Entry::default() };
        let lost =
            Entry { path: "Docs\\open.pst".into(), note: Some(Note::Busy), old: Some("x".into()), ..entry("", None) };
        let all = [folder, entry("Docs\\ä 1.txt", None), Entry { path: "Docs\\open.pst".into(), ..lost }];
        put(&shelf, "a", 5, &all);
        let (head, back) = shelf.read("a").unwrap();
        assert_eq!((head.date.as_str(), head.at, back.as_slice()), ("a", 5, all.as_slice()));
        assert!(look(&shelf.new_one()).is_err() && look(&shelf.list("new")).is_err());
        // One other letter, packed again as neatly as before.
        let mut text = String::new();
        io::Read::read_to_string(&mut GzDecoder::new(File::open(shelf.list("a")).unwrap()), &mut text).unwrap();
        let mut gz = GzEncoder::new(File::create(shelf.list("a")).unwrap(), Compression::fast());
        gz.write_all(text.replace("1.txt", "2.txt").as_bytes()).unwrap();
        drop(gz.finish().unwrap());
        assert!(shelf.read("a").unwrap_err().to_string().contains("damaged"));
        // Cut off in the middle.
        let bytes = std::fs::read(shelf.list("a")).unwrap();
        std::fs::write(shelf.list("a"), &bytes[..bytes.len() / 2]).unwrap();
        assert!(shelf.read("a").is_err());
    }

    #[test]
    fn a_date_gets_its_name_even_if_the_program_ended_in_between() {
        for step in 0..4 {
            let (_dir, shelf) = shelf();
            std::fs::create_dir_all(shelf.new_one().join("Docs")).unwrap();
            let head = Head { date: "a".into(), at: 5, ..Head::default() };
            shelf.write(&head, &[entry("Docs\\x", None)]).unwrap();
            match step {
                0 => {}
                1 => std::fs::rename(shelf.new_one(), shelf.date("a")).unwrap(),
                2 => shelf.publish("a").unwrap(),
                // The list itself is not whole: then the new date is not either.
                _ => {
                    let bytes = std::fs::read(shelf.list("new")).unwrap();
                    std::fs::write(shelf.list("new"), &bytes[..bytes.len() - 9]).unwrap();
                }
            }
            shelf.finish_half().unwrap();
            shelf.finish_half().unwrap();
            assert_eq!(shelf.dates().unwrap().len(), usize::from(step < 3), "{step}");
            assert!(look(&shelf.list("new")).is_err());
            assert_eq!(look(&shelf.new_one()).is_ok(), step == 3, "what is there already can be used again");
        }
    }

    #[test]
    fn without_second_names_the_next_date_takes_over_what_it_needs() {
        let (_dir, shelf) = shelf();
        put(&shelf, "a", 1, &[entry("D\\one", None), entry("D\\two", None), entry("D\\three", None)]);
        put(&shelf, "b", 2, &[entry("D\\one", Some(("a", "D\\one"))), entry("D\\2", Some(("a", "D\\two")))]);
        put(&shelf, "c", 3, &[entry("D\\1", Some(("a", "D\\one"))), entry("D\\2", Some(("a", "D\\two")))]);
        let read = |date: &str| -> Vec<String> {
            let (_, list) = shelf.read(date).unwrap();
            list.iter().map(|e| std::fs::read_to_string(shelf.place(date, e)).unwrap()).collect()
        };
        assert_eq!(read("c"), ["a D\\one", "a D\\two"]);
        // `remove` asks the drive, and this one has second names. So the steps for the others are done by hand.
        shelf.rescue(&["a".into()], "b").unwrap();
        shelf.remove(&shelf.dates().unwrap(), &["a".into()], &|| true).unwrap();
        assert_eq!((read("b"), read("c")), (read("c"), vec!["a D\\one".into(), "a D\\two".into()]));
        assert!(look(&shelf.date("a")).is_err());
        shelf.rescue(&["b".into()], "c").unwrap();
        shelf.remove(&shelf.dates().unwrap(), &["b".into()], &|| true).unwrap();
        assert_eq!(read("c"), ["a D\\one", "a D\\two"]);
        assert_eq!(shelf.dates().unwrap().len(), 1);
    }

    #[test]
    fn removing_goes_on_after_an_end_in_the_middle() {
        let (_dir, shelf) = shelf();
        put(&shelf, "a", 1, &[entry("D\\one", None)]);
        put(&shelf, "b", 2, &[entry("D\\one", None)]);
        let mut lock = std::fs::metadata(shelf.date("a").join("D\\one")).unwrap().permissions();
        lock.set_readonly(true);
        std::fs::set_permissions(shelf.date("a").join("D\\one"), lock).unwrap();
        // The list has gone, the folder has not.
        std::fs::rename(shelf.list("a"), shelf.list("old-a")).unwrap();
        assert_eq!(shelf.dates().unwrap().len(), 1);
        assert_eq!(shelf.free_date(0).len(), "1970-01-01 00.00".len());
        shelf.clean(&|| true).unwrap();
        assert!(look(&shelf.date("a")).is_err() && look(&shelf.list("old-a")).is_err());
        assert!(look(&shelf.date("b").join("D\\one")).is_ok());
        assert!(shelf.links());
    }

    #[test]
    fn looking_into_folders_of_a_date() {
        let folder = |p: &str| Entry { path: p.into(), folder: true, ..Entry::default() };
        let base = Base::new(
            Head::default(),
            vec![
                folder("Docs"),
                entry("Docs\\b.txt", None),
                folder("Docs\\A"),
                entry("Docs\\A\\x", None),
                entry("Docs 2", None),
            ],
        );
        let names = |list: Vec<&Entry>| list.iter().map(|e| e.path.clone()).collect::<Vec<_>>();
        assert_eq!(names(base.within("")), ["Docs", "Docs 2"]);
        assert_eq!(names(base.within("docs")), ["Docs\\A", "Docs\\b.txt"]);
        assert_eq!(names(base.below(&["DOCS".into()]).collect()).len(), 4);
        assert_eq!(names(base.below(&["Docs\\A\\x".into()]).collect()), ["Docs\\A\\x"]);
        assert_eq!(base.below(&[]).count(), 5);
        assert!(base.find("docs\\B.TXT").is_some());
    }
}
