//! All jobs together: which of them runs now, what others can ask for, and what they hear about.

mod backups;
mod saved;

pub use backups::BackupView;

use crate::VERSION;
use crate::check::{self, Check, Question};
use crate::clips::{self, Clips};
use crate::copy::Wish;
use crate::hide::{self, Hidden};
use crate::holders::{self, Search};
use crate::model::*;
use crate::run::{End, Live, Now, Runner, free_name, size};
use crate::speed::Speed;
use crate::store::Store;
use platform::Kind;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// While something runs, everybody hears this often about it.
const BEAT: Duration = Duration::from_millis(250);
/// While something waits for a drive or for room, it is looked for this often.
const LOOK: Duration = Duration::from_secs(3);

#[derive(Debug, Clone, Serialize)]
#[serde(tag = "event", rename_all = "snake_case")]
pub enum Happened {
    Job {
        job: Box<View>,
    },
    Gone {
        id: i64,
    },
    Check {
        check: Box<check::View>,
    },
    CheckGone {
        id: i64,
    },
    /// The search for programs that hold something.
    Who {
        who: Box<holders::View>,
    },
    /// The clipboard history is another one than before. What is in it is never told here.
    Clips,
    /// The list of hidden folders, or one of them, has changed.
    Hidden,
    /// The copies that have a name are other ones than before.
    Saved,
    Backup {
        backup: Box<BackupView>,
    },
    BackupGone {
        id: i64,
    },
    /// How much there is to back up, and how long it takes.
    Estimate {
        estimate: Box<crate::estimate::View>,
    },
    Settings {
        settings: Settings,
    },
    /// Somebody wants to see the window, and maybe one of its pages.
    Show {
        page: Option<String>,
    },
    /// The engine ends.
    End,
}

/// What holds for everything that Kaeru does with one drive.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Rule {
    /// Megabytes in a second. Zero: as fast as it goes.
    pub limit: u32,
    /// Never two things at a time.
    pub alone: bool,
    /// Read again everything that was written to it.
    pub verify: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Settings {
    pub theme: String,
    /// What a new job begins with.
    pub options: Options,
    /// Megabytes for the buffers of one job.
    pub memory: u32,
    /// Say so when a job is over.
    pub notify: bool,
    pub clipboard: clips::Wishes,
    /// When hidden folders are hidden again.
    pub hide: hide::Wishes,
    /// By the number of the drive, not by its letter.
    pub drives: BTreeMap<String, Rule>,
}

impl Default for Settings {
    fn default() -> Self {
        Settings {
            theme: "system".into(),
            options: Options::default(),
            memory: 64,
            notify: true,
            clipboard: Default::default(),
            hide: Default::default(),
            drives: BTreeMap::new(),
        }
    }
}

/// A job as others see it.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub id: i64,
    pub work: Work,
    pub state: State,
    pub reason: String,
    pub names: Vec<String>,
    pub sources: Vec<PathBuf>,
    pub target: PathBuf,
    pub target_drive: String,
    pub options: Options,
    /// How fast it may be, in megabytes a second, with the rules of its drives. Zero: as fast as it goes.
    pub pace: u32,
    pub created: i64,
    pub started: Option<i64>,
    pub finished: Option<i64>,
    pub scanned: bool,
    pub tally: Tally,
    /// Bytes of everything that is settled, and of the file that is being copied.
    pub settled: u64,
    pub now: Option<Now>,
    pub speed: u64,
    pub average: u64,
    /// Milliseconds.
    pub left: Option<i64>,
    pub active: i64,
    pub kept: u64,
    /// Kilobytes in a second, over the time at work.
    pub line: Vec<u32>,
    /// The backup that it belongs to, and the date that it made or takes something out of.
    pub backup: Option<i64>,
    pub date: String,
}

struct Running {
    live: Arc<Live>,
    speed: Mutex<Speed>,
    /// The disks it uses, and whether each of them can only do one thing at a time.
    claims: Vec<(String, bool)>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

/// A check and its thread. Checks are not written down: they are there until the service ends.
struct Checking {
    check: Arc<Check>,
    claims: Vec<(String, bool)>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

impl Checking {
    /// It has its thread. The check itself may not know it yet.
    fn runs(&self) -> bool {
        self.thread.lock().unwrap().is_some() && !self.check.state().is_over()
    }
}

/// A search for programs that hold something, and its thread. There is one at a time.
struct Looking {
    search: Arc<Search>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

pub struct Engine {
    pub data: PathBuf,
    store: Store,
    running: Mutex<BTreeMap<i64, Arc<Running>>>,
    checks: Mutex<BTreeMap<i64, Arc<Checking>>>,
    next_check: AtomicI64,
    who: Mutex<Option<Arc<Looking>>>,
    pub clips: Arc<Clips>,
    /// Only for notes that go from computer to computer: there whether the clipboard is kept is a mark of this one.
    clips_here: Option<PathBuf>,
    pub hidden: Arc<Hidden>,
    backups: backups::Desk,
    listeners: Mutex<Vec<Sender<Happened>>>,
    kick: Sender<()>,
    ending: AtomicBool,
    settings: Mutex<Settings>,
    me: Weak<Engine>,
}

type Answer = Result<Value, String>;

fn given<T: serde::de::DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("\"{name}\" is not right: {e}"))
}

fn value(v: impl Serialize) -> Answer {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// The drives that a job reads from and writes to.
fn volumes(job: &Job) -> impl Iterator<Item = &platform::Volume> {
    job.roots.iter().map(|r| &r.from.volume).chain([&job.target.volume])
}

fn claims<'a>(
    volumes: impl Iterator<Item = &'a platform::Volume>,
    rules: &BTreeMap<String, Rule>,
) -> Vec<(String, bool)> {
    let mut out: Vec<(String, bool)> = Vec::new();
    for volume in volumes {
        // A disk that does not say what it is counts as one with a moving head.
        let slow = volume.spins != Some(false) && volume.kind != Kind::Network
            || rules.get(&volume.id).is_some_and(|r| r.alone);
        let disks: Vec<String> = if volume.disks.is_empty() {
            vec![volume.id.clone()]
        } else {
            volume.disks.iter().map(|d| format!("disk {d}")).collect()
        };
        for disk in disks {
            match out.iter_mut().find(|c| c.0 == disk) {
                Some(claim) => claim.1 |= slow,
                None => out.push((disk, slow)),
            }
        }
    }
    out
}

/// Whether a job can run beside these others without both becoming slower.
fn fits(wanted: &[(String, bool)], others: &[&[(String, bool)]]) -> bool {
    wanted.iter().all(|(disk, slow)| {
        let same: Vec<bool> = others.iter().flat_map(|c| c.iter()).filter(|c| c.0 == *disk).map(|c| c.1).collect();
        same.is_empty() || !slow && same.len() < 2 && !same.contains(&true)
    })
}

impl Engine {
    /// Opens the notes in this folder and goes on with what was left.
    pub fn open(data: &Path) -> Result<Arc<Engine>, String> {
        Self::open_on(data, data)
    }

    /// The same for notes that go from computer to computer. What was copied to the clipboard stays in `own`, which is for
    /// this one: it is sealed for its user, and they decide on every computer anew whether anything is kept there.
    pub fn open_on(data: &Path, own: &Path) -> Result<Arc<Engine>, String> {
        std::fs::create_dir_all(data).map_err(|e| format!("{}: {e}", data.display()))?;
        let store = Store::open(&data.join("kaeru.db"))?;
        let settings = store.setting("settings")?.and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default();
        for job in store.jobs()? {
            match job.state {
                State::Running | State::Scanning => {
                    store.tell(
                        job.id,
                        "sudden_end",
                        "Kaeru or the computer ended suddenly. It goes on from where it was.",
                    )?;
                    store.set_state(job.id, State::Queued, "")?;
                }
                State::Stopping => drop(store.set_state(job.id, State::Paused, "")?),
                // What came of it is in the backup.
                State::Completed | State::Cancelled if job.work == Work::Backup => store.forget(job.id)?,
                _ => {}
            }
        }
        let (kick, kicked) = channel();
        let mut settings: Settings = settings;
        let clips_here = (own != data).then(|| own.join("clips.on"));
        if let Some(mark) = &clips_here {
            settings.clipboard.on = mark.is_file();
        }
        let kept = store.setting("hidden")?;
        let engine = Arc::new_cyclic(|me| Engine {
            data: data.into(),
            store,
            running: Mutex::default(),
            checks: Mutex::default(),
            next_check: AtomicI64::new(1),
            who: Mutex::default(),
            clips_here,
            clips: Clips::new(own, {
                let me = me.clone();
                move || {
                    if let Some(me) = Weak::<Engine>::upgrade(&me) {
                        me.tell(&Happened::Clips);
                    }
                }
            }),
            hidden: Hidden::new(
                kept.as_deref(),
                settings.hide.clone(),
                {
                    let me = me.clone();
                    move |list| {
                        let me = Weak::<Engine>::upgrade(&me).ok_or("Kaeru ends.")?;
                        me.store.set_setting("hidden", list)
                    }
                },
                {
                    let me = me.clone();
                    move || {
                        if let Some(me) = Weak::<Engine>::upgrade(&me) {
                            me.tell(&Happened::Hidden);
                        }
                    }
                },
            ),
            backups: Default::default(),
            listeners: Mutex::default(),
            kick,
            ending: AtomicBool::new(false),
            settings: Mutex::new(settings),
            me: me.clone(),
        });
        let me = Arc::downgrade(&engine);
        std::thread::Builder::new().name("beat".into()).spawn(move || beat(&me, &kicked)).map_err(|e| e.to_string())?;
        // Without a clipboard history everything else still works.
        if let Err(e) = engine.clips.follow(&engine.settings().clipboard) {
            eprintln!("{e}");
        }
        engine.hidden.begin();
        engine.wake();
        Ok(engine)
    }

    /// What was copied, for whoever takes it to other computers.
    pub fn clips(&self) -> &Arc<Clips> {
        &self.clips
    }

    pub fn listen(&self) -> Receiver<Happened> {
        let (tell, hear) = channel();
        self.listeners.lock().unwrap().push(tell);
        hear
    }

    pub fn tell(&self, what: &Happened) {
        self.listeners.lock().unwrap().retain(|l| l.send(what.clone()).is_ok());
    }

    fn tell_job(&self, id: i64) {
        if let Ok(job) = self.view(id) {
            self.tell(&Happened::Job { job: Box::new(job) });
        }
    }

    fn wake(&self) {
        let _ = self.kick.send(());
    }

    pub fn settings(&self) -> Settings {
        self.settings.lock().unwrap().clone()
    }

    /// Nothing is at work and nothing waits.
    pub fn is_idle(&self) -> bool {
        self.running.lock().unwrap().is_empty()
            && self.checks.lock().unwrap().values().all(|c| c.check.state().is_over())
            && self.looking().is_none_or(|l| l.search.is_over())
            && self.estimating().is_none()
            && !self.tidies()
            && self.store.jobs().is_ok_and(|jobs| {
                !jobs.iter().any(|j| j.state == State::Queued || j.state.waits() || j.state.is_at_work())
            })
    }

    // What others see

    fn view_of(&self, job: Job) -> Result<View, String> {
        let running = self.running.lock().unwrap().get(&job.id).cloned();
        let (allowed, again) = (self.pace(&job), self.reads_again(&job));
        let (tally, now, speed, active, line, kept) = match &running {
            Some(r) => {
                let speed = r.speed.lock().unwrap();
                let (tally, now) = (r.live.tally.lock().unwrap().clone(), r.live.now.lock().unwrap().clone());
                (tally, now, speed.now(), speed.active(), speed.line().to_vec(), r.live.kept.load(Ordering::Relaxed))
            }
            None => (self.store.tally(job.id)?, None, 0, job.active, job.history, job.kept),
        };
        let copying = now.as_ref().filter(|n| n.phase == crate::run::Phase::Copying).map_or(0, |n| n.at);
        let checking = now.as_ref().filter(|n| n.phase == crate::run::Phase::Checking).map_or(0, |n| n.size);
        // Of a job that rests: what is safe on the disk of a file that it has begun.
        let begun = if running.is_none() && !job.state.is_over() { self.begun(job.id)? } else { 0 };
        let settled = (tally.all.bytes - tally.left.bytes + copying.max(checking).max(begun)).min(tally.all.bytes);
        // What it did itself, without what was there already or what an earlier run left.
        let did = tally.done.bytes + copying.max(checking);
        let average = if active > 0 { (did as f64 / active as f64 * 1000.0) as u64 } else { 0 };
        let pace = if speed > 0 { speed } else { average };
        let twice = again || matches!(job.work, Work::Backup | Work::Restore);
        let left = if running.is_none() || !job.scanned {
            None
        } else if twice {
            // Every byte is written and then read again. The time for both is only in the average.
            let checked = now.as_ref().filter(|n| n.phase == crate::run::Phase::Checking).map_or(0, |n| n.at);
            let done = 2 * tally.done.bytes + copying + if checking > 0 { checking + checked } else { 0 };
            let open = (2 * (tally.done.bytes + tally.left.bytes)).saturating_sub(done);
            (active > 1_000 && done > 0).then(|| (open as f64 / done as f64 * active as f64) as i64)
        } else {
            (pace > 0).then(|| ((tally.all.bytes - settled) as f64 / pace as f64 * 1000.0) as i64)
        };
        Ok(View {
            id: job.id,
            work: job.work,
            state: job.state,
            reason: job.reason,
            names: job.roots.iter().map(|r| r.name.clone()).collect(),
            sources: job.roots.iter().map(|r| r.from.shown()).collect(),
            target: job.target.now().unwrap_or_else(|| job.target.shown()),
            target_drive: job.target.drive(),
            options: job.options,
            pace: allowed,
            created: job.created,
            started: job.started,
            finished: job.finished,
            scanned: job.scanned,
            tally,
            settled,
            now,
            speed,
            average,
            left,
            active,
            kept,
            line,
            backup: job.backup,
            date: if job.work == Work::Backup { job.plan.made } else { job.plan.date },
        })
    }

    /// Bytes of unfinished copies that are on the disk for certain.
    fn begun(&self, id: i64) -> Result<u64, String> {
        Ok(self.store.in_state(id, ItemState::Copying, 0, 1_000)?.iter().map(|i| i.durable).sum())
    }

    pub fn view(&self, id: i64) -> Result<View, String> {
        self.view_of(self.store.job(id)?)
    }

    // What others can ask for

    pub fn call(&self, what: &str, args: &Value) -> Answer {
        let id = || given::<i64>(args, "id");
        match what {
            "hello" => Ok(json!({ "version": VERSION, "data": self.data })),
            "show" => {
                self.tell(&Happened::Show { page: given(args, "page")? });
                Ok(Value::Null)
            }
            "check" => {
                let question = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
                value(self.check_new(question)?)
            }
            "checks" => value(self.checks().iter().map(|c| c.check.view()).collect::<Vec<_>>()),
            "check_view" => value(self.checking(id()?)?.check.view()),
            "check_found" => {
                let (kind, from): (_, Option<usize>) = (given(args, "kind")?, given(args, "from")?);
                value(self.checking(id()?)?.check.found(kind, from.unwrap_or(0), 200))
            }
            "check_groups" => {
                let from: Option<usize> = given(args, "from")?;
                value(self.checking(id()?)?.check.groups(from.unwrap_or(0), 50))
            }
            "check_sum" => {
                let one = self.checking(id()?)?;
                one.check.promise(&given::<String>(args, "sum")?)?;
                self.tell_check(&one.check);
                value(one.check.view())
            }
            "check_stop" => {
                let one = self.checking(id()?)?;
                check::stop(&one.check);
                self.tell_check(&one.check);
                Ok(Value::Null)
            }
            "check_forget" => {
                let id = id()?;
                if !self.checking(id)?.check.state().is_over() {
                    return Err("Stop it first.".into());
                }
                self.checks.lock().unwrap().remove(&id);
                self.tell(&Happened::CheckGone { id });
                Ok(Value::Null)
            }
            "who" => value(self.who_new(given(args, "paths")?)?),
            "who_view" => value(self.looking().map(|l| l.search.view())),
            "who_stop" => {
                if let Some(l) = self.looking() {
                    l.search.stop();
                }
                Ok(Value::Null)
            }
            "who_close" => value(self.let_go_of(args, platform::ask_to_close)?),
            "who_end" => value(self.let_go_of(args, platform::end)?),
            "drives" => value(self.drives()?),
            "disks" => value(platform::disks()),
            "clips" => {
                let search: Option<String> = given(args, "search")?;
                let from: Option<usize> = given(args, "from")?;
                value(self.clips.list(&search.unwrap_or_default(), given(args, "kind")?, from.unwrap_or(0))?)
            }
            "clip_copy" => value(self.clips.copy(id()?, given::<Option<bool>>(args, "plain")?.unwrap_or(false))?),
            "clip_text" => value(self.clips.text(id()?)?),
            "clip_small" => value(self.clips.small(id()?)?),
            "clip_pin" => value(self.clips.pin(id()?, given(args, "on")?)?),
            "clip_delete" => value(self.clips.delete(id()?)?),
            "clips_clear" => value(self.clips.clear(given(args, "pinned")?)?),
            "hidden" => value(self.hidden.list()),
            "hide_add" => value(self.hidden.add(&given::<PathBuf>(args, "path")?)?),
            "hide_set" => value(self.hidden.set(id()?, given(args, "hidden")?)?),
            "hide_all" => {
                self.hidden.again();
                Ok(Value::Null)
            }
            "hide_remove" => value(self.hidden.remove(id()?, given::<Option<bool>>(args, "sure")?.unwrap_or(false))?),
            "hide_clear" => value(self.hidden.clear()?),
            "eject" => {
                self.eject(&given::<String>(args, "device")?, given::<Option<bool>>(args, "pause")?.unwrap_or(false))
            }
            "jobs" => value(self.store.jobs()?.into_iter().map(|j| self.view_of(j)).collect::<Result<Vec<_>, _>>()?),
            "job" => value(self.view(id()?)?),
            "create" => {
                let new: NewJob = serde_json::from_value(args.clone()).map_err(|e| e.to_string())?;
                value(self.create(new)?)
            }
            "plan" => self.plan(given(args, "sources")?, given(args, "target")?),
            "pause" => self.pause(id()?),
            "resume" => self.resume(id()?),
            "cancel" => self.cancel(id()?),
            "retry" => self.retry(id()?, given::<Option<bool>>(args, "online")?.unwrap_or(false)),
            "again" => self.again(id()?),
            "first" => {
                self.store.first(id()?)?;
                self.wake();
                Ok(Value::Null)
            }
            "forget" => self.forget(id()?),
            "forget_finished" => {
                for job in
                    self.store.jobs()?.into_iter().filter(|j| matches!(j.state, State::Completed | State::Cancelled))
                {
                    self.forget(job.id)?;
                }
                Ok(Value::Null)
            }
            "answer" => {
                let only: Option<Vec<i64>> = given(args, "items")?;
                self.answer(id()?, given(args, "how")?, &only.unwrap_or_default())
            }
            "limit" => self.limit(id()?, given(args, "limit")?),
            "items" => self.items(args),
            "events" => value(self.store.events(id()?)?),
            "settings" => value(self.settings()),
            "set" => self.set(args),
            other if other.starts_with("saved") => self.saved_call(other, args),
            other => self.backup_call(other, args),
        }
    }

    fn set(&self, args: &Value) -> Answer {
        let mut all = value(self.settings())?;
        if let (Some(all), Some(new)) = (all.as_object_mut(), args.as_object()) {
            for (name, new) in new {
                match (all.get_mut(name).and_then(Value::as_object_mut), new.as_object()) {
                    // Of a group only what was named.
                    (Some(old), Some(new)) => old.extend(new.clone()),
                    _ => drop(all.insert(name.clone(), new.clone())),
                }
            }
        }
        let mut new: Settings = serde_json::from_value(all).map_err(|e| e.to_string())?;
        new.memory = new.memory.clamp(16, 1024);
        new.clipboard = new.clipboard.sane();
        new.hide.idle = new.hide.idle.min(1440);
        new.drives.retain(|_, rule| *rule != Rule::default());
        self.clips.follow(&new.clipboard)?;
        if let Some(mark) = &self.clips_here {
            let done = if new.clipboard.on { std::fs::write(mark, []) } else { std::fs::remove_file(mark) };
            done.or_else(|e| if e.kind() == std::io::ErrorKind::NotFound { Ok(()) } else { Err(e) })
                .map_err(|e| format!("{}: {e}", mark.display()))?;
        }
        self.hidden.follow(&new.hide);
        self.store.set_setting("settings", &serde_json::to_string(&new).map_err(|e| e.to_string())?)?;
        *self.settings.lock().unwrap() = new.clone();
        self.follow_rules();
        self.tell(&Happened::Settings { settings: new.clone() });
        value(new)
    }

    // Checks

    fn checks(&self) -> Vec<Arc<Checking>> {
        self.checks.lock().unwrap().values().cloned().collect()
    }

    fn checking(&self, id: i64) -> Result<Arc<Checking>, String> {
        self.checks.lock().unwrap().get(&id).cloned().ok_or(format!("There is no check {id}."))
    }

    fn tell_check(&self, check: &Check) {
        self.tell(&Happened::Check { check: Box::new(check.view()) });
    }

    fn check_new(&self, question: Question) -> Result<check::View, String> {
        let check = Arc::new(Check::new(self.next_check.fetch_add(1, Ordering::Relaxed), question)?);
        let claims = self.claims(check.volumes());
        let one = Arc::new(Checking { check: check.clone(), claims, thread: Mutex::default() });
        self.checks.lock().unwrap().insert(check.id, one);
        self.tell_check(&check);
        self.wake();
        Ok(check.view())
    }

    /// Starts the checks for whose disks it is time. Copies go first.
    fn start_checks(&self) -> Result<(), String> {
        for one in self.checks().into_iter().filter(|c| c.check.state() == check::State::Queued) {
            if self.ending.load(Ordering::Relaxed) || !self.has_room_for(&one.claims) {
                continue;
            }
            let Some(me) = self.me.upgrade() else { return Ok(()) };
            let mut thread = one.thread.lock().unwrap();
            if thread.is_some() {
                continue;
            }
            let check = one.check.clone();
            let work = move || {
                platform::stay_awake(true);
                check.run();
                me.learn(&check);
                platform::stay_awake(false);
                me.tell_check(&check);
                me.wake();
            };
            let name = format!("check {}", one.check.id);
            *thread = Some(std::thread::Builder::new().name(name).spawn(work).map_err(|e| e.to_string())?);
        }
        Ok(())
    }

    // Who holds something

    fn looking(&self) -> Option<Arc<Looking>> {
        self.who.lock().unwrap().clone()
    }

    fn tell_who(&self, search: &Search) {
        self.tell(&Happened::Who { who: Box::new(search.view()) });
    }

    fn who_new(&self, paths: Vec<PathBuf>) -> Result<holders::View, String> {
        let search = Arc::new(Search::new(self.next_check.fetch_add(1, Ordering::Relaxed), paths)?);
        let me = self.me.upgrade().ok_or("Kaeru ends.")?;
        let found = search.clone();
        let work = move || {
            found.run();
            // A newer question may have taken its place.
            if me.looking().is_some_and(|l| l.search.id == found.id) {
                me.tell_who(&found);
            }
        };
        let mut who = self.who.lock().unwrap();
        if let Some(old) = who.take() {
            old.search.stop();
        }
        let thread = std::thread::Builder::new().name("who".into()).spawn(work).map_err(|e| e.to_string())?;
        *who = Some(Arc::new(Looking { search: search.clone(), thread: Mutex::new(Some(thread)) }));
        drop(who);
        self.wake();
        Ok(search.view())
    }

    /// Closes or ends a program, but only one that was found just now, and only if it is still the same one.
    fn let_go_of(&self, args: &Value, how: fn(u32, u64) -> std::io::Result<bool>) -> Result<bool, String> {
        let (pid, began): (u32, String) = (given(args, "pid")?, given(args, "began")?);
        let holder = self.looking().and_then(|l| l.search.holder(pid)).filter(|h| h.began == began);
        let holder = holder.ok_or("Look again who uses it first.")?;
        how(pid, began.parse().unwrap_or(0)).map_err(|e| format!("{}: {e}", holder.name))
    }

    /// The jobs that have one of these drives in use right now.
    fn at_work_on(&self, volumes: &[String]) -> Result<Vec<Job>, String> {
        let ids: Vec<i64> = self.running.lock().unwrap().keys().copied().collect();
        let jobs = ids.into_iter().map(|id| self.store.job(id)).collect::<Result<Vec<_>, _>>()?;
        let uses = |j: &Job| {
            j.roots.iter().map(|r| &r.from.volume.id).chain([&j.target.volume.id]).any(|id| volumes.contains(id))
        };
        Ok(jobs.into_iter().filter(uses).collect())
    }

    fn drives(&self) -> Result<Vec<Value>, String> {
        let one = |drive: platform::Drive| {
            let jobs = self.at_work_on(std::slice::from_ref(&drive.volume.id))?;
            let mut out = value(&drive)?;
            out["jobs"] = value(jobs.iter().map(|j| j.id).collect::<Vec<_>>())?;
            Ok(out)
        };
        platform::drives().into_iter().map(one).collect()
    }

    /// Lets a device go. With `pause`, what Kaeru does there itself is paused first, and goes on when the drive is back.
    fn eject(&self, device: &str, pause: bool) -> Answer {
        let there: Vec<platform::Volume> = platform::drives()
            .into_iter()
            .filter(|d| d.device.as_ref().is_some_and(|d| d.id == device))
            .map(|d| d.volume)
            .collect();
        if there.is_empty() {
            return Err("This device is not there any more.".into());
        }
        let ids: Vec<String> = there.iter().map(|v| v.id.clone()).collect();
        let jobs = self.at_work_on(&ids)?;
        if !jobs.is_empty() && !pause {
            let names: Vec<&str> = jobs.iter().flat_map(|j| j.roots.iter().map(|r| r.name.as_str())).collect();
            return Ok(json!({ "state": "busy", "jobs": names }));
        }
        for job in &jobs {
            // It may be done by now, and that is as good.
            let _ = self.pause(job.id);
        }
        if let Some(l) = self.looking() {
            l.search.stop();
        }
        let checks: Vec<Arc<Checking>> =
            self.checks().into_iter().filter(|c| c.runs() && c.check.volumes().any(|v| ids.contains(&v.id))).collect();
        checks.iter().for_each(|c| check::stop(&c.check));
        let began = Instant::now();
        while !self.at_work_on(&ids)?.is_empty()
            || checks.iter().any(|c| c.runs())
            || self.looking().is_some_and(|l| !l.search.is_over())
        {
            if began.elapsed() > Duration::from_secs(20) {
                return Err("Kaeru's own copies did not stop in time. Try again.".into());
            }
            std::thread::sleep(Duration::from_millis(20));
        }
        if let Err(kept) = platform::let_go(device) {
            return Ok(
                json!({ "state": "kept", "why": kept.why, "by": kept.by.map(|(pid, name)| json!({ "pid": pid, "name": name })) }),
            );
        }
        for job in &jobs {
            // They wait for the drive now, instead of for the user.
            let _ = self.resume(job.id);
        }
        // Windows says yes a moment before the letters are gone.
        let gone = || there.iter().all(|v| platform::find_volume(&v.id).is_none());
        let began = Instant::now();
        while !gone() && began.elapsed() < Duration::from_secs(5) {
            std::thread::sleep(Duration::from_millis(50));
        }
        Ok(json!({ "state": if gone() { "gone" } else { "still_there" } }))
    }

    /// Whether the disks have time for one more.
    fn has_room_for(&self, wanted: &[(String, bool)]) -> bool {
        let running = self.running.lock().unwrap();
        let checks = self.checks();
        let checks = checks.iter().filter(|c| c.runs());
        let others: Vec<&[(String, bool)]> =
            running.values().map(|r| r.claims.as_slice()).chain(checks.map(|c| c.claims.as_slice())).collect();
        fits(wanted, &others)
    }

    /// Looks at the wish of the user before anything is written: whether it is possible at all, and what it is about.
    fn check(&self, work: Work, sources: &[PathBuf], target: &Path) -> Result<(Vec<Root>, Place), String> {
        let whole = |p: &Path| std::path::absolute(platform::plain(p)).map_err(|e| format!("{}: {e}", p.display()));
        if sources.is_empty() {
            return Err("Choose what to copy first.".into());
        }
        if target.as_os_str().is_empty() {
            return Err("Choose where it goes first.".into());
        }
        let target = whole(target)?;
        let place = Place::of(&target).map_err(|_| format!("The drive of {} is not connected.", target.display()))?;
        if platform::look(&target).is_ok() && !platform::long(&target).is_dir() {
            return Err(format!("{} is a file. Choose a folder.", target.display()));
        }
        let inside = |inner: &Path, outer: &Path| {
            let small = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
            let (inner, outer) = (small(inner), small(outer));
            inner == outer || inner.starts_with(&format!("{outer}\\"))
        };
        let mut roots: Vec<Root> = Vec::new();
        for source in sources {
            let source = whole(source)?;
            let meta = std::fs::symlink_metadata(platform::long(&source))
                .map_err(|_| format!("{} is not there.", source.display()))?;
            if meta.is_dir() && inside(&target, &source) {
                return Err(format!("{} cannot go into itself.", source.display()));
            }
            let from = Place::of(&source).map_err(|e| format!("{}: {e}", source.display()))?;
            let mut name = match source.file_name() {
                Some(name) => name.to_string_lossy().into_owned(),
                // A whole drive becomes a folder with its name.
                None if from.volume.label.is_empty() => {
                    source.to_string_lossy().chars().filter(|c| c.is_alphanumeric()).collect()
                }
                None => from.volume.label.clone(),
            };
            let beside = source.parent().is_some_and(|p| inside(p, &target) && inside(&target, p));
            if beside && work == Work::Move {
                return Err(format!("{} is there already.", source.display()));
            }
            if beside {
                name = free_name(&target.join(&name)).file_name().unwrap_or_default().to_string_lossy().into_owned();
            }
            while roots.iter().any(|r| r.name.eq_ignore_ascii_case(&name)) {
                // Two things with one name, from two places.
                let (stem, ending) =
                    name.rsplit_once('.').map_or((name.as_str(), String::new()), |(s, e)| (s, format!(".{e}")));
                let (stem, n) = stem
                    .strip_suffix(')')
                    .and_then(|s| s.rsplit_once(" ("))
                    .and_then(|(s, n)| Some((s, n.parse::<u32>().ok()? + 1)))
                    .unwrap_or((stem, 2));
                name = format!("{stem} ({n}){ending}");
            }
            roots.push(Root { from, name });
        }
        Ok((roots, place))
    }

    fn plan(&self, sources: Vec<PathBuf>, target: PathBuf) -> Answer {
        let (roots, place) = self.check(Work::Copy, &sources, &target)?;
        let slow = |v: &platform::Volume| v.spins == Some(true);
        let one_disk = roots.iter().any(|r| r.from.volume.disks.iter().any(|d| place.volume.disks.contains(d)));
        Ok(json!({
            "target_drive": place.drive(),
            "free": platform::free_space(&target).ok(),
            "same_drive": roots.iter().all(|r| r.from.volume.id == place.volume.id),
            "one_hard_disk": one_disk && slow(&place.volume),
            "hard_disk": slow(&place.volume),
            "usb": place.volume.usb,
        }))
    }

    pub fn create(&self, new: NewJob) -> Result<View, String> {
        if !matches!(new.work, Work::Copy | Work::Move) {
            return Err("A backup has its own commands.".into());
        }
        let (roots, target) = self.check(new.work, &new.sources, &new.target)?;
        let id = self.store.add_job(&new, &roots, &target, None)?;
        self.wake();
        self.tell_job(id);
        self.view(id)
    }

    fn state(&self, id: i64, next: State, reason: &str) -> Result<(), String> {
        if !self.store.set_state(id, next, reason)? {
            let was = self.store.job(id)?.state;
            return Err(format!(
                "This job is {} and cannot become {}.",
                was.text().replace('_', " "),
                next.text().replace('_', " ")
            ));
        }
        self.tell_job(id);
        Ok(())
    }

    fn running(&self, id: i64) -> Option<Arc<Running>> {
        self.running.lock().unwrap().get(&id).cloned()
    }

    fn pause(&self, id: i64) -> Answer {
        if let Some(r) = self.running(id) {
            self.state(id, State::Stopping, "")?;
            r.live.control.want(Wish::Pause);
        } else {
            self.state(id, State::Paused, "")?;
        }
        Ok(Value::Null)
    }

    fn resume(&self, id: i64) -> Answer {
        self.state(id, State::Queued, "")?;
        self.wake();
        Ok(Value::Null)
    }

    fn cancel(&self, id: i64) -> Answer {
        if let Some(r) = self.running(id) {
            self.state(id, State::Stopping, "")?;
            r.live.control.want(Wish::Cancel);
            return Ok(Value::Null);
        }
        let job = self.store.job(id)?;
        self.state(id, State::Cancelled, "")?;
        let of = job.backup.filter(|_| job.work == Work::Backup);
        // If the drive is not there, neither are the unfinished copies.
        let live = Live::new(Tally::default(), 0, 0);
        if let Ok(runner) = Runner::new(&self.store, &live, job, 0) {
            runner.drop_parts()?;
        }
        if let Some(backup) = of {
            self.backup_ended(backup, &End::Stopped, true)?;
            self.forget(id)?;
            self.tell_backup(backup);
        }
        Ok(Value::Null)
    }

    /// Once more, for what did not work. `online`: also what has to be downloaded first.
    fn retry(&self, id: i64, online: bool) -> Answer {
        let mut job = self.store.job(id)?;
        if !job.state.may_become(State::Queued) {
            return Err("There is nothing to try again.".into());
        }
        if let (Work::Backup, Some(backup)) = (job.work, job.backup) {
            return value(self.backup_now(backup)?);
        }
        if online {
            job.options.online = true;
            self.store.set_options(id, &job.options)?;
        }
        // Where the copy is fine and only the original stayed, only that is left to do.
        let failed = self.store.in_state(id, ItemState::Failed, 0, usize::MAX >> 1)?;
        let stay: Vec<i64> =
            failed.iter().filter(|i| matches!(i.note, Some(Note::Stays | Note::Extra))).map(|i| i.id).collect();
        if !stay.is_empty() {
            self.store.turn(id, ItemState::Failed, ItemState::Removing, None, &stay)?;
        }
        self.store.turn(id, ItemState::Failed, ItemState::Waiting, None, &[])?;
        self.store.turn(id, ItemState::Busy, ItemState::Waiting, None, &[])?;
        self.resume(id)
    }

    /// The same wish as a new job.
    fn again(&self, id: i64) -> Answer {
        let job = self.store.job(id)?;
        if let Some(backup) = job.backup {
            return if job.work == Work::Backup {
                value(self.backup_now(backup)?)
            } else {
                let target = job.target.now().unwrap_or_else(|| job.target.shown());
                let (date, paths) = (job.plan.date, job.plan.paths);
                self.call("backup_restore", &json!({ "id": backup, "date": date, "paths": paths, "target": target }))
            };
        }
        let sources = job.roots.iter().map(|r| r.from.now().unwrap_or_else(|| r.from.shown())).collect();
        let target = job.target.now().unwrap_or_else(|| job.target.shown());
        value(self.create(NewJob { work: job.work, sources, target, options: job.options })?)
    }

    fn forget(&self, id: i64) -> Answer {
        if !self.store.job(id)?.state.is_over() {
            return Err("Cancel this job first.".into());
        }
        self.store.forget(id)?;
        self.tell(&Happened::Gone { id });
        Ok(Value::Null)
    }

    fn answer(&self, id: i64, how: IfExists, only: &[i64]) -> Answer {
        let next = |state, decision| (state, decision);
        let (state, decision) = match how {
            IfExists::Ask => return Err("Choose what to do.".into()),
            IfExists::Skip => next(ItemState::Skipped, None),
            IfExists::Replace => next(ItemState::Waiting, Some(Decision::Replace)),
            IfExists::Both => next(ItemState::Waiting, Some(Decision::Both)),
            IfExists::Newer => return self.answer_newer(id, only),
        };
        self.store.turn(id, ItemState::Question, state, decision, only)?;
        self.answered(id)
    }

    fn answer_newer(&self, id: i64, only: &[i64]) -> Answer {
        let job = self.store.job(id)?;
        let target = job.target.now().ok_or("The drive is not connected.")?;
        let (mut newer, mut older) = (Vec::new(), Vec::new());
        for item in self.store.in_state(id, ItemState::Question, 0, usize::MAX >> 1)? {
            if !only.is_empty() && !only.contains(&item.id) {
                continue;
            }
            let there = platform::look(&target.join(&job.roots[item.root].name).join(&item.path));
            if there.is_ok_and(|t| item.stamp.modified <= t.modified) {
                older.push(item.id)
            } else {
                newer.push(item.id)
            }
        }
        if !newer.is_empty() {
            self.store.turn(id, ItemState::Question, ItemState::Waiting, Some(Decision::Replace), &newer)?;
        }
        if !older.is_empty() {
            self.store.turn(id, ItemState::Question, ItemState::Skipped, None, &older)?;
        }
        self.answered(id)
    }

    fn answered(&self, id: i64) -> Answer {
        if let Some(r) = self.running(id) {
            // It finds the answered files by itself before it ends.
            *r.live.tally.lock().unwrap() = self.store.tally(id)?;
            self.tell_job(id);
        } else if self.store.job(id)?.state == State::WaitingAnswer {
            self.resume(id)?;
        }
        Ok(Value::Null)
    }

    fn limit(&self, id: i64, limit: u32) -> Answer {
        let mut job = self.store.job(id)?;
        job.options.limit = limit;
        self.store.set_options(id, &job.options)?;
        if let Some(r) = self.running(id) {
            r.live.control.limit.store(u64::from(self.pace(&job)) << 20, Ordering::Relaxed);
        }
        self.tell_job(id);
        Ok(Value::Null)
    }

    /// Files of a job in one state, a page at a time.
    fn items(&self, args: &Value) -> Answer {
        let (id, state): (i64, ItemState) = (given(args, "id")?, given(args, "state")?);
        let from: Option<usize> = given(args, "from")?;
        let job = self.store.job(id)?;
        let target = job.target.now();
        let roots: Vec<Option<PathBuf>> = job.roots.iter().map(|r| r.from.now()).collect();
        let show = |i: Item| {
            let name = if i.path.is_empty() {
                job.roots[i.root].name.clone()
            } else {
                format!("{}\\{}", job.roots[i.root].name, i.path)
            };
            let there = (state == ItemState::Question)
                .then(|| platform::look(&target.as_ref()?.join(&name)).ok())
                .flatten()
                .map(|t| json!({ "size": t.size, "modified": people(t.modified) }));
            let from = roots[i.root].as_ref().map(|r| if i.path.is_empty() { r.clone() } else { r.join(&i.path) });
            json!({
                "id": i.id, "name": name, "path": from, "size": i.stamp.size, "modified": people(i.stamp.modified), "there": there,
                "note": i.note, "text": i.note.map(Note::explain), "detail": i.detail,
            })
        };
        value(self.store.in_state(id, state, from.unwrap_or(0), 200)?.into_iter().map(show).collect::<Vec<_>>())
    }

    // What the user wants for single drives

    fn claims<'a>(&self, volumes: impl Iterator<Item = &'a platform::Volume>) -> Vec<(String, bool)> {
        claims(volumes, &self.settings.lock().unwrap().drives)
    }

    /// The slowest of what the job and its drives allow.
    fn pace(&self, job: &Job) -> u32 {
        self.slowest(volumes(job), job.options.limit)
    }

    fn slowest<'a>(&self, volumes: impl Iterator<Item = &'a platform::Volume>, own: u32) -> u32 {
        let settings = self.settings.lock().unwrap();
        let rules = volumes.filter_map(|v| settings.drives.get(&v.id)).map(|r| r.limit);
        rules.chain([own]).filter(|l| *l > 0).min().unwrap_or(0)
    }

    fn reads_again(&self, job: &Job) -> bool {
        let there = &job.target.volume.id;
        job.options.verify || self.settings.lock().unwrap().drives.get(there).is_some_and(|r| r.verify)
    }

    /// What runs already hears of a new speed. Everything else holds from the next job on.
    fn follow_rules(&self) {
        let running: Vec<(i64, Arc<Running>)> =
            self.running.lock().unwrap().iter().map(|(id, r)| (*id, r.clone())).collect();
        for (id, r) in running {
            if let Ok(job) = self.store.job(id) {
                r.live.control.limit.store(u64::from(self.pace(&job)) << 20, Ordering::Relaxed);
            }
        }
    }

    // What runs

    /// Starts everything that can run now.
    fn start(&self) -> Result<(), String> {
        for job in self.store.jobs()?.into_iter().filter(|j| j.state == State::Queued) {
            if self.ending.load(Ordering::Relaxed) {
                return Ok(());
            }
            let wanted = self.claims(volumes(&job));
            if self.running(job.id).is_some() || !self.has_room_for(&wanted) {
                continue;
            }
            self.launch(job, wanted)?;
        }
        self.start_checks()
    }

    fn launch(&self, mut job: Job, claims: Vec<(String, bool)>) -> Result<(), String> {
        let id = job.id;
        job.options.verify = self.reads_again(&job);
        let tally = self.store.tally(id)?;
        let live = Arc::new(Live::new(tally, job.kept, self.pace(&job)));
        let speed = Mutex::new(Speed::new(job.active, job.history.clone()));
        let running = Arc::new(Running { live: live.clone(), speed, claims, thread: Mutex::default() });
        self.running.lock().unwrap().insert(id, running.clone());
        let begins = if job.scanned { State::Running } else { State::Scanning };
        if !self.store.set_state(id, begins, "")? {
            self.running.lock().unwrap().remove(&id);
            return Ok(());
        }
        self.tell_job(id);
        let Some(me) = self.me.upgrade() else { return Ok(()) };
        let memory = (self.settings().memory as usize) << 20;
        let thread = std::thread::Builder::new().name(format!("job {id}")).spawn(move || {
            platform::stay_awake(true);
            let end = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
                let backup = job.backup.filter(|_| job.work == Work::Backup);
                let end = match Runner::new(&me.store, &live, job, memory) {
                    Ok(runner) => runner.run(),
                    Err(end) => end,
                };
                if let Some(backup) = backup.filter(|_| matches!(end, End::Done | End::Problems)) {
                    me.after_backup(backup, &live);
                }
                end
            }));
            platform::stay_awake(false);
            me.ended(id, end.unwrap_or_else(|_| End::Broken("Kaeru made a mistake here.".into())));
        });
        match thread {
            Ok(thread) => *running.thread.lock().unwrap() = Some(thread),
            Err(e) => self.ended(id, End::Broken(e.to_string())),
        }
        Ok(())
    }

    fn ended(&self, id: i64, end: End) {
        let Some(running) = self.running.lock().unwrap().remove(&id) else { return };
        {
            let mut speed = running.speed.lock().unwrap();
            speed.look(running.live.written.load(Ordering::Relaxed));
            let _ = self.store.worked(id, speed.active(), speed.line());
        }
        let wish = running.live.control.wish();
        let job = self.store.job(id).ok();
        let restores = job.as_ref().is_some_and(|j| j.work == Work::Restore);
        // First what came of a backup, then that its run is over. So nobody sees the one without the other.
        let backup = job.and_then(|j| j.backup.filter(|_| j.work == Work::Backup));
        let served = backup.map(|b| self.backup_ended(b, &end, wish == Wish::Cancel));
        let result = match &end {
            _ if wish == Wish::Cancel => {
                let job = self.store.job(id);
                job.and_then(|job| match Runner::new(&self.store, &running.live, job, 0) {
                    Ok(runner) => runner.drop_parts(),
                    Err(_) => Ok(()),
                })
                .and_then(|()| self.finish(id, State::Cancelled, "", "Cancelled. What was finished stays."))
            }
            End::Stopped if wish == Wish::Quit => self.finish(id, State::Queued, "", ""),
            End::Stopped => self.finish(id, State::Paused, "", "Paused."),
            End::Done => self.finish(id, State::Completed, "", "Everything is there."),
            End::Problems => self.finish(
                id,
                State::Problems,
                if restores { "Some files could not be restored." } else { "Some files could not be copied." },
                "Finished, but some files could not be copied.",
            ),
            End::Questions => {
                let ask = "Files with these names are there already. Choose what to do with them.";
                self.finish(id, State::WaitingAnswer, ask, "Everything else is done. Some names were taken.")
            }
            End::Device(drive) => {
                let text = format!("{drive} is not connected. Connect it, and the copy goes on by itself.");
                self.finish(id, State::WaitingDevice, &text, &text)
            }
            End::Space(bytes) => {
                let text = format!(
                    "There is not enough room: {} more are needed. It goes on by itself when there is.",
                    size(*bytes)
                );
                self.finish(id, State::WaitingSpace, &text, &text)
            }
            End::Broken(why) => self.finish(id, State::Failed, why, why),
        };
        // A run of a backup that did all it should does not stay in the list. What came of it is in the backup.
        let result = result.and_then(|()| match served {
            Some(Ok(true)) if self.store.job(id)?.state.is_over() => self.forget(id).map(drop),
            Some(Err(e)) => Err(e),
            _ => Ok(()),
        });
        if let Err(e) = result {
            eprintln!("job {id}: {e}");
        }
        if let Some(backup) = backup {
            self.tell_backup(backup);
        }
        self.wake();
    }

    fn finish(&self, id: i64, state: State, reason: &str, event: &str) -> Result<(), String> {
        let was = self.store.job(id)?.state;
        // Somebody paused it at the very moment at which it was done.
        if was == State::Stopping || was != state {
            self.store.set_state(id, state, reason)?;
        }
        if !event.is_empty() {
            self.store.tell(id, state.text(), event)?;
        }
        self.tell_job(id);
        Ok(())
    }

    /// Looks whether what a job waits for is there now.
    fn look_again(&self) -> Result<bool, String> {
        let mut waits = false;
        for job in self.store.jobs()?.into_iter().filter(|j| j.state.waits()) {
            waits = true;
            let here = job.target.now().is_some() && job.roots.iter().all(|r| r.from.now().is_some());
            let ready = here
                && (job.state == State::WaitingDevice || {
                    let tally = self.store.tally(job.id)?;
                    let begun = self.begun(job.id)?;
                    let target = job.target.now().unwrap_or_default();
                    // Names and lists need some room as well.
                    let least = if job.work == Work::Backup { 16 << 20 } else { 0 };
                    platform::free_space(&target).unwrap_or(0) >= tally.left.bytes.saturating_sub(begun).max(least)
                });
            if ready {
                self.store.tell(job.id, "ready", "It goes on.")?;
                self.state(job.id, State::Queued, "")?;
                self.wake();
            }
        }
        Ok(waits)
    }

    /// Ends everything in good order. Jobs that are at work go on by themselves the next time.
    pub fn close(&self) {
        self.ending.store(true, Ordering::SeqCst);
        let running: Vec<Arc<Running>> = self.running.lock().unwrap().values().cloned().collect();
        running.iter().for_each(|r| r.live.control.want(Wish::Quit));
        let checks = self.checks();
        checks.iter().for_each(|c| check::stop(&c.check));
        let looking = self.looking();
        if let Some(l) = &looking {
            l.search.stop();
        }
        if let Some(e) = self.estimating() {
            e.stop();
        }
        // What was begun with old dates goes on the next time.
        let began = Instant::now();
        while (self.tidies() || self.estimating().is_some()) && began.elapsed() < Duration::from_secs(10) {
            std::thread::sleep(Duration::from_millis(10));
        }
        let threads = checks.iter().filter_map(|c| c.thread.lock().unwrap().take());
        for thread in threads.chain(looking.iter().filter_map(|l| l.thread.lock().unwrap().take())) {
            let _ = thread.join();
        }
        for r in running {
            let thread = r.thread.lock().unwrap().take();
            if let Some(thread) = thread {
                let _ = thread.join();
            }
        }
        self.tell(&Happened::End);
        self.wake();
    }
}

/// Milliseconds since 1970, as everybody but Windows counts.
pub(crate) fn people(ticks: u64) -> i64 {
    ticks as i64 / 10_000 - 11_644_473_600_000
}

/// Everything that has to happen again and again. With nothing to do it sleeps until somebody wakes it.
fn beat(engine: &Weak<Engine>, kicked: &Receiver<()>) {
    let (mut waits, mut woken, mut looked, mut noted) = (true, true, Instant::now() - LOOK, Instant::now());
    loop {
        let Some(me) = engine.upgrade() else { return };
        if me.ending.load(Ordering::SeqCst) {
            return;
        }
        if waits && looked.elapsed() >= LOOK {
            waits = me.look_again().unwrap_or(true);
            looked = Instant::now();
        }
        let next = me.start_backups().unwrap_or_else(|e| {
            eprintln!("{e}");
            Some(LOOK)
        });
        if woken && let Err(e) = me.start() {
            eprintln!("{e}");
        }
        let running: Vec<(i64, Arc<Running>)> =
            me.running.lock().unwrap().iter().map(|(id, r)| (*id, r.clone())).collect();
        let note = noted.elapsed() >= LOOK;
        if note {
            noted = Instant::now();
        }
        for (id, r) in &running {
            let mut speed = r.speed.lock().unwrap();
            speed.look(r.live.written.load(Ordering::Relaxed));
            if note {
                // After a sudden end the time that was worked must not be forgotten, or the average would be too good.
                let _ = me.store.worked(*id, speed.active(), speed.line());
            }
            drop(speed);
            // The search for files is over, and its first file is on its way.
            let looking = r.live.now.lock().unwrap().as_ref().is_none_or(|n| n.phase == crate::run::Phase::Looking);
            if !looking && me.store.job(*id).is_ok_and(|j| j.state == State::Scanning) {
                let _ = me.store.set_state(*id, State::Running, "");
            }
            me.tell_job(*id);
            if note && let Some(backup) = me.store.job(*id).ok().and_then(|j| j.backup) {
                me.tell_backup(backup);
            }
        }
        let estimate = me.estimating();
        if let Some(e) = &estimate {
            me.tell(&Happened::Estimate { estimate: Box::new(e.view()) });
        }
        let checks: Vec<_> = me.checks().into_iter().filter(|c| c.runs()).collect();
        for one in &checks {
            one.check.look();
            me.tell_check(&one.check);
        }
        let looking = me.looking().filter(|l| !l.search.is_over());
        if let Some(l) = &looking {
            me.tell_who(&l.search);
        }
        drop(me);
        let busy = !running.is_empty() || !checks.is_empty() || looking.is_some() || estimate.is_some();
        woken = match next {
            _ if busy => kicked.recv_timeout(BEAT).is_ok(),
            _ if waits => kicked.recv_timeout(next.map_or(LOOK, |n| n.min(LOOK))).is_ok(),
            Some(next) => kicked.recv_timeout(next).is_ok(),
            None => kicked.recv().is_ok(),
        };
        // Somebody did something: a job may wait now that did not a moment ago.
        waits |= woken;
        while kicked.try_recv().is_ok() {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_disk_with_a_moving_head_does_one_job_at_a_time() {
        let hard = |d: &str| vec![(d.to_string(), true)];
        let quick = |d: &str| vec![(d.to_string(), false)];
        assert!(fits(&hard("a"), &[]));
        assert!(!fits(&hard("a"), &[&hard("a")]));
        assert!(fits(&hard("b"), &[&hard("a")]));
        assert!(fits(&quick("c"), &[&quick("c")]));
        assert!(!fits(&quick("c"), &[&quick("c"), &quick("c")]), "three would be too many");
        // From one SSD to two hard disks: both at the same time.
        let to = |d: &str| [quick("ssd"), hard(d)].concat();
        assert!(fits(&to("x"), &[&to("y")]) && !fits(&to("x"), &[&to("x")]));
    }

    #[test]
    fn times_for_people() {
        assert_eq!(people(116_444_736_000_000_000), 0);
    }
}
