//! Looking into backups and fetching something from them. Nothing here can change one.

use crate::files::{self, Entry, Listing, Open, Piece};
use crate::hub::Ask;
use crate::places::{No, Root};
use serde::Deserialize;
use serde_json::{Value, json};
use std::path::PathBuf;

const MOST: usize = 20_000;

/// A backup that is shared.
#[derive(Clone)]
pub struct Back {
    pub id: i64,
    pub ask: Ask,
}

#[derive(Deserialize)]
struct Date {
    date: String,
    at: i64,
    bytes: u64,
    missed: u64,
}

#[derive(Deserialize)]
struct About {
    here: bool,
    dates: Vec<Date>,
}

#[derive(Deserialize)]
struct Seen {
    name: String,
    path: String,
    folder: bool,
    size: u64,
    modified: i64,
    missing: bool,
    text: Option<String>,
    old: Option<String>,
}

#[derive(Deserialize)]
struct Found {
    all: usize,
    entries: Vec<Seen>,
}

#[derive(Deserialize)]
struct Taken {
    path: String,
    folder: bool,
    modified: i64,
    place: Option<PathBuf>,
    sum: Option<String>,
}

#[derive(Deserialize)]
struct Lot {
    folder: PathBuf,
    all: Vec<Vec<Taken>>,
}

fn read<T: for<'d> Deserialize<'d>>(said: Value) -> Result<T, No> {
    serde_json::from_value(said).map_err(|e| No::Trouble(e.to_string()))
}

impl Back {
    fn ask(&self, what: &str, args: Value) -> Result<Value, No> {
        (self.ask)(what, &args).map_err(No::Trouble)
    }

    fn about(&self) -> Result<About, No> {
        let about: About = read(self.ask("backup", json!({ "id": self.id }))?)?;
        if about.here { Ok(about) } else { Err(No::Trouble("The drive of this backup is not connected.".into())) }
    }

    /// `2026-12-30 14-00/Photos/a.jpg`: the date, and the path as the backup writes it. Only a date that is really there.
    fn parts(&self, told: &str) -> Result<(String, String), No> {
        let (date, path) = told.split_once('/').unwrap_or((told, ""));
        if path.contains('\\') || !self.about()?.dates.iter().any(|d| d.date == date) {
            return Err(No::Gone);
        }
        Ok((date.into(), path.replace('/', "\\")))
    }

    /// First the dates, and then what was there at that time.
    pub fn list(&self, told: &str, letters: &str) -> Result<Listing, No> {
        if told.is_empty() {
            let note = |n| if n == 0 { String::new() } else { format!("{n} could not be read") };
            let all = self.about()?.dates.into_iter().map(|d| Entry {
                name: d.date,
                folder: true,
                size: d.bytes,
                modified: d.at,
                note: note(d.missed),
                ..Entry::default()
            });
            return Ok(Listing { entries: all.collect(), more: false });
        }
        let (date, path) = self.parts(told)?;
        let what = json!({ "id": self.id, "date": date, "path": path, "search": letters, "most": MOST });
        let found: Found = read(self.ask("backup_browse", what)?)?;
        let start = if path.is_empty() { 0 } else { path.len() + 1 };
        let entry = |s: Seen| {
            let within = if letters.trim().is_empty() { "" } else { s.path.rsplit_once('\\').map_or("", |(f, _)| f) };
            let note = match (s.missing, s.text, s.old) {
                (true, text, _) => {
                    format!("not in this backup: {}", text.unwrap_or_else(|| "it could not be read".into()))
                }
                (_, _, Some(old)) => format!("from {old}"),
                _ => String::new(),
            };
            let within = within.get(start..).unwrap_or_default().replace('\\', "/");
            Entry { name: s.name, within, folder: s.folder, size: s.size, modified: s.modified, online: false, note }
        };
        Ok(Listing { more: found.all > found.entries.len(), entries: found.entries.into_iter().map(entry).collect() })
    }

    fn take(&self, date: &str, paths: &[String]) -> Result<(Root, Vec<Vec<Taken>>), No> {
        let lot: Lot = read(self.ask("backup_take", json!({ "id": self.id, "date": date, "paths": paths }))?)?;
        Ok((Root::new(&lot.folder)?, lot.all))
    }

    /// A file, and the checksum that it had when it was put there.
    pub fn open(&self, told: &str) -> Result<(Open, Option<blake3::Hash>), No> {
        let (date, path) = self.parts(told)?;
        let (root, mut all) = self.take(&date, &[path])?;
        let one = all.pop().and_then(|mut one| if one.len() == 1 { one.pop() } else { None }).filter(|t| !t.folder);
        let one = one.ok_or(No::Bad)?;
        let place = one.place.ok_or_else(|| No::Trouble("There is nothing of it in this backup.".into()))?;
        root.is_inside(&place)?;
        Ok((files::open_at(&place)?, sum_of(one.sum)))
    }

    /// Everything that was chosen, for an archive. What the backup could not read then is not in it.
    pub fn pieces(&self, told: &[String]) -> Result<(Root, Vec<Piece>), No> {
        let parts = told.iter().map(|t| self.parts(t)).collect::<Result<Vec<_>, _>>()?;
        let date = parts.first().ok_or(No::Bad)?.0.clone();
        if parts.iter().any(|(d, _)| *d != date) {
            return Err(No::Trouble("Choose from one date at a time.".into()));
        }
        let paths: Vec<String> = parts.into_iter().map(|(_, p)| p).collect();
        let (root, all) = self.take(&date, &paths)?;
        let mut out = Vec::new();
        for ((path, name), entries) in paths.iter().zip(files::own_names(told)).zip(all) {
            for e in entries.into_iter().filter(|e| e.folder || e.place.is_some()) {
                let rest = e.path.get(path.len()..).unwrap_or_default().trim_start_matches('\\').replace('\\', "/");
                let name = if rest.is_empty() { name.clone() } else { format!("{name}/{rest}") };
                out.push(Piece { name, at: e.place, modified: e.modified, sum: sum_of(e.sum) });
            }
        }
        Ok((root, out))
    }
}

fn sum_of(text: Option<String>) -> Option<blake3::Hash> {
    text.and_then(|t| blake3::Hash::from_hex(t).ok())
}
