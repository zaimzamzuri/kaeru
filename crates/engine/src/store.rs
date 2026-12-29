//! The notebook: every job, every file, and how far each of them is. A second look at it after a crash tells what to do.

use crate::copy::Sum;
use crate::model::*;
use platform::Stamp;
use rusqlite::{Connection, OptionalExtension, Row, params};
use serde::Serialize;
use serde::de::DeserializeOwned;
use std::path::Path;
use std::sync::{Mutex, MutexGuard};
use std::time::{SystemTime, UNIX_EPOCH};

pub type Result<T> = std::result::Result<T, String>;

const MIGRATIONS: [&str; 2] = [include_str!("../migrations/1.sql"), include_str!("../migrations/2.sql")];

pub fn now() -> i64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_millis() as i64)
}

fn say(e: impl std::fmt::Display) -> String {
    format!("Kaeru's own notes cannot be used: {e}")
}

pub struct Store(Mutex<Connection>);

#[derive(Debug, Clone, Serialize)]
pub struct Event {
    pub at: i64,
    pub kind: String,
    pub text: String,
}

const JOB: &str = "id, token, work, state, reason, roots, target, options, place, scanned, created, started, finished, active, kept, history, backup, plan";
const ITEM: &str = "id, root, path, kind, size, modified, created, attributes, state, durable, source_key, part_key, final, decision, note, detail, sum, origin";

const BACKUP: &str = "id, token, name, roots, folder, wishes, created, tried, done, problem, dates";

/// Something in the database that this version cannot read.
fn odd(at: usize) -> rusqlite::Error {
    rusqlite::Error::InvalidColumnType(at, "text".into(), rusqlite::types::Type::Text)
}

fn json<T: DeserializeOwned>(row: &Row, at: usize) -> rusqlite::Result<T> {
    serde_json::from_str(&row.get::<_, String>(at)?).map_err(|_| odd(at))
}

fn word<T>(row: &Row, at: usize, parse: fn(&str) -> Option<T>) -> rusqlite::Result<T> {
    parse(row.get_ref(at)?.as_str()?).ok_or_else(|| odd(at))
}

fn maybe<T>(row: &Row, at: usize, parse: fn(&str) -> Option<T>) -> rusqlite::Result<Option<T>> {
    Ok(row.get::<_, Option<String>>(at)?.and_then(|t| parse(&t)))
}

fn job(row: &Row) -> rusqlite::Result<Job> {
    Ok(Job {
        id: row.get(0)?,
        token: row.get(1)?,
        work: word(row, 2, Work::parse)?,
        state: word(row, 3, State::parse)?,
        reason: row.get(4)?,
        roots: json(row, 5)?,
        target: json(row, 6)?,
        options: json(row, 7)?,
        place: row.get(8)?,
        scanned: row.get(9)?,
        created: row.get(10)?,
        started: row.get(11)?,
        finished: row.get(12)?,
        active: row.get(13)?,
        kept: row.get::<_, i64>(14)? as u64,
        history: json(row, 15)?,
        backup: row.get(16)?,
        plan: json(row, 17)?,
    })
}

fn item(row: &Row) -> rusqlite::Result<Item> {
    Ok(Item {
        id: row.get(0)?,
        root: row.get::<_, i64>(1)? as usize,
        path: row.get(2)?,
        kind: word(row, 3, ItemKind::parse)?,
        stamp: Stamp {
            size: row.get::<_, i64>(4)? as u64,
            modified: row.get::<_, i64>(5)? as u64,
            created: row.get::<_, i64>(6)? as u64,
            attributes: row.get(7)?,
        },
        state: word(row, 8, ItemState::parse)?,
        durable: row.get::<_, i64>(9)? as u64,
        source_key: row.get(10)?,
        part_key: row.get(11)?,
        last: row.get(12)?,
        decision: maybe(row, 13, Decision::parse)?,
        note: maybe(row, 14, Note::parse)?,
        detail: row.get(15)?,
        sum: row.get(16)?,
        origin: row.get(17)?,
    })
}

fn backup(row: &Row) -> rusqlite::Result<Backup> {
    Ok(Backup {
        id: row.get(0)?,
        token: row.get(1)?,
        name: row.get(2)?,
        roots: json(row, 3)?,
        folder: json(row, 4)?,
        wishes: json(row, 5)?,
        created: row.get(6)?,
        tried: row.get(7)?,
        done: row.get(8)?,
        problem: row.get(9)?,
        dates: json(row, 10)?,
    })
}

fn save(db: &Connection, i: &Item) -> rusqlite::Result<()> {
    db.prepare_cached(
        "UPDATE items SET size=?2, modified=?3, created=?4, attributes=?5, state=?6, durable=?7, source_key=?8, part_key=?9, \
         final=?10, decision=?11, note=?12, detail=?13, sum=?14, origin=?15 WHERE id=?1",
    )?
    .execute(params![
        i.id,
        i.stamp.size as i64,
        i.stamp.modified as i64,
        i.stamp.created as i64,
        i.stamp.attributes,
        i.state.text(),
        i.durable as i64,
        i.source_key,
        i.part_key,
        i.last,
        i.decision.map(Decision::text),
        i.note.map(Note::text),
        i.detail,
        i.sum,
        i.origin,
    ])?;
    // The checksums have done their work.
    if matches!(i.state, ItemState::Done | ItemState::Same | ItemState::Skipped | ItemState::Removing) {
        db.prepare_cached("DELETE FROM segments WHERE item=?1")?.execute([i.id])?;
    }
    Ok(())
}

impl Store {
    pub fn open(path: &Path) -> Result<Store> {
        let db = Connection::open(path).map_err(say)?;
        db.busy_timeout(std::time::Duration::from_secs(5)).map_err(say)?;
        // FULL: what is written down is on the disk before the next step begins.
        db.execute_batch(
            "PRAGMA journal_mode=WAL; PRAGMA synchronous=FULL; PRAGMA foreign_keys=ON; PRAGMA temp_store=MEMORY;",
        )
        .map_err(say)?;
        let version: usize = db.query_row("PRAGMA user_version", [], |r| r.get::<_, i64>(0)).map_err(say)? as usize;
        if version > MIGRATIONS.len() {
            return Err("A newer version of Kaeru wrote these notes. Please use that one.".into());
        }
        for (i, step) in MIGRATIONS.iter().enumerate().skip(version) {
            db.execute_batch(&format!("BEGIN; {step} PRAGMA user_version={}; COMMIT;", i + 1)).map_err(say)?;
        }
        Ok(Store(Mutex::new(db)))
    }

    fn db(&self) -> MutexGuard<'_, Connection> {
        self.0.lock().unwrap_or_else(|e| e.into_inner())
    }

    fn all_or_nothing<T>(&self, work: impl FnOnce(&Connection) -> rusqlite::Result<T>) -> Result<T> {
        let mut db = self.db();
        let step = db.transaction().map_err(say)?;
        let out = work(&step).map_err(say)?;
        step.commit().map_err(say)?;
        Ok(out)
    }

    pub fn add_job(&self, new: &NewJob, roots: &[Root], target: &Place, plan: Option<(i64, &Plan)>) -> Result<i64> {
        let text = |v: serde_json::Result<String>| v.map_err(say);
        let (backup, plan) = (plan.map(|p| p.0), plan.map(|p| p.1.clone()).unwrap_or_default());
        let plan = text(serde_json::to_string(&plan))?;
        let (roots, place, options) = (
            text(serde_json::to_string(roots))?,
            text(serde_json::to_string(target))?,
            text(serde_json::to_string(&new.options))?,
        );
        let id = self.all_or_nothing(|db| {
            db.execute(
                "INSERT INTO jobs (token, work, state, roots, target, options, place, created, backup, plan) \
                 VALUES (lower(hex(randomblob(4))), ?1, 'queued', ?2, ?3, ?4, (SELECT coalesce(max(place), 0) + 1 FROM jobs), ?5, ?6, ?7)",
                params![new.work.text(), roots, place, options, now(), backup, plan],
            )?;
            Ok(db.last_insert_rowid())
        })?;
        Ok(id)
    }

    pub fn job(&self, id: i64) -> Result<Job> {
        self.db()
            .query_row(&format!("SELECT {JOB} FROM jobs WHERE id=?1"), [id], job)
            .optional()
            .map_err(say)?
            .ok_or_else(|| "This job is no longer there.".into())
    }

    /// In the order in which they are done.
    pub fn jobs(&self) -> Result<Vec<Job>> {
        let db = self.db();
        let mut ask = db.prepare_cached(&format!("SELECT {JOB} FROM jobs ORDER BY place, id")).map_err(say)?;
        ask.query_map([], job).and_then(Iterator::collect).map_err(say)
    }

    /// The only place where the state of a job changes. False: that step does not exist, and nothing happened.
    pub fn set_state(&self, id: i64, next: State, reason: &str) -> Result<bool> {
        self.all_or_nothing(|db| {
            let Some(was) = db
                .query_row("SELECT state FROM jobs WHERE id=?1", [id], |r| word(r, 0, State::parse))
                .optional()?
            else {
                return Ok(false);
            };
            if was == next {
                db.execute("UPDATE jobs SET reason=?2 WHERE id=?1", params![id, reason])?;
                return Ok(true);
            }
            if !was.may_become(next) {
                return Ok(false);
            }
            db.execute(
                "UPDATE jobs SET state=?2, reason=?3, started=CASE WHEN ?5 THEN coalesce(started, ?4) ELSE started END, \
                 finished=CASE WHEN ?6 THEN ?4 ELSE NULL END WHERE id=?1",
                params![id, next.text(), reason, now(), next.is_at_work(), next.is_over()],
            )?;
            Ok(true)
        })
    }

    pub fn set_options(&self, id: i64, options: &Options) -> Result<()> {
        let text = serde_json::to_string(options).map_err(say)?;
        self.db().execute("UPDATE jobs SET options=?2 WHERE id=?1", params![id, text]).map(drop).map_err(say)
    }

    pub fn worked(&self, id: i64, active: i64, history: &[u32]) -> Result<()> {
        let history = serde_json::to_string(history).map_err(say)?;
        self.db()
            .execute("UPDATE jobs SET active=?2, history=?3 WHERE id=?1", params![id, active, history])
            .map(drop)
            .map_err(say)
    }

    pub fn kept(&self, id: i64, bytes: u64) -> Result<()> {
        self.db().execute("UPDATE jobs SET kept=kept+?2 WHERE id=?1", params![id, bytes as i64]).map(drop).map_err(say)
    }

    /// Before all others that have not begun.
    pub fn first(&self, id: i64) -> Result<()> {
        self.db()
            .execute("UPDATE jobs SET place=(SELECT min(place) - 1 FROM jobs) WHERE id=?1", [id])
            .map(drop)
            .map_err(say)
    }

    pub fn forget(&self, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM jobs WHERE id=?1", [id]).map(drop).map_err(say)
    }

    /// Looking for the files begins, once more if it was interrupted.
    pub fn begin_scan(&self, id: i64) -> Result<()> {
        self.all_or_nothing(|db| {
            db.execute("DELETE FROM items WHERE job=?1", [id])?;
            db.execute("UPDATE jobs SET scanned=0, same=NULL, same_files=0, same_bytes=0 WHERE id=?1", [id]).map(drop)
        })
    }

    pub fn set_plan(&self, id: i64, plan: &Plan) -> Result<()> {
        let text = serde_json::to_string(plan).map_err(say)?;
        self.db().execute("UPDATE jobs SET plan=?2 WHERE id=?1", params![id, text]).map(drop).map_err(say)
    }

    /// Which lines of the last list of a backup are still true.
    pub fn set_same(&self, id: i64, lines: &[u8], count: Count) -> Result<()> {
        self.db()
            .execute(
                "UPDATE jobs SET same=?2, same_files=?3, same_bytes=?4 WHERE id=?1",
                params![id, lines, count.files as i64, count.bytes as i64],
            )
            .map(drop)
            .map_err(say)
    }

    pub fn same(&self, id: i64) -> Result<(Vec<u8>, Count)> {
        self.db()
            .query_row("SELECT coalesce(same, x''), same_files, same_bytes FROM jobs WHERE id=?1", [id], |r| {
                let count = Count { files: r.get::<_, i64>(1)? as u64, bytes: r.get::<_, i64>(2)? as u64 };
                Ok((r.get(0)?, count))
            })
            .map_err(say)
    }

    /// Every file and folder of a job, a page at a time. `after`: the last one of the page before.
    pub fn after(&self, job: i64, after: i64) -> Result<Vec<Item>> {
        self.items("job=?1 AND id>?2 ORDER BY id LIMIT 5000", params![job, after])
    }

    pub fn end_scan(&self, id: i64) -> Result<()> {
        self.db().execute("UPDATE jobs SET scanned=1 WHERE id=?1", [id]).map(drop).map_err(say)
    }

    pub fn add_items(&self, job: i64, items: &[Item]) -> Result<()> {
        self.all_or_nothing(|db| {
            let mut add = db.prepare_cached(
                "INSERT INTO items (job, root, path, kind, size, modified, created, attributes, state, decision, note, detail, \
                 source_key, sum, origin) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11, ?12, ?13, ?14, ?15)",
            )?;
            for i in items {
                add.execute(params![
                    job,
                    i.root as i64,
                    i.path,
                    i.kind.text(),
                    i.stamp.size as i64,
                    i.stamp.modified as i64,
                    i.stamp.created as i64,
                    i.stamp.attributes,
                    i.state.text(),
                    i.decision.map(Decision::text),
                    i.note.map(Note::text),
                    i.detail,
                    i.source_key,
                    i.sum,
                    i.origin,
                ])?;
            }
            Ok(())
        })
    }

    fn items(&self, rest: &str, given: impl rusqlite::Params) -> Result<Vec<Item>> {
        let db = self.db();
        let mut ask = db.prepare_cached(&format!("SELECT {ITEM} FROM items WHERE {rest}")).map_err(say)?;
        ask.query_map(given, item).and_then(Iterator::collect).map_err(say)
    }

    /// The next ones that are to be done.
    pub fn next(&self, job: i64, count: usize) -> Result<Vec<Item>> {
        // What was begun comes first: two short questions, each of which the index answers.
        let mut out = self.items("job=?1 AND state='copying' ORDER BY id LIMIT ?2", params![job, count as i64])?;
        out.extend(
            self.items("job=?1 AND state='waiting' ORDER BY id LIMIT ?2", params![job, (count - out.len()) as i64])?,
        );
        Ok(out)
    }

    pub fn in_state(&self, job: i64, state: ItemState, from: usize, count: usize) -> Result<Vec<Item>> {
        self.items(
            "job=?1 AND state=?2 ORDER BY id LIMIT ?4 OFFSET ?3",
            params![job, state.text(), from as i64, count as i64],
        )
    }

    /// The last ones first, so that what is inside a folder comes before the folder.
    pub fn folders(&self, job: i64) -> Result<Vec<Item>> {
        self.items("job=?1 AND kind='folder' ORDER BY id DESC", [job])
    }

    pub fn save(&self, items: &[&Item]) -> Result<()> {
        self.all_or_nothing(|db| items.iter().try_for_each(|i| save(db, i)))
    }

    /// From here it can go on: `at` bytes and their checksums. The disk has them already.
    pub fn point(&self, id: i64, at: u64, sums: &[(u64, Sum)]) -> Result<()> {
        self.all_or_nothing(|db| {
            let mut add =
                db.prepare_cached("INSERT OR REPLACE INTO segments (item, number, sum) VALUES (?1, ?2, ?3)")?;
            for (number, sum) in sums {
                add.execute(params![id, *number as i64, sum])?;
            }
            db.prepare_cached("UPDATE items SET durable=?2 WHERE id=?1")?.execute(params![id, at as i64])?;
            Ok(())
        })
    }

    pub fn sums(&self, id: i64) -> Result<std::collections::HashMap<u64, Sum>> {
        let db = self.db();
        let mut ask = db.prepare_cached("SELECT number, sum FROM segments WHERE item=?1").map_err(say)?;
        ask.query_map([id], |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, Sum>(1)?)))
            .and_then(Iterator::collect)
            .map_err(say)
    }

    pub fn forget_sums(&self, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM segments WHERE item=?1", [id]).map(drop).map_err(say)
    }

    /// Everything in one state goes to another, for example for a second try. `only`: just these, if any are named.
    pub fn turn(
        &self,
        job: i64,
        from: ItemState,
        to: ItemState,
        decision: Option<Decision>,
        only: &[i64],
    ) -> Result<usize> {
        self.all_or_nothing(|db| {
            let (one, all) = (
                "UPDATE items SET state=?3, decision=coalesce(?4, decision), note=NULL, detail=NULL WHERE job=?1 AND state=?2 AND id=?5",
                "UPDATE items SET state=?3, decision=coalesce(?4, decision), note=NULL, detail=NULL WHERE job=?1 AND state=?2",
            );
            let decision = decision.map(Decision::text);
            if only.is_empty() {
                return db.execute(all, params![job, from.text(), to.text(), decision]);
            }
            let mut turn = db.prepare_cached(one)?;
            only.iter().try_fold(0, |n, id| Ok(n + turn.execute(params![job, from.text(), to.text(), decision, id])?))
        })
    }

    pub fn tally(&self, job: i64) -> Result<Tally> {
        let db = self.db();
        let mut ask = db
            .prepare_cached("SELECT state, count(*), coalesce(sum(size), 0) FROM items WHERE job=?1 AND kind<>'folder' GROUP BY state")
            .map_err(say)?;
        let rows = ask
            .query_map([job], |r| {
                Ok((word(r, 0, ItemState::parse)?, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64))
            })
            .map_err(say)?;
        let mut out = Tally::default();
        // What a backup has already is not listed file by file.
        let same = db
            .prepare_cached("SELECT same_files, same_bytes FROM jobs WHERE id=?1")
            .and_then(|mut s| {
                s.query_row([job], |r| {
                    Ok(Count { files: r.get::<_, i64>(0)? as u64, bytes: r.get::<_, i64>(1)? as u64 })
                })
                .optional()
            })
            .map_err(say)?
            .unwrap_or_default();
        (out.all, out.same) = (same, same);
        for row in rows {
            let (state, files, bytes) = row.map_err(say)?;
            let count = out.of(state);
            (count.files, count.bytes) = (count.files + files, count.bytes + bytes);
            (out.all.files, out.all.bytes) = (out.all.files + files, out.all.bytes + bytes);
        }
        Ok(out)
    }

    pub fn tell(&self, job: i64, kind: &str, text: &str) -> Result<()> {
        self.db()
            .prepare_cached("INSERT INTO events (job, at, kind, text) VALUES (?1, ?2, ?3, ?4)")
            .and_then(|mut s| s.execute(params![job, now(), kind, text]))
            .map(drop)
            .map_err(say)
    }

    pub fn events(&self, job: i64) -> Result<Vec<Event>> {
        let db = self.db();
        let mut ask = db
            .prepare_cached(
                "SELECT at, kind, text FROM (SELECT * FROM events WHERE job=?1 ORDER BY id DESC LIMIT 200) ORDER BY id",
            )
            .map_err(say)?;
        ask.query_map([job], |r| Ok(Event { at: r.get(0)?, kind: r.get(1)?, text: r.get(2)? }))
            .and_then(Iterator::collect)
            .map_err(say)
    }

    // Backups

    /// Something that nobody else has.
    pub fn token(&self) -> Result<String> {
        self.db().query_row("SELECT lower(hex(randomblob(16)))", [], |r| r.get(0)).map_err(say)
    }

    pub fn add_backup(&self, b: &Backup) -> Result<i64> {
        let text = |v: serde_json::Result<String>| v.map_err(say);
        let (roots, folder, wishes, dates) = (
            text(serde_json::to_string(&b.roots))?,
            text(serde_json::to_string(&b.folder))?,
            text(serde_json::to_string(&b.wishes))?,
            text(serde_json::to_string(&b.dates))?,
        );
        let db = self.db();
        db.execute(
            "INSERT INTO backups (token, name, roots, folder, wishes, created, dates) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?7)",
            params![b.token, b.name, roots, folder, wishes, now(), dates],
        )
        .map_err(say)?;
        Ok(db.last_insert_rowid())
    }

    pub fn save_backup(&self, b: &Backup) -> Result<()> {
        let text = |v: serde_json::Result<String>| v.map_err(say);
        let (roots, folder, wishes, dates) = (
            text(serde_json::to_string(&b.roots))?,
            text(serde_json::to_string(&b.folder))?,
            text(serde_json::to_string(&b.wishes))?,
            text(serde_json::to_string(&b.dates))?,
        );
        self.db()
            .execute(
                "UPDATE backups SET name=?2, roots=?3, folder=?4, wishes=?5, tried=?6, done=?7, problem=?8, dates=?9 WHERE id=?1",
                params![b.id, b.name, roots, folder, wishes, b.tried, b.done, b.problem, dates],
            )
            .map(drop)
            .map_err(say)
    }

    pub fn backups(&self) -> Result<Vec<Backup>> {
        let db = self.db();
        let mut ask = db.prepare_cached(&format!("SELECT {BACKUP} FROM backups ORDER BY id")).map_err(say)?;
        ask.query_map([], backup).and_then(Iterator::collect).map_err(say)
    }

    pub fn backup(&self, id: i64) -> Result<Backup> {
        self.db()
            .query_row(&format!("SELECT {BACKUP} FROM backups WHERE id=?1"), [id], backup)
            .optional()
            .map_err(say)?
            .ok_or_else(|| "This backup is no longer in the list.".into())
    }

    pub fn forget_backup(&self, id: i64) -> Result<()> {
        self.db().execute("DELETE FROM backups WHERE id=?1", [id]).map(drop).map_err(say)
    }

    pub fn setting(&self, name: &str) -> Result<Option<String>> {
        self.db().query_row("SELECT value FROM settings WHERE name=?1", [name], |r| r.get(0)).optional().map_err(say)
    }

    pub fn set_setting(&self, name: &str, value: &str) -> Result<()> {
        self.db()
            .execute(
                "INSERT INTO settings (name, value) VALUES (?1, ?2) ON CONFLICT(name) DO UPDATE SET value=?2",
                params![name, value],
            )
            .map(drop)
            .map_err(say)
    }
}
