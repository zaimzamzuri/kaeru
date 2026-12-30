//! What this computer knows of its backups somewhere else. All of it can be learned again from the place, with the password.

use crate::cut::{Spot, Sum};
use crate::list::{Head, Source};
use crate::locked;
use crate::store::Place;
use engine::keep::Keep;
use engine::place::Place as Here;
use platform::Stamp;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::{Deserialize, Serialize};
use std::collections::HashSet;
use std::path::Path;
use std::sync::Mutex;

type Result<T> = std::result::Result<T, String>;

/// Something in the notes that nobody expects: the file is damaged, or its disk is full.
fn bad(e: impl std::fmt::Display) -> String {
    format!("Kaeru's notes of the backups cannot be used: {e}")
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wishes {
    /// Minutes from one to the next. Zero: only by hand.
    pub every: u32,
    pub keep: Keep,
    pub leave_out: Vec<String>,
    /// Megabits in a second, as lines are sold. Zero: as fast as it goes.
    pub limit: u32,
    /// Also files that first have to be downloaded from a cloud.
    pub online: bool,
    /// Whether it also comes by itself where what goes over the line costs something, and without the plug.
    pub metered: bool,
    pub battery: bool,
}

impl Default for Wishes {
    fn default() -> Self {
        let keep = Keep { latest: 3, hours: Some(0), ..Keep::default() };
        let leave_out = engine::leave::usual();
        Wishes { every: 24 * 60, keep, leave_out, limit: 0, online: false, metered: false, battery: true }
    }
}

/// A folder that is kept, and its name in every date.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Root {
    pub name: String,
    pub from: Here,
}

/// What the last run could not do, and what it did.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Last {
    /// Some of those that could not be read, and why.
    pub missed: Vec<(String, String)>,
    /// How much went over the line, and in how many milliseconds.
    pub sent: u64,
    pub time: i64,
    /// Something that is no failure, but should be known.
    pub note: String,
    /// So many files are only in a cloud and were left out.
    pub online: u64,
    /// So many links could not be taken along.
    pub links: u64,
}

/// What is different from the last date. It is counted over several runs if one was interrupted.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Since {
    pub files: u64,
    pub bytes: u64,
    pub gone: u64,
}

#[derive(Debug, Clone)]
pub struct Backup {
    pub id: i64,
    /// The number by which the place knows it.
    pub token: String,
    pub name: String,
    /// Empty: it was only opened, to bring something back.
    pub roots: Vec<Root>,
    pub place: Place,
    /// Sealed by the system.
    pub secret: Vec<u8>,
    pub public: String,
    /// The secret key, sealed with the password. If it is lost at the place it is brought there again.
    pub key: Vec<u8>,
    /// What marks the dates, sealed by the system.
    pub marker: Vec<u8>,
    pub wishes: Wishes,
    pub created: i64,
    pub tried: Option<i64>,
    /// When it was last certain that everything is there.
    pub done: Option<i64>,
    /// When all packs were last looked for.
    pub looked: Option<i64>,
    pub problem: String,
    /// How often in a row it did not succeed.
    pub vain: u32,
    pub last: Last,
    /// None: the last date has everything as it is now.
    pub since: Option<Since>,
}

/// A file or folder as it was at the last run.
#[derive(Debug, Clone, PartialEq)]
pub struct Known {
    pub path: String,
    pub folder: bool,
    pub stamp: Stamp,
    /// None: a folder.
    pub sum: Option<Sum>,
    pub parts: Vec<Sum>,
    /// Who may read, write and run it. Only on a Mac and on Linux.
    pub mode: u32,
    /// Where it leads, if it is a link.
    pub link: String,
    /// The date that has this version, if a newer one could not be read.
    pub old: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Dated {
    pub head: Head,
    pub pinned: bool,
    /// Its file has arrived.
    pub there: bool,
    /// Something of it is missing at the place.
    pub broken: bool,
    /// Packs that it needs, by their number here.
    pub packs: Vec<u32>,
}

/// How far a pack is.
const SENT: i64 = 0;
const THERE: i64 = 1;
const GOING: i64 = 2;

pub struct Notes(Mutex<Connection>);

const TABLES: &str = "
CREATE TABLE IF NOT EXISTS backups(id INTEGER PRIMARY KEY, token TEXT NOT NULL, name TEXT NOT NULL, roots TEXT NOT NULL,
  place TEXT NOT NULL, secret BLOB NOT NULL, public TEXT NOT NULL, key BLOB NOT NULL, marker BLOB NOT NULL,
  wishes TEXT NOT NULL, created INTEGER NOT NULL, tried INTEGER, done INTEGER, looked INTEGER, problem TEXT NOT NULL,
  vain INTEGER NOT NULL, last TEXT NOT NULL, since TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS packs(n INTEGER PRIMARY KEY, backup INTEGER NOT NULL, name TEXT NOT NULL, size INTEGER NOT NULL,
  state INTEGER NOT NULL, UNIQUE(backup, name));
CREATE TABLE IF NOT EXISTS parts(backup INTEGER NOT NULL, sum BLOB NOT NULL, pack INTEGER NOT NULL, at INTEGER NOT NULL,
  size INTEGER NOT NULL, raw INTEGER NOT NULL, PRIMARY KEY(backup, sum)) WITHOUT ROWID;
CREATE INDEX IF NOT EXISTS parts_of ON parts(pack);
CREATE TABLE IF NOT EXISTS files(backup INTEGER NOT NULL, path TEXT NOT NULL, folder INTEGER NOT NULL, size INTEGER NOT NULL,
  modified INTEGER NOT NULL, created INTEGER NOT NULL, attributes INTEGER NOT NULL, sum BLOB, parts BLOB NOT NULL,
  old TEXT NOT NULL, mode INTEGER NOT NULL, link TEXT NOT NULL, PRIMARY KEY(backup, path)) WITHOUT ROWID;
CREATE TABLE IF NOT EXISTS dates(backup INTEGER NOT NULL, date TEXT NOT NULL, head TEXT NOT NULL, packs BLOB NOT NULL,
  pinned INTEGER NOT NULL, there INTEGER NOT NULL, broken INTEGER NOT NULL, PRIMARY KEY(backup, date)) WITHOUT ROWID;
PRAGMA user_version = 1;";

fn json<T: Serialize>(what: &T) -> Result<String> {
    serde_json::to_string(what).map_err(bad)
}

fn from<T: serde::de::DeserializeOwned>(text: &str) -> rusqlite::Result<T> {
    serde_json::from_str(text)
        .map_err(|e| rusqlite::Error::FromSqlConversionFailure(0, rusqlite::types::Type::Text, Box::new(e)))
}

fn backup_of(r: &Row) -> rusqlite::Result<Backup> {
    let text = |n: usize| r.get_ref(n)?.as_str().map_err(rusqlite::Error::from);
    Ok(Backup {
        id: r.get(0)?,
        token: r.get(1)?,
        name: r.get(2)?,
        roots: from(text(3)?)?,
        place: from(text(4)?)?,
        secret: r.get(5)?,
        public: r.get(6)?,
        key: r.get(7)?,
        marker: r.get(8)?,
        wishes: from(text(9)?)?,
        created: r.get(10)?,
        tried: r.get(11)?,
        done: r.get(12)?,
        looked: r.get(13)?,
        problem: r.get(14)?,
        vain: r.get(15)?,
        last: from(text(16)?)?,
        since: from(text(17)?)?,
    })
}

fn sum_of(data: &[u8]) -> Sum {
    data.try_into().unwrap_or_default()
}

fn known_of(r: &Row) -> rusqlite::Result<Known> {
    let number = |n: usize| r.get::<_, i64>(n).map(|v| v as u64);
    Ok(Known {
        path: r.get(0)?,
        folder: r.get(1)?,
        stamp: Stamp { size: number(2)?, modified: number(3)?, created: number(4)?, attributes: number(5)? as u32 },
        sum: r.get_ref(6)?.as_blob_or_null()?.map(sum_of),
        parts: r.get_ref(7)?.as_blob()?.as_chunks::<32>().0.to_vec(),
        old: r.get(8)?,
        mode: r.get(9)?,
        link: r.get(10)?,
    })
}

const FILE: &str = "path, folder, size, modified, created, attributes, sum, parts, old, mode, link";
const BACKUP: &str = "id, token, name, roots, place, secret, public, key, marker, wishes, created, tried, done, looked,
    problem, vain, last, since";

fn put_file(db: &Connection, id: i64, k: &Known) -> rusqlite::Result<()> {
    let s = &k.stamp;
    let mut put = db.prepare_cached("INSERT OR REPLACE INTO files VALUES(?,?,?,?,?,?,?,?,?,?,?,?)")?;
    let (size, modified, created) = (s.size as i64, s.modified as i64, s.created as i64);
    let parts = k.parts.concat();
    put.execute(params![
        id,
        k.path,
        k.folder,
        size,
        modified,
        created,
        s.attributes,
        k.sum,
        parts,
        k.old,
        k.mode,
        k.link
    ])?;
    Ok(())
}

impl Notes {
    pub fn open(folder: &Path) -> Result<Notes> {
        let db = Connection::open(folder.join("offsite.db")).map_err(bad)?;
        db.busy_timeout(std::time::Duration::from_secs(10)).map_err(bad)?;
        db.pragma_update(None, "journal_mode", "WAL").map_err(bad)?;
        // What was removed at the place must not come back in the notes when the power fails.
        db.pragma_update(None, "synchronous", "FULL").map_err(bad)?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(bad)?;
        if version > 1 {
            return Err("The notes of the backups are from a newer Kaeru.".into());
        }
        db.execute_batch(TABLES).map_err(bad)?;
        Ok(Notes(Mutex::new(db)))
    }

    fn with<T>(&self, work: impl FnOnce(&mut Connection) -> rusqlite::Result<T>) -> Result<T> {
        work(&mut locked(&self.0)).map_err(bad)
    }

    // The backups

    pub fn all(&self) -> Result<Vec<Backup>> {
        self.with(|db| {
            db.prepare_cached(&format!("SELECT {BACKUP} FROM backups ORDER BY id"))?.query_map([], backup_of)?.collect()
        })
    }

    pub fn backup(&self, id: i64) -> Result<Backup> {
        let found = self.with(|db| {
            db.prepare_cached(&format!("SELECT {BACKUP} FROM backups WHERE id=?"))?
                .query_row([id], backup_of)
                .optional()
        })?;
        found.ok_or_else(|| format!("There is no backup {id} somewhere else. kaeru offsite shows them."))
    }

    fn write(db: &Connection, b: &Backup) -> Result<i64> {
        let (roots, place, wishes) = (json(&b.roots)?, json(&b.place)?, json(&b.wishes)?);
        db.execute(
            "INSERT OR REPLACE INTO backups VALUES(?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?,?)",
            params![
                (b.id != 0).then_some(b.id),
                b.token,
                b.name,
                roots,
                place,
                b.secret,
                b.public,
                b.key,
                b.marker,
                wishes,
                b.created,
                b.tried,
                b.done,
                b.looked,
                b.problem,
                b.vain,
                json(&b.last)?,
                json(&b.since)?
            ],
        )
        .map_err(bad)?;
        Ok(db.last_insert_rowid())
    }

    /// A new backup gets its number.
    pub fn add(&self, b: &Backup) -> Result<i64> {
        Notes::write(&locked(&self.0), b)
    }

    /// Changes something of a backup. Whoever else wants to change it waits meanwhile.
    pub fn change(&self, id: i64, how: impl FnOnce(&mut Backup)) -> Result<Backup> {
        let db = locked(&self.0);
        let ask = format!("SELECT {BACKUP} FROM backups WHERE id=?");
        let found = db.query_row(&ask, [id], backup_of).optional().map_err(bad)?;
        let mut b = found.ok_or("This backup was forgotten meanwhile.")?;
        how(&mut b);
        Notes::write(&db, &b)?;
        Ok(b)
    }

    pub fn forget(&self, id: i64) -> Result<()> {
        self.with(|db| {
            let all = db.transaction()?;
            for table in ["files", "parts", "packs", "dates"] {
                all.execute(&format!("DELETE FROM {table} WHERE backup=?"), [id])?;
            }
            all.execute("DELETE FROM backups WHERE id=?", [id])?;
            all.commit()
        })
    }

    // Packs and parts

    /// Notes a pack before it goes, so that it is found again when nobody could note that it had arrived.
    pub fn going_out(&self, id: i64, name: &str, size: u64, parts: &[(Sum, Spot)]) -> Result<u32> {
        self.with(|db| {
            let all = db.transaction()?;
            all.execute("INSERT INTO packs VALUES(NULL,?,?,?,?)", params![id, name, size as i64, SENT])?;
            let pack = all.last_insert_rowid();
            {
                let mut put = all.prepare_cached("INSERT OR REPLACE INTO parts VALUES(?,?,?,?,?,?)")?;
                for (sum, s) in parts {
                    put.execute(params![id, sum, pack, s.at, s.size, s.raw])?;
                }
            }
            all.commit()?;
            Ok(pack as u32)
        })
    }

    /// A pack that was there before this computer knew of it.
    pub fn add_pack(&self, id: i64, name: &str, size: u64) -> Result<u32> {
        self.with(|db| {
            let known = db
                .prepare_cached("SELECT n FROM packs WHERE backup=? AND name=?")?
                .query_row(params![id, name], |r| r.get(0));
            if let Some(known) = known.optional()? {
                return Ok(known);
            }
            db.execute("INSERT INTO packs VALUES(NULL,?,?,?,?)", params![id, name, size as i64, THERE])?;
            Ok(db.last_insert_rowid() as u32)
        })
    }

    pub fn add_parts(&self, id: i64, parts: &[(Sum, u32, Spot)]) -> Result<()> {
        self.with(|db| {
            let all = db.transaction()?;
            for (sum, pack, s) in parts {
                let mut put = all.prepare_cached("INSERT OR REPLACE INTO parts VALUES(?,?,?,?,?,?)")?;
                put.execute(params![id, sum, pack, s.at, s.size, s.raw])?;
            }
            all.commit()
        })
    }

    pub fn arrived(&self, pack: u32) -> Result<()> {
        self.with(|db| db.execute("UPDATE packs SET state=? WHERE n=?", [THERE, pack.into()])).map(drop)
    }

    /// Forgets a pack and everything in it.
    pub fn drop_pack(&self, pack: u32) -> Result<()> {
        self.with(|db| {
            let all = db.transaction()?;
            all.execute("DELETE FROM parts WHERE pack=?", [pack])?;
            all.execute("DELETE FROM packs WHERE n=?", [pack])?;
            all.commit()
        })
    }

    /// Nothing new may count on these any more. Only then they are removed at the place.
    pub fn may_go(&self, packs: &[u32]) -> Result<()> {
        self.with(|db| {
            let all = db.transaction()?;
            for pack in packs {
                all.execute("DELETE FROM parts WHERE pack=?", [pack])?;
                all.execute("UPDATE packs SET state=? WHERE n=?", [GOING, (*pack).into()])?;
            }
            all.commit()
        })
    }

    /// Number, name, size, and how far it is: on its way, there, or to be removed.
    pub fn packs(&self, id: i64) -> Result<Vec<(u32, String, u64, Way)>> {
        self.with(|db| {
            let mut ask = db.prepare_cached("SELECT n, name, size, state FROM packs WHERE backup=?")?;
            let all = ask.query_map([id], |r| {
                let way = match r.get(3)? {
                    SENT => Way::Sent,
                    THERE => Way::There,
                    _ => Way::Going,
                };
                Ok((r.get(0)?, r.get(1)?, r.get::<_, i64>(2)? as u64, way))
            })?;
            all.collect()
        })
    }

    /// Whether a part is on its way or there.
    pub fn has(&self, id: i64, sum: &Sum) -> Result<bool> {
        self.with(|db| db.prepare_cached("SELECT 1 FROM parts WHERE backup=? AND sum=?")?.exists(params![id, sum]))
    }

    pub fn has_all(&self, id: i64, sums: &[Sum]) -> Result<bool> {
        self.with(|db| {
            let mut ask = db.prepare_cached("SELECT 1 FROM parts WHERE backup=? AND sum=?")?;
            for sum in sums {
                if !ask.exists(params![id, sum])? {
                    return Ok(false);
                }
            }
            Ok(true)
        })
    }

    /// Where these parts are: the number of the pack, its name, and the place in it. None: one of them is not known to be there.
    pub fn spots(&self, id: i64, sums: &[Sum]) -> Result<Option<Vec<(u32, String, Spot)>>> {
        self.with(|db| {
            let mut ask = db.prepare_cached(
                "SELECT k.n, k.name, p.at, p.size, p.raw FROM parts p JOIN packs k ON k.n=p.pack
                 WHERE p.backup=? AND p.sum=? AND k.state=1",
            )?;
            let mut out = Vec::with_capacity(sums.len());
            for sum in sums {
                let one = |r: &Row| Ok((r.get(0)?, r.get(1)?, Spot { at: r.get(2)?, size: r.get(3)?, raw: r.get(4)? }));
                match ask.query_row(params![id, sum], one).optional()? {
                    Some(spot) => out.push(spot),
                    None => return Ok(None),
                }
            }
            Ok(Some(out))
        })
    }

    // Files

    pub fn file(&self, id: i64, path: &str) -> Result<Option<Known>> {
        self.with(|db| {
            let mut ask = db.prepare_cached(&format!("SELECT {FILE} FROM files WHERE backup=? AND path=?"))?;
            ask.query_row(params![id, path], known_of).optional()
        })
    }

    /// Everything in one step, and with it what is different from the last date.
    pub fn write_files(&self, id: i64, put: &[Known], drop: &[String], since: Option<Since>) -> Result<()> {
        let since = since.map(|s| json(&s)).transpose()?;
        self.with(|db| {
            let all = db.transaction()?;
            for file in put {
                put_file(&all, id, file)?;
            }
            for path in drop {
                all.prepare_cached("DELETE FROM files WHERE backup=? AND path=?")?.execute(params![id, path])?;
            }
            if let Some(since) = since {
                all.execute("UPDATE backups SET since=? WHERE id=?", params![since, id])?;
            }
            all.commit()
        })
    }

    /// Some files in the order of their paths, beginning after this one.
    pub fn files_after(&self, id: i64, path: Option<&str>, most: usize) -> Result<Vec<Known>> {
        self.with(|db| {
            // No path is empty, so all of them come after the empty one.
            let ask = format!("SELECT {FILE} FROM files WHERE backup=? AND path>? ORDER BY path LIMIT ?");
            db.prepare_cached(&ask)?.query_map(params![id, path.unwrap_or(""), most as i64], known_of)?.collect()
        })
    }

    // Dates

    pub fn put_date(&self, id: i64, date: &Dated) -> Result<()> {
        // The parts of the list are only needed by whoever opens it, and then they come from the place.
        let head = json(&Head { parts: Vec::new(), ..date.head.clone() })?;
        let packs: Vec<u8> = date.packs.iter().flat_map(|n| n.to_le_bytes()).collect();
        let packs = zstd::bulk::compress(&packs, 3).map_err(bad)?;
        self.with(|db| {
            let put = "INSERT OR REPLACE INTO dates VALUES(?,?,?,?,?,?,?)";
            db.execute(put, params![id, date.head.date, head, packs, date.pinned, date.there, date.broken])
        })?;
        Ok(())
    }

    /// The file of a date has arrived, so from now on the backup has everything as it was then.
    pub fn date_arrived(&self, id: i64, date: &str) -> Result<()> {
        self.with(|db| {
            let all = db.transaction()?;
            all.execute("UPDATE dates SET there=1 WHERE backup=? AND date=?", params![id, date])?;
            all.execute("UPDATE backups SET since='null' WHERE id=?", [id])?;
            all.commit()
        })
    }

    /// These packs are not at the place any more, or not whole. What needs them is broken, and what is in them is sent again.
    pub fn lost(&self, id: i64, packs: &HashSet<u32>) -> Result<()> {
        for date in self.dates(id)?.iter().filter(|d| !d.broken && d.packs.iter().any(|p| packs.contains(p))) {
            self.with(|db| {
                db.execute("UPDATE dates SET broken=1 WHERE backup=? AND date=?", params![id, date.head.date])
            })?;
        }
        packs.iter().try_for_each(|pack| self.drop_pack(*pack))
    }

    /// The newest first.
    pub fn dates(&self, id: i64) -> Result<Vec<Dated>> {
        self.dated(id, true)
    }

    /// The same without the packs, which are many.
    pub fn heads(&self, id: i64) -> Result<Vec<Dated>> {
        self.dated(id, false)
    }

    fn dated(&self, id: i64, packs: bool) -> Result<Vec<Dated>> {
        self.with(|db| {
            let mut ask = db.prepare_cached("SELECT head, pinned, packs, there, broken FROM dates WHERE backup=?")?;
            let all = ask.query_map([id], |r| {
                let head = from(r.get_ref(0)?.as_str()?)?;
                let mut out = Dated { head, pinned: r.get(1)?, there: r.get(3)?, broken: r.get(4)?, packs: Vec::new() };
                if packs {
                    let odd =
                        |e| rusqlite::Error::FromSqlConversionFailure(2, rusqlite::types::Type::Blob, Box::new(e));
                    let all = zstd::stream::decode_all(r.get_ref(2)?.as_blob()?).map_err(odd)?;
                    out.packs = all.as_chunks::<4>().0.iter().map(|n| u32::from_le_bytes(*n)).collect();
                }
                Ok(out)
            })?;
            // Not by their names: twice a year the clock goes over the same hour again.
            let mut all = all.collect::<rusqlite::Result<Vec<_>>>()?;
            all.sort_by_key(|d| std::cmp::Reverse(d.head.made));
            Ok(all)
        })
    }

    pub fn drop_date(&self, id: i64, date: &str) -> Result<()> {
        self.with(|db| db.execute("DELETE FROM dates WHERE backup=? AND date=?", params![id, date])).map(drop)
    }

    pub fn pin(&self, id: i64, date: &str, on: bool) -> Result<bool> {
        self.with(|db| db.execute("UPDATE dates SET pinned=? WHERE backup=? AND date=?", params![on, id, date]))
            .map(|n| n > 0)
    }

    /// Packs that no date needs.
    pub fn needless(&self, id: i64) -> Result<Vec<u32>> {
        let needed: HashSet<u32> = self.dates(id)?.into_iter().flat_map(|d| d.packs).collect();
        Ok(self.packs(id)?.into_iter().map(|p| p.0).filter(|n| !needed.contains(n)).collect())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    Sent,
    There,
    Going,
}

impl Backup {
    pub fn sources(&self) -> Vec<Source> {
        let path = |r: &Root| r.from.now().unwrap_or_else(|| r.from.shown()).to_string_lossy().into_owned();
        self.roots.iter().map(|r| Source { name: r.name.clone(), path: path(r) }).collect()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_written_is_read_again() {
        let dir = tempfile::tempdir().unwrap();
        let notes = Notes::open(dir.path()).unwrap();
        let new = Backup {
            id: 0,
            token: "t".into(),
            name: "Work".into(),
            roots: vec![Root { name: "a".into(), from: Here::of(dir.path()).unwrap() }],
            place: Place::Folder { path: "/x".into() },
            secret: vec![1, 2],
            public: "p".into(),
            key: vec![3],
            marker: vec![4],
            wishes: Wishes::default(),
            created: 5,
            tried: None,
            done: None,
            looked: None,
            problem: String::new(),
            vain: 0,
            last: Last::default(),
            since: None,
        };
        let id = notes.add(&new).unwrap();
        let b = notes
            .change(id, |b| (b.problem, b.done, b.since) = ("none".into(), Some(9), Some(Since::default())))
            .unwrap();
        let read = notes.backup(id).unwrap();
        assert_eq!(
            (read.problem.as_str(), read.done, &read.roots, &read.wishes),
            ("none", Some(9), &b.roots, &b.wishes)
        );
        assert!(notes.backup(id + 1).is_err() && notes.change(id + 1, |_| ()).is_err());

        // A part only counts for a list when its pack has arrived.
        let (one, two) = ([1; 32], [2; 32]);
        let spot = Spot { at: 7, size: 8, raw: 9 };
        let pack = notes.going_out(id, "ab", 100, &[(one, spot)]).unwrap();
        assert!(notes.has(id, &one).unwrap() && !notes.has_all(id, &[one, two]).unwrap());
        assert_eq!(notes.spots(id, &[one]).unwrap(), None);
        notes.arrived(pack).unwrap();
        assert_eq!(notes.spots(id, &[one, one]).unwrap().unwrap(), vec![(pack, "ab".to_string(), spot); 2]);
        assert_eq!(notes.packs(id).unwrap(), [(pack, "ab".into(), 100, Way::There)]);

        let stamp = Stamp { size: 9, modified: 1 << 57, created: 0, attributes: 1 };
        let file = |path: &str| Known {
            path: path.into(),
            folder: false,
            stamp,
            sum: Some(one),
            parts: vec![one, two],
            mode: 0o750,
            link: "there".into(),
            old: String::new(),
        };
        let folder = Known { folder: true, sum: None, parts: Vec::new(), ..file("a") };
        notes.write_files(id, &[file(r"a\ä"), folder.clone(), file(r"a\b")], &[], None).unwrap();
        assert_eq!(notes.backup(id).unwrap().since, Some(Since::default()));
        assert_eq!(notes.file(id, r"a\ä").unwrap(), Some(file(r"a\ä")));
        assert_eq!(notes.files_after(id, None, 2).unwrap(), [folder, file(r"a\b")]);
        assert_eq!(notes.files_after(id, Some(r"a\b"), 2).unwrap(), [file(r"a\ä")]);
        let since = Some(Since { files: 1, bytes: 2, gone: 3 });
        notes.write_files(id, &[], &[r"a\b".into()], since).unwrap();
        assert_eq!((notes.file(id, r"a\b").unwrap(), notes.backup(id).unwrap().since), (None, since));

        // A pack goes when the last date that needs it has gone.
        let date = |name: &str, packs: &[u32]| Dated {
            head: Head { date: name.into(), made: if name.ends_with('2') { 2 } else { 1 }, ..Head::default() },
            pinned: false,
            there: false,
            broken: false,
            packs: packs.into(),
        };
        let other = notes.going_out(id, "cd", 5, &[(two, spot)]).unwrap();
        notes.put_date(id, &date("2026-01-01", &[pack, other])).unwrap();
        notes.put_date(id, &date("2026-01-02", &[other])).unwrap();
        assert_eq!(notes.dates(id).unwrap(), [date("2026-01-02", &[other]), date("2026-01-01", &[pack, other])]);
        assert!(notes.needless(id).unwrap().is_empty());
        assert!(notes.pin(id, "2026-01-02", true).unwrap() && !notes.pin(id, "2026-01-03", true).unwrap());
        notes.date_arrived(id, "2026-01-02").unwrap();
        assert!(notes.heads(id).unwrap()[0].pinned && notes.backup(id).unwrap().since.is_none());
        assert_eq!(notes.heads(id).unwrap().iter().map(|d| d.there).collect::<Vec<_>>(), [true, false]);
        notes.drop_date(id, "2026-01-01").unwrap();
        assert_eq!(notes.needless(id).unwrap(), [pack]);
        notes.may_go(&[pack]).unwrap();
        assert!(!notes.has(id, &one).unwrap() && notes.packs(id).unwrap()[0].3 == Way::Going);
        notes.drop_pack(pack).unwrap();
        notes.lost(id, &HashSet::from([other])).unwrap();
        assert!(notes.heads(id).unwrap()[0].broken && !notes.has(id, &two).unwrap());
        notes.going_out(id, "ef", 5, &[(two, spot)]).unwrap();
        drop(notes);
        let notes = Notes::open(dir.path()).unwrap();
        assert_eq!((notes.packs(id).unwrap().len(), notes.all().unwrap().len()), (1, 1));
        notes.forget(id).unwrap();
        assert!(notes.all().unwrap().is_empty() && notes.packs(id).unwrap().is_empty());
    }
}
