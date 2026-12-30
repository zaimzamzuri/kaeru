//! Copies of files that other programs have open. No other program can look into a vault, so it gets a copy that only this user
//! can read, in Kaeru's own folder. What is saved there goes back into the vault within seconds, and the copy is deleted when
//! the vault is locked. A copy that a program still has open is never torn away from it.
//!
//! Backups, folders that are kept the same and the page for phones leave this folder out: they know its name.

use crate::moves::{Names, Show, names_in, out_of};
use crate::tree::{Result, Trouble, Vault, join, split};
use platform::{Stamp, Way, long};
use serde::{Deserialize, Serialize};
use std::io;
use std::path::{Path, PathBuf};
use std::time::Instant;

/// Says on the disk where a copy belongs, so that nothing is lost after a crash.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Note {
    vault: String,
    path: String,
    /// The copy keeps its name, also when the file in the vault gets another one: a program may have it open under it.
    name: String,
    /// The copy as it was when it was the same as in the vault.
    stamp: Stamp,
    sum: String,
    /// What was in the vault at that time: its size and time.
    inside: (u64, u64),
}

#[derive(Debug)]
pub struct Lent {
    pub id: String,
    pub file: PathBuf,
    folder: PathBuf,
    note: Note,
    /// It was seen like this the last time. When it stays like that, nobody is writing any more.
    seen: Option<Stamp>,
    /// It did not work, so it is not tried again before this.
    pub rests: Option<Instant>,
    pub problem: String,
    /// It could not be put away, because these programs have it open. An empty list: nobody says which.
    pub held: Option<Vec<String>>,
}

/// Whether a copy could be put away.
#[derive(Debug, PartialEq)]
pub enum End {
    Gone,
    /// These programs have it open.
    Held(Vec<String>),
}

fn folder(data: &Path) -> PathBuf {
    data.join(platform::LENT)
}

fn sum_of(from: &mut dyn io::Read) -> io::Result<String> {
    let (mut sum, mut some) = (blake3::Hasher::new(), vec![0; 1 << 20]);
    loop {
        match from.read(&mut some)? {
            0 => return Ok(sum.finalize().to_hex().to_string()),
            n => drop(sum.update(&some[..n])),
        }
    }
}

/// What programs put beside a file while they work on it.
fn is_scrap(name: &str) -> bool {
    let name = name.to_lowercase();
    name.starts_with("~$")
        || name.starts_with(".~")
        || name.starts_with("._")
        || name == ".ds_store"
        || name == "thumbs.db"
        || [".tmp", ".temp", ".part", ".crdownload", ".kaeru-part", "~"].iter().any(|end| name.ends_with(end))
}

/// Which programs have it open. An empty list: somebody has, but nobody says who.
#[cfg(windows)]
fn holders(file: &Path) -> Option<Vec<String>> {
    let users = platform::users_of(file).unwrap_or_default();
    if users.is_empty() && !platform::is_in_use(file) {
        return None;
    }
    let names = platform::Names::now();
    let mut all: Vec<String> = users.iter().filter_map(|pid| Some(platform::program(*pid, &names)?.name)).collect();
    all.sort();
    all.dedup();
    Some(all)
}

#[cfg(not(windows))]
fn holders(_: &Path) -> Option<Vec<String>> {
    None
}

/// Copies that a crash has left behind. Those that nobody has changed go away at once; the others wait for their vault.
pub fn left(data: &Path) -> Vec<Lent> {
    let mut out = Vec::new();
    let mut known = Vec::new();
    for entry in std::fs::read_dir(folder(data)).into_iter().flatten().flatten() {
        let at = entry.path();
        let Some(id) = entry.file_name().to_str().and_then(|n| n.strip_suffix(".json")).map(str::to_string) else {
            continue;
        };
        let note = std::fs::read(&at).ok().and_then(|n| serde_json::from_slice::<Note>(&n).ok());
        let Some(note) = note else { continue };
        let folder = at.with_extension("");
        let file = folder.join(&note.name);
        let lent = Lent::of(id.clone(), file, folder, note);
        if lent.is_untouched() && lent.put_away().is_ok() {
            continue;
        }
        known.push(id);
        out.push(lent);
    }
    // A copy that was never finished has no note. Nobody can have worked on it.
    for entry in std::fs::read_dir(folder(data)).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if entry.path().is_dir() && !known.contains(&name) {
            let _ = std::fs::remove_dir_all(entry.path());
        }
    }
    let _ = std::fs::remove_dir(folder(data));
    out
}

impl Lent {
    fn of(id: String, file: PathBuf, folder: PathBuf, note: Note) -> Lent {
        Lent { id, file, folder, note, seen: None, rests: None, problem: String::new(), held: None }
    }

    /// Makes a copy for another program.
    pub fn new(data: &Path, vault: &Vault, id: &str, path: &str, show: &Show) -> Result<Lent> {
        let node = vault.find(path)?.ok_or_else(|| Trouble::Other(format!("{path} is not in the vault any more.")))?;
        let own = crate::hex(&platform::random(6));
        let folder = folder(data).join(&own);
        std::fs::create_dir_all(long(&folder))?;
        platform::only_mine(&folder)?;
        let file = folder.join(split(path).1);
        let made = (|| {
            out_of(vault, &node, &file, false, show)?;
            let sum = sum_of(&mut platform::open_source(&file, Way::Usual, false)?)?;
            let stamp = platform::look(&file)?;
            let (vault, path, name) = (id.into(), path.into(), split(path).1.into());
            let note = Note { vault, path, name, stamp, sum, inside: (node.size, node.modified) };
            let lent = Lent::of(own, file.clone(), folder.clone(), note);
            lent.write()?;
            Ok(lent)
        })();
        if made.is_err() {
            let _ = std::fs::remove_dir_all(long(&folder));
        }
        made
    }

    pub fn vault(&self) -> &str {
        &self.note.vault
    }
    pub fn path(&self) -> &str {
        &self.note.path
    }

    fn write(&self) -> io::Result<()> {
        let at = self.folder.with_extension("json");
        let part = self.folder.with_extension("json.new");
        std::fs::write(long(&part), serde_json::to_vec(&self.note)?)?;
        platform::publish(&part, &at, true)
    }

    /// The file or its folder has another name in the vault now.
    pub fn moved(&mut self, from: &str, to: &str) {
        let rest = self.note.path.strip_prefix(from).filter(|r| r.is_empty() || r.starts_with('/'));
        if let Some(rest) = rest {
            self.note.path = format!("{to}{rest}");
            let _ = self.write();
        }
    }

    fn extras(&self) -> Vec<PathBuf> {
        let all = std::fs::read_dir(long(&self.folder)).into_iter().flatten().flatten().map(|e| e.path());
        all.filter(|p| p.file_name() != self.file.file_name() && p.is_file())
            .filter(|p| p.file_name().is_some_and(|n| !is_scrap(&n.to_string_lossy())))
            .collect()
    }

    fn is_untouched(&self) -> bool {
        self.extras().is_empty()
            && match platform::look(&self.file) {
                Ok(now) => {
                    now.same_content(&self.note.stamp, false)
                        || platform::open_source(&self.file, Way::Usual, false)
                            .and_then(|mut f| sum_of(&mut f))
                            .is_ok_and(|sum| sum == self.note.sum)
                }
                Err(e) => e.kind() == io::ErrorKind::NotFound,
            }
    }

    /// Puts what was saved into the vault. `last`: there is no later time for it. Ok(true): something went in.
    pub fn look(&mut self, vault: &Vault, last: bool) -> Result<bool> {
        let now = match platform::look(&self.file) {
            // Some programs write a new file and give it the old name. For a moment there is none.
            Err(e) if e.kind() == io::ErrorKind::NotFound => return Ok(false),
            now => now?,
        };
        if now.same_content(&self.note.stamp, false) {
            return Ok(false);
        }
        if !last && self.seen != Some(now) {
            self.seen = Some(now);
            return Ok(false);
        }
        // Nobody writes to it while it is read, or it waits.
        let sum = sum_of(&mut platform::open_source(&self.file, Way::Usual, true)?)?;
        if sum == self.note.sum {
            self.note.stamp = now;
            self.write()?;
            return Ok(false);
        }
        let there = vault.find(&self.note.path)?;
        let as_known = there.as_ref().is_some_and(|n| (n.size, n.modified) == self.note.inside);
        let mut path = self.note.path.clone();
        if !as_known {
            // Somebody else has changed it in the vault meanwhile, or removed it, or its folder. Both stay.
            let above = split(&path).0;
            let above = if vault.folder(above).is_ok() { above } else { "" };
            let names = names_in(vault, above)?;
            let name = split(&path).1;
            path = join(above, &if names.has(name) { names.free(name) } else { name.into() });
        }
        let mut from = platform::open_source(&self.file, Way::Usual, true)?;
        vault.put(&path, &mut from, &now, as_known, |_| true)?;
        drop(from);
        let node = vault.find(&path)?.ok_or_else(|| Trouble::Other(format!("{path} did not arrive.")))?;
        self.note = Note { path, stamp: now, sum, inside: (node.size, node.modified), ..self.note.clone() };
        self.write()?;
        Ok(true)
    }

    /// Takes over what is new and deletes the copy, unless a program has it open.
    pub fn end(&mut self, vault: &Vault) -> Result<End> {
        if let Some(programs) = holders(&self.file).filter(|_| self.file.exists()) {
            // It may have been saved meanwhile.
            let _ = self.look(vault, false);
            return Ok(End::Held(programs));
        }
        self.look(vault, true)?;
        let mut names = None;
        for extra in self.extras() {
            let above = split(&self.note.path).0;
            let above = if vault.folder(above).is_ok() { above } else { "" };
            let names: &mut Names = match &mut names {
                Some(names) => names,
                none => none.insert(names_in(vault, above)?),
            };
            let name = extra.file_name().unwrap_or_default().to_string_lossy().into_owned();
            let name = if names.has(&name) { names.free(&name) } else { name };
            let mut from = platform::open_source(&extra, Way::Usual, true)?;
            vault.put(&join(above, &name), &mut from, &platform::look(&extra)?, false, |_| true)?;
            names.add(&name);
            drop(from);
            std::fs::remove_file(long(&extra))?;
        }
        match self.put_away() {
            Ok(()) => Ok(End::Gone),
            // Somebody has opened it right now.
            Err(_) if holders(&self.file).is_some() => Ok(End::Held(holders(&self.file).unwrap_or_default())),
            Err(e) => Err(e.into()),
        }
    }

    /// The copy goes first and the note last.
    fn put_away(&self) -> io::Result<()> {
        if self.file.exists() {
            let _ = platform::unlock(&self.file);
            std::fs::remove_file(long(&self.file))?;
        }
        if self.folder.exists() {
            std::fs::remove_dir_all(long(&self.folder))?;
        }
        std::fs::remove_file(self.folder.with_extension("json"))?;
        // The last one takes the folder of all copies along.
        let _ = self.folder.parent().map(std::fs::remove_dir);
        Ok(())
    }
}
