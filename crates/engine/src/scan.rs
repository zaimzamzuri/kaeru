//! Looks for everything that belongs to a job, and at what is in the target already, so that questions come at the
//! beginning and not after an hour.

use crate::copy::Control;
use crate::model::*;
use crate::store::Store;
use platform::{Stamp, long};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// What happens to a file whose name is taken.
pub fn decide(work: Work, how: IfExists, source: &Stamp, there: &Stamp, coarse: bool) -> (ItemState, Option<Decision>) {
    // Same size and time say enough to leave a copy out, but not enough to remove an original.
    if work == Work::Copy && source.same_content(there, coarse) {
        return (ItemState::Same, None);
    }
    let newer = source.modified > there.modified && !source.same_content(there, coarse);
    match how {
        IfExists::Ask => (ItemState::Question, None),
        IfExists::Skip => (ItemState::Skipped, None),
        IfExists::Newer if !newer => (ItemState::Skipped, None),
        IfExists::Newer | IfExists::Replace => (ItemState::Waiting, Some(Decision::Replace)),
        IfExists::Both => (ItemState::Waiting, Some(Decision::Both)),
    }
}

struct Seen {
    stamp: Stamp,
    folder: bool,
}

/// What a folder of the target holds, by name. None: it is not there yet.
fn holds(folder: &Path) -> Option<HashMap<String, Seen>> {
    let list = std::fs::read_dir(long(folder)).ok()?;
    let of = |e: std::fs::DirEntry| {
        let meta = e.metadata().ok()?;
        let seen = Seen { stamp: platform::stamp(&meta), folder: meta.is_dir() };
        Some((e.file_name().to_string_lossy().to_lowercase(), seen))
    };
    Some(list.flatten().filter_map(of).collect())
}

pub struct Scan<'a> {
    pub store: &'a Store,
    pub job: &'a Job,
    pub target: &'a Path,
    pub control: &'a Control,
    pub tally: &'a Mutex<Tally>,
    pub now: &'a dyn Fn(&str),
    found: Vec<Item>,
}

/// A folder that is still to be looked at: its root, its path below it, where it is, and where it goes if that is there.
struct Folder {
    root: usize,
    path: String,
    from: PathBuf,
    to: Option<PathBuf>,
}

impl<'a> Scan<'a> {
    pub fn new(
        store: &'a Store,
        job: &'a Job,
        target: &'a Path,
        control: &'a Control,
        tally: &'a Mutex<Tally>,
        now: &'a dyn Fn(&str),
    ) -> Self {
        Scan { store, job, target, control, tally, now, found: Vec::new() }
    }

    fn add(&mut self, item: Item) -> Result<(), String> {
        if item.kind != ItemKind::Folder || item.state == ItemState::Failed {
            self.tally.lock().unwrap().found(item.state, item.stamp.size);
        }
        self.found.push(item);
        if self.found.len() >= 2_000 { self.flush() } else { Ok(()) }
    }

    fn flush(&mut self) -> Result<(), String> {
        self.store.add_items(self.job.id, &self.found)?;
        self.found.clear();
        Ok(())
    }

    fn item(root: usize, path: String, kind: ItemKind, stamp: Stamp) -> Item {
        Item {
            id: 0,
            root,
            path,
            kind,
            stamp,
            state: ItemState::Waiting,
            durable: 0,
            source_key: None,
            part_key: None,
            last: None,
            decision: None,
            note: None,
            detail: None,
        }
    }

    fn failed(&mut self, mut item: Item, note: Note, detail: Option<String>) -> Result<(), String> {
        // A folder counts as one thing that did not work.
        (item.state, item.note, item.detail, item.stamp.size) = (ItemState::Failed, Some(note), detail, 0);
        self.add(item)
    }

    fn file(&mut self, root: usize, path: String, stamp: Stamp, there: Option<&Seen>) -> Result<(), String> {
        let mut item = Self::item(root, path, ItemKind::File, stamp);
        match there {
            Some(seen) if seen.folder => return self.failed(item, Note::FolderThere, None),
            Some(seen) => {
                let coarse = self.job.target.volume.coarse_times() || self.job.roots[root].from.volume.coarse_times();
                (item.state, item.decision) =
                    decide(self.job.work, self.job.options.if_exists, &item.stamp, &seen.stamp, coarse);
                item.note = matches!(item.state, ItemState::Question | ItemState::Skipped).then_some(Note::There);
            }
            None => {}
        }
        if item.state == ItemState::Waiting && item.stamp.size > self.job.target.volume.largest_file() {
            return self.failed(item, Note::TooBig, None);
        }
        self.add(item)
    }

    /// `roots` says where each of them is now. False: it was stopped, and begins anew the next time.
    pub fn run(mut self, roots: &[PathBuf]) -> Result<bool, String> {
        self.store.begin_scan(self.job.id)?;
        *self.tally.lock().unwrap() = Tally::default();
        let mut folders: Vec<Folder> = Vec::new();
        let there = holds(self.target);
        for (root, from) in roots.iter().enumerate() {
            let name = &self.job.roots[root].name;
            let seen = there.as_ref().and_then(|t| t.get(&name.to_lowercase()));
            let meta = match std::fs::symlink_metadata(long(from)) {
                Ok(meta) => meta,
                Err(e) => {
                    let none = Stamp { size: 0, modified: 0, created: 0, attributes: 0 };
                    let item = Self::item(root, String::new(), ItemKind::File, none);
                    let note = if e.kind() == io::ErrorKind::NotFound { Note::Missing } else { Note::Denied };
                    self.failed(item, note, Some(e.to_string()))?;
                    continue;
                }
            };
            let stamp = platform::stamp(&meta);
            let moves = self.job.work == Work::Move && self.job.roots[root].from.volume.id == self.job.target.volume.id;
            if moves && seen.is_none() {
                // The same drive, and the name is free: it only gets another place, however large it is.
                let stamp = Stamp { size: if meta.is_dir() { 0 } else { stamp.size }, ..stamp };
                self.add(Self::item(root, String::new(), ItemKind::Whole, stamp))?;
            } else if platform::is_link(&meta) {
                self.link(root, String::new(), stamp)?;
            } else if meta.is_dir() {
                let to = there.is_some().then(|| self.target.join(name));
                folders.push(Folder { root, path: String::new(), from: from.clone(), to });
            } else {
                self.file(root, String::new(), stamp, seen)?;
            }
        }
        folders.reverse();
        while let Some(folder) = folders.pop() {
            if self.control.stopped() {
                return Ok(false);
            }
            (self.now)(if folder.path.is_empty() { &self.job.roots[folder.root].name } else { &folder.path });
            self.folder(folder, &mut folders)?;
        }
        self.flush()?;
        self.store.end_scan(self.job.id)?;
        Ok(true)
    }

    fn link(&mut self, root: usize, path: String, stamp: Stamp) -> Result<(), String> {
        let mut item = Self::item(root, path, ItemKind::File, Stamp { size: 0, ..stamp });
        (item.state, item.note) = (ItemState::Skipped, Some(Note::Link));
        self.add(item)
    }

    fn folder(&mut self, folder: Folder, folders: &mut Vec<Folder>) -> Result<(), String> {
        let Folder { root, path, from, to } = folder;
        let none = Stamp { size: 0, modified: 0, created: 0, attributes: 0 };
        let stamp = platform::look(&from).unwrap_or(none);
        let item = Self::item(root, path.clone(), ItemKind::Folder, Stamp { size: 0, ..stamp });
        let list = match std::fs::read_dir(long(&from)) {
            Ok(list) => list,
            Err(e) => return self.failed(item, Note::Denied, Some(e.to_string())),
        };
        let there = to.as_deref().and_then(holds);
        self.add(item)?;
        let (mut files, mut below) = (Vec::new(), Vec::new());
        for entry in list {
            let named = entry.and_then(|e| Ok((e.metadata()?, e.file_name())));
            let (meta, name) = match named {
                Ok(named) => named,
                Err(e) => {
                    let item = Self::item(root, path.clone(), ItemKind::File, none);
                    self.failed(item, Note::Unreadable, Some(e.to_string()))?;
                    continue;
                }
            };
            let stamp = platform::stamp(&meta);
            let shown = name.to_string_lossy().into_owned();
            let path = if path.is_empty() { shown.clone() } else { format!("{path}\\{shown}") };
            if name.to_str().is_none() {
                let item = Self::item(root, path, ItemKind::File, stamp);
                self.failed(item, Note::Name, Some("The name has letters that do not exist.".into()))?;
            } else if platform::is_link(&meta) {
                self.link(root, path, stamp)?;
            } else if meta.is_dir() {
                let seen = there.as_ref().is_some_and(|t| t.contains_key(&shown.to_lowercase()));
                below.push(Folder {
                    root,
                    path,
                    from: from.join(&name),
                    to: seen.then(|| to.as_ref().unwrap().join(&name)),
                });
            } else {
                files.push((path, stamp, shown.to_lowercase()));
            }
        }
        for (path, stamp, name) in files {
            self.file(root, path, stamp, there.as_ref().and_then(|t| t.get(&name)))?;
        }
        folders.extend(below.into_iter().rev());
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_taken_name_is_never_overwritten_without_a_word() {
        let old = Stamp { size: 10, modified: 1_000_000_000, created: 1, attributes: 0 };
        let new = Stamp { modified: 2_000_000_000, ..old };
        let go = |how, source: &Stamp, there: &Stamp| decide(Work::Copy, how, source, there, false);
        assert_eq!(go(IfExists::Ask, &new, &old), (ItemState::Question, None));
        assert_eq!(go(IfExists::Ask, &old, &old), (ItemState::Same, None));
        assert_eq!(go(IfExists::Newer, &new, &old), (ItemState::Waiting, Some(Decision::Replace)));
        assert_eq!(go(IfExists::Newer, &old, &new), (ItemState::Skipped, None));
        assert_eq!(go(IfExists::Both, &new, &old), (ItemState::Waiting, Some(Decision::Both)));
        // An original is never removed because something of the same size and time is there.
        assert_eq!(decide(Work::Move, IfExists::Ask, &old, &old, false), (ItemState::Question, None));
        assert_eq!(decide(Work::Move, IfExists::Newer, &old, &old, false), (ItemState::Skipped, None));
        // FAT rounds times.
        let round = Stamp { modified: old.modified + 15_000_000, ..old };
        assert_eq!(decide(Work::Copy, IfExists::Ask, &old, &round, true), (ItemState::Same, None));
        assert_eq!(decide(Work::Copy, IfExists::Ask, &old, &round, false), (ItemState::Question, None));
    }
}
