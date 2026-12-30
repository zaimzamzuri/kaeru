//! Looks after the backups somewhere else: knows when the next one is due, does what the window and the command line ask for, and
//! tells how far everything is.

use crate::back::{self, IfThere, Restore, Safe, To};
use crate::list::Date;
use crate::notes::{Backup, Dated, Last, Notes, Root, Wishes};
use crate::run::{self, Phase, Run, Show, dates_there, patiently};
use crate::seal::{self, Key, Lock, Marker};
use crate::store::{Flow, Place, Store, Trouble};
use crate::{hex, locked};
use engine::place::Place as Here;
use engine::speed::Speed;
use serde::Serialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, String>;

const MINUTE: i64 = 60_000;
/// After a failure it is tried again after so many minutes, and then once in so many.
const AGAIN: [i64; 4] = [5, 15, 30, 60];
/// So often it is looked whether the line costs something now.
const EVERY: Duration = Duration::from_secs(20);
const HELD: &str = "It stopped because the connection is metered now, and goes on from there.";
/// So long the key stays in memory after it was last used.
const OPEN: Duration = Duration::from_secs(15 * 60);
/// Shorter ones are found by trying.
const SHORTEST: usize = 8;

pub struct Setup {
    pub data: PathBuf,
    /// What goes over the line costs something now.
    pub metered: Asks,
    /// There is no plug.
    pub battery: Asks,
}

pub type Asks = Arc<dyn Fn() -> bool + Send + Sync>;

impl Setup {
    pub fn usual(data: PathBuf) -> Setup {
        Setup { data, metered: Arc::new(platform::is_metered), battery: Arc::new(platform::on_battery) }
    }
}

/// What is done with a backup right now.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Backup,
    Restore,
    /// Looks what a restore would do.
    Plan,
    Check,
    /// Reads all lists, so that this computer can go on with it.
    Learn,
}

struct Work {
    what: What,
    /// It has to stop when the line begins to cost something.
    careful: bool,
    held: AtomicBool,
    flow: Flow,
    show: Show,
    began: i64,
    speed: Mutex<(Speed, Phase)>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// A backup that somebody has opened with its password.
struct Unlocked {
    key: Key,
    used: Instant,
    /// The date that was last looked into.
    date: Option<Arc<Date>>,
}

struct Count {
    stop: AtomicBool,
    files: AtomicU64,
    bytes: AtomicU64,
    done: Mutex<Value>,
}

struct Inner {
    setup: Setup,
    notes: Notes,
    /// For what those wait that would be due.
    waits: Mutex<HashMap<i64, &'static str>>,
    works: Mutex<HashMap<i64, Arc<Work>>>,
    /// How the last restore or check ended.
    came: Mutex<HashMap<i64, Value>>,
    keys: Mutex<HashMap<i64, Unlocked>>,
    count: Mutex<Option<Arc<Count>>>,
    end: AtomicBool,
    bell: (Mutex<bool>, Condvar),
    changed: Mutex<HashSet<i64>>,
    listeners: Mutex<Vec<Sender<Value>>>,
}

pub struct Hub {
    inner: Arc<Inner>,
    keeper: Mutex<Option<JoinHandle<()>>>,
}

fn given<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("\"{name}\" is not right: {e}"))
}

/// The commands that belong here.
pub fn knows(what: &str) -> bool {
    what.starts_with("offsite")
}

fn say(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn seal_up(data: &[u8]) -> Result<Vec<u8>> {
    platform::seal(data).map_err(|e| format!("The system could not seal a secret: {e}"))
}

fn open_up(data: &[u8]) -> Result<Vec<u8>> {
    let why = "The system does not open what it has sealed for Kaeru. Was Windows installed anew? Then forget this backup and open it again";
    platform::unseal(data).map_err(|e| format!("{why}: {e}"))
}

fn inside(inner: &Path, outer: &Path) -> bool {
    let small = |p: &Path| {
        let text = p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_string();
        if platform::TWO_CASES { text } else { text.to_lowercase() }
    };
    let (inner, outer) = (small(inner), small(outer));
    inner == outer || inner.starts_with(&format!("{outer}/"))
}

fn store_of(b: &Backup) -> Result<Box<dyn Store>> {
    b.place.open(&String::from_utf8_lossy(&open_up(&b.secret)?))
}

/// Milliseconds since 1970, from the steps of the lists.
fn people(ticks: u64) -> i64 {
    (ticks / 10_000) as i64 - 11_644_473_600_000
}

impl Hub {
    pub fn open(setup: Setup) -> Result<Hub> {
        std::fs::create_dir_all(&setup.data).map_err(|e| format!("{}: {e}", setup.data.display()))?;
        let inner = Arc::new(Inner {
            notes: Notes::open(&setup.data)?,
            setup,
            waits: Mutex::default(),
            works: Mutex::default(),
            came: Mutex::default(),
            keys: Mutex::default(),
            count: Mutex::default(),
            end: AtomicBool::new(false),
            bell: Default::default(),
            changed: Mutex::default(),
            listeners: Mutex::default(),
        });
        let me = inner.clone();
        let keeper = std::thread::Builder::new().name("offsite".into()).spawn(move || me.keep()).map_err(say)?;
        Ok(Hub { inner, keeper: Mutex::new(Some(keeper)) })
    }

    pub fn listen(&self) -> Receiver<Value> {
        let (tell, hear) = channel();
        locked(&self.inner.listeners).push(tell);
        hear
    }

    /// Backups that come by themselves need somebody who is there, and so does what is on its way.
    pub fn is_on(&self) -> bool {
        !locked(&self.inner.works).is_empty()
            || self.inner.notes.all().is_ok_and(|all| all.iter().any(|b| due(b).is_some()))
    }

    pub fn close(&self) {
        let i = &self.inner;
        i.end.store(true, Ordering::SeqCst);
        if let Some(count) = &*locked(&i.count) {
            count.stop.store(true, Ordering::SeqCst);
        }
        i.wake();
        if let Some(keeper) = locked(&self.keeper).take() {
            let _ = keeper.join();
        }
        let works: Vec<Arc<Work>> = locked(&i.works).values().cloned().collect();
        for work in &works {
            work.flow.stop.store(true, Ordering::SeqCst);
        }
        for work in works {
            let thread = locked(&work.thread).take();
            if let Some(thread) = thread {
                let _ = thread.join();
            }
        }
    }

    pub fn call(&self, what: &str, args: &Value) -> Result<Value> {
        let i = &self.inner;
        let id = || given::<i64>(args, "id");
        let view = |id: i64| i.view(&i.notes.backup(id)?);
        match what {
            "offsite" => {
                let all = i.notes.all()?;
                Ok(Value::Array(all.iter().map(|b| i.view(b)).collect::<Result<_>>()?))
            }
            "offsite_view" => view(id()?),
            "offsite_try" => {
                i.try_place(&given(args, "place")?, &given::<Option<String>>(args, "secret")?.unwrap_or_default())
            }
            "offsite_new" => view(i.new_one(args)?),
            "offsite_open" => view(i.open_one(args)?),
            "offsite_go_on" => {
                i.go_on(id()?, args)?;
                view(id()?)
            }
            "offsite_set" => {
                i.set(id()?, args)?;
                view(id()?)
            }
            "offsite_now" => {
                i.start_run(id()?)?;
                view(id()?)
            }
            "offsite_stop" => {
                if let Some(work) = locked(&i.works).get(&id()?) {
                    work.flow.stop.store(true, Ordering::SeqCst);
                }
                view(id()?)
            }
            "offsite_forget" => {
                let id = id()?;
                i.is_free(id)?;
                i.notes.forget(id)?;
                locked(&i.keys).remove(&id);
                locked(&i.came).remove(&id);
                i.tell(&json!({ "event": "offsite", "gone": id }));
                Ok(Value::Null)
            }
            "offsite_pin" => {
                if !i.notes.pin(id()?, &given::<String>(args, "date")?, given(args, "on")?)? {
                    return Err("There is no such date.".into());
                }
                i.changed(id()?);
                view(id()?)
            }
            "offsite_remove" => {
                i.remove(id()?, given(args, "dates")?)?;
                view(id()?)
            }
            "offsite_unlock" => {
                i.unlock(id()?, &given::<String>(args, "password")?)?;
                view(id()?)
            }
            "offsite_lock" => {
                locked(&i.keys).remove(&id()?);
                i.changed(id()?);
                view(id()?)
            }
            "offsite_browse" => {
                let (path, search): (Option<String>, Option<String>) = (given(args, "path")?, given(args, "search")?);
                let (from, most): (Option<usize>, Option<usize>) = (given(args, "from")?, given(args, "most")?);
                let date = i.date(id()?, &given::<String>(args, "date")?)?;
                let part = (from.unwrap_or(0), most.unwrap_or(500).min(20_000));
                Ok(browse(&date, &path.unwrap_or_default(), &search.unwrap_or_default(), part))
            }
            "offsite_restore" => {
                i.restore(id()?, args)?;
                view(id()?)
            }
            "offsite_check" => {
                i.check(id()?)?;
                view(id()?)
            }
            "offsite_key" => i.recovery(id()?, &given::<String>(args, "password")?, given(args, "to")?),
            "offsite_password" => {
                i.password(id()?, &given::<String>(args, "old")?, &given::<String>(args, "new")?)?;
                view(id()?)
            }
            "offsite_estimate" => i.estimate(args),
            "offsite_estimate_view" => Ok(i.estimated()),
            "offsite_estimate_stop" => {
                if let Some(count) = &*locked(&i.count) {
                    count.stop.store(true, Ordering::SeqCst);
                }
                Ok(Value::Null)
            }
            _ => Err(format!("\"{what}\" is not known.")),
        }
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.close();
    }
}

/// When it comes by itself. None: only by hand.
fn due(b: &Backup) -> Option<i64> {
    let every = i64::from(b.wishes.every) * MINUTE;
    if every == 0 || b.roots.is_empty() {
        return None;
    }
    let wait = match b.vain {
        0 => every,
        n => every.min(AGAIN[(n as usize - 1).min(AGAIN.len() - 1)] * MINUTE),
    };
    Some(b.tried.map_or(b.created, |t| t + wait))
}

impl Inner {
    fn wake(&self) {
        *locked(&self.bell.0) = true;
        self.bell.1.notify_all();
    }

    fn changed(&self, id: i64) {
        locked(&self.changed).insert(id);
        self.wake();
    }

    fn tell(&self, event: &Value) {
        locked(&self.listeners).retain(|l| l.send(event.clone()).is_ok());
    }

    fn keep(self: &Arc<Self>) {
        let mut asked = Instant::now();
        while !self.end.load(Ordering::SeqCst) {
            if asked.elapsed() > EVERY {
                asked = Instant::now();
                self.hold();
            }
            let soonest = self.start_due().unwrap_or(None);
            let mut news: HashSet<i64> = std::mem::take(&mut *locked(&self.changed));
            {
                let mut keys = locked(&self.keys);
                keys.retain(|id, k| {
                    let stays = k.used.elapsed() < OPEN;
                    if !stays {
                        news.insert(*id);
                    }
                    stays
                });
            }
            let working: Vec<i64> = locked(&self.works).keys().copied().collect();
            news.extend(&working);
            if !locked(&self.listeners).is_empty() {
                for id in news {
                    if let Ok(view) = self.notes.backup(id).and_then(|b| self.view(&b)) {
                        self.tell(&json!({ "event": "offsite", "backup": view }));
                    }
                }
            }
            let wait = if working.is_empty() {
                soonest.unwrap_or(Duration::from_secs(3600))
            } else {
                Duration::from_millis(500)
            };
            // A computer that slept does not know how long.
            let most = if locked(&self.waits).is_empty() { Duration::from_secs(60) } else { EVERY };
            let wait = wait.min(most);
            let bell = self.bell.1.wait_timeout_while(locked(&self.bell.0), wait, |b| !*b);
            *bell.unwrap_or_else(std::sync::PoisonError::into_inner).0 = false;
        }
    }

    /// Starts what is due. How long until the next one.
    fn start_due(self: &Arc<Self>) -> Result<Option<Duration>> {
        let now = platform::now();
        let mut soonest: Option<i64> = None;
        for b in self.notes.all()? {
            // A clock that was wrong must not stop backups for years.
            let longest = i64::from(b.wishes.every) * MINUTE;
            let left = due(&b).map(|at| if at - now > longest { 0 } else { (at - now).max(0) });
            let is_time = left == Some(0) && !locked(&self.works).contains_key(&b.id);
            let why = if is_time { self.waits_for(&b) } else { None };
            let before = match why {
                Some(why) => locked(&self.waits).insert(b.id, why),
                None => locked(&self.waits).remove(&b.id),
            };
            if before != why {
                locked(&self.changed).insert(b.id);
            }
            if is_time && why.is_none() {
                self.start_run(b.id)?;
            }
            soonest = [soonest, left.filter(|l| *l > 0)].into_iter().flatten().min();
        }
        Ok(soonest.map(|ms| Duration::from_millis(ms as u64)))
    }

    /// Why it does not begin by itself now, although it is time.
    fn waits_for(&self, b: &Backup) -> Option<&'static str> {
        let far = !matches!(b.place, Place::Folder { .. });
        if far && !b.wishes.metered && (self.setup.metered)() {
            Some("metered")
        } else if !b.wishes.battery && (self.setup.battery)() {
            Some("battery")
        } else {
            None
        }
    }

    /// The computer is in another network now, in which every byte counts. What goes over the line stops until that is over.
    fn hold(&self) {
        let careful: Vec<Arc<Work>> = locked(&self.works).values().filter(|w| w.careful).cloned().collect();
        if !careful.is_empty() && (self.setup.metered)() {
            for work in careful {
                work.held.store(true, Ordering::SeqCst);
                work.flow.stop.store(true, Ordering::SeqCst);
            }
        }
    }

    fn is_free(&self, id: i64) -> Result<()> {
        if locked(&self.works).contains_key(&id) {
            Err("Kaeru works on this backup right now. Stop that first, or wait.".into())
        } else {
            Ok(())
        }
    }

    /// Does something with a backup in the background. Only one thing at a time.
    fn start(
        self: &Arc<Self>,
        b: &Backup,
        what: What,
        work: impl FnOnce(&Inner, &Work) + Send + 'static,
    ) -> Result<()> {
        let far = !matches!(b.place, Place::Folder { .. });
        // Whoever starts it on such a line wants that.
        let careful = what == What::Backup && far && !b.wishes.metered && !(self.setup.metered)();
        let flow = Flow::default();
        // A megabit has a million bits.
        flow.most.store(u64::from(b.wishes.limit) * 125_000, Ordering::Relaxed);
        let one = Arc::new(Work {
            what,
            careful,
            held: AtomicBool::new(false),
            flow,
            show: Show::default(),
            began: platform::now(),
            speed: Mutex::new((Speed::from(0), Phase::Looking)),
            thread: Mutex::default(),
        });
        {
            let mut works = locked(&self.works);
            if self.end.load(Ordering::SeqCst) {
                return Err("Kaeru is about to end.".into());
            }
            if works.contains_key(&b.id) {
                drop(works);
                return self.is_free(b.id);
            }
            works.insert(b.id, one.clone());
        }
        let (me, id, mine) = (self.clone(), b.id, one.clone());
        let thread = std::thread::Builder::new().name(format!("offsite {id}")).spawn(move || {
            // Whatever happens in there, nobody may wait for it for ever.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&me, &mine)));
            if done.is_err() {
                let _ = me.notes.change(id, |b| b.problem = "Something went wrong in Kaeru itself.".into());
            }
            locked(&me.works).remove(&id);
            me.changed(id);
        });
        match thread {
            Ok(thread) => *locked(&one.thread) = Some(thread),
            Err(e) => {
                locked(&self.works).remove(&b.id);
                return Err(say(e));
            }
        }
        self.changed(b.id);
        Ok(())
    }

    // What others see

    fn view(&self, b: &Backup) -> Result<Value> {
        // First the work: when it is over, everything that came of it is written down.
        let work = locked(&self.works).get(&b.id).cloned();
        let b = &self.notes.backup(b.id)?;
        let dates: Vec<Value> = self.notes.heads(b.id)?.iter().filter(|d| d.there).map(date_view).collect();
        let sources: Vec<Value> = (b.roots.iter())
            .map(|r| {
                let now = r.from.now();
                let here = now.as_ref().is_some_and(|p| platform::look(p).is_ok());
                json!({ "name": r.name, "path": now.unwrap_or_else(|| r.from.shown()), "here": here })
            })
            .collect();
        let stored: u64 = self.notes.packs(b.id)?.iter().map(|p| p.2).sum();
        let open = locked(&self.keys).get(&b.id).map(|k| OPEN.saturating_sub(k.used.elapsed()).as_secs());
        Ok(json!({
            "id": b.id,
            "name": b.name,
            "where": b.place.name(),
            "place": b.place,
            "sources": sources,
            "wishes": b.wishes,
            "created": b.created,
            "tried": b.tried,
            "done": b.done,
            "problem": b.problem,
            "vain": b.vain,
            "last": b.last,
            "next": due(b),
            "waits": locked(&self.waits).get(&b.id),
            "dates": dates,
            "stored": stored,
            "open": open,
            "work": work.map(|w| w.view()),
            "came": locked(&self.came).get(&b.id),
        }))
    }

    // Beginning

    fn try_place(&self, place: &Place, secret: &str) -> Result<Value> {
        let store = place.open(secret)?;
        let found = match run::about(&*store) {
            Err(Trouble::Away(_)) => {
                store.begin().map_err(say)?;
                run::about(&*store).map_err(say)?
            }
            other => other.map_err(say)?,
        };
        let known = match &found {
            Some(about) => self.notes.all()?.into_iter().find(|b| b.token == about.backup).map(|b| b.id),
            None => {
                // Better now than after an hour.
                let flow = Flow::default();
                store.put("kaeru.test", b"Kaeru may write here.", &flow).map_err(say)?;
                let read = store.get("kaeru.test", 100).map_err(say)?;
                store.remove("kaeru.test").map_err(say)?;
                if read != b"Kaeru may write here." {
                    return Err("What was written there does not come back the same.".into());
                }
                None
            }
        };
        Ok(json!({ "found": found.is_some(), "known": known, "where": place.name() }))
    }

    /// The folders that are kept, with the names that they have in every date.
    fn roots(&self, sources: &[PathBuf], place: &Place, old: &[Root]) -> Result<Vec<Root>> {
        if sources.is_empty() {
            return Err("Choose what to back up first.".into());
        }
        let mut out: Vec<Root> = Vec::new();
        for source in sources {
            let source =
                std::path::absolute(platform::plain(source)).map_err(|e| format!("{}: {e}", source.display()))?;
            if let Place::Folder { path } = place {
                if inside(Path::new(path), &source) {
                    return Err(format!("The backup cannot be inside of {}, which is backed up.", source.display()));
                }
                if inside(&source, Path::new(path)) {
                    return Err(format!("{} is in the backup itself.", source.display()));
                }
            }
            if let Some(known) = old.iter().find(|r| r.from.now().unwrap_or_else(|| r.from.shown()) == source) {
                out.push(known.clone());
                continue;
            }
            if !platform::look(&source).is_ok_and(|_| source.exists()) {
                return Err(format!("{} is not there.", source.display()));
            }
            let from = Here::of(&source).map_err(|e| format!("{}: {e}", source.display()))?;
            let name = match source.file_name().and_then(|n| platform::told(Path::new(n))) {
                Some(name) => name,
                // A whole drive.
                None => {
                    let letters: String =
                        source.to_string_lossy().chars().filter(char::is_ascii_alphanumeric).collect();
                    if letters.is_empty() { "Computer".into() } else { format!("Drive {letters}") }
                }
            };
            out.push(Root { name, from });
        }
        for n in 0..out.len() {
            let path = |r: &Root| r.from.now().unwrap_or_else(|| r.from.shown());
            if let Some(outer) = (0..out.len()).find(|m| *m != n && inside(&path(&out[n]), &path(&out[*m]))) {
                return Err(format!("{} is in {} already.", path(&out[n]).display(), path(&out[outer]).display()));
            }
            let plain = out[n].name.clone();
            for more in 2.. {
                if !out.iter().enumerate().any(|(m, r)| m != n && r.name.eq_ignore_ascii_case(&out[n].name)) {
                    break;
                }
                out[n].name = format!("{plain} ({more})");
            }
        }
        Ok(out)
    }

    fn new_one(self: &Arc<Self>, args: &Value) -> Result<i64> {
        let place: Place = given(args, "place")?;
        let secret = given::<Option<String>>(args, "secret")?.unwrap_or_default();
        let wishes = given::<Option<Wishes>>(args, "wishes")?.unwrap_or_default();
        let password: String = given(args, "password")?;
        is_long_enough(&password)?;
        let roots = self.roots(&given::<Vec<PathBuf>>(args, "sources")?, &place, &[])?;
        let mut name = given::<Option<String>>(args, "name")?.unwrap_or_default().trim().to_string();
        if name.is_empty() {
            name =
                if let [one] = &roots[..] { one.name.clone() } else { format!("Backup of {}", platform::computer()) };
        }
        if self.try_place(&place, &secret)?["found"] == true {
            return Err("There is a backup at this place already. Open it, or choose another folder.".into());
        }
        let store = place.open(&secret)?;
        for folder in ["packs", "dates"] {
            if !store.list(folder).map_err(say)?.is_empty() {
                return Err("Something of another backup is at this place. Choose another folder.".into());
            }
        }
        let keys = seal::new(&password)?;
        let token = hex(&platform::random(16));
        let flow = Flow::default();
        let about = run::About {
            about: "A backup made by Kaeru. \"Read me.txt\" says what is what.".into(),
            format: crate::list::FORMAT,
            backup: token.clone(),
            public: keys.public.clone(),
        };
        let about = format!("{}\n", serde_json::to_string_pretty(&about).map_err(say)?);
        // The last one makes it a backup.
        for (name, data) in [
            ("Read me.txt", include_bytes!("place/Read me.txt").as_slice()),
            ("restore.py", include_bytes!("place/restore.py").as_slice()),
            ("key.age", &keys.sealed),
            ("kaeru.json", about.as_bytes()),
        ] {
            patiently(&flow, || store.put(name, data, &flow)).map_err(say)?;
        }
        let id = self.notes.add(&Backup {
            id: 0,
            token,
            name,
            roots,
            place,
            secret: seal_up(secret.as_bytes())?,
            public: keys.public,
            key: keys.sealed,
            marker: seal_up(&keys.marker.0)?,
            wishes,
            created: platform::now(),
            tried: None,
            done: None,
            looked: Some(platform::now()),
            problem: String::new(),
            vain: 0,
            last: Last::default(),
            since: None,
        })?;
        self.start_run(id)?;
        Ok(id)
    }

    /// A backup that is there already: from another computer, or from before this one was set up anew.
    fn open_one(self: &Arc<Self>, args: &Value) -> Result<i64> {
        let place: Place = given(args, "place")?;
        let secret = given::<Option<String>>(args, "secret")?.unwrap_or_default();
        let store = place.open(&secret)?;
        let about = run::about(&*store).map_err(say)?;
        let about = about.ok_or_else(|| format!("There is no backup of Kaeru at {}.", place.name()))?;
        if about.format > crate::list::FORMAT {
            return Err("This backup was made by a newer Kaeru. Bring this one up to date first.".into());
        }
        if let Some(known) = self.notes.all()?.into_iter().find(|b| b.token == about.backup) {
            return Err(format!("This is \"{}\", which is in the list already.", known.name));
        }
        let sealed = match store.get("key.age", 64 << 10) {
            Err(Trouble::Gone) => Vec::new(),
            other => other.map_err(say)?,
        };
        let key = Key::open(&sealed, &given::<String>(args, "password")?)?;
        if key.public() != about.public {
            return Err("This key does not belong to the backup at this place.".into());
        }
        let flow = Flow::default();
        let safe = Safe::new(&*store, &key, &flow);
        let names: Vec<String> = dates_there(&*store).map_err(say)?.into_iter().collect();
        let (queue, heads) = (Mutex::new(names.iter()), Mutex::new(Vec::new()));
        std::thread::scope(|s| {
            for _ in 0..place.lines() {
                s.spawn(|| {
                    loop {
                        let Some(date) = locked(&queue).next() else { return };
                        let head = safe.head(date, &about.backup);
                        locked(&heads).push(head);
                    }
                });
            }
        });
        let (mut good, mut last) = (Vec::new(), Last::default());
        for head in heads.into_inner().unwrap_or_else(std::sync::PoisonError::into_inner) {
            match head {
                Ok(head) => good.push(head),
                Err(e @ Trouble::Other(_)) => last.note = format!("One date or more cannot be opened: {e}"),
                Err(e) => return Err(say(e)),
            }
        }
        let newest = good.iter().max_by_key(|h| h.made);
        let id = self.notes.add(&Backup {
            id: 0,
            token: about.backup,
            name: newest.map_or_else(|| "Backup".into(), |h| h.name.clone()),
            roots: Vec::new(),
            place: place.clone(),
            secret: seal_up(secret.as_bytes())?,
            public: about.public,
            key: sealed,
            marker: seal_up(&key.marker().0)?,
            wishes: Wishes::default(),
            created: platform::now(),
            tried: None,
            done: newest.map(|h| h.made),
            looked: None,
            problem: String::new(),
            vain: 0,
            last,
            since: None,
        })?;
        for head in good {
            self.notes.put_date(id, &Dated { head, pinned: false, there: true, broken: false, packs: Vec::new() })?;
        }
        locked(&self.keys).insert(id, Unlocked { key, used: Instant::now(), date: None });
        self.changed(id);
        Ok(id)
    }

    /// This computer goes on with a backup that it has only opened.
    fn go_on(self: &Arc<Self>, id: i64, args: &Value) -> Result<()> {
        let b = self.notes.backup(id)?;
        if !b.roots.is_empty() {
            return Err("This computer makes this backup already.".into());
        }
        let key = self.key(id)?;
        let sources: Vec<PathBuf> = match given::<Option<Vec<PathBuf>>>(args, "sources")? {
            Some(sources) => sources,
            None => {
                let dates = self.notes.heads(id)?;
                dates.first().map_or(Vec::new(), |d| d.head.sources.iter().map(|s| PathBuf::from(&s.path)).collect())
            }
        };
        let roots = self.roots(&sources, &b.place, &[])?;
        let work = b.clone();
        self.start(&b, What::Learn, move |me, w| {
            let done = learn(me, &work, &key, w).and_then(|()| {
                me.notes.change(id, |b| (b.roots, b.problem) = (roots, String::new())).map(drop).map_err(Trouble::Other)
            });
            me.ended(id, "learn", done.map(|()| Value::Null));
        })
    }

    fn set(&self, id: i64, args: &Value) -> Result<()> {
        let b = self.notes.backup(id)?;
        let name: Option<String> = given(args, "name")?;
        let wishes: Option<Wishes> = given(args, "wishes")?;
        let sources: Option<Vec<PathBuf>> = given(args, "sources")?;
        let place: Option<Place> = given(args, "place")?;
        let secret: Option<String> = given(args, "secret")?;
        let roots = match sources {
            Some(_) if b.roots.is_empty() => {
                return Err("This computer does not make this backup. Go on with it first.".into());
            }
            Some(sources) => Some(self.roots(&sources, place.as_ref().unwrap_or(&b.place), &b.roots)?),
            None => None,
        };
        if place.is_some() || secret.is_some() {
            self.is_free(id)?;
            // It may have moved, or have another key. But it has to be the same backup.
            let (place, secret) = (
                place.clone().unwrap_or(b.place),
                match &secret {
                    Some(secret) => secret.clone(),
                    None => String::from_utf8_lossy(&open_up(&b.secret)?).into_owned(),
                },
            );
            match run::about(&*place.open(&secret)?).map_err(say)? {
                Some(about) if about.backup == b.token => {}
                Some(_) => return Err("Another backup is at this place.".into()),
                None => return Err("This backup is not at this place.".into()),
            }
        }
        let secret = secret.map(|s| seal_up(s.as_bytes())).transpose()?;
        let b = self.notes.change(id, |b| {
            b.name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).unwrap_or_else(|| b.name.clone());
            b.wishes = wishes.unwrap_or_else(|| b.wishes.clone());
            b.roots = roots.unwrap_or_else(|| b.roots.clone());
            b.place = place.unwrap_or_else(|| b.place.clone());
            b.secret = secret.unwrap_or_else(|| b.secret.clone());
            b.vain = 0;
        })?;
        if let Some(work) = locked(&self.works).get(&id) {
            work.flow.most.store(u64::from(b.wishes.limit) * 125_000, Ordering::Relaxed);
        }
        self.changed(id);
        Ok(())
    }

    // Working

    fn start_run(self: &Arc<Self>, id: i64) -> Result<()> {
        let b = self.notes.backup(id)?;
        if b.roots.is_empty() {
            return Err("This backup was only opened. This computer can go on with it, then it makes new dates.".into());
        }
        self.start(&b, What::Backup, move |me, w| {
            let (began, before) = (Instant::now(), me.notes.backup(id).ok().and_then(|b| b.tried));
            let done = me.notes.change(id, |b| b.tried = Some(platform::now())).map_err(Trouble::Other).and_then(|b| {
                let marker =
                    open_up(&b.marker)?.try_into().map_err(|_| "The notes of this backup are damaged.".to_string())?;
                let (store, lock, lines) = (store_of(&b)?, Lock::read(&b.public)?, b.place.lines());
                let (flow, show) = (&w.flow, &w.show);
                Run { notes: &me.notes, b: &b, store: &*store, lock, marker: Marker(marker), flow, show, lines }.run()
            });
            let (sent, time) = (w.flow.gone.load(Ordering::Relaxed), began.elapsed().as_millis() as i64);
            let written = me.notes.change(id, |b| match done {
                Ok(done) => {
                    (b.done, b.problem, b.vain) = (Some(platform::now()), String::new(), 0);
                    b.last = Last { sent, time, ..done.last };
                    b.looked = if done.looked { Some(platform::now()) } else { b.looked };
                }
                // It is still due, and goes on when it may.
                Err(Trouble::Stopped) if w.held.load(Ordering::SeqCst) => {
                    b.tried = before;
                    b.last = Last { sent, time, note: HELD.into(), ..Last::default() };
                }
                // The user wanted that. It begins again at its usual time.
                Err(Trouble::Stopped) => b.last = Last { sent, time, ..Last::default() },
                Err(e) => {
                    (b.problem, b.vain) = (say(e), b.vain.saturating_add(1));
                    b.last = Last { sent, time, ..Last::default() };
                }
            });
            if let Err(e) = written {
                eprintln!("{e}");
            }
        })
    }

    fn ended(&self, id: i64, what: &str, done: std::result::Result<Value, Trouble>) {
        let came = match done {
            Ok(value) => json!({ "what": what, "at": platform::now(), "done": value }),
            Err(Trouble::Stopped) => json!({ "what": what, "at": platform::now(), "stopped": true }),
            Err(e) => json!({ "what": what, "at": platform::now(), "problem": say(e) }),
        };
        locked(&self.came).insert(id, came);
    }

    fn remove(&self, id: i64, dates: Vec<String>) -> Result<()> {
        self.is_free(id)?;
        let b = self.notes.backup(id)?;
        let known = self.notes.heads(id)?;
        if b.roots.is_empty() {
            return Err(
                "Only the computer that makes this backup can remove something from it. Go on with it first.".into()
            );
        }
        if let Some(none) = dates.iter().find(|d| !known.iter().any(|k| k.head.date == **d)) {
            return Err(format!("There is no date {none}."));
        }
        let store = store_of(&b)?;
        if !dates_there(&*store).map_err(say)?.iter().all(|d| known.iter().any(|k| k.head.date == *d)) {
            return Err("Another computer has made dates in this backup as well, so nothing is removed.".into());
        }
        // Without the newest date nobody knows any more that everything is as it was then.
        if known.first().is_some_and(|k| dates.contains(&k.head.date)) {
            self.notes.change(id, |b| b.since = Some(b.since.unwrap_or_default()))?;
        }
        let (flow, show) = (Flow::default(), Show::default());
        let (lock, marker) = (Lock::read(&b.public)?, Marker([0; 32]));
        let run = Run { notes: &self.notes, b: &b, store: &*store, lock, marker, flow: &flow, show: &show, lines: 1 };
        run.remove(&dates, |_| false).map_err(say)?;
        self.changed(id);
        Ok(())
    }

    fn check(self: &Arc<Self>, id: i64) -> Result<()> {
        let b = self.notes.backup(id)?;
        if b.roots.is_empty() {
            return Err("Only the computer that makes this backup can check it. Go on with it first.".into());
        }
        let work = b.clone();
        self.start(&b, What::Check, move |me, w| {
            let done = store_of(&work)
                .map_err(Trouble::Other)
                .and_then(|store| back::check(&me.notes, &work, &*store, &w.flow, &w.show, work.place.lines()));
            me.ended(id, "check", done.map(|c| json!(c)));
        })
    }

    // With the password

    fn unlock(&self, id: i64, password: &str) -> Result<()> {
        let b = self.notes.backup(id)?;
        // The one at the place is the right one: the password may have been changed on another computer.
        let sealed = store_of(&b)?.get("key.age", 64 << 10).unwrap_or_else(|_| b.key.clone());
        let key = Key::open(&sealed, password)?;
        if key.public() != b.public {
            return Err("This key does not belong to this backup.".into());
        }
        locked(&self.keys).insert(id, Unlocked { key, used: Instant::now(), date: None });
        self.changed(id);
        Ok(())
    }

    fn key(&self, id: i64) -> Result<Key> {
        let mut keys = locked(&self.keys);
        let one = keys.get_mut(&id).ok_or("This backup is locked. Its password opens it.")?;
        one.used = Instant::now();
        Ok(one.key.clone())
    }

    /// The list of a date. The last one stays in memory as long as the key does.
    fn date(&self, id: i64, date: &str) -> Result<Arc<Date>> {
        let key = self.key(id)?;
        let held = locked(&self.keys).get(&id).and_then(|k| k.date.clone()).filter(|d| d.head.date == date);
        if let Some(held) = held {
            return Ok(held);
        }
        if !crate::list::is_date(date) {
            return Err(format!("There is no date {date}."));
        }
        let b = self.notes.backup(id)?;
        let (store, flow) = (store_of(&b)?, Flow::default());
        let new = Arc::new(Safe::new(&*store, &key, &flow).date(date, &b.token).map_err(say)?);
        if let Some(open) = locked(&self.keys).get_mut(&id) {
            open.date = Some(new.clone());
        }
        Ok(new)
    }

    fn restore(self: &Arc<Self>, id: i64, args: &Value) -> Result<()> {
        let (b, key) = (self.notes.backup(id)?, self.key(id)?);
        let name: String = given(args, "date")?;
        let paths = given::<Option<Vec<String>>>(args, "paths")?.unwrap_or_default();
        let target: Option<PathBuf> = given(args, "to")?;
        let original = given::<Option<bool>>(args, "original")?.unwrap_or(false);
        let only_look = given::<Option<bool>>(args, "look")?.unwrap_or(false);
        let if_there = given::<Option<IfThere>>(args, "if_there")?.unwrap_or_default();
        if target.is_some() == original {
            return Err("Say where to: into a folder, or to where it was.".into());
        }
        let to = match target {
            Some(to) => {
                let to = std::path::absolute(platform::plain(&to)).map_err(say)?;
                if matches!(&b.place, Place::Folder { path } if inside(&to, Path::new(path))) {
                    return Err("Choose a folder outside of the backup.".into());
                }
                To::Folder(to)
            }
            None => To::Original(HashMap::new()),
        };
        self.is_free(id)?;
        let (work, what) = (b.clone(), if only_look { What::Plan } else { What::Restore });
        self.start(&b, what, move |me, w| {
            let done = || -> std::result::Result<Value, Trouble> {
                let date = me.date(id, &name)?;
                let to = match to {
                    To::Original(_) => To::Original(places(&work, &date)?),
                    to => to,
                };
                let store = store_of(&work)?;
                let safe = Safe::new(&*store, &key, &w.flow);
                let lines = work.place.lines();
                let restore = Restore { safe: &safe, date: &date, show: &w.show, to, if_there, lines };
                Ok(if only_look { json!(restore.plan(&paths)?) } else { json!(restore.run(&paths)?) })
            };
            me.ended(id, if only_look { "plan" } else { "restore" }, done());
        })
    }

    /// A file for paper or a safe: with it the backup opens without the password.
    fn recovery(&self, id: i64, password: &str, to: Option<PathBuf>) -> Result<Value> {
        self.unlock(id, password)?;
        let (b, key) = (self.notes.backup(id)?, self.key(id)?.recovery());
        let Some(to) = to else { return Ok(json!({ "key": key })) };
        let to = std::path::absolute(platform::plain(&to)).map_err(say)?;
        let name: String = b.name.chars().filter(|c| !r#"<>:"/\|?*"#.contains(*c) && !c.is_control()).collect();
        let file = to.join(format!("Recovery key of {}.txt", name.trim()));
        let text = format!(
            "Recovery key of the backup \"{}\"\nWhere it is: {}\n\nWhoever has this key can read the whole backup, without the password. Keep it where nobody finds it, and not on\nthe computer that is backed up: a printed page is good.\n\nIn Kaeru: open the backup, and give this instead of the password. Without Kaeru: \"Read me.txt\" at the place of the\nbackup says how.\n\n{key}\n",
            b.name,
            b.place.name(),
        );
        use std::io::Write;
        let write = || {
            let mut file = std::fs::File::create_new(platform::long(&file))?;
            file.write_all(text.as_bytes())?;
            file.sync_all()
        };
        write().map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(json!({ "file": file }))
    }

    fn password(&self, id: i64, old: &str, new: &str) -> Result<()> {
        is_long_enough(new)?;
        self.is_free(id)?;
        self.unlock(id, old)?;
        let (b, sealed) = (self.notes.backup(id)?, self.key(id)?.with(new)?);
        let flow = Flow::default();
        let store = store_of(&b)?;
        patiently(&flow, || store.put("key.age", &sealed, &flow)).map_err(say)?;
        self.notes.change(id, |b| b.key = sealed)?;
        self.changed(id);
        Ok(())
    }

    // How long it would take

    /// Counts what there is, and measures how fast it goes to the place, for some seconds.
    fn estimate(self: &Arc<Self>, args: &Value) -> Result<Value> {
        let place: Place = given(args, "place")?;
        let secret = given::<Option<String>>(args, "secret")?.unwrap_or_default();
        let wishes = given::<Option<Wishes>>(args, "wishes")?.unwrap_or_default();
        let roots = self.roots(&given::<Vec<PathBuf>>(args, "sources")?, &place, &[])?;
        let store = place.open(&secret)?;
        let count = Arc::new(Count {
            stop: AtomicBool::new(false),
            files: AtomicU64::new(0),
            bytes: AtomicU64::new(0),
            done: Mutex::new(Value::Null),
        });
        if let Some(before) = locked(&self.count).replace(count.clone()) {
            before.stop.store(true, Ordering::SeqCst);
        }
        std::thread::spawn(move || {
            let counting = count.clone();
            let counted = std::thread::spawn(move || {
                run::count(&roots, &wishes.leave_out, &counting.stop, &counting.files, &counting.bytes)
            });
            let speed = measure(&*store, &count.stop, place.lines());
            let online = counted.join().unwrap_or(0);
            let bytes = count.bytes.load(Ordering::Relaxed);
            *locked(&count.done) = match speed {
                Ok(speed) => {
                    let limit = u64::from(wishes.limit) * 125_000;
                    let speed = if limit > 0 { speed.min(limit) } else { speed }.max(1);
                    json!({ "speed": speed, "time": (bytes as f64 / speed as f64 * 1000.0) as i64, "online": online })
                }
                Err(e) => json!({ "problem": say(e), "online": online }),
            };
        });
        Ok(self.estimated())
    }

    fn estimated(&self) -> Value {
        let Some(count) = locked(&self.count).clone() else { return Value::Null };
        let done = locked(&count.done).clone();
        json!({
            "files": count.files.load(Ordering::Relaxed),
            "bytes": count.bytes.load(Ordering::Relaxed),
            "ready": !done.is_null(),
            "speed": done["speed"],
            "time": done["time"].as_f64().map(|t| t as i64),
            "online": done["online"],
            "problem": done["problem"],
        })
    }
}

/// Bytes in a second to this place. What was sent for it is removed again.
fn measure(store: &dyn Store, stop: &AtomicBool, lines: usize) -> std::result::Result<u64, Trouble> {
    match run::about(store) {
        Err(Trouble::Away(_)) => store.begin()?,
        other => drop(other?),
    }
    let (flow, began) = (Flow::default(), Instant::now());
    let trouble = Mutex::new(None);
    // The first second is only for the line to get going.
    let warm = Mutex::new(None::<(Instant, u64)>);
    std::thread::scope(|s| {
        let threads: Vec<_> = (0..lines)
            .map(|n| {
                let (flow, trouble) = (&flow, &trouble);
                s.spawn(move || {
                    let name = format!("kaeru.test-{n}");
                    // Something that nobody can pack.
                    let data = platform::random(4 << 20);
                    while !flow.is_over() && began.elapsed() < Duration::from_secs(8) {
                        match store.put(&name, &data, flow) {
                            Ok(()) | Err(Trouble::Stopped) => {}
                            Err(e) => {
                                locked(trouble).get_or_insert(e);
                                break;
                            }
                        }
                    }
                    let _ = store.remove(&name);
                    // Some places leave behind what was not finished.
                    let _ = store.remove(&format!("{name}.part"));
                })
            })
            .collect();
        while threads.iter().any(|t| !t.is_finished()) {
            std::thread::sleep(Duration::from_millis(20));
            let mut warm = locked(&warm);
            if warm.is_none() && began.elapsed() > Duration::from_secs(1) {
                *warm = Some((Instant::now(), flow.gone.load(Ordering::Relaxed)));
            }
            if began.elapsed() > Duration::from_secs(8) || stop.load(Ordering::SeqCst) {
                break;
            }
        }
        let now = flow.gone.load(Ordering::Relaxed);
        let (from, before) = locked(&warm).unwrap_or((began, 0));
        let speed = (now.saturating_sub(before)) as f64 / from.elapsed().as_secs_f64().max(0.001);
        flow.stop.store(true, Ordering::SeqCst);
        threads.into_iter().for_each(|t| drop(t.join()));
        match locked(&trouble).take() {
            Some(e) => Err(e),
            None if stop.load(Ordering::SeqCst) => Err(Trouble::Stopped),
            None => Ok(speed as u64),
        }
    })
}

fn is_long_enough(password: &str) -> Result<()> {
    if password.chars().count() >= SHORTEST {
        Ok(())
    } else {
        Err(format!("The password needs {SHORTEST} letters or more."))
    }
}

fn date_view(d: &Dated) -> Value {
    let h = &d.head;
    json!({
        "date": h.date, "at": h.made, "files": h.files, "bytes": h.bytes, "new_files": h.new_files, "new_bytes": h.new_bytes,
        "gone": h.gone, "missed": h.missed, "older": h.older, "pinned": d.pinned, "broken": d.broken, "computer": h.computer,
        "sources": h.sources,
    })
}

/// Where the folders of a date are on this computer.
fn places(b: &Backup, date: &Date) -> Result<HashMap<String, PathBuf>> {
    let mut out: HashMap<String, PathBuf> =
        b.roots.iter().map(|r| (r.name.clone(), r.from.now().unwrap_or_else(|| r.from.shown()))).collect();
    for source in &date.head.sources {
        let path = PathBuf::from(&source.path);
        if path.is_absolute() {
            out.entry(source.name.clone()).or_insert(path);
        }
    }
    Ok(out)
}

/// What somebody sees in one folder of a date, or finds in all of it.
fn browse(date: &Date, path: &str, search: &str, (from, most): (usize, usize)) -> Value {
    #[derive(Default, Serialize)]
    struct Seen {
        name: String,
        path: String,
        folder: bool,
        files: u64,
        size: u64,
        modified: i64,
        old: Option<String>,
        link: Option<String>,
    }
    let search = search.trim().to_lowercase();
    let start = if path.is_empty() { String::new() } else { format!("{path}\\") };
    let mut found: BTreeMap<(bool, String, String), Seen> = BTreeMap::new();
    for item in &date.items {
        let Some(rest) = item.path.strip_prefix(&start).filter(|r| !r.is_empty()) else { continue };
        let name = item.path.rsplit('\\').next().unwrap_or_default();
        if !search.is_empty() {
            if !name.to_lowercase().contains(&search) {
                continue;
            }
        } else if let Some(at) = rest.find('\\') {
            // It counts for the folder that is seen here.
            let folder = &rest[..at];
            let seen = found.entry((false, folder.to_lowercase(), folder.into())).or_default();
            (seen.files, seen.size) = (seen.files + u64::from(!item.folder), seen.size + item.stamp.size);
            continue;
        }
        let key = (!item.folder, name.to_lowercase(), item.path[start.len()..].to_string());
        let seen = found.entry(key).or_default();
        (seen.name, seen.path, seen.folder) = (name.into(), item.path.clone(), item.folder);
        seen.modified = people(item.stamp.modified);
        seen.size += item.stamp.size;
        seen.old = Some(item.old.clone()).filter(|o| !o.is_empty());
        seen.link = Some(item.link.clone()).filter(|l| !l.is_empty());
    }
    let all = found.len();
    let list: Vec<Seen> = found.into_values().skip(from).take(most).collect();
    json!({ "all": all, "entries": list })
}

/// Reads the lists of all dates, so that nothing that is there has to go once more.
fn learn(me: &Inner, b: &Backup, key: &Key, w: &Work) -> std::result::Result<(), Trouble> {
    let store = store_of(b)?;
    w.show.phase(Phase::Fetching);
    let there: HashMap<String, u64> = patiently(&w.flow, || store.list("packs"))?.into_iter().collect();
    let safe = Safe::new(&*store, key, &w.flow);
    let dates = me.notes.heads(b.id)?;
    w.show.all.store(dates.len() as u64, Ordering::Relaxed);
    let mut packs: HashMap<String, Option<u32>> = HashMap::new();
    let mut seen = HashSet::new();
    // The newest first: its files are those that are compared with what is here.
    for (n, date) in dates.iter().enumerate() {
        if w.flow.is_over() {
            return Err(Trouble::Stopped);
        }
        let name = &date.head.date;
        let read = match safe.date(name, &b.token) {
            Ok(read) => read,
            Err(Trouble::Other(_)) => {
                me.notes.put_date(b.id, &Dated { broken: true, ..date.clone() })?;
                continue;
            }
            Err(e) => return Err(e),
        };
        let mut number = |pack: &String| -> Result<Option<u32>> {
            if let Some(known) = packs.get(pack) {
                return Ok(*known);
            }
            let size = there.get(&crate::cut::place_of(pack));
            let new = size.map(|size| me.notes.add_pack(b.id, pack, *size)).transpose()?;
            packs.insert(pack.clone(), new);
            Ok(new)
        };
        let numbers = read.packs.iter().map(&mut number).collect::<Result<Vec<_>>>()?;
        let mut of_list = Vec::new();
        let mut parts = Vec::new();
        for part in &read.head.parts {
            let sum = crate::unhex(&part.4);
            let n = number(&part.0)?;
            of_list.push(n);
            if let (Some(n), Some(sum)) = (n, sum)
                && seen.insert(sum)
            {
                parts.push((sum, n, crate::cut::Spot { at: part.1, size: part.2, raw: part.3 }));
            }
        }
        for (pack, spot, sum) in read.items.iter().flat_map(|i| &i.parts) {
            if let Some(n) = numbers[*pack as usize]
                && seen.insert(*sum)
            {
                parts.push((*sum, n, *spot));
            }
        }
        me.notes.add_parts(b.id, &parts)?;
        if n == 0 {
            for some in read.items.chunks(1000) {
                let files: Vec<_> = some.iter().map(known_as).collect();
                me.notes.write_files(b.id, &files, &[], None)?;
            }
        }
        let all: Vec<Option<u32>> = numbers.into_iter().chain(of_list).collect();
        let broken = all.iter().any(Option::is_none);
        let mut needs: Vec<u32> = all.into_iter().flatten().collect();
        needs.sort_unstable();
        needs.dedup();
        me.notes.put_date(b.id, &Dated { broken, packs: needs, ..date.clone() })?;
        w.show.done.fetch_add(1, Ordering::Relaxed);
    }
    Ok(())
}

fn known_as(item: &crate::list::Item) -> crate::notes::Known {
    crate::notes::Known {
        path: item.path.clone(),
        folder: item.folder,
        stamp: item.stamp,
        sum: (!item.folder).then_some(item.sum),
        parts: item.parts.iter().map(|p| p.2).collect(),
        mode: item.mode,
        link: item.link.clone(),
        old: item.old.clone(),
    }
}

impl Work {
    fn view(&self) -> Value {
        let show = &self.show;
        let phase = *locked(&show.phase);
        let (all, done) = (show.all.load(Ordering::Relaxed), show.done.load(Ordering::Relaxed));
        let mut speed = locked(&self.speed);
        if speed.1 != phase {
            *speed = (Speed::from(done), phase);
        }
        speed.0.look(done);
        let now = speed.0.now();
        // What is read waits for what is sent, so one speed says both.
        let left = (now > 0 && all > done).then(|| (all - done) as f64 / now as f64 * 1000.0);
        json!({
            "what": self.what,
            "phase": phase,
            "name": *locked(&show.name),
            "files": show.files.load(Ordering::Relaxed),
            "all": all,
            "done": done,
            "sent": self.flow.gone.load(Ordering::Relaxed),
            "speed": now,
            "left": left.map(|l| l as i64),
            "began": self.began,
            "stopping": self.flow.is_over(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_waits_while_every_byte_counts() {
        let dir = tempfile::tempdir().unwrap();
        std::fs::create_dir(dir.path().join("work")).unwrap();
        std::fs::write(dir.path().join("work/a.txt"), "a").unwrap();
        let metered = Arc::new(AtomicBool::new(true));
        let asks = metered.clone();
        let setup = Setup {
            data: dir.path().join("notes"),
            metered: Arc::new(move || asks.load(Ordering::SeqCst)),
            battery: Arc::new(|| true),
        };
        let hub = Hub::open(setup).unwrap();
        let i = &hub.inner;
        // Nobody is at this place, so what begins tries again and again.
        let nowhere =
            json!({ "kind": "s3", "endpoint": "http://127.0.0.1:1", "region": "", "bucket": "b", "key": "k" });
        let place: Place = serde_json::from_value(nowhere).unwrap();
        let keys = seal::new("a green frog").unwrap();
        let new = Backup {
            id: 0,
            token: "t".into(),
            name: "work".into(),
            roots: i.roots(&[dir.path().join("work")], &place, &[]).unwrap(),
            place,
            secret: seal_up(b"s").unwrap(),
            public: keys.public,
            key: keys.sealed,
            marker: seal_up(&keys.marker.0).unwrap(),
            wishes: Wishes::default(),
            created: platform::now() - 86_400_000,
            tried: None,
            done: None,
            looked: None,
            problem: String::new(),
            vain: 0,
            last: Last::default(),
            since: None,
        };
        let id = i.notes.add(&new).unwrap();
        let view = || hub.call("offsite_view", &json!({ "id": id })).unwrap();
        let until = |what: &str, look: &dyn Fn(&Value) -> bool| {
            let began = Instant::now();
            while !look(&view()) {
                assert!(began.elapsed() < Duration::from_secs(20), "{what}: {:#}", view());
                i.wake();
                std::thread::sleep(Duration::from_millis(20));
            }
        };
        until("it waits", &|v| v["waits"] == "metered" && v["work"].is_null());
        metered.store(false, Ordering::SeqCst);
        until("it begins", &|v| v["waits"].is_null() && !v["work"].is_null());
        // The computer is on another line now.
        metered.store(true, Ordering::SeqCst);
        i.hold();
        until("it stops", &|v| v["work"].is_null() && v["waits"] == "metered");
        assert_eq!((&view()["last"]["note"], &view()["tried"]), (&json!(HELD), &Value::Null));
        // Whoever says "now" means it.
        hub.call("offsite_now", &json!({ "id": id })).unwrap();
        i.hold();
        assert!(!view()["work"]["stopping"].as_bool().unwrap());
        hub.call("offsite_stop", &json!({ "id": id })).unwrap();
        until("it ends", &|v| v["work"].is_null() && v["waits"].is_null());
        i.notes.change(id, |b| (b.wishes.battery, b.wishes.metered, b.tried) = (false, true, None)).unwrap();
        until("the plug", &|v| v["waits"] == "battery");
    }
}
