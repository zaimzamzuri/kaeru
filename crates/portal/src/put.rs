//! Files that come from a phone. They come in pieces, each with its checksum, into a part that nobody sees. Only when all of it
//! is on the disk does it get its name. After a break, on either side, it goes on where it was.

use crate::change::{self, joined, own_folder};
use crate::files::ticks;
use crate::locked;
use crate::places::{No, Root};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

/// The largest piece.
pub const PIECE: usize = 4 << 20;
/// After so much it is made sure that the data is on the disk, and then written down.
const STEP: u64 = 64 << 20;
/// So much room stays free on the drive.
const SPARE: u64 = 200 << 20;
/// So many files one device can have on their way at the same time.
const OPEN: usize = 32;
/// A part that nobody goes on with is thrown away after this time.
const LEFT: Duration = Duration::from_secs(7 * 86_400);

/// What happens if the name is taken.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Taken {
    Ask,
    Both,
    Replace,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct New {
    pub share: i64,
    /// The folder it goes into.
    #[serde(default)]
    pub path: String,
    pub name: String,
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: i64,
    pub taken: Taken,
}

#[derive(Debug, PartialEq)]
pub enum Wrong {
    No(No),
    /// This name is taken, by something of this size and this time.
    Taken(u64, i64),
    /// The next piece has to begin here.
    At(u64),
}

impl<E: Into<No>> From<E> for Wrong {
    fn from(e: E) -> Wrong {
        Wrong::No(e.into())
    }
}

struct Put {
    guest: i64,
    new: New,
    part: PathBuf,
    file: Option<File>,
    at: u64,
    /// So much is certainly on the disk.
    safe: u64,
}

#[derive(Serialize, Deserialize)]
struct Note {
    new: New,
    safe: u64,
}

#[derive(Default)]
pub struct Puts(Mutex<HashMap<String, Arc<Mutex<Put>>>>);

fn trouble(why: &str) -> Wrong {
    Wrong::No(No::Trouble(why.into()))
}

/// The same file chosen again on the same device is the same upload.
fn id(guest: i64, new: &New) -> String {
    let all = serde_json::json!([guest, new.share, new.path, new.name, new.size, new.modified]).to_string();
    blake3::hash(all.as_bytes()).to_hex()[..32].into()
}

impl Put {
    fn note(&self) -> PathBuf {
        self.part.with_extension("json")
    }

    /// First the data, then the note about it. The other way round it would promise what is not there.
    fn settle(&mut self) -> std::io::Result<()> {
        let Some(file) = &self.file else { return Ok(()) };
        platform::settle(file)?;
        self.safe = self.at;
        let new = self.part.with_extension("new");
        std::fs::write(platform::long(&new), serde_json::to_vec(&Note { new: self.new.clone(), safe: self.safe })?)?;
        platform::publish(&new, &self.note(), true)
    }
}

impl Puts {
    /// Returns the name of the upload and where it goes on.
    pub fn begin(&self, root: &Root, guest: i64, new: New) -> Result<(String, u64), Wrong> {
        let told = joined(&new.path, &new.name);
        if new.name.contains('/') {
            return Err(No::Bad.into());
        }
        let at = root.free(&told)?;
        if new.taken == Taken::Ask
            && let Ok(meta) = std::fs::symlink_metadata(platform::long(&at))
        {
            let stamp = platform::stamp(&meta);
            return Err(Wrong::Taken(stamp.size, crate::files::people(stamp.modified)));
        }
        let id = id(guest, &new);
        let mut all = locked(&self.0);
        if let Some(put) = all.get(&id) {
            let mut put = locked(put);
            put.new.taken = new.taken;
            return Ok((id.clone(), put.at));
        }
        if all.values().filter(|p| locked(p).guest == guest).count() >= OPEN {
            return Err(trouble("Too many files are on their way. Wait until some of them are here."));
        }
        let drive = platform::volume_of(&root.path)?;
        if new.size > drive.largest_file() {
            return Err(trouble("The drive cannot hold a file as large as this."));
        }
        let folder = own_folder(root)?.join("page");
        std::fs::create_dir_all(platform::long(&folder))?;
        root.is_inside(&folder)?;
        let part = folder.join(format!("{id}.part"));
        let long = platform::long(&part);
        let note =
            std::fs::read(long.with_extension("json")).ok().and_then(|n| serde_json::from_slice::<Note>(&n).ok());
        let there = std::fs::metadata(&long).map_or(0, |m| m.len());
        let safe = note.filter(|n| n.new.size == new.size).map_or(0, |n| n.safe).min(there);
        if new.size - safe.min(new.size) > platform::free_space(&root.path)?.saturating_sub(SPARE) {
            return Err(trouble("There is not enough room on the drive."));
        }
        let file = platform::open_part(&part, platform::Way::Usual, there == 0 && !long.exists())?;
        // What came after the last note may be torn.
        file.set_len(safe)?;
        let mut put = Put { guest, new, part, file: Some(file), at: safe, safe };
        put.settle()?;
        all.insert(id.clone(), Arc::new(Mutex::new(put)));
        Ok((id, safe))
    }

    fn one(&self, guest: i64, id: &str) -> Result<Arc<Mutex<Put>>, Wrong> {
        let put = locked(&self.0).get(id).cloned().ok_or(No::Gone)?;
        // Somebody else's upload is none of theirs.
        if locked(&put).guest != guest { Err(No::Gone.into()) } else { Ok(put) }
    }

    /// The next piece. Returns how much is here.
    pub fn add(&self, guest: i64, id: &str, at: u64, data: &[u8], sum: &str) -> Result<u64, Wrong> {
        let put = self.one(guest, id)?;
        let mut put = locked(&put);
        if at != put.at {
            return Err(Wrong::At(put.at));
        }
        if data.is_empty() || data.len() > PIECE || at + data.len() as u64 > put.new.size {
            return Err(No::Bad.into());
        }
        let real: String = Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect();
        // The line itself lets nothing through that was changed. A browser that can count the sum lets it be checked once more.
        if !sum.is_empty() && !real.eq_ignore_ascii_case(sum) {
            return Err(Wrong::At(put.at));
        }
        let file = put.file.as_ref().ok_or(No::Gone)?;
        platform::write_at(file, data, at)?;
        put.at += data.len() as u64;
        if put.at - put.safe >= STEP {
            put.settle()?;
        }
        Ok(put.at)
    }

    /// Everything is here: it gets its name, and that name is returned.
    pub fn end(&self, root: &Root, guest: i64, id: &str) -> Result<String, Wrong> {
        let one = self.one(guest, id)?;
        let mut put = locked(&one);
        if put.at != put.new.size {
            return Err(Wrong::At(put.at));
        }
        put.settle()?;
        let file = put.file.take().ok_or(No::Gone)?;
        let now = platform::stamp(&file.metadata()?);
        let modified = if put.new.modified > 0 { ticks(put.new.modified) } else { now.modified };
        // Until now it was hidden, as everything that is only half there.
        let like = platform::Stamp { modified, attributes: 0, ..now };
        let done = platform::finish(&file, &like).map_err(Wrong::from).and_then(|()| {
            drop(file);
            give_name(root, &put.new, &put.part)
        });
        match done {
            Ok(name) => {
                let _ = std::fs::remove_file(platform::long(&put.note()));
                drop(put);
                locked(&self.0).remove(id);
                Ok(name)
            }
            Err(e) => {
                // It is still whole, so asking again is enough.
                put.file = platform::open_part(&put.part, platform::Way::Usual, false).ok();
                Err(e)
            }
        }
    }

    pub fn stop(&self, guest: i64, id: &str) -> Result<(), Wrong> {
        let put = self.one(guest, id)?;
        locked(&self.0).remove(id);
        let mut put = locked(&put);
        put.file = None;
        for file in [put.part.clone(), put.note()] {
            let _ = std::fs::remove_file(platform::long(&file));
        }
        Ok(())
    }

    /// Before the end of the program, or when nobody is there any more.
    pub fn close(&self) {
        for (_, put) in locked(&self.0).drain() {
            let mut put = locked(&put);
            let _ = put.settle();
            put.file = None;
        }
    }
}

fn give_name(root: &Root, new: &New, part: &Path) -> Result<String, Wrong> {
    let mut name = new.name.clone();
    for n in 2..1000 {
        let told = joined(&new.path, &name);
        let at = root.free(&told)?;
        let Ok(meta) = std::fs::symlink_metadata(platform::long(&at)) else {
            platform::publish(part, &at, false)?;
            return Ok(name);
        };
        match new.taken {
            Taken::Ask => {
                let stamp = platform::stamp(&meta);
                return Err(Wrong::Taken(stamp.size, crate::files::people(stamp.modified)));
            }
            Taken::Replace if meta.is_file() => change::put_away(root, &told, &at)?,
            Taken::Replace => return Err(trouble("A folder has this name.")),
            Taken::Both => {
                let (stem, ending) = match new.name.rfind('.').filter(|at| *at > 0) {
                    Some(at) => new.name.split_at(at),
                    None => (new.name.as_str(), ""),
                };
                name = format!("{stem} ({n}){ending}");
            }
        }
    }
    Err(trouble("No free name was found."))
}

/// Parts that nobody has gone on with for a week.
pub fn tidy(root: &Root) {
    let folder = root.path.join(sync::names::OURS).join("page");
    for entry in std::fs::read_dir(platform::long(&folder)).into_iter().flatten().flatten() {
        let old = entry.metadata().and_then(|m| m.modified()).is_ok_and(|m| m.elapsed().is_ok_and(|e| e > LEFT));
        if old {
            let _ = std::fs::remove_file(platform::long(&entry.path()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sum(data: &[u8]) -> String {
        Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect()
    }
    fn new(name: &str, size: usize, taken: Taken) -> New {
        New { share: 1, path: String::new(), name: name.into(), size: size as u64, modified: 1_600_000_000_000, taken }
    }

    #[test]
    fn a_file_comes_in_pieces() {
        let dir = tempfile::tempdir().unwrap();
        let root = Root::new(dir.path()).unwrap();
        let data: Vec<u8> = (0..PIECE + 5000).map(|n| (n % 251) as u8).collect();
        let (puts, one) = (Puts::default(), new("film.mp4", data.len(), Taken::Ask));
        let (id, at) = puts.begin(&root, 7, one.clone()).unwrap();
        assert_eq!(at, 0);
        assert_eq!(puts.add(7, &id, 0, &data[..PIECE], &sum(b"other")), Err(Wrong::At(0)), "it came in broken");
        assert_eq!(puts.add(8, &id, 0, &data[..PIECE], &sum(&data[..PIECE])), Err(Wrong::No(No::Gone)), "not theirs");
        assert_eq!(puts.add(7, &id, 0, &data[..PIECE], &sum(&data[..PIECE])), Ok(PIECE as u64));
        assert_eq!(puts.add(7, &id, 0, &data[..PIECE], &sum(&data[..PIECE])), Err(Wrong::At(PIECE as u64)), "twice");
        assert_eq!(puts.end(&root, 7, &id), Err(Wrong::At(PIECE as u64)), "not all of it is here");
        assert!(!dir.path().join("film.mp4").exists());
        // The program ends, and a new one goes on.
        puts.close();
        let puts = Puts::default();
        assert_eq!(puts.begin(&root, 7, one.clone()).unwrap(), (id.clone(), PIECE as u64));
        let rest = &data[PIECE..];
        assert_eq!(puts.add(7, &id, PIECE as u64, &[rest, b"more"].concat(), ""), Err(Wrong::No(No::Bad)), "too much");
        puts.add(7, &id, PIECE as u64, rest, &sum(rest)).unwrap();
        assert_eq!(puts.end(&root, 7, &id).unwrap(), "film.mp4");
        assert!(std::fs::read(dir.path().join("film.mp4")).unwrap() == data);
        let there = platform::look(&dir.path().join("film.mp4")).unwrap();
        assert_eq!(crate::files::people(there.modified), 1_600_000_000_000);
        assert_eq!(std::fs::read_dir(dir.path().join(".kaeru/page")).unwrap().count(), 0, "nothing is left behind");
        // The name is taken now.
        assert_eq!(puts.begin(&root, 7, one), Err(Wrong::Taken(data.len() as u64, 1_600_000_000_000)));
    }

    #[test]
    fn a_name_that_is_taken() {
        let dir = tempfile::tempdir().unwrap();
        let root = Root::new(dir.path()).unwrap();
        let puts = Puts::default();
        std::fs::write(dir.path().join("a.txt"), "before").unwrap();
        let bring = |text: &str, taken| {
            let (id, _) = puts.begin(&root, 1, new("a.txt", text.len(), taken)).unwrap();
            puts.add(1, &id, 0, text.as_bytes(), &sum(text.as_bytes())).unwrap();
            puts.end(&root, 1, &id).unwrap()
        };
        assert_eq!(bring("second", Taken::Both), "a (2).txt");
        assert_eq!(bring("third one", Taken::Both), "a (3).txt");
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "before");
        assert_eq!(bring("newer", Taken::Replace), "a.txt");
        assert_eq!(std::fs::read_to_string(dir.path().join("a.txt")).unwrap(), "newer");
        let date = std::fs::read_dir(dir.path().join(".kaeru/old")).unwrap().next().unwrap().unwrap().path();
        assert_eq!(std::fs::read_to_string(date.join("a.txt")).unwrap(), "before", "the one before is kept");
        // An empty file, one that was given up, and names that lead out.
        let (id, _) = puts.begin(&root, 1, new("empty", 0, Taken::Ask)).unwrap();
        assert_eq!(puts.end(&root, 1, &id).unwrap(), "empty");
        let (id, _) = puts.begin(&root, 1, new("given up", 10, Taken::Ask)).unwrap();
        assert!(puts.stop(2, &id).is_err() && puts.stop(1, &id).is_ok() && puts.stop(1, &id).is_err());
        for bad in ["../x", "a/b", "", ".kaeru", "nul", "x:y", r"..\x"] {
            assert_eq!(puts.begin(&root, 1, new(bad, 1, Taken::Both)), Err(Wrong::No(No::Bad)), "{bad:?}");
        }
        let huge = New { size: u64::MAX / 2, ..new("huge", 1, Taken::Ask) };
        assert!(matches!(puts.begin(&root, 1, huge), Err(Wrong::No(No::Trouble(_)))));
        for n in 0..OPEN {
            puts.begin(&root, 3, new(&format!("n{n}"), 5, Taken::Ask)).unwrap();
        }
        assert!(puts.begin(&root, 3, new("one more", 5, Taken::Ask)).is_err());
    }
}
