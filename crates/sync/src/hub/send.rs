//! Things that are sent once to another computer. The other side says yes, chooses a folder, and fetches them; so a break on
//! either side is only a pause. Nothing that is there already is ever replaced.

use super::{Inner, Result, given, spawn};
use crate::index::LARGEST;
use crate::names;
use crate::parcels::{HERE, MISSED, Parcel, Piece};
use crate::scan::is_not_there;
use crate::talk::Conn;
use crate::words::{Listed, Say, Stage, Want, Word};
use crate::{hex, locked, tidy};
use engine::breaks;
use engine::place::Place;
use engine::speed::Speed;
use platform::{Stamp, Way as Reading, long, now};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, HashSet, VecDeque};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::RecvTimeoutError;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// More than this belongs into a shared folder.
const MOST: usize = 200_000;
/// So many of one computer can wait for an answer.
const MOST_WAITING: usize = 100;
/// So many entries of the list come in one go.
const PAGE: usize = 2000;
/// Larger files come one after the other, next to the small ones.
const LARGE: u64 = 2 << 20;
const LANES: usize = 12;
const LANES_SPINNING: usize = 6;
/// So much is asked for in one go, and so many questions are on their way for one file.
const PART: u64 = 2 << 20;
const AHEAD: usize = 4;
/// After so much it is made sure that the data is on the disk, and then written down.
const STEP: u64 = 64 << 20;
/// So much room stays free on the drive.
const SPARE: u64 = 200 << 20;
const PATIENCE: Duration = Duration::from_secs(90);
const ODD_NAME: &str = "Its name does not work on every computer.";

/// Everything that is sent once, as it is right now.
#[derive(Default)]
pub struct Post {
    all: Mutex<Vec<Parcel>>,
    jobs: Mutex<HashMap<i64, Arc<Job>>>,
    /// Those that did not work are tried again at this time.
    later: Mutex<HashMap<i64, Instant>>,
    /// How fast what is sent arrives, as the other side says.
    pace: Mutex<HashMap<i64, Speed>>,
}

/// Somebody works on a parcel.
struct Job {
    device: i64,
    /// Files are being fetched. Otherwise they are only counted.
    fetches: bool,
    stop: AtomicBool,
    files: AtomicU64,
    bytes: AtomicU64,
    missed: AtomicU64,
    speed: Mutex<Speed>,
    now: Mutex<String>,
}

#[derive(Debug, Serialize)]
pub struct ParcelView {
    pub id: i64,
    pub out: bool,
    pub device: i64,
    pub name: String,
    pub label: String,
    pub files: u64,
    pub bytes: u64,
    pub here_files: u64,
    pub here_bytes: u64,
    pub missed: u64,
    pub stage: Stage,
    pub why: String,
    /// Where it goes on this computer.
    pub to: String,
    pub now: String,
    pub speed: u64,
    pub left_ms: Option<i64>,
    pub made: i64,
    pub ended: Option<i64>,
}

/// Why it does not go on.
enum Halt {
    Stopped,
    /// The line is gone. It goes on when it is back.
    Lost,
    /// This one file does not come, and why.
    Not(String),
    /// None of it goes on right now, and why.
    All(String),
}

impl From<io::Error> for Halt {
    fn from(e: io::Error) -> Halt {
        match e.raw_os_error() {
            Some(c) if platform::NO_ROOM.contains(&c) => {
                Halt::All("There is not enough room for it on the drive.".into())
            }
            _ => Halt::Not(e.to_string()),
        }
    }
}
impl From<String> for Halt {
    fn from(e: String) -> Halt {
        Halt::All(e)
    }
}

fn is_id(id: &str) -> bool {
    id.len() == 32 && id.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
}

/// "film (2).mp4"
fn numbered(name: &str, n: usize) -> String {
    let (stem, ending) = match name.rfind('.').filter(|at| *at > 0) {
        Some(at) => name.split_at(at),
        None => (name, ""),
    };
    let more = format!(" ({n})");
    let room = 255usize.saturating_sub(more.len() + ending.encode_utf16().count());
    let mut short = String::new();
    let mut used = 0;
    for c in stem.chars() {
        used += c.len_utf16();
        if used > room {
            break;
        }
        short.push(c);
    }
    format!("{short}{more}{ending}")
}

/// The first name that nobody has, as `taken` sees it.
fn free_name(name: &str, taken: impl Fn(&str) -> bool) -> Option<String> {
    if !taken(name) {
        return Some(name.into());
    }
    (2..10_000).map(|n| numbered(name, n)).find(|n| !taken(n))
}

fn stamp_of(is: &Listed) -> Stamp {
    Stamp { size: is.size, modified: is.modified, created: is.created, attributes: is.attributes }
}

fn is_there(path: &Path) -> bool {
    !std::fs::symlink_metadata(long(path)).is_err_and(|e| is_not_there(&e))
}

/// Where unfinished files lie, inside the folder that they go to.
fn workshop(root: &Path, id: &str) -> PathBuf {
    root.join(format!(".kaeru-{}", &id[..8]))
}

impl Inner {
    pub(super) fn begin_post(&self) -> Result<()> {
        let all = self.index.parcels()?;
        // The program may have ended before it could clean up.
        for p in all.iter().filter(|p| !p.out && p.stage.is_over()) {
            self.clean_up(p);
        }
        *locked(&self.post.all) = all;
        Ok(())
    }

    pub(super) fn end_post(&self) {
        for job in locked(&self.post.jobs).values() {
            job.stop.store(true, Ordering::SeqCst);
        }
        let began = Instant::now();
        while !locked(&self.post.jobs).is_empty() && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
    }

    pub(super) fn has_post(&self) -> bool {
        !locked(&self.post.jobs).is_empty()
            || locked(&self.post.all).iter().any(|p| p.out && p.stage == Stage::Going && self.conn(p.device).is_some())
    }

    fn parcel(&self, n: i64) -> Option<Parcel> {
        locked(&self.post.all).iter().find(|p| p.n == n).cloned()
    }
    fn parcel_of(&self, device: i64, out: bool, id: &str) -> Option<Parcel> {
        locked(&self.post.all).iter().find(|p| p.device == device && p.out == out && p.id == id).cloned()
    }

    /// Changes a parcel here and in the notes. What is over stays as it is.
    fn note_parcel(&self, n: i64, change: impl FnOnce(&mut Parcel)) -> Option<Parcel> {
        let mut all = locked(&self.post.all);
        let parcel = all.iter_mut().find(|p| p.n == n && !p.stage.is_over())?;
        change(parcel);
        if parcel.stage.is_over() {
            parcel.ended = Some(now());
        }
        let after = parcel.clone();
        let _ = self.index.set_parcel(&after);
        drop(all);
        if after.stage.is_over() {
            if let Some(job) = locked(&self.post.jobs).get(&n) {
                job.stop.store(true, Ordering::SeqCst);
            }
            let _ = self.index.empty_parcel(n);
            locked(&self.post.pace).remove(&n);
        }
        self.changed();
        Some(after)
    }

    fn say_of(p: &Parcel) -> Say {
        if p.out {
            Say::Offer { label: p.label.clone(), files: p.files, bytes: p.bytes }
        } else {
            Say::At { stage: p.stage, files: p.here_files, bytes: p.here_bytes, missed: p.missed }
        }
    }
    fn tell_parcel(&self, p: &Parcel) {
        if let Some(conn) = self.conn(p.device) {
            let _ = conn.say(&Word::Parcel { id: p.id.clone(), say: Self::say_of(p) }, &[]);
        }
    }
    /// The line is new: both say what is not over yet.
    pub(super) fn tell_parcels(&self, conn: &Conn) {
        let all = locked(&self.post.all).clone();
        for p in all.iter().filter(|p| p.device == conn.device && matches!(p.stage, Stage::Asked | Stage::Going)) {
            let _ = conn.say(&Word::Parcel { id: p.id.clone(), say: Self::say_of(p) }, &[]);
        }
    }

    pub(super) fn hear_parcel(&self, conn: &Conn, id: &str, say: Say) {
        if !is_id(id) {
            return;
        }
        match say {
            Say::Offer { label, files, bytes } => self.hear_offer(conn, id, &label, files, bytes),
            Say::Stop => {
                if let Some(p) = self.parcel_of(conn.device, false, id) {
                    self.end_parcel(&p, Stage::Stopped, "It was taken back on the other computer.");
                }
            }
            Say::At { stage, files, bytes, missed } => {
                let known = self.parcel_of(conn.device, true, id);
                let Some(p) = known.filter(|p| !p.stage.is_over()) else {
                    // It was stopped here while the other one was away.
                    if !stage.is_over() {
                        let _ = conn.say(&Word::Parcel { id: id.into(), say: Say::Stop }, &[]);
                    }
                    return;
                };
                if stage == Stage::Counting {
                    return;
                }
                self.note_parcel(p.n, |p| {
                    p.stage = stage;
                    p.here_files = files.min(p.files);
                    p.here_bytes = bytes.min(p.bytes);
                    p.missed = p.missed.max(missed);
                });
                if stage == Stage::Going {
                    let mut pace = locked(&self.post.pace);
                    pace.entry(p.n).or_insert_with(|| Speed::from(bytes)).look(bytes);
                }
            }
        }
    }

    fn hear_offer(&self, conn: &Conn, id: &str, label: &str, files: u64, bytes: u64) {
        if let Some(p) = self.parcel_of(conn.device, false, id) {
            return self.tell_parcel(&p);
        }
        let label = tidy(label);
        let waiting = |p: &&Parcel| p.device == conn.device && !p.out && !p.stage.is_over();
        if label.is_empty()
            || files > MOST as u64
            || bytes > i64::MAX as u64
            || locked(&self.post.all).iter().filter(waiting).count() >= MOST_WAITING
        {
            let say = Say::At { stage: Stage::Refused, files: 0, bytes: 0, missed: 0 };
            let _ = conn.say(&Word::Parcel { id: id.into(), say }, &[]);
            return;
        }
        let mut new = Parcel {
            n: 0,
            id: id.into(),
            device: conn.device,
            out: false,
            label,
            files,
            bytes,
            stage: Stage::Asked,
            goal: String::new(),
            listed: false,
            here_files: 0,
            here_bytes: 0,
            missed: 0,
            why: String::new(),
            made: now(),
            ended: None,
        };
        // The user has said for this computer that nothing has to be asked.
        if self.index.device(conn.device).is_ok_and(|d| d.takes)
            && let Ok(place) = self.landing("")
        {
            new.stage = Stage::Going;
            new.goal = place;
        }
        let Ok(n) = self.index.add_parcel(&new) else { return };
        new.n = n;
        locked(&self.post.all).push(new.clone());
        self.tell_parcel(&new);
        self.changed();
        self.wake();
    }

    /// The folder for something that comes. Without a wish it is the one from the settings.
    fn landing(&self, wish: &str) -> Result<String> {
        let path = if wish.trim().is_empty() { self.inbox()? } else { PathBuf::from(wish.trim()) };
        if !path.is_absolute() {
            return Err("Give the whole path of the folder.".into());
        }
        std::fs::create_dir_all(long(&path)).map_err(|e| format!("{}: {e}", path.display()))?;
        let real = platform::true_path(&path).unwrap_or_else(|_| path.clone());
        let data = platform::true_path(&self.setup.data).unwrap_or_else(|_| self.setup.data.clone());
        // In tests the folder for what arrives lies next to the notes.
        let own = self.setup.listen.is_none() && platform::is_within(&real, &data);
        if platform::holds_the_system(&real) || own {
            return Err("Nothing can be put there. Choose a folder with your own files.".into());
        }
        let place = Place::of(&path).map_err(|e| format!("{}: {e}", path.display()))?;
        serde_json::to_string(&place).map_err(|e| e.to_string())
    }

    pub(super) fn inbox(&self) -> Result<PathBuf> {
        let wish = self.wishes().inbox;
        if !wish.is_empty() {
            return Ok(wish.into());
        }
        if self.setup.listen.is_some() {
            return Ok(self.setup.data.join("inbox"));
        }
        platform::downloads().ok_or_else(|| "Choose a folder for what other computers send.".into())
    }

    // What the user does.

    pub(super) fn send_new(self: &Arc<Self>, args: &Value) -> Result<i64> {
        self.needs_on()?;
        let device = self.index.device(given(args, "device")?)?;
        let paths: Vec<PathBuf> = given(args, "paths")?;
        let mut names = Vec::new();
        for path in &paths {
            let name = path.file_name().map(|n| n.to_string_lossy().into_owned());
            let Some(name) = name.filter(|_| path.is_absolute()) else {
                return Err("Choose files or folders, and not a whole drive.".into());
            };
            let meta = std::fs::symlink_metadata(long(path)).map_err(|e| format!("{}: {e}", path.display()))?;
            if platform::is_link(&meta) {
                return Err(format!("{} is only a link to something else.", path.display()));
            }
            let real = platform::true_path(path).unwrap_or_else(|_| path.clone());
            let data = platform::true_path(&self.setup.data).unwrap_or_else(|_| self.setup.data.clone());
            if platform::is_within(&real, &data) || platform::is_within(&data, &real) {
                return Err("Kaeru keeps its own notes in there. Choose something else.".into());
            }
            if meta.is_dir() && platform::holds_the_system(&real) {
                return Err(format!("This folder holds {} or its programs. Choose your own files.", platform::SYSTEM));
            }
            names.push(name);
        }
        let label = match names.as_slice() {
            [] => return Err("Choose at least one file or folder.".into()),
            [one] => one.clone(),
            [one, more @ ..] => format!("{} and {} more", one.chars().take(40).collect::<String>(), more.len()),
        };
        let mut new = Parcel {
            n: 0,
            id: hex(&platform::random(16)),
            device: device.n,
            out: true,
            label: tidy(&label),
            files: 0,
            bytes: 0,
            stage: Stage::Counting,
            goal: serde_json::to_string(&paths).map_err(|e| e.to_string())?,
            listed: false,
            here_files: 0,
            here_bytes: 0,
            missed: 0,
            why: String::new(),
            made: now(),
            ended: None,
        };
        new.n = self.index.add_parcel(&new)?;
        locked(&self.post.all).push(new.clone());
        self.look_after_post();
        Ok(new.n)
    }

    pub(super) fn send_take(&self, id: i64, args: &Value) -> Result<()> {
        let p = self.parcel(id).filter(|p| !p.out && p.stage == Stage::Asked);
        let p = p.ok_or("This is not waiting for an answer any more.")?;
        let to: Option<String> = given(args, "to")?;
        let goal = self.landing(&to.unwrap_or_default())?;
        if let Some(p) = self.note_parcel(p.n, |p| (p.stage, p.goal) = (Stage::Going, goal)) {
            self.tell_parcel(&p);
        }
        Ok(())
    }

    /// Says no, or stops it. What is here already stays, except the file that was on its way.
    pub(super) fn send_stop(&self, id: i64) -> Result<()> {
        let p = self.parcel(id).ok_or("This is not there any more.")?;
        let no = !p.out && p.stage == Stage::Asked;
        self.end_parcel(&p, if no { Stage::Refused } else { Stage::Stopped }, "");
        Ok(())
    }

    fn end_parcel(&self, p: &Parcel, stage: Stage, why: &str) {
        let Some(after) = self.note_parcel(p.n, |p| (p.stage, p.why) = (stage, why.into())) else { return };
        if after.out {
            if let Some(conn) = self.conn(after.device) {
                let _ = conn.say(&Word::Parcel { id: after.id.clone(), say: Say::Stop }, &[]);
            }
            return;
        }
        self.tell_parcel(&after);
        // Whoever works on it cleans up when it ends.
        if !locked(&self.post.jobs).contains_key(&after.n) {
            self.clean_up(&after);
        }
    }

    /// Takes what is over off the list.
    pub(super) fn send_clear(&self, args: &Value) -> Result<()> {
        let one: Option<i64> = given(args, "id")?;
        let over: Vec<i64> = {
            let mut all = locked(&self.post.all);
            let goes = |p: &Parcel| p.stage.is_over() && one.is_none_or(|id| p.n == id);
            let over = all.iter().filter(|p| goes(p)).map(|p| p.n).collect();
            all.retain(|p| !goes(p));
            over
        };
        over.into_iter().try_for_each(|n| self.index.remove_parcel(n))
    }

    pub(super) fn send_problems(&self, id: i64) -> Result<Vec<Value>> {
        let missed = self.index.missed_pieces(id)?;
        Ok(missed.into_iter().map(|(path, why)| json!({ "path": path, "why": why })).collect())
    }

    pub(super) fn forget_post(&self, device: i64) {
        for job in locked(&self.post.jobs).values().filter(|j| j.device == device) {
            job.stop.store(true, Ordering::SeqCst);
        }
        let gone: Vec<Parcel> = {
            let mut all = locked(&self.post.all);
            let gone = all.iter().filter(|p| p.device == device).cloned().collect();
            all.retain(|p| p.device != device);
            gone
        };
        for p in gone.iter().filter(|p| !p.out && !p.stage.is_over()) {
            if !locked(&self.post.jobs).contains_key(&p.n) {
                self.clean_up(p);
            }
        }
    }

    pub(super) fn parcel_views(&self, name: impl Fn(i64) -> String) -> Vec<ParcelView> {
        let all = locked(&self.post.all).clone();
        let (jobs, pace) = (locked(&self.post.jobs), locked(&self.post.pace));
        let view = |p: Parcel| {
            let job = jobs.get(&p.n);
            let mut v = ParcelView {
                id: p.n,
                out: p.out,
                device: p.device,
                name: name(p.device),
                files: p.files,
                bytes: p.bytes,
                here_files: p.here_files,
                here_bytes: p.here_bytes,
                missed: p.missed,
                stage: p.stage,
                why: p.why,
                to: serde_json::from_str::<Place>(&p.goal)
                    .map(|p| p.now().unwrap_or_else(|| p.shown()).display().to_string())
                    .unwrap_or_default(),
                now: String::new(),
                speed: 0,
                left_ms: None,
                label: p.label,
                made: p.made,
                ended: p.ended,
            };
            if let Some(job) = job.filter(|_| !p.stage.is_over()) {
                (v.here_files, v.here_bytes) = (job.files.load(Ordering::Relaxed), job.bytes.load(Ordering::Relaxed));
                v.missed = v.missed.max(job.missed.load(Ordering::Relaxed));
                v.now = locked(&job.now).clone();
                v.speed = locked(&job.speed).now();
                if !job.fetches {
                    (v.files, v.bytes) = (v.here_files, v.here_bytes);
                    (v.here_files, v.here_bytes, v.speed) = (0, 0, 0);
                }
            } else if p.out && p.stage == Stage::Going && self.conn(p.device).is_some() {
                v.speed = pace.get(&p.n).map_or(0, Speed::now);
            }
            if p.stage == Stage::Going && v.speed > 0 {
                v.left_ms = Some((v.bytes.saturating_sub(v.here_bytes) as f64 / v.speed as f64 * 1000.0) as i64);
            }
            v
        };
        all.into_iter().rev().map(view).collect()
    }

    // What happens by itself.

    /// Begins whatever can be done right now: of each computer one after the other.
    pub(super) fn look_after_post(self: &Arc<Self>) {
        if self.stopped() {
            return;
        }
        let all = locked(&self.post.all).clone();
        for p in all.into_iter().filter(|p| !p.stage.is_over()) {
            let counts = p.stage == Stage::Counting;
            let conn = self.conn(p.device);
            if !counts && (p.out || p.stage != Stage::Going || conn.is_none()) {
                continue;
            }
            let wait = locked(&self.post.later).get(&p.n).is_some_and(|t| *t > Instant::now());
            let mut jobs = locked(&self.post.jobs);
            let busy = jobs.values().any(|j| j.fetches && j.device == p.device);
            if wait || jobs.contains_key(&p.n) || (!counts && busy) {
                continue;
            }
            let job = Arc::new(Job {
                device: p.device,
                fetches: !counts,
                stop: AtomicBool::new(false),
                files: AtomicU64::new(p.here_files),
                bytes: AtomicU64::new(p.here_bytes),
                missed: AtomicU64::new(0),
                speed: Mutex::new(Speed::new(0, Vec::new())),
                now: Mutex::default(),
            });
            jobs.insert(p.n, job.clone());
            drop(jobs);
            let me = self.clone();
            spawn("parcel", move || {
                match conn.filter(|_| !counts) {
                    None => me.count_parcel(&p, &job),
                    Some(conn) => me.fetch_parcel(&p, &job, &conn),
                }
                locked(&me.post.jobs).remove(&p.n);
                // Somebody can have stopped it at the very end, and left the cleaning to this work.
                if !p.out && me.parcel(p.n).is_none_or(|p| p.stage.is_over()) {
                    me.clean_up(&p);
                }
                me.changed();
                me.wake();
            });
        }
    }

    /// Looks at everything that was chosen, and then offers it.
    fn count_parcel(&self, p: &Parcel, job: &Job) {
        match self.list_all(p, job) {
            Ok(()) => {
                let (files, bytes) = (job.files.load(Ordering::Relaxed), job.bytes.load(Ordering::Relaxed));
                let missed = job.missed.load(Ordering::Relaxed);
                let after = self.note_parcel(p.n, |p| {
                    (p.files, p.bytes, p.missed) = (files, bytes, missed);
                    (p.stage, p.listed) = (Stage::Asked, true);
                });
                if let Some(p) = after {
                    self.tell_parcel(&p);
                }
            }
            Err(Halt::Stopped | Halt::Lost) => {}
            Err(Halt::Not(why) | Halt::All(why)) => {
                drop(self.note_parcel(p.n, |p| (p.stage, p.why) = (Stage::Stopped, why)));
            }
        }
    }

    fn list_all(&self, p: &Parcel, job: &Job) -> std::result::Result<(), Halt> {
        self.index.clear_pieces(p.n)?;
        job.files.store(0, Ordering::Relaxed);
        job.bytes.store(0, Ordering::Relaxed);
        let tops: Vec<PathBuf> = serde_json::from_str(&p.goal).map_err(|e| e.to_string())?;
        let (mut n, mut used, mut some) = (0, HashSet::new(), Vec::new());
        for top in tops {
            let name = top.file_name().unwrap_or_default();
            let told = platform::told(Path::new(name)).unwrap_or_else(|| name.to_string_lossy().into_owned());
            // Two that come from different folders can have the same name.
            let name = free_name(&told, |n| used.contains(&names::key(n)))
                .ok_or("There are too many of one name.".to_string())?;
            used.insert(names::key(&name));
            let mut open = vec![(top, name)];
            while let Some((from, path)) = open.pop() {
                if job.stop.load(Ordering::Relaxed) {
                    return Err(Halt::Stopped);
                }
                let mut piece = Piece { source: from.display().to_string(), ..Piece::default() };
                (piece.is.n, piece.is.path) = (n + 1, path.clone());
                let mut why = None;
                match std::fs::symlink_metadata(long(&from)) {
                    Err(e) => why = Some(e.to_string()),
                    Ok(meta) => {
                        let stamp = platform::stamp(&meta);
                        piece.is.folder = meta.is_dir();
                        (piece.is.modified, piece.is.created) = (stamp.modified, stamp.created);
                        piece.is.attributes = stamp.attributes;
                        if platform::is_link(&meta) {
                            why = Some("It is only a link to something else.".into());
                        } else if platform::is_online_only(stamp.attributes) {
                            why = Some("It is only online. Open it once on this computer first.".into());
                        } else if !names::is_sound(&path) {
                            why = Some(ODD_NAME.into());
                        } else if meta.is_dir() {
                            match std::fs::read_dir(long(&from)).and_then(Iterator::collect::<io::Result<Vec<_>>>) {
                                Err(e) => why = Some(e.to_string()),
                                Ok(list) => open.extend(list.into_iter().map(|entry| {
                                    let name = entry.file_name();
                                    let told = platform::told(Path::new(&name));
                                    let told = told.unwrap_or_else(|| name.to_string_lossy().into_owned());
                                    (from.join(&name), format!("{path}\\{told}"))
                                })),
                            }
                        } else {
                            piece.is.size = stamp.size;
                        }
                    }
                }
                n += 1;
                if n as usize > MOST {
                    return Err(Halt::All(format!("These are more than {MOST} files. Share the folder instead.")));
                }
                if why.is_some() {
                    job.missed.fetch_add(1, Ordering::Relaxed);
                } else if !piece.is.folder {
                    job.files.fetch_add(1, Ordering::Relaxed);
                    job.bytes.fetch_add(piece.is.size, Ordering::Relaxed);
                }
                some.push((piece, why));
                if some.len() >= 1000 {
                    self.index.add_pieces(p.n, &some)?;
                    some.clear();
                }
            }
        }
        self.index.add_pieces(p.n, &some)?;
        if n as u64 == job.missed.load(Ordering::Relaxed) {
            return Err(Halt::All("Nothing of it can be read.".into()));
        }
        Ok(())
    }

    /// Gives a part of something that was offered to exactly this computer.
    pub(super) fn give_parcel(&self, conn: &Conn, want: &Want) -> Result<Vec<u8>> {
        let no = || "That is not here.".to_string();
        let mine = |id: &str| {
            let p = self.parcel_of(conn.device, true, id);
            p.filter(|p| matches!(p.stage, Stage::Asked | Stage::Going)).ok_or_else(no)
        };
        match want {
            Want::List { parcel, after } => {
                let some = self.index.pieces_after(mine(parcel)?.n, *after, PAGE)?;
                let some: Vec<Listed> = some.into_iter().map(|p| p.is).collect();
                serde_json::to_vec(&some).map_err(|e| e.to_string())
            }
            Want::Piece { parcel, n, at, size } => {
                let piece = self.index.piece(mine(parcel)?.n, *n)?.filter(|p| !p.is.folder).ok_or_else(no)?;
                if u64::from(*size) > PART || at.checked_add((*size).into()).is_none_or(|end| end > piece.is.size) {
                    return Err(no());
                }
                let from = PathBuf::from(&piece.source);
                let gone =
                    |e: io::Error| if is_not_there(&e) { "It is not there any more.".into() } else { e.to_string() };
                if platform::is_link(&std::fs::symlink_metadata(long(&from)).map_err(gone)?) {
                    return Err(no());
                }
                let file = platform::open_source(&from, Reading::Usual, false).map_err(gone)?;
                let stamp = platform::stamp(&file.metadata().map_err(gone)?);
                if (stamp.size, stamp.modified) != (piece.is.size, piece.is.modified) {
                    return Err("It was changed after it was sent.".into());
                }
                let mut data = vec![0; *size as usize];
                let got = platform::read_at(&file, Reading::Usual, &mut data, *at).map_err(gone)?;
                if got != data.len() {
                    return Err(no());
                }
                self.up.wait((*size).into(), &self.stop);
                Ok(data)
            }
            _ => Err(no()),
        }
    }

    fn fetch_parcel(&self, p: &Parcel, job: &Job, conn: &Conn) {
        let done = self.fetch_all(p, job, conn);
        if done.is_ok() {
            self.clean_up(p);
        }
        let tally = self.index.parcel_tally(p.n).unwrap_or((p.here_files, p.here_bytes, p.missed));
        let after = self.note_parcel(p.n, |p| {
            (p.here_files, p.here_bytes, p.missed) = tally;
            p.why.clear();
            match &done {
                Ok(()) => p.stage = Stage::Done,
                Err(Halt::Not(why) | Halt::All(why)) => p.why = why.clone(),
                Err(_) => {}
            }
        });
        if let Err(Halt::Not(_) | Halt::All(_)) = done {
            locked(&self.post.later).insert(p.n, Instant::now() + Duration::from_secs(5));
        }
        match after {
            Some(p) => {
                self.tell_parcel(&p);
                if p.stage.is_over() {
                    self.clean_up(&p);
                }
            }
            // It was stopped, or the computer was forgotten.
            None => self.clean_up(p),
        }
    }

    /// What was only half there goes.
    fn clean_up(&self, p: &Parcel) {
        let Some(root) = serde_json::from_str::<Place>(&p.goal).ok().and_then(|p| p.now()) else { return };
        let own = workshop(&root, &p.id);
        for entry in std::fs::read_dir(long(&own)).into_iter().flatten().flatten() {
            let _ = platform::unlock(&entry.path());
            let _ = std::fs::remove_file(long(&entry.path()));
        }
        let _ = std::fs::remove_dir(long(&own));
    }

    fn fetch_all(&self, p: &Parcel, job: &Job, conn: &Conn) -> std::result::Result<(), Halt> {
        let place: Place = serde_json::from_str(&p.goal).map_err(|e| e.to_string())?;
        let root = place.now().ok_or_else(|| format!("The drive {} is not connected.", place.drive()))?;
        std::fs::create_dir_all(long(&root)).map_err(|e| e.to_string())?;
        let own = workshop(&root, &p.id);
        std::fs::create_dir_all(long(&own)).map_err(|e| format!("Kaeru may not write into {}: {e}", root.display()))?;
        let _ = platform::set_hidden(&own, true);
        if !p.listed {
            self.learn_list(p, job, conn, &root)?;
            self.note_parcel(p.n, |p| p.listed = true).ok_or(Halt::Stopped)?;
        }
        let (files, bytes, missed) = self.index.parcel_tally(p.n)?;
        job.files.store(files, Ordering::Relaxed);
        job.bytes.store(bytes, Ordering::Relaxed);
        job.missed.store(missed, Ordering::Relaxed);
        *locked(&job.speed) = Speed::from(bytes);
        let open = self.index.open_pieces(p.n)?;
        let need: u64 = open.iter().map(|p| p.is.size - p.safe.min(p.is.size)).sum();
        let free = platform::free_space(&root).map_err(|e| e.to_string())?;
        if need + SPARE.min(free / 20) > free {
            return Err(Halt::All("There is not enough room for it on the drive.".into()));
        }
        let (folders, files): (Vec<Piece>, Vec<Piece>) = open.into_iter().partition(|p| p.is.folder);
        for f in &folders {
            let path = names::below(&root, &f.is.path)?;
            std::fs::create_dir_all(long(&path)).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        let largest = place.volume.largest_file();
        let (fits, huge): (Vec<Piece>, Vec<Piece>) = files.into_iter().partition(|p| p.is.size <= largest);
        self.miss(
            p,
            job,
            huge.iter().map(|p| (p.is.n, "The drive cannot hold a file as large as this.".into())).collect(),
        )?;
        let work =
            Work { me: self, p, job, conn, root: &root, own: &own, halt: Mutex::new(None), done: Mutex::default() };
        // What is in use right now may be free in a moment.
        let mut left = fits;
        for round in 0..3 {
            if round > 0 {
                work.pause(Duration::from_secs(2))?;
            }
            let failed = work.all(left, place.volume.spins == Some(true))?;
            if round == 2 || failed.is_empty() {
                self.miss(p, job, failed.into_iter().map(|(p, why)| (p.is.n, why)).collect())?;
                break;
            }
            left = failed.into_iter().map(|(p, _)| p).collect();
            // How far they are was noted meanwhile.
            for one in &mut left {
                one.safe = self.index.piece(p.n, one.is.n)?.map_or(0, |p| p.safe);
            }
        }
        // A folder gets a new time with every file that comes into it, so that is the last thing.
        for f in folders.iter().rev() {
            if let Ok(path) = names::below(&root, &f.is.path) {
                let _ = platform::set_folder_times(&path, &stamp_of(&f.is));
                let _ = platform::set_attributes(&path, &stamp_of(&f.is));
            }
        }
        self.index.set_pieces(p.n, HERE, &folders.iter().map(|f| (f.is.n, String::new())).collect::<Vec<_>>())?;
        Ok(())
    }

    fn miss(&self, p: &Parcel, job: &Job, those: Vec<(i64, String)>) -> Result<()> {
        job.missed.fetch_add(those.len() as u64, Ordering::Relaxed);
        self.index.set_pieces(p.n, MISSED, &those)
    }

    /// What is in it, and which name each of it gets here.
    fn learn_list(&self, p: &Parcel, job: &Job, conn: &Conn, root: &Path) -> std::result::Result<(), Halt> {
        self.index.clear_pieces(p.n)?;
        let (mut after, mut count) = (0, 0);
        let mut tops: HashMap<String, String> = HashMap::new();
        let mut used = HashSet::new();
        loop {
            let answer = conn.ask(Want::List { parcel: p.id.clone(), after }).recv_timeout(PATIENCE);
            if job.stop.load(Ordering::Relaxed) {
                return Err(Halt::Stopped);
            }
            let data = answer.map_err(|_| Halt::Lost)??;
            let list: Vec<Listed> =
                serde_json::from_slice(&data).map_err(|_| "The other computer has sent something odd.".to_string())?;
            if list.is_empty() {
                return Ok(());
            }
            let mut some = Vec::new();
            for mut is in list {
                count += 1;
                if is.n <= after || count > MOST || is.size > LARGEST || is.modified.max(is.created) > i64::MAX as u64 {
                    return Err(Halt::All("The other computer has sent something odd.".into()));
                }
                after = is.n;
                if !names::is_sound(&is.path) {
                    is.path = tidy(&is.path);
                    some.push((Piece { is, ..Piece::default() }, Some(ODD_NAME.into())));
                    continue;
                }
                let (top, rest) = is.path.split_once('\\').map_or((is.path.as_str(), None), |(t, r)| (t, Some(r)));
                let key = names::key(top);
                if !tops.contains_key(&key) {
                    let taken = |n: &str| used.contains(&names::key(n)) || is_there(&names::at(root, n));
                    let name = free_name(top, taken).ok_or("There are too many of one name.".to_string())?;
                    used.insert(names::key(&name));
                    // The folder is there at once, so nobody else can take its name meanwhile.
                    if is.folder || rest.is_some() {
                        std::fs::create_dir(long(&names::at(root, &name))).map_err(|e| e.to_string())?;
                    }
                    tops.insert(key.clone(), name);
                }
                let top = &tops[&key];
                is.path = rest.map_or_else(|| top.clone(), |r| format!("{top}\\{r}"));
                if is.folder {
                    is.size = 0;
                }
                some.push((Piece { is, ..Piece::default() }, None));
            }
            self.index.add_pieces(p.n, &some)?;
        }
    }
}

/// Everything that those who fetch files at the same time need.
struct Work<'a> {
    me: &'a Inner,
    p: &'a Parcel,
    job: &'a Job,
    conn: &'a Conn,
    root: &'a Path,
    own: &'a Path,
    /// Why all of them have to stop.
    halt: Mutex<Option<Halt>>,
    /// Those that are here and not noted yet.
    done: Mutex<Vec<(i64, String)>>,
}

impl Work<'_> {
    fn stopped(&self) -> bool {
        self.job.stop.load(Ordering::Relaxed) || self.conn.is_closed() || locked(&self.halt).is_some()
    }

    fn check(&self) -> std::result::Result<(), Halt> {
        if self.job.stop.load(Ordering::Relaxed) {
            return Err(Halt::Stopped);
        }
        if self.conn.is_closed() { Err(Halt::Lost) } else { Ok(()) }
    }

    fn pause(&self, time: Duration) -> std::result::Result<(), Halt> {
        let until = Instant::now() + time;
        while Instant::now() < until {
            self.check()?;
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(())
    }

    fn note(&self) -> Result<()> {
        let done = std::mem::take(&mut *locked(&self.done));
        if done.is_empty() { Ok(()) } else { self.me.index.set_pieces(self.p.n, HERE, &done) }
    }

    /// Fetches these files. Returns those that did not work, and why.
    fn all(&self, files: Vec<Piece>, spins: bool) -> std::result::Result<Vec<(Piece, String)>, Halt> {
        let (large, small): (Vec<Piece>, Vec<Piece>) = files.into_iter().partition(|p| p.is.size > LARGE);
        let failed = Mutex::new(Vec::new());
        let lane = |queue: &Mutex<std::vec::IntoIter<Piece>>| {
            while !self.stopped() {
                let Some(piece) = locked(queue).next() else { return };
                *locked(&self.job.now) = piece.is.path.clone();
                match self.bring(&piece) {
                    Ok(()) => {
                        self.job.files.fetch_add(1, Ordering::Relaxed);
                        let full = {
                            let mut done = locked(&self.done);
                            done.push((piece.is.n, String::new()));
                            done.len() >= 200
                        };
                        if full && let Err(why) = self.note() {
                            *locked(&self.halt) = Some(Halt::All(why));
                        }
                    }
                    Err(Halt::Not(why)) => locked(&failed).push((piece, why)),
                    Err(halt) => drop(locked(&self.halt).get_or_insert(halt)),
                }
            }
        };
        let (large, small) = (Mutex::new(large.into_iter()), Mutex::new(small.into_iter()));
        std::thread::scope(|s| {
            let lanes = if spins { LANES_SPINNING } else { LANES };
            let mut all: Vec<_> = (0..lanes).map(|_| s.spawn(|| lane(&small))).collect();
            all.push(s.spawn(|| lane(&large)));
            let mut told = Instant::now();
            while all.iter().any(|t| !t.is_finished()) {
                std::thread::sleep(Duration::from_millis(40));
                if told.elapsed() < Duration::from_millis(500) {
                    continue;
                }
                told = Instant::now();
                let bytes = self.job.bytes.load(Ordering::Relaxed);
                locked(&self.job.speed).look(bytes);
                let say = Say::At {
                    stage: Stage::Going,
                    files: self.job.files.load(Ordering::Relaxed),
                    bytes,
                    missed: self.job.missed.load(Ordering::Relaxed),
                };
                // Whether it was stopped meanwhile is known by whoever hears it: it says so.
                if !self.stopped() {
                    let _ = self.conn.say(&Word::Parcel { id: self.p.id.clone(), say }, &[]);
                }
            }
        });
        self.note()?;
        self.check()?;
        if let Some(halt) = locked(&self.halt).take() {
            return Err(halt);
        }
        Ok(failed.into_inner().unwrap_or_default())
    }

    fn bring(&self, piece: &Piece) -> std::result::Result<(), Halt> {
        let (is, size) = (&piece.is, piece.is.size);
        let path = names::below(self.root, &is.path)?;
        // It was finished just before a break, and that was not noted any more.
        if platform::look(&path).is_ok_and(|s| s.same_content(&stamp_of(is), true)) && self.p.listed {
            self.job.bytes.fetch_add(size - piece.safe.min(size), Ordering::Relaxed);
            return Ok(());
        }
        let part = self.own.join(is.n.to_string());
        let there = std::fs::symlink_metadata(long(&part)).ok().map(|m| m.len());
        let open = || platform::open_part(&part, Reading::Usual, there.is_none());
        // It can have been finished already, as a file that nobody may write to.
        let file = open().or_else(|e| match there {
            Some(_) => platform::unlock(&part).and_then(|()| open()),
            None => Err(e),
        })?;
        let mut at = piece.safe.min(there.unwrap_or(0)).min(size);
        // What came after the last note may be torn.
        file.set_len(at)?;
        let mut mine = at;
        let done = self.fill(is, &file, &mut at, &mut mine);
        if let Err(e) = done {
            // It counts only up to where it goes on the next time.
            let safe = self.me.index.piece(self.p.n, is.n)?.map_or(0, |p| p.safe);
            self.job.bytes.fetch_sub(mine - safe.min(mine), Ordering::Relaxed);
            return Err(e);
        }
        breaks::here("filled");
        platform::finish(&file, &stamp_of(is))?;
        platform::settle(&file)?;
        drop(file);
        self.give_name(is, &part, &path)?;
        breaks::here("named");
        Ok(())
    }

    /// `at` is how much was here at the beginning, `mine` how much was counted.
    fn fill(&self, is: &Listed, file: &std::fs::File, at: &mut u64, mine: &mut u64) -> std::result::Result<(), Halt> {
        let (mut asked, mut safe) = (*at, *at);
        let mut coming = VecDeque::new();
        while *at < is.size {
            self.check()?;
            while asked < is.size && coming.len() < AHEAD {
                let size = (is.size - asked).min(PART);
                self.me.down.wait(size, &self.job.stop);
                let want = Want::Piece { parcel: self.p.id.clone(), n: is.n, at: asked, size: size as u32 };
                coming.push_back((size, self.conn.ask(want)));
                asked += size;
            }
            let Some((size, answer)) = coming.pop_front() else { return Err(Halt::Lost) };
            let data = match answer.recv_timeout(PATIENCE) {
                Ok(Ok(data)) if data.len() as u64 == size => data,
                Ok(Ok(_)) => return Err(Halt::Not("The other computer has sent something odd.".into())),
                Ok(Err(why)) => return Err(Halt::Not(why)),
                Err(RecvTimeoutError::Timeout | RecvTimeoutError::Disconnected) => return Err(Halt::Lost),
            };
            platform::write_at(file, &data, *at)?;
            *at += size;
            *mine += size;
            self.job.bytes.fetch_add(size, Ordering::Relaxed);
            breaks::here("part");
            if *at - safe >= STEP && *at < is.size {
                platform::settle(file)?;
                self.me.index.piece_is_safe(self.p.n, is.n, *at)?;
                safe = *at;
            }
        }
        Ok(())
    }

    /// If somebody took the name meanwhile it gets a number.
    fn give_name(&self, is: &Listed, part: &Path, path: &Path) -> std::result::Result<(), Halt> {
        if let Some(folder) = path.parent() {
            std::fs::create_dir_all(long(folder))?;
        }
        if platform::publish(part, path, false).is_ok() {
            return Ok(());
        }
        if !is_there(path) {
            return Ok(platform::publish(part, path, false)?);
        }
        let (folder, name) = is.path.rsplit_once('\\').map_or(("", is.path.as_str()), |(f, n)| (f, n));
        let at = |n: &str| if folder.is_empty() { n.to_string() } else { format!("{folder}\\{n}") };
        let free = free_name(name, |n| is_there(&names::at(self.root, &at(n))));
        let free = free.ok_or_else(|| Halt::Not("There are too many of one name.".into()))?;
        Ok(platform::publish(part, &names::below(self.root, &at(&free))?, false)?)
    }
}

#[test]
fn names_that_are_taken() {
    assert_eq!(numbered("film.tar.gz", 2), "film.tar (2).gz");
    assert_eq!(numbered(".env", 3), ".env (3)");
    let long = numbered(&format!("{}.txt", "x".repeat(251)), 10);
    assert!(long.len() == 255 && names::is_sound(&long) && long.ends_with(" (10).txt"));
    assert_eq!(free_name("a", |n| n == "a" || n == "a (2)").as_deref(), Some("a (3)"));
}
