//! Files that are there more than once. It only reports them. Files count as the same when every byte is: first by size, then by
//! a few samples, and then by the checksum of all of it.

use crate::check::{Check, End, Found, OF_WINDOWS};
use crate::copy::{self, Buffers, Sum};
use crate::model::Note;
use platform::{Stamp, Way, long};
use serde::Serialize;
use std::collections::{BTreeMap, HashMap};
use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

/// So much is read at the beginning, in the middle and at the end before all of it is read.
const SAMPLE: usize = 64 << 10;

/// Some files with the same content.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Group {
    pub size: u64,
    pub files: Vec<Twin>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Twin {
    pub path: PathBuf,
    pub modified: i64,
    /// Other names of this very file. They take no room of their own.
    pub names: Vec<PathBuf>,
}

/// What all of them come to.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize)]
pub struct Total {
    pub groups: usize,
    /// So many files are there although another one has the same content, and so much room they take.
    pub extra: u64,
    pub bytes: u64,
}

impl Group {
    fn extra(&self) -> u64 {
        self.files.len() as u64 - 1
    }
}

impl Total {
    pub fn of(groups: &[Group]) -> Total {
        Total {
            groups: groups.len(),
            extra: groups.iter().map(Group::extra).sum(),
            bytes: groups.iter().map(|g| g.extra() * g.size).sum(),
        }
    }
}

/// The most room first.
pub fn sort(groups: &mut [Group]) {
    groups.sort_by(|a, b| {
        (b.extra() * b.size).cmp(&(a.extra() * a.size)).then_with(|| a.files[0].path.cmp(&b.files[0].path))
    });
}

/// Without those that lie within another one.
pub fn apart(places: Vec<PathBuf>) -> Vec<PathBuf> {
    let real: Vec<PathBuf> = places.iter().map(|p| platform::true_path(p).unwrap_or_else(|_| p.clone())).collect();
    let within = |a: usize, b: usize| platform::is_within(&real[a], &real[b]);
    let keep: Vec<bool> =
        (0..real.len()).map(|a| !(0..real.len()).any(|b| a != b && within(a, b) && (!within(b, a) || b < a))).collect();
    places.into_iter().zip(keep).filter_map(|(p, keep)| keep.then_some(p)).collect()
}

/// A file that was seen. There can be millions, so the folder is only a number.
struct Seen {
    place: usize,
    folder: u32,
    name: OsString,
    stamp: Stamp,
}

struct One {
    place: usize,
    stamp: Stamp,
    twin: Twin,
}

fn sample(path: &Path, size: u64) -> io::Result<Sum> {
    let file = platform::open_source(path, Way::Usual, false)?;
    let mut sum = blake3::Hasher::new();
    let mut room = vec![0; SAMPLE];
    for at in [0, size / 2, size - SAMPLE as u64] {
        let got = platform::read_at(&file, Way::Usual, &mut room, at)?;
        sum.update(&room[..got]);
    }
    Ok(*sum.finalize().as_bytes())
}

impl Check {
    fn not_read(&self, path: &Path, stamp: Stamp, note: Note, detail: Option<String>) {
        self.add(Found::unread(&path.to_string_lossy(), stamp, note, detail));
    }

    /// Every file that is large enough, and the folders they are in.
    fn gather(&self, places: &[PathBuf], least: u64) -> Result<(Vec<PathBuf>, Vec<Seen>), End> {
        let (mut folders, mut files) = (Vec::new(), Vec::new());
        let mut open: Vec<(usize, PathBuf)> = places.iter().cloned().enumerate().rev().collect();
        while let Some((place, folder)) = open.pop() {
            if self.control.stopped() {
                return Err(End::Stopped);
            }
            self.show(&folder.to_string_lossy());
            let list = match std::fs::read_dir(long(&folder)) {
                Ok(list) => list,
                Err(e) => {
                    let (note, detail) = self.wrong(place, &e)?;
                    self.not_read(&folder, crate::check::NOTHING, note, detail);
                    continue;
                }
            };
            let number = folders.len() as u32;
            let mut used = false;
            for entry in list.flatten() {
                let Ok(meta) = entry.metadata() else { continue };
                let (name, stamp) = (entry.file_name(), platform::stamp(&meta));
                if platform::is_link(&meta) || platform::is_online_only(stamp.attributes) {
                    continue;
                }
                let shown = name.to_string_lossy();
                if meta.is_dir() {
                    if folder.parent().is_some() || !OF_WINDOWS.contains(&shown.to_lowercase().as_str()) {
                        open.push((place, folder.join(&name)));
                    }
                    continue;
                }
                // A copy that Kaeru has not finished yet.
                let unfinished = shown.starts_with('.') && shown.ends_with(".kaeru");
                if stamp.size >= least.max(1) && !unfinished {
                    used = true;
                    files.push(Seen { place, folder: number, name, stamp });
                }
            }
            if used {
                folders.push(folder);
            }
        }
        Ok((folders, files))
    }

    /// Files of one size that could be the same: each file once, whatever its names are, and only with samples that fit.
    fn alike(&self, class: &[Seen], folders: &[PathBuf], out: &mut Vec<Vec<One>>) -> Result<(), End> {
        let mut ones: Vec<One> = Vec::new();
        let mut known_keys: HashMap<String, usize> = HashMap::new();
        for seen in class {
            let path = folders[seen.folder as usize].join(&seen.name);
            match platform::key_of(&path) {
                Ok(key) => match known_keys.get(&key) {
                    Some(at) => ones[*at].twin.names.push(path),
                    None => {
                        known_keys.insert(key, ones.len());
                        let twin =
                            Twin { path, modified: crate::engine::people(seen.stamp.modified), names: Vec::new() };
                        ones.push(One { place: seen.place, stamp: seen.stamp, twin });
                    }
                },
                Err(e) => {
                    let (note, detail) = self.wrong(seen.place, &e)?;
                    self.not_read(&path, seen.stamp, note, detail);
                }
            }
        }
        let size = class[0].stamp.size;
        if ones.len() < 2 || size <= 3 * SAMPLE as u64 {
            out.extend((ones.len() > 1).then_some(ones));
            return Ok(());
        }
        let mut by_sample: BTreeMap<Sum, Vec<One>> = BTreeMap::new();
        for one in ones {
            if self.control.stopped() {
                return Err(End::Stopped);
            }
            self.show(&one.twin.path.to_string_lossy());
            match sample(&one.twin.path, size) {
                Ok(sum) => by_sample.entry(sum).or_default().push(one),
                Err(e) => {
                    let (note, detail) = self.wrong(one.place, &e)?;
                    self.not_read(&one.twin.path, one.stamp, note, detail);
                }
            }
        }
        out.extend(by_sample.into_values().filter(|g| g.len() > 1));
        Ok(())
    }

    pub(crate) fn twins(&self, places: &[PathBuf], least: u64, buffers: &mut Buffers) -> Result<(), End> {
        let mut classes = Vec::new();
        {
            let (folders, mut files) = self.gather(places, least)?;
            // The largest first: they are worth the most, also if somebody stops it on the way.
            files.sort_by(|a, b| {
                b.stamp.size.cmp(&a.stamp.size).then(a.folder.cmp(&b.folder)).then_with(|| a.name.cmp(&b.name))
            });
            for class in files.chunk_by(|a, b| a.stamp.size == b.stamp.size).filter(|c| c.len() > 1) {
                self.alike(class, &folders, &mut classes)?;
            }
        }
        let all = || classes.iter().flatten();
        self.begins(all().count() as u64, all().map(|o| o.stamp.size).sum());
        for class in classes {
            let size = class[0].stamp.size;
            let mut same: BTreeMap<Sum, Vec<Twin>> = BTreeMap::new();
            for one in class {
                if self.control.stopped() {
                    return Err(End::Stopped);
                }
                let path = one.twin.path.clone();
                self.show(&path.to_string_lossy());
                let before = self.so_far();
                let sum = self.reads(&path, one.place, &mut |file, way| {
                    copy::sum(file, way, size, buffers, &self.control, &|at| self.is_at(before + at.min(size)))
                })?;
                // Somebody may have written to it in the meantime.
                let still = platform::look(&path).is_ok_and(|s| s.same_content(&one.stamp, false));
                match sum {
                    Ok(sum) if still => same.entry(sum).or_default().push(one.twin),
                    Ok(_) => self.not_read(&path, one.stamp, Note::Changing, None),
                    Err((note, detail)) => self.not_read(&path, one.stamp, note, detail),
                }
                self.is_at(before + size);
                self.one_more();
            }
            self.found_twins(same.into_values().filter(|f| f.len() > 1).map(|files| Group { size, files }));
        }
        Ok(())
    }
}
