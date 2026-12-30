//! Notes about what is sent once: every parcel, and every file in it that is still on its way.

use crate::index::{Index, Result};
use crate::words::{Listed, Stage};
use rusqlite::{OptionalExtension, Row as Line, params};

#[derive(Debug, Clone, PartialEq)]
pub struct Parcel {
    pub n: i64,
    /// Its name between the two computers.
    pub id: String,
    pub device: i64,
    pub out: bool,
    pub label: String,
    pub files: u64,
    pub bytes: u64,
    pub stage: Stage,
    /// Where it comes from: the paths that were chosen. Where it goes: the place, once somebody said yes.
    pub goal: String,
    /// All that is in it is known.
    pub listed: bool,
    pub here_files: u64,
    pub here_bytes: u64,
    pub missed: u64,
    pub why: String,
    pub made: i64,
    pub ended: Option<i64>,
}

/// One file or folder of it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Piece {
    /// Its path is the one that it has on this computer.
    pub is: Listed,
    /// Where it lies, on the computer that it comes from.
    pub source: String,
    /// So much of it is certainly on the disk.
    pub safe: u64,
}

pub const OPEN: i64 = 0;
pub const HERE: i64 = 1;
pub const MISSED: i64 = 2;

const PARCEL: &str =
    "n, id, device, out, label, files, bytes, stage, goal, listed, here_files, here_bytes, missed, why, made, ended";
const PIECE: &str = "n, path, folder, size, modified, created, attributes, source, safe";

fn word(stage: Stage) -> &'static str {
    match stage {
        Stage::Counting => "counting",
        Stage::Asked => "asked",
        Stage::Going => "going",
        Stage::Done => "done",
        Stage::Refused => "refused",
        Stage::Stopped => "stopped",
    }
}

fn parcel_at(r: &Line) -> rusqlite::Result<Parcel> {
    let stage: String = r.get(7)?;
    let all = [Stage::Counting, Stage::Asked, Stage::Going, Stage::Done, Stage::Refused];
    Ok(Parcel {
        n: r.get(0)?,
        id: r.get(1)?,
        device: r.get(2)?,
        out: r.get(3)?,
        label: r.get(4)?,
        files: r.get::<_, i64>(5)? as u64,
        bytes: r.get::<_, i64>(6)? as u64,
        stage: all.into_iter().find(|s| word(*s) == stage).unwrap_or(Stage::Stopped),
        goal: r.get(8)?,
        listed: r.get(9)?,
        here_files: r.get::<_, i64>(10)? as u64,
        here_bytes: r.get::<_, i64>(11)? as u64,
        missed: r.get::<_, i64>(12)? as u64,
        why: r.get(13)?,
        made: r.get(14)?,
        ended: r.get(15)?,
    })
}

fn piece_at(r: &Line) -> rusqlite::Result<Piece> {
    Ok(Piece {
        is: Listed {
            n: r.get(0)?,
            path: r.get(1)?,
            folder: r.get(2)?,
            size: r.get::<_, i64>(3)? as u64,
            modified: r.get::<_, i64>(4)? as u64,
            created: r.get::<_, i64>(5)? as u64,
            attributes: r.get::<_, i64>(6)? as u32,
        },
        source: r.get(7)?,
        safe: r.get::<_, i64>(8)? as u64,
    })
}

impl Index {
    pub fn parcels(&self) -> Result<Vec<Parcel>> {
        self.with(|db| {
            let mut all = db.prepare_cached(&format!("SELECT {PARCEL} FROM parcel ORDER BY n"))?;
            all.query_map([], parcel_at)?.collect()
        })
    }

    pub fn add_parcel(&self, p: &Parcel) -> Result<i64> {
        self.with(|db| {
            db.execute(
                "INSERT INTO parcel(id, device, out, label, files, bytes, stage, goal, listed, here_files, here_bytes, missed, why, made)
                 VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, 0, 0, 0, 0, '', ?9)",
                params![p.id, p.device, p.out, p.label, p.files as i64, p.bytes as i64, word(p.stage), p.goal, p.made],
            )?;
            Ok(db.last_insert_rowid())
        })
    }

    pub fn set_parcel(&self, p: &Parcel) -> Result<()> {
        self.with(|db| {
            db.prepare_cached(
                "UPDATE parcel SET label=?2, files=?3, bytes=?4, stage=?5, goal=?6, listed=?7, here_files=?8, here_bytes=?9,
                 missed=?10, why=?11, ended=?12 WHERE n=?1",
            )?
            .execute(params![
                p.n,
                p.label,
                p.files as i64,
                p.bytes as i64,
                word(p.stage),
                p.goal,
                p.listed,
                p.here_files as i64,
                p.here_bytes as i64,
                p.missed as i64,
                p.why,
                p.ended
            ])
        })
        .map(drop)
    }

    /// It is over: only what did not arrive is still worth knowing.
    pub fn empty_parcel(&self, n: i64) -> Result<()> {
        self.with(|db| db.execute("DELETE FROM piece WHERE parcel=?1 AND state<>?2", [n, MISSED])).map(drop)
    }

    pub fn remove_parcel(&self, n: i64) -> Result<()> {
        self.with(|db| {
            let t = db.unchecked_transaction()?;
            t.execute("DELETE FROM piece WHERE parcel=?1", [n])?;
            t.execute("DELETE FROM parcel WHERE n=?1", [n])?;
            t.commit()
        })
    }

    pub fn clear_pieces(&self, parcel: i64) -> Result<()> {
        self.with(|db| db.execute("DELETE FROM piece WHERE parcel=?1", [parcel])).map(drop)
    }

    /// Each with the reason why it cannot come along, if there is one.
    pub fn add_pieces(&self, parcel: i64, pieces: &[(Piece, Option<String>)]) -> Result<()> {
        self.with(|db| {
            let t = db.unchecked_transaction()?;
            {
                let mut add = t.prepare_cached(
                    "INSERT INTO piece(parcel, n, path, source, folder, size, modified, created, attributes, state, why)
                     VALUES(?1, ?2, ?3, ?4, ?5, ?6, ?7, ?8, ?9, ?10, ?11)",
                )?;
                for (p, why) in pieces {
                    let state = if why.is_some() { MISSED } else { OPEN };
                    add.execute(params![
                        parcel,
                        p.is.n,
                        p.is.path,
                        p.source,
                        p.is.folder,
                        p.is.size as i64,
                        p.is.modified as i64,
                        p.is.created as i64,
                        p.is.attributes,
                        state,
                        why.as_deref().unwrap_or_default()
                    ])?;
                }
            }
            t.commit()
        })
    }

    /// What is offered of it, after this number.
    pub fn pieces_after(&self, parcel: i64, after: i64, most: usize) -> Result<Vec<Piece>> {
        self.with(|db| {
            let mut all = db.prepare_cached(&format!(
                "SELECT {PIECE} FROM piece WHERE parcel=?1 AND n>?2 AND state<>?3 ORDER BY n LIMIT ?4"
            ))?;
            all.query_map(params![parcel, after, MISSED, most as i64], piece_at)?.collect()
        })
    }

    pub fn piece(&self, parcel: i64, n: i64) -> Result<Option<Piece>> {
        self.with(|db| {
            db.prepare_cached(&format!("SELECT {PIECE} FROM piece WHERE parcel=?1 AND n=?2 AND state<>?3"))?
                .query_row(params![parcel, n, MISSED], piece_at)
                .optional()
        })
    }

    /// What has still to come.
    pub fn open_pieces(&self, parcel: i64) -> Result<Vec<Piece>> {
        self.with(|db| {
            let mut all =
                db.prepare_cached(&format!("SELECT {PIECE} FROM piece WHERE parcel=?1 AND state=?2 ORDER BY n"))?;
            all.query_map([parcel, OPEN], piece_at)?.collect()
        })
    }

    pub fn set_pieces(&self, parcel: i64, state: i64, pieces: &[(i64, String)]) -> Result<()> {
        self.with(|db| {
            let t = db.unchecked_transaction()?;
            {
                let mut set = t.prepare_cached("UPDATE piece SET state=?3, why=?4 WHERE parcel=?1 AND n=?2")?;
                for (n, why) in pieces {
                    set.execute(params![parcel, n, state, why])?;
                }
            }
            t.commit()
        })
    }

    pub fn piece_is_safe(&self, parcel: i64, n: i64, safe: u64) -> Result<()> {
        self.with(|db| db.execute("UPDATE piece SET safe=?3 WHERE parcel=?1 AND n=?2", params![parcel, n, safe as i64]))
            .map(drop)
    }

    /// Files and bytes that are here, and how many cannot come.
    pub fn parcel_tally(&self, parcel: i64) -> Result<(u64, u64, u64)> {
        self.with(|db| {
            db.query_row(
                "SELECT COALESCE(SUM(state=1 AND NOT folder), 0),
                        COALESCE(SUM(CASE WHEN state=1 THEN size WHEN state=0 THEN safe ELSE 0 END), 0),
                        COALESCE(SUM(state=2), 0) FROM piece WHERE parcel=?1",
                [parcel],
                |r| Ok((r.get::<_, i64>(0)? as u64, r.get::<_, i64>(1)? as u64, r.get::<_, i64>(2)? as u64)),
            )
        })
    }

    pub fn missed_pieces(&self, parcel: i64) -> Result<Vec<(String, String)>> {
        self.with(|db| {
            let mut all =
                db.prepare_cached("SELECT path, why FROM piece WHERE parcel=?1 AND state=?2 ORDER BY n LIMIT 500")?;
            all.query_map([parcel, MISSED], |r| Ok((r.get(0)?, r.get(1)?)))?.collect()
        })
    }
}
