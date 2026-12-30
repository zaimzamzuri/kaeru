//! What is in the shared folders: here, and on each of the other computers. In a database of its own.

use crate::key::Key;
use crate::names;
use crate::versions::Versions;
use crate::words::{Item, Way};
use crate::{from_hex, hex, locked};
use engine::place::Place;
use rusqlite::{Connection, OptionalExtension, Row as Line, params};
use std::path::Path;
use std::sync::Mutex;

pub type Result<T> = std::result::Result<T, String>;

const SMALLEST_BLOCK: u64 = 256 << 10;
const LARGEST_BLOCK: u64 = 16 << 20;
/// What the list of blocks may have at most: it is sent in one message.
const MOST_BLOCKS: u64 = 400_000;
/// No file is larger than this.
pub const LARGEST: u64 = LARGEST_BLOCK * MOST_BLOCKS;
/// So many files are sent, or written into the database, in one go.
pub const PAGE: usize = 1000;

/// How large the blocks of a file are. It follows from its size alone, so that every computer cuts it the same way.
pub fn block_size(size: u64) -> u64 {
    let mut block = SMALLEST_BLOCK;
    while (block < 4 << 20 && size > block * 2048) || size > block * MOST_BLOCKS {
        block *= 2;
    }
    block
}

/// The checksum of a file is that of the list of its blocks, together with its size.
pub fn sum_of(size: u64, list: &[u8]) -> String {
    let mut all = blake3::Hasher::new_derive_key("Kaeru 2026-12-29 a file as the list of its blocks");
    all.update(&size.to_be_bytes());
    all.update(list);
    all.finalize().to_hex().to_string()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Device {
    pub n: i64,
    pub key: Key,
    pub name: String,
    /// The user gave this address. Empty: it is found by itself.
    pub fixed: String,
    /// Where it was the last time.
    pub at: String,
    pub added: i64,
    pub seen: Option<i64>,
    pub paused: bool,
    /// Files that it sends come in without a question.
    pub takes: bool,
    /// What is copied here goes to its clipboard by itself.
    pub clips_out: bool,
    /// What it sends of its clipboard goes into the one here without a question.
    pub clips_in: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Share {
    pub n: i64,
    pub id: String,
    pub label: String,
    pub place: Place,
    pub way: Way,
    pub leave_out: Vec<String>,
    /// How many days what was replaced or removed is kept. 0: for ever.
    pub days: u32,
    pub paused: bool,
    pub started: bool,
    pub looked: bool,
    pub maker: bool,
    pub epoch: u64,
    pub created: i64,
    /// When all of them were the same the last time.
    pub same: Option<i64>,
}

/// A file or folder of a shared folder on this computer.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Row {
    pub item: Item,
    /// Its time as the drive keeps it. Some keep it less exactly than the version says.
    pub disk: u64,
    /// It is only here, because this computer does not give away what it changes.
    pub own: bool,
}

pub struct Index {
    db: Mutex<Connection>,
    /// For long lists, so that nobody waits for them.
    read: Mutex<Connection>,
}

fn say(e: impl std::fmt::Display) -> String {
    format!("Kaeru's list of shared files cannot be used: {e}")
}

const TABLES: &str = "
CREATE TABLE note(name TEXT PRIMARY KEY, value BLOB NOT NULL) WITHOUT ROWID;
CREATE TABLE device(n INTEGER PRIMARY KEY AUTOINCREMENT, key TEXT NOT NULL UNIQUE, name TEXT NOT NULL, fixed TEXT NOT NULL,
  at TEXT NOT NULL, added INTEGER NOT NULL, seen INTEGER, paused INTEGER NOT NULL DEFAULT 0);
CREATE TABLE share(n INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL UNIQUE, label TEXT NOT NULL, place TEXT NOT NULL,
  way TEXT NOT NULL, leave_out TEXT NOT NULL, days INTEGER NOT NULL, paused INTEGER NOT NULL, started INTEGER NOT NULL,
  looked INTEGER NOT NULL, maker INTEGER NOT NULL, epoch INTEGER NOT NULL, created INTEGER NOT NULL, same INTEGER);
CREATE TABLE partner(share INTEGER NOT NULL, device INTEGER NOT NULL, epoch INTEGER NOT NULL DEFAULT 0, seq INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(share, device)) WITHOUT ROWID;
CREATE TABLE no_thanks(device INTEGER NOT NULL, id TEXT NOT NULL, PRIMARY KEY(device, id)) WITHOUT ROWID;
CREATE TABLE item(share INTEGER NOT NULL, key TEXT NOT NULL, path TEXT NOT NULL, folder INTEGER NOT NULL, gone INTEGER NOT NULL,
  size INTEGER NOT NULL, modified INTEGER NOT NULL, created INTEGER NOT NULL, attributes INTEGER NOT NULL, sum BLOB,
  versions TEXT NOT NULL, disk INTEGER NOT NULL, own INTEGER NOT NULL, seq INTEGER NOT NULL, PRIMARY KEY(share, key)) WITHOUT ROWID;
CREATE UNIQUE INDEX item_seq ON item(share, seq);
CREATE INDEX item_sum ON item(sum) WHERE sum IS NOT NULL;
CREATE TABLE away(share INTEGER NOT NULL, key TEXT NOT NULL, device INTEGER NOT NULL, path TEXT NOT NULL, folder INTEGER NOT NULL,
  gone INTEGER NOT NULL, size INTEGER NOT NULL, modified INTEGER NOT NULL, created INTEGER NOT NULL, attributes INTEGER NOT NULL,
  sum BLOB, versions TEXT NOT NULL, PRIMARY KEY(share, key, device)) WITHOUT ROWID;
CREATE INDEX away_sum ON away(share, sum) WHERE sum IS NOT NULL;
CREATE TABLE blocks(sum BLOB NOT NULL UNIQUE, list BLOB NOT NULL);
";

/// What came with the second version: things that are sent once.
const SENDING: &str = "
ALTER TABLE device ADD COLUMN takes INTEGER NOT NULL DEFAULT 0;
ALTER TABLE device ADD COLUMN clips_out INTEGER NOT NULL DEFAULT 0;
ALTER TABLE device ADD COLUMN clips_in INTEGER NOT NULL DEFAULT 0;
CREATE TABLE parcel(n INTEGER PRIMARY KEY AUTOINCREMENT, id TEXT NOT NULL, device INTEGER NOT NULL, out INTEGER NOT NULL,
  label TEXT NOT NULL, files INTEGER NOT NULL, bytes INTEGER NOT NULL, stage TEXT NOT NULL, goal TEXT NOT NULL,
  listed INTEGER NOT NULL, here_files INTEGER NOT NULL, here_bytes INTEGER NOT NULL, missed INTEGER NOT NULL,
  why TEXT NOT NULL, made INTEGER NOT NULL, ended INTEGER, UNIQUE(device, out, id));
CREATE TABLE piece(parcel INTEGER NOT NULL, n INTEGER NOT NULL, path TEXT NOT NULL, source TEXT NOT NULL, folder INTEGER NOT NULL,
  size INTEGER NOT NULL, modified INTEGER NOT NULL, created INTEGER NOT NULL, attributes INTEGER NOT NULL, state INTEGER NOT NULL,
  safe INTEGER NOT NULL DEFAULT 0, why TEXT NOT NULL DEFAULT '', PRIMARY KEY(parcel, n)) WITHOUT ROWID;
";

const ITEM: &str = "path, folder, gone, size, modified, created, attributes, sum, versions";

fn item_at(r: &Line, at: usize) -> rusqlite::Result<Item> {
    let sum: Option<Vec<u8>> = r.get(at + 7)?;
    Ok(Item {
        path: r.get(at)?,
        folder: r.get(at + 1)?,
        gone: r.get(at + 2)?,
        size: r.get::<_, i64>(at + 3)? as u64,
        modified: r.get::<_, i64>(at + 4)? as u64,
        created: r.get::<_, i64>(at + 5)? as u64,
        attributes: r.get::<_, i64>(at + 6)? as u32,
        sum: sum.map(|s| hex(&s)).unwrap_or_default(),
        versions: Versions::read(r.get_ref(at + 8)?.as_str()?),
    })
}

fn row_at(r: &Line, at: usize) -> rusqlite::Result<Row> {
    Ok(Row { item: item_at(r, at)?, disk: r.get::<_, i64>(at + 9)? as u64, own: r.get(at + 10)? })
}

fn sum_blob(sum: &str) -> Option<Vec<u8>> {
    from_hex::<32>(sum).map(|s| s.to_vec())
}

fn device_at(r: &Line) -> rusqlite::Result<Device> {
    let key: String = r.get(1)?;
    Ok(Device {
        n: r.get(0)?,
        key: Key::read(&key).unwrap_or(Key([0; 32])),
        name: r.get(2)?,
        fixed: r.get(3)?,
        at: r.get(4)?,
        added: r.get(5)?,
        seen: r.get(6)?,
        paused: r.get(7)?,
        takes: r.get(8)?,
        clips_out: r.get(9)?,
        clips_in: r.get(10)?,
    })
}

fn share_at(r: &Line) -> rusqlite::Result<Share> {
    let read = |at: usize| r.get::<_, String>(at);
    let bad =
        |e: serde_json::Error| rusqlite::Error::FromSqlConversionFailure(3, rusqlite::types::Type::Text, Box::new(e));
    Ok(Share {
        n: r.get(0)?,
        id: r.get(1)?,
        label: r.get(2)?,
        place: serde_json::from_str(&read(3)?).map_err(bad)?,
        way: serde_json::from_str(&read(4)?).map_err(bad)?,
        leave_out: serde_json::from_str(&read(5)?).map_err(bad)?,
        days: r.get(6)?,
        paused: r.get(7)?,
        started: r.get(8)?,
        looked: r.get(9)?,
        maker: r.get(10)?,
        epoch: r.get::<_, i64>(11)? as u64,
        created: r.get(12)?,
        same: r.get(13)?,
    })
}

const DEVICE: &str = "n, key, name, fixed, at, added, seen, paused, takes, clips_out, clips_in";
const SHARE: &str = "n, id, label, place, way, leave_out, days, paused, started, looked, maker, epoch, created, same";

/// Another number each time. It fits into a number with a sign.
pub fn new_number() -> u64 {
    let bytes = platform::random(8);
    (u64::from_be_bytes(bytes.try_into().unwrap_or_default()) >> 1).max(1)
}

impl Index {
    pub fn open(file: &Path) -> Result<Index> {
        let open = || -> rusqlite::Result<Connection> {
            let db = Connection::open(file)?;
            db.busy_timeout(std::time::Duration::from_secs(20))?;
            db.execute_batch(
                "PRAGMA journal_mode=WAL; PRAGMA synchronous=NORMAL; PRAGMA temp_store=MEMORY; PRAGMA cache_size=-32000;
                 PRAGMA fullfsync=ON; PRAGMA checkpoint_fullfsync=ON;",
            )?;
            db.set_prepared_statement_cache_capacity(64);
            Ok(db)
        };
        let db = open().map_err(say)?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |r| r.get(0)).map_err(say)?;
        match version {
            0 => db.execute_batch(&format!("BEGIN; {TABLES} {SENDING} PRAGMA user_version=2; COMMIT;")).map_err(say)?,
            1 => db.execute_batch(&format!("BEGIN; {SENDING} PRAGMA user_version=2; COMMIT;")).map_err(say)?,
            2 => {}
            _ => return Err("The list of shared files was made by a newer Kaeru. Update this one.".into()),
        }
        let index = Index { db: Mutex::new(db), read: Mutex::new(open().map_err(say)?) };
        index.begin()?;
        Ok(index)
    }

    /// The program may have ended without a word the last time, or the power went. The others may then know of changes that
    /// were lost here, and the same numbers would be given to others. So they get a new list.
    fn begin(&self) -> Result<()> {
        if self.note("open")?.is_some() {
            for share in self.shares()? {
                self.with(|db| {
                    db.execute("UPDATE share SET epoch=?2 WHERE n=?1", params![share.n, new_number() as i64])
                })?;
            }
        }
        self.with(|db| {
            db.execute_batch("PRAGMA synchronous=FULL;")?;
            db.execute("INSERT OR REPLACE INTO note VALUES('open', x'01')", [])?;
            db.execute(
                "DELETE FROM blocks WHERE NOT EXISTS (SELECT 1 FROM item WHERE item.sum = blocks.sum AND item.sum IS NOT NULL)",
                [],
            )?;
            db.execute_batch("PRAGMA synchronous=NORMAL;")
        })
    }

    /// Everything is written, and the next beginning may count on it.
    pub fn close(&self) {
        let _ = self.with(|db| {
            db.execute_batch("PRAGMA synchronous=FULL; PRAGMA wal_checkpoint(TRUNCATE);")?;
            db.execute("DELETE FROM note WHERE name='open'", [])
        });
    }

    pub(crate) fn with<T>(&self, work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        work(&locked(&self.db)).map_err(say)
    }

    pub fn note(&self, name: &str) -> Result<Option<Vec<u8>>> {
        self.with(|db| db.query_row("SELECT value FROM note WHERE name=?1", [name], |r| r.get(0)).optional())
    }
    pub fn set_note(&self, name: &str, value: &[u8]) -> Result<()> {
        self.with(|db| db.execute("INSERT OR REPLACE INTO note VALUES(?1, ?2)", params![name, value])).map(drop)
    }

    // Computers.

    pub fn devices(&self) -> Result<Vec<Device>> {
        self.with(|db| {
            let mut all = db.prepare_cached(&format!("SELECT {DEVICE} FROM device ORDER BY n"))?;
            all.query_map([], device_at)?.collect()
        })
    }
    pub fn device(&self, n: i64) -> Result<Device> {
        self.devices()?.into_iter().find(|d| d.n == n).ok_or_else(|| "This computer is not connected any more.".into())
    }
    pub fn device_of(&self, key: &Key) -> Result<Option<Device>> {
        Ok(self.devices()?.into_iter().find(|d| d.key == *key))
    }
    /// Known from now on. If it was known before only its name and address are new.
    pub fn add_device(&self, key: &Key, name: &str, fixed: &str, at: &str, now: i64) -> Result<Device> {
        self.with(|db| {
            db.execute(
                "INSERT INTO device(key, name, fixed, at, added) VALUES(?1, ?2, ?3, ?4, ?5)
                 ON CONFLICT(key) DO UPDATE SET name=?2, fixed=?3, at=?4",
                params![key.text(), name, fixed, at, now],
            )
        })?;
        self.device_of(key)?.ok_or_else(|| say("a computer was not kept"))
    }
    /// What the user can change about it.
    pub fn set_device(&self, d: &Device) -> Result<()> {
        self.with(|db| {
            db.execute(
                "UPDATE device SET name=?2, fixed=?3, paused=?4, takes=?5, clips_out=?6, clips_in=?7 WHERE n=?1",
                params![d.n, d.name, d.fixed, d.paused, d.takes, d.clips_out, d.clips_in],
            )
        })
        .map(drop)
    }
    /// It was there right now. Its own name only counts as long as it has none here.
    pub fn met_device(&self, n: i64, name: &str, at: &str, now: i64) -> Result<()> {
        self.with(|db| {
            db.execute(
                "UPDATE device SET name=CASE name WHEN '' THEN ?2 ELSE name END, at=CASE ?3 WHEN '' THEN at ELSE ?3 END, seen=?4
                 WHERE n=?1",
                params![n, name, at, now],
            )
        })
        .map(drop)
    }
    pub fn forget_device(&self, n: i64) -> Result<()> {
        self.with(|db| {
            let t = db.unchecked_transaction()?;
            t.execute("DELETE FROM piece WHERE parcel IN (SELECT n FROM parcel WHERE device=?1)", [n])?;
            for table in ["away", "partner", "no_thanks", "parcel"] {
                t.execute(&format!("DELETE FROM {table} WHERE device=?1"), [n])?;
            }
            t.execute("DELETE FROM device WHERE n=?1", [n])?;
            t.commit()
        })
    }

    // Folders.

    pub fn shares(&self) -> Result<Vec<Share>> {
        self.with(|db| {
            let mut all = db.prepare_cached(&format!("SELECT {SHARE} FROM share ORDER BY n"))?;
            all.query_map([], share_at)?.collect()
        })
    }
    pub fn share(&self, n: i64) -> Result<Share> {
        self.with(|db| db.query_row(&format!("SELECT {SHARE} FROM share WHERE n=?1"), [n], share_at).optional())?
            .ok_or_else(|| "This folder is not shared any more.".into())
    }
    pub fn add_share(&self, s: &Share) -> Result<i64> {
        self.with(|db| {
            db.execute(
                "INSERT INTO share(id, label, place, way, leave_out, days, paused, started, looked, maker, epoch, created)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, ?9, ?10, ?11)",
                params![
                    s.id,
                    s.label,
                    json(&s.place),
                    json(&s.way),
                    json(&s.leave_out),
                    s.days,
                    s.paused,
                    s.started,
                    s.maker,
                    new_number() as i64,
                    s.created
                ],
            )?;
            Ok(db.last_insert_rowid())
        })
    }
    /// What the user can change about it.
    pub fn set_share(&self, s: &Share) -> Result<()> {
        self.with(|db| {
            db.execute(
                "UPDATE share SET label=?2, way=?3, leave_out=?4, days=?5, paused=?6, started=?7 WHERE n=?1",
                params![s.n, s.label, json(&s.way), json(&s.leave_out), s.days, s.paused, s.started],
            )
        })
        .map(drop)
    }
    pub fn set_looked(&self, n: i64) -> Result<()> {
        self.with(|db| db.execute("UPDATE share SET looked=1 WHERE n=?1", [n])).map(drop)
    }
    pub fn set_same(&self, n: i64, at: i64) -> Result<()> {
        self.with(|db| db.execute("UPDATE share SET same=?2 WHERE n=?1", params![n, at])).map(drop)
    }
    pub fn new_epoch(&self, n: i64) -> Result<()> {
        self.with(|db| db.execute("UPDATE share SET epoch=?2 WHERE n=?1", params![n, new_number() as i64])).map(drop)
    }
    pub fn forget_share(&self, n: i64) -> Result<()> {
        self.with(|db| {
            let t = db.unchecked_transaction()?;
            for table in ["away", "partner", "item"] {
                t.execute(&format!("DELETE FROM {table} WHERE share=?1"), [n])?;
            }
            t.execute("DELETE FROM share WHERE n=?1", [n])?;
            t.commit()
        })
    }

    /// The computers that a folder is shared with.
    pub fn partners(&self, share: i64) -> Result<Vec<i64>> {
        self.with(|db| {
            let mut all = db.prepare_cached("SELECT device FROM partner WHERE share=?1 ORDER BY device")?;
            all.query_map([share], |r| r.get(0))?.collect()
        })
    }
    pub fn add_partner(&self, share: i64, device: i64) -> Result<()> {
        self.with(|db| db.execute("INSERT OR IGNORE INTO partner(share, device) VALUES(?1, ?2)", [share, device]))
            .map(drop)
    }
    pub fn drop_partner(&self, share: i64, device: i64) -> Result<()> {
        self.with(|db| {
            let t = db.unchecked_transaction()?;
            t.execute("DELETE FROM partner WHERE share=?1 AND device=?2", [share, device])?;
            t.execute("DELETE FROM away WHERE share=?1 AND device=?2", [share, device])?;
            t.commit()
        })
    }
    pub fn refuse(&self, device: i64, id: &str) -> Result<()> {
        self.with(|db| db.execute("INSERT OR IGNORE INTO no_thanks VALUES(?1, ?2)", params![device, id])).map(drop)
    }
    pub fn unrefuse(&self, device: i64, id: &str) -> Result<()> {
        self.with(|db| db.execute("DELETE FROM no_thanks WHERE device=?1 AND id=?2", params![device, id])).map(drop)
    }
    pub fn refused(&self, device: i64, id: &str) -> Result<bool> {
        self.with(|db| {
            db.query_row("SELECT count(*) FROM no_thanks WHERE device=?1 AND id=?2", params![device, id], |r| {
                r.get::<_, i64>(0)
            })
        })
        .map(|n| n > 0)
    }

    // Files here.

    pub fn row(&self, share: i64, key: &str) -> Result<Option<Row>> {
        self.with(|db| {
            db.prepare_cached(&format!("SELECT {ITEM}, disk, own FROM item WHERE share=?1 AND key=?2"))?
                .query_row(params![share, key], |r| row_at(r, 0))
                .optional()
        })
    }

    /// Each of them gets a new number, so the others hear of it.
    pub fn put(&self, share: i64, rows: &[Row]) -> Result<()> {
        self.with(|db| {
            let t = db.unchecked_transaction()?;
            {
                let mut seq: i64 = t
                    .prepare_cached("SELECT coalesce(max(seq), 0) FROM item WHERE share=?1")?
                    .query_row([share], |r| r.get(0))?;
                let mut put = t.prepare_cached(
                    "INSERT OR REPLACE INTO item(share, key, path, folder, gone, size, modified, created, attributes, sum, versions,
                       disk, own, seq) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14)",
                )?;
                for Row { item: i, disk, own } in rows {
                    seq += 1;
                    put.execute(params![
                        share,
                        names::key(&i.path),
                        i.path,
                        i.folder,
                        i.gone,
                        i.size as i64,
                        i.modified as i64,
                        i.created as i64,
                        i.attributes,
                        sum_blob(&i.sum),
                        i.versions.text(),
                        *disk as i64,
                        own,
                        seq
                    ])?;
                }
            }
            t.commit()
        })
    }

    /// Not even a power cut takes this back.
    pub fn put_surely(&self, share: i64, row: &Row) -> Result<()> {
        self.with(|db| db.execute_batch("PRAGMA synchronous=FULL;"))?;
        let done = self.put(share, std::slice::from_ref(row));
        self.with(|db| db.execute_batch("PRAGMA synchronous=NORMAL;"))?;
        done
    }

    /// Only the drive's idea of its time is another one. Nobody else has to hear of that.
    pub fn set_disk(&self, share: i64, key: &str, disk: u64) -> Result<()> {
        self.with(|db| {
            db.prepare_cached("UPDATE item SET disk=?3 WHERE share=?1 AND key=?2")?.execute(params![
                share,
                key,
                disk as i64
            ])
        })
        .map(drop)
    }

    /// The paths of what is there. `below`: only what is in this folder.
    pub fn paths(&self, share: i64, below: Option<&str>) -> Result<Vec<String>> {
        // Behind the last path that begins with the folder comes the letter after the separator.
        let (from, to) = match below {
            Some(key) => (format!("{key}\\"), format!("{key}]")),
            None => (String::new(), "\u{10ffff}".into()),
        };
        self.with(|db| {
            let mut all = db.prepare_cached(
                "SELECT path FROM item WHERE share=?1 AND key>=?2 AND key<?3 AND gone=0 ORDER BY key",
            )?;
            all.query_map(params![share, from, to], |r| r.get(0))?.collect()
        })
    }

    /// What this computer changed while it only took from the others, when it gives away its changes from now on.
    pub fn own_up(&self, share: i64, me: u64, seconds: u64) -> Result<()> {
        let own: Vec<Row> = self.with(|db| {
            let mut all = db.prepare(&format!("SELECT {ITEM}, disk, own FROM item WHERE share=?1 AND own=1"))?;
            all.query_map([share], |r| row_at(r, 0))?.collect()
        })?;
        let ours = |mut row: Row| {
            row.item.versions.change(me, seconds);
            row.own = false;
            row
        };
        self.put(share, &own.into_iter().map(ours).collect::<Vec<_>>())
    }

    /// Files with this content, in any shared folder: the folder, and what is known of it.
    pub fn with_sum(&self, sum: &str) -> Result<Vec<(i64, Row)>> {
        self.with(|db| {
            let sql = format!("SELECT {ITEM}, disk, own, share FROM item WHERE sum=?1 AND gone=0 LIMIT 20");
            let mut all = db.prepare_cached(&sql)?;
            all.query_map([sum_blob(sum)], |r| Ok((r.get(11)?, row_at(r, 0)?)))?.collect()
        })
    }

    /// The next changes after `from`: up to where they go, and what can be told to others.
    pub fn after(&self, share: i64, from: i64) -> Result<(i64, Vec<Item>)> {
        let some: Vec<(i64, Row)> = self.with(|db| {
            let sql =
                format!("SELECT {ITEM}, disk, own, seq FROM item WHERE share=?1 AND seq>?2 ORDER BY seq LIMIT ?3");
            let mut all = db.prepare_cached(&sql)?;
            all.query_map(params![share, from, PAGE as i64], |r| Ok((r.get(11)?, row_at(r, 0)?)))?.collect()
        })?;
        // A message has room for so much.
        let (mut upto, mut size, mut items) = (from, 0, Vec::new());
        for (seq, row) in some {
            size += row.item.path.len() * 2 + row.item.versions.text().len() + 200;
            if size > 4 << 20 && upto > from {
                break;
            }
            upto = seq;
            if !row.own {
                items.push(row.item);
            }
        }
        Ok((upto, items))
    }

    pub fn last(&self, share: i64) -> Result<i64> {
        self.with(|db| {
            db.prepare_cached("SELECT coalesce(max(seq), 0) FROM item WHERE share=?1")?.query_row([share], |r| r.get(0))
        })
    }

    pub fn blocks(&self, sum: &str) -> Result<Option<Vec<u8>>> {
        self.with(|db| {
            db.prepare_cached("SELECT list FROM blocks WHERE sum=?1")?
                .query_row([sum_blob(sum)], |r| r.get(0))
                .optional()
        })
    }
    pub fn put_blocks(&self, sum: &str, list: &[u8]) -> Result<()> {
        // The list of a small file is one sum, and that is found in a moment.
        if list.len() <= 32 {
            return Ok(());
        }
        self.with(|db| {
            db.prepare_cached("INSERT OR IGNORE INTO blocks VALUES(?1, ?2)")?.execute(params![sum_blob(sum), list])
        })
        .map(drop)
    }

    // Files of the others.

    /// How far the list of another computer is known: which list, and up to where.
    pub fn known(&self, share: i64, device: i64) -> Result<(u64, i64)> {
        self.with(|db| {
            db.query_row("SELECT epoch, seq FROM partner WHERE share=?1 AND device=?2", [share, device], |r| {
                Ok((r.get::<_, i64>(0)? as u64, r.get(1)?))
            })
            .optional()
        })
        .map(Option::unwrap_or_default)
    }

    pub fn learn(&self, share: i64, device: i64, epoch: u64, first: bool, upto: i64, items: &[Item]) -> Result<()> {
        self.with(|db| {
            let t = db.unchecked_transaction()?;
            if first {
                t.execute("DELETE FROM away WHERE share=?1 AND device=?2", [share, device])?;
            }
            {
                let mut put = t.prepare_cached(
                    "INSERT OR REPLACE INTO away(share, key, device, path, folder, gone, size, modified, created, attributes, sum,
                       versions) VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12)",
                )?;
                for i in items {
                    put.execute(params![
                        share,
                        names::key(&i.path),
                        device,
                        i.path,
                        i.folder,
                        i.gone,
                        i.size as i64,
                        i.modified as i64,
                        i.created as i64,
                        i.attributes,
                        sum_blob(&i.sum),
                        i.versions.text()
                    ])?;
                }
            }
            t.execute(
                "UPDATE partner SET epoch=?3, seq=?4 WHERE share=?1 AND device=?2",
                params![share, device, epoch as i64, upto],
            )?;
            t.commit()
        })
    }

    pub fn away(&self, share: i64, key: &str) -> Result<Vec<(i64, Item)>> {
        self.with(|db| {
            let sql = format!("SELECT {ITEM}, device FROM away WHERE share=?1 AND key=?2 ORDER BY device");
            let mut all = db.prepare_cached(&sql)?;
            all.query_map(params![share, key], |r| Ok((r.get(9)?, item_at(r, 0)?)))?.collect()
        })
    }

    /// The names under which others have this content, and this computer has not.
    pub fn awaited(&self, share: i64, sum: &str) -> Result<Vec<String>> {
        self.with(|db| {
            let mut all = db.prepare_cached(
                "SELECT DISTINCT a.key FROM away a LEFT JOIN item i ON i.share=a.share AND i.key=a.key
                 WHERE a.share=?1 AND a.sum=?2 AND (i.key IS NULL OR i.sum IS NOT a.sum) LIMIT 100",
            )?;
            all.query_map(params![share, sum_blob(sum)], |r| r.get(0))?.collect()
        })
    }

    /// Goes through everything that is known of a folder: each name, what is here, and what the others have.
    pub fn each(
        &self,
        share: i64,
        mut see: impl FnMut(&str, Option<&Row>, &[(i64, Item)]) -> std::ops::ControlFlow<()>,
    ) -> Result<()> {
        let db = locked(&self.read);
        let mut go = || -> rusqlite::Result<()> {
            // Both lists as they are at one moment.
            let _one = db.unchecked_transaction()?;
            let mut here =
                db.prepare_cached(&format!("SELECT {ITEM}, disk, own, key FROM item WHERE share=?1 ORDER BY key"))?;
            let mut away = db
                .prepare_cached(&format!("SELECT {ITEM}, device, key FROM away WHERE share=?1 ORDER BY key, device"))?;
            let (mut here, mut away) = (here.query([share])?, away.query([share])?);
            let own = |here: &mut rusqlite::Rows| -> rusqlite::Result<Option<(String, Row)>> {
                here.next()?.map(|r| Ok((r.get(11)?, row_at(r, 0)?))).transpose()
            };
            let mut mine = own(&mut here)?;
            let next = |away: &mut rusqlite::Rows| -> rusqlite::Result<Option<(String, i64, Item)>> {
                away.next()?.map(|r| Ok((r.get(10)?, r.get(9)?, item_at(r, 0)?))).transpose()
            };
            let mut theirs = next(&mut away)?;
            loop {
                let key = match (&mine, &theirs) {
                    (None, None) => return Ok(()),
                    (Some((a, _)), Some((b, ..))) => a.min(b).clone(),
                    (Some((a, _)), None) => a.clone(),
                    (None, Some((b, ..))) => b.clone(),
                };
                let mut all = Vec::new();
                while theirs.as_ref().is_some_and(|(k, ..)| *k == key) {
                    if let Some((_, device, item)) = theirs.take() {
                        all.push((device, item));
                    }
                    theirs = next(&mut away)?;
                }
                let row = mine.take_if(|(k, _)| *k == key);
                if see(&key, row.as_ref().map(|(_, r)| r), &all).is_break() {
                    return Ok(());
                }
                if row.is_some() {
                    mine = own(&mut here)?;
                }
            }
        };
        go().map_err(say)
    }
}

fn json(of: &impl serde::Serialize) -> String {
    serde_json::to_string(of).unwrap_or_default()
}

#[test]
fn blocks_and_sums() {
    assert_eq!(block_size(0), 256 << 10);
    assert_eq!(block_size(512 << 20), 256 << 10);
    assert_eq!(block_size((512 << 20) + 1), 512 << 10);
    assert_eq!(block_size(1 << 40), 4 << 20);
    assert_eq!(block_size(LARGEST), LARGEST_BLOCK);
    assert!(
        block_size(LARGEST) as usize <= crate::line::MOST_DATA && MOST_BLOCKS as usize * 32 <= crate::line::MOST_DATA
    );
    assert!(sum_of(1, b"x") != sum_of(2, b"x"));
}

#[test]
fn what_is_kept_and_what_is_told() {
    let dir = tempfile::tempdir().unwrap();
    let file = dir.path().join("sync.db");
    let index = Index::open(&file).unwrap();
    let place = Place::of(dir.path()).unwrap();
    let share = Share {
        n: 0,
        id: "f".into(),
        label: "F".into(),
        place,
        way: Way::Both,
        leave_out: vec!["*.tmp".into()],
        days: 30,
        paused: false,
        started: false,
        looked: false,
        maker: true,
        epoch: 0,
        created: 5,
        same: None,
    };
    let f = index.add_share(&share).unwrap();
    let kept = index.share(f).unwrap();
    assert_eq!(kept, Share { n: f, epoch: kept.epoch, ..share });
    let key = crate::key::Identity::new().unwrap().key;
    let d = index.add_device(&key, "B", "", "1.2.3.4:5", 7).unwrap();
    index.add_partner(f, d.n).unwrap();
    let mut v = Versions::default();
    v.change(1, 10);
    let one = |path: &str, sum: char| Item {
        path: path.into(),
        size: 3,
        modified: 1 << 56,
        sum: sum.to_string().repeat(64),
        versions: v.clone(),
        ..Item::default()
    };
    let row = |path: &str, sum: char| Row { item: one(path, sum), disk: 9, own: false };
    index.put(f, &[row("A", 'a'), row(r"A\x", 'b'), row(r"A\Y", 'c'), row("A b", 'd'), row("B", 'e')]).unwrap();
    assert_eq!(index.row(f, r"a\y").unwrap(), Some(row(r"A\Y", 'c')));
    assert_eq!(index.paths(f, Some("a")).unwrap(), [r"A\x", r"A\Y"]);
    assert_eq!(index.paths(f, None).unwrap().len(), 5);
    let (upto, items) = index.after(f, 0).unwrap();
    assert_eq!((upto, items.len()), (5, 5));
    // A change is told again, what is only here is not, and both move on.
    index.put(f, &[row("B", 'f'), Row { own: true, ..row("own", 'a') }]).unwrap();
    let (upto, items) = index.after(f, upto).unwrap();
    assert_eq!((upto, items), (7, vec![one("B", 'f')]));
    assert_eq!(index.with_sum(&"a".repeat(64)).unwrap().len(), 2);
    // What the other one has.
    index.learn(f, d.n, 77, true, 3, &[one("a", 'a'), one("c", '9'), one("zz", '8')]).unwrap();
    assert_eq!(index.known(f, d.n).unwrap(), (77, 3));
    assert_eq!(index.awaited(f, &"9".repeat(64)).unwrap(), ["c"]);
    assert!(index.awaited(f, &"a".repeat(64)).unwrap().is_empty());
    let mut seen = Vec::new();
    index
        .each(f, |key, here, away| {
            seen.push((key.to_string(), here.is_some(), away.len()));
            std::ops::ControlFlow::Continue(())
        })
        .unwrap();
    let want =
        [("a", true, 1), (r"a\x", true, 0), (r"a\y", true, 0), ("a b", true, 0), ("b", true, 0), ("c", false, 1)];
    let mut want: Vec<(String, bool, usize)> = want.map(|(k, h, n)| (k.to_string(), h, n)).to_vec();
    want.extend([("own".to_string(), true, 0), ("zz".to_string(), false, 1)]);
    want.sort();
    assert_eq!(seen, want);
    index.own_up(f, 1, 50).unwrap();
    assert_eq!(index.after(f, 7).unwrap().1.len(), 1);
    // Closed in order: the list goes on. Otherwise the others get a new one.
    let epoch = index.share(f).unwrap().epoch;
    index.close();
    drop(index);
    let index = Index::open(&file).unwrap();
    assert_eq!(index.share(f).unwrap().epoch, epoch);
    drop(index);
    let index = Index::open(&file).unwrap();
    assert!(index.share(f).unwrap().epoch != epoch);
    index.forget_device(d.n).unwrap();
    assert!(index.away(f, "a").unwrap().is_empty() && index.partners(f).unwrap().is_empty());
    index.forget_share(f).unwrap();
    assert!(index.shares().unwrap().is_empty());
}
