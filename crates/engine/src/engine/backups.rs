//! Backups: which there are, when the next one is due, what is in them, and how something comes back out.

use super::*;
use crate::check::Kind;
use crate::estimate::{Asked, Estimate};
use crate::shelf::{About, Base, Head, Shelf, Source};
use std::collections::HashSet;

/// Drives and folders that are not there are looked for this often when a backup is due.
const PATIENCE: i64 = 30_000;
/// A computer that slept does not know how long. So nobody sleeps longer than this when something comes later.
const NAP: Duration = Duration::from_secs(60);
const MINUTE: i64 = 60_000;

#[derive(Debug, Clone, Serialize)]
pub struct SourceView {
    pub name: String,
    pub path: PathBuf,
    pub here: bool,
}

/// A backup as others see it.
#[derive(Debug, Clone, Serialize)]
pub struct BackupView {
    pub id: i64,
    pub name: String,
    pub sources: Vec<SourceView>,
    pub folder: PathBuf,
    pub drive: String,
    /// Its drive is connected.
    pub here: bool,
    /// The folders are on the same disk as their backup.
    pub same_disk: bool,
    pub free: Option<u64>,
    pub wishes: Wishes,
    pub created: i64,
    pub tried: Option<i64>,
    /// When it was last certain that everything is in it.
    pub done: Option<i64>,
    pub problem: String,
    pub dates: Vec<Date>,
    /// When it comes by itself. None: only by hand.
    pub next: Option<i64>,
    /// What it does right now, or what the last run could not do.
    pub job: Option<View>,
    /// Old dates are being removed.
    pub tidying: bool,
}

/// What somebody can see in one folder of a date.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Seen {
    pub name: String,
    pub path: String,
    pub folder: bool,
    /// Of a folder: everything in it.
    pub files: u64,
    pub size: u64,
    pub modified: i64,
    /// There is nothing of it in this date.
    pub missing: bool,
    /// Why it could not be read then.
    pub text: Option<&'static str>,
    /// It is from this older date.
    pub old: Option<String>,
}

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
struct NewBackup {
    #[serde(default)]
    name: String,
    sources: Vec<PathBuf>,
    target: PathBuf,
    #[serde(default)]
    wishes: Wishes,
}

#[derive(Default)]
pub(super) struct Desk {
    /// Backups whose old dates are being removed.
    tidying: Mutex<HashSet<i64>>,
    /// The date that somebody looks into.
    open: Mutex<Option<(i64, String, Arc<Base>)>>,
    pub(super) estimate: Mutex<Option<Arc<Estimate>>>,
    /// When a backup that is due was last found to be impossible.
    in_vain: Mutex<BTreeMap<i64, i64>>,
}

fn seen_as(head: &Head, pinned: &[String]) -> Date {
    Date {
        date: head.date.clone(),
        at: head.at,
        files: head.files,
        bytes: head.bytes,
        new_files: head.new_files,
        new_bytes: head.new_bytes,
        gone: head.gone,
        missed: head.missed,
        pinned: pinned.contains(&head.date),
    }
}

fn inside(inner: &Path, outer: &Path) -> bool {
    let small = |p: &Path| p.to_string_lossy().trim_end_matches('\\').to_lowercase();
    let (inner, outer) = (small(inner), small(outer));
    inner == outer || inner.starts_with(&format!("{outer}\\"))
}

impl Engine {
    pub(super) fn backup_call(&self, what: &str, args: &Value) -> Answer {
        let id = || given::<i64>(args, "id");
        let date = || given::<String>(args, "date");
        match what {
            "backups" => {
                value(self.store.backups()?.into_iter().map(|b| self.backup_view(b.id)).collect::<Result<Vec<_>, _>>()?)
            }
            "backup" => value(self.backup_view(id()?)?),
            "backup_create" => {
                value(self.backup_new(serde_json::from_value(args.clone()).map_err(|e| e.to_string())?)?)
            }
            "backup_open" => value(self.backup_open(&given::<PathBuf>(args, "folder")?)?),
            "backup_set" => value(self.backup_set(id()?, args)?),
            "backup_now" => value(self.backup_now(id()?)?),
            "backup_look" => value(self.backup_look(id()?)?),
            "backup_forget" => self.backup_forget(id()?),
            "backup_pin" => value(self.backup_pin(id()?, &date()?, given(args, "on")?)?),
            "backup_remove" => self.backup_remove(id()?, given(args, "dates")?),
            "backup_browse" => {
                let (path, search): (Option<String>, Option<String>) = (given(args, "path")?, given(args, "search")?);
                let (from, most): (Option<usize>, Option<usize>) = (given(args, "from")?, given(args, "most")?);
                let part = (from.unwrap_or(0), most.unwrap_or(500).min(20_000));
                self.backup_browse(id()?, &date()?, &path.unwrap_or_default(), &search.unwrap_or_default(), part)
            }
            "backup_take" => self.backup_take(id()?, &date()?, &given::<Vec<String>>(args, "paths")?),
            "backup_restore" => value(self.backup_restore(args)?),
            "backup_check" => {
                let (b, date) = (self.store.backup(id()?)?, date()?);
                self.is_free(b.id)?;
                let folder = b.folder.now().ok_or_else(|| format!("{} is not connected.", b.folder.drive()))?;
                value(self.check_new(Question::Backup { folder, date })?)
            }
            "estimate" => value(self.estimate_new(args)?),
            "estimate_view" => value(self.backups.estimate.lock().unwrap().as_ref().map(|e| e.view())),
            "estimate_stop" => {
                if let Some(e) = self.backups.estimate.lock().unwrap().as_ref() {
                    e.stop();
                }
                Ok(Value::Null)
            }
            other => Err(format!("Kaeru does not know \"{other}\".")),
        }
    }

    // What others see

    fn jobs_of(&self, id: i64) -> Result<Vec<Job>, String> {
        Ok(self.store.jobs()?.into_iter().filter(|j| j.backup == Some(id) && j.work == Work::Backup).collect())
    }

    fn backup_view(&self, id: i64) -> Result<BackupView, String> {
        // First the job and whether dates are going: when that is over, everything that came of it is written down.
        let tidying = self.backups.tidying.lock().unwrap().contains(&id);
        let job = self.jobs_of(id)?.pop().map(|j| self.view_of(j)).transpose()?;
        let b = self.store.backup(id)?;
        let folder = b.folder.now();
        let next = self.due(&b);
        let disks = &b.folder.volume.disks;
        Ok(BackupView {
            id: b.id,
            sources: (b.roots.iter())
                .map(|r| {
                    let now = r.from.now();
                    let here = now.as_ref().is_some_and(|p| platform::look(p).is_ok());
                    SourceView { name: r.name.clone(), path: now.unwrap_or_else(|| r.from.shown()), here }
                })
                .collect(),
            drive: b.folder.drive(),
            here: folder.is_some(),
            same_disk: b.roots.iter().any(|r| {
                r.from.volume.id == b.folder.volume.id || r.from.volume.disks.iter().any(|d| disks.contains(d))
            }),
            free: folder.as_ref().and_then(|f| platform::free_space(f).ok()),
            folder: folder.unwrap_or_else(|| b.folder.shown()),
            name: b.name,
            wishes: b.wishes,
            created: b.created,
            tried: b.tried,
            done: b.done,
            problem: b.problem,
            dates: b.dates,
            next,
            job,
            tidying,
        })
    }

    pub(super) fn tell_backup(&self, id: i64) {
        if let Ok(b) = self.backup_view(id) {
            self.tell(&Happened::Backup { backup: Box::new(b) });
        }
    }

    /// Reads again which dates are on the drive.
    fn backup_look(&self, id: i64) -> Result<BackupView, String> {
        let mut b = self.store.backup(id)?;
        if self.is_free(id).is_ok()
            && self.jobs_of(id)?.iter().all(|j| !j.state.is_at_work())
            && let Some(folder) = b.folder.now()
        {
            let dates = self.dates_of(&folder)?;
            if dates != b.dates {
                b.dates = dates;
                self.store.save_backup(&b)?;
                self.tell_backup(id);
            }
        }
        self.backup_view(id)
    }

    fn dates_of(&self, folder: &Path) -> Result<Vec<Date>, String> {
        let shelf = Shelf::at(folder);
        let bad = |e: std::io::Error| format!("{}: {e}", folder.display());
        let pinned = shelf.about().map_err(bad)?.map(|a| a.pinned).unwrap_or_default();
        Ok(shelf.dates().map_err(bad)?.iter().map(|h| seen_as(h, &pinned)).collect())
    }

    // Making and changing one

    /// The folders that are backed up, with the names that they have in every date.
    fn backup_roots(&self, sources: &[PathBuf], folder: &Path, old: &[Root]) -> Result<Vec<Root>, String> {
        for source in sources {
            if inside(folder, source) {
                return Err(format!("The backup cannot be inside of {}, which is backed up.", source.display()));
            }
            if inside(source, folder) {
                return Err(format!("{} is in the backup itself.", source.display()));
            }
        }
        let known = |source: &PathBuf| old.iter().find(|r| r.from.now().unwrap_or(r.from.shown()) == *source).cloned();
        let mut roots: Vec<Root> = sources.iter().filter_map(known).collect();
        let new: Vec<PathBuf> = sources.iter().filter(|s| known(s).is_none()).cloned().collect();
        if !new.is_empty() {
            for root in self.check(Work::Backup, &new, folder)?.0 {
                let mut name = root.name.clone();
                for n in 2.. {
                    if !roots.iter().any(|r| r.name.eq_ignore_ascii_case(&name)) {
                        break;
                    }
                    name = format!("{} ({n})", root.name);
                }
                roots.push(Root { name, ..root });
            }
        }
        if roots.is_empty() { Err("Choose what to back up first.".into()) } else { Ok(roots) }
    }

    fn backup_new(&self, new: NewBackup) -> Result<BackupView, String> {
        let whole = |p: &Path| std::path::absolute(platform::plain(p)).map_err(|e| format!("{}: {e}", p.display()));
        if new.sources.is_empty() {
            return Err("Choose what to back up first.".into());
        }
        if new.target.as_os_str().is_empty() {
            return Err("Choose where the backup goes first.".into());
        }
        let sources = new.sources.iter().map(|s| whole(s)).collect::<Result<Vec<_>, _>>()?;
        let mut name = new.name.trim().trim_end_matches('.').to_string();
        if name.is_empty() {
            name = match (sources.as_slice(), platform::computer()) {
                ([one], _) if one.file_name().is_some() => {
                    one.file_name().unwrap_or_default().to_string_lossy().into_owned()
                }
                (_, computer) if !computer.is_empty() => format!("Backup of {computer}"),
                _ => "Backup".into(),
            };
        }
        if name.contains(['<', '>', ':', '"', '/', '\\', '|', '?', '*']) || name.chars().any(char::is_control) {
            return Err("A name cannot have these letters: < > : \" / \\ | ? *".into());
        }
        let folder = whole(&new.target)?.join(&name);
        let shelf = Shelf::at(&folder);
        if shelf.about().is_ok_and(|a| a.is_some()) {
            return Err(format!("There is a backup in {} already. Open it, or choose another name.", folder.display()));
        }
        if std::fs::read_dir(platform::long(&folder)).is_ok_and(|mut l| l.next().is_some()) {
            return Err(format!("{} is there already and is not empty. Choose another name.", folder.display()));
        }
        let place =
            Place::of(&folder).map_err(|_| format!("The drive of {} is not connected.", new.target.display()))?;
        let roots = self.backup_roots(&sources, &folder, &[])?;
        let b = Backup {
            id: 0,
            token: self.store.token()?,
            name,
            roots,
            folder: place,
            wishes: new.wishes,
            created: crate::store::now(),
            tried: None,
            done: None,
            problem: String::new(),
            dates: Vec::new(),
        };
        let id = self.store.add_backup(&b)?;
        self.backup_now(id)
    }

    /// A backup that is on a drive already: from another computer, or from before Windows was installed anew.
    fn backup_open(&self, folder: &Path) -> Result<BackupView, String> {
        let folder = std::path::absolute(platform::plain(folder)).map_err(|e| e.to_string())?;
        let about = |f: &Path| Shelf::at(f).about().ok().flatten().map(|a| (f.to_path_buf(), a));
        let within = || {
            let list = std::fs::read_dir(platform::long(&folder)).into_iter().flatten().flatten();
            list.filter_map(|e| about(&folder.join(e.file_name()))).collect::<Vec<_>>()
        };
        let mut found: Vec<(PathBuf, About)> = folder.ancestors().take(3).find_map(about).into_iter().collect();
        if found.is_empty() {
            found = within();
        }
        let (folder, about) = match found.len() {
            0 => return Err(format!("There is no backup of Kaeru in {}.", folder.display())),
            1 => found.remove(0),
            _ => {
                let names: Vec<&str> = found.iter().map(|(_, a)| a.name.as_str()).collect();
                return Err(format!(
                    "There are several backups in this folder. Choose one of them: {}.",
                    names.join(", ")
                ));
            }
        };
        let place = Place::of(&folder).map_err(|e| e.to_string())?;
        if let Some(mut known) = self.store.backups()?.into_iter().find(|b| b.token == about.token) {
            if known.folder.now().is_none_or(|now| now != folder) {
                // The drive or the folder is another one now.
                known.folder = place;
                self.store.save_backup(&known)?;
            }
            return self.backup_look(known.id);
        }
        // Here it can go on, if this is the computer that it is of. Otherwise it is only for taking something out.
        let here = about.computer.eq_ignore_ascii_case(&platform::computer())
            && about.sources.iter().all(|s| platform::look(&s.path).is_ok());
        let root = |s: &Source| Some(Root { from: Place::of(&s.path).ok()?, name: s.name.clone() });
        let roots = if here { about.sources.iter().filter_map(root).collect() } else { Vec::new() };
        let b = Backup {
            id: 0,
            token: about.token,
            name: about.name,
            roots,
            folder: place,
            // Nothing begins by itself in a backup that was only opened.
            wishes: Wishes { every: 0, ..Wishes::default() },
            created: about.made,
            tried: None,
            done: None,
            problem: String::new(),
            dates: self.dates_of(&folder)?,
        };
        let id = self.store.add_backup(&b)?;
        self.tell_backup(id);
        self.backup_view(id)
    }

    fn backup_set(&self, id: i64, args: &Value) -> Result<BackupView, String> {
        let mut b = self.store.backup(id)?;
        if let Some(name) = given::<Option<String>>(args, "name")?.filter(|n| !n.trim().is_empty()) {
            b.name = name.trim().into();
        }
        if let Some(new) = args.get("wishes").and_then(Value::as_object) {
            let mut all = value(&b.wishes)?;
            all.as_object_mut().ok_or("no wishes")?.extend(new.clone());
            b.wishes = serde_json::from_value(all).map_err(|e| e.to_string())?;
            // Once a minute is often enough for anybody, and a year is by hand.
            b.wishes.every = b.wishes.every.min(527_040);
        }
        if let Some(sources) = given::<Option<Vec<PathBuf>>>(args, "sources")? {
            self.is_free(id)?;
            if self.at_work(id)?.is_some() {
                return Err("Wait until this backup is done, or cancel it. Then choose other folders.".into());
            }
            let folder = b.folder.now().unwrap_or_else(|| b.folder.shown());
            b.roots = self.backup_roots(&sources, &folder, &b.roots)?;
        }
        self.store.save_backup(&b)?;
        self.tell_backup(id);
        self.wake();
        self.backup_view(id)
    }

    fn backup_forget(&self, id: i64) -> Answer {
        self.is_free(id)?;
        if self.at_work(id)?.is_some() {
            return Err("Cancel this backup first.".into());
        }
        for job in self.jobs_of(id)? {
            self.forget(job.id)?;
        }
        self.store.forget_backup(id)?;
        self.tell(&Happened::BackupGone { id });
        Ok(Value::Null)
    }

    /// Writes down what a check has found damaged, so that the next run copies it again.
    pub(super) fn learn(&self, check: &Check) {
        let Question::Backup { folder, date } = check.view().question else { return };
        let bad: HashSet<String> = [Kind::Wrong, Kind::Unread, Kind::Missing]
            .into_iter()
            .flat_map(|kind| check.found(Some(kind), 0, usize::MAX))
            .map(|f| f.name.to_lowercase())
            .collect();
        if bad.is_empty() {
            return;
        }
        let shelf = Shelf::at(&folder);
        let note = || -> std::io::Result<()> {
            let (_, entries) = shelf.read(&date)?;
            let Some(mut about) = shelf.about()? else { return Ok(()) };
            let sums = entries.iter().filter(|e| bad.contains(&e.path.to_lowercase())).filter_map(|e| e.sum);
            about.damaged.extend(sums.map(|s| check::hex(&s)));
            about.damaged.sort();
            about.damaged.dedup();
            shelf.set_about(&about)
        };
        if let Err(e) = note() {
            eprintln!("what is damaged in {} could not be noted: {e}", folder.display());
        }
    }

    // Making a new date

    fn at_work(&self, id: i64) -> Result<Option<Job>, String> {
        Ok(self.jobs_of(id)?.into_iter().find(|j| !j.state.is_over()))
    }

    fn is_free(&self, id: i64) -> Result<(), String> {
        if self.backups.tidying.lock().unwrap().contains(&id) {
            return Err("Old dates of this backup are being removed. Try again in a moment.".into());
        }
        Ok(())
    }

    pub(super) fn backup_now(&self, id: i64) -> Result<BackupView, String> {
        let mut b = self.store.backup(id)?;
        self.is_free(id)?;
        if b.roots.is_empty() {
            return Err("Choose first which folders of this computer it is for.".into());
        }
        if let Some(job) = self.at_work(id)? {
            if job.state == State::Paused {
                self.resume(job.id)?;
            }
            return self.backup_view(id);
        }
        for job in self.jobs_of(id)? {
            self.forget(job.id)?;
        }
        let place = b.folder.now().and_then(|f| Place::of(&f).ok()).unwrap_or(b.folder.clone());
        let target = Place { rest: place.rest.join(crate::shelf::OWN).join("new"), volume: place.volume };
        let mut leave_out = b.wishes.leave_out.clone();
        // Its own notes change with every run.
        leave_out.push(self.data.to_string_lossy().into_owned());
        let plan = Plan { token: b.token.clone(), name: b.name.clone(), leave_out, ..Plan::default() };
        let options =
            Options { if_exists: IfExists::Replace, verify: true, limit: b.wishes.limit, online: b.wishes.online };
        let new = NewJob { work: Work::Backup, sources: Vec::new(), target: target.shown(), options };
        let job = self.store.add_job(&new, &b.roots, &target, Some((id, &plan)))?;
        b.tried = Some(crate::store::now());
        self.store.save_backup(&b)?;
        self.wake();
        self.tell_job(job);
        self.tell_backup(id);
        self.backup_view(id)
    }

    /// When it comes by itself.
    fn due(&self, b: &Backup) -> Option<i64> {
        let every = i64::from(b.wishes.every) * MINUTE;
        (every > 0 && !b.roots.is_empty()).then(|| b.tried.map_or(b.created, |t| t + every))
    }

    /// Backups come by themselves, so somebody has to stay for them.
    pub fn has_timetable(&self) -> bool {
        self.store.backups().is_ok_and(|all| all.iter().any(|b| self.due(b).is_some()))
    }

    /// Starts every backup that is due and possible. How long until somebody has to look again.
    pub(super) fn start_backups(&self) -> Result<Option<Duration>, String> {
        let now = crate::store::now();
        let mut soonest: Option<i64> = None;
        for b in self.store.backups()? {
            let Some(due) = self.due(&b) else { continue };
            // A clock that was wrong must not stop backups for years.
            let due = if due - now > i64::from(b.wishes.every) * MINUTE { now } else { due };
            let mut wait = due - now;
            if wait <= 0 {
                if self.at_work(b.id)?.is_some() {
                    continue;
                }
                let last = self.backups.in_vain.lock().unwrap().get(&b.id).copied().unwrap_or(0);
                wait = last + PATIENCE - now;
                if wait <= 0 || wait > PATIENCE {
                    let here = b.folder.now().is_some() && b.roots.iter().all(|r| r.from.now().is_some());
                    if here && self.backup_now(b.id).is_ok() {
                        self.backups.in_vain.lock().unwrap().remove(&b.id);
                        continue;
                    }
                    self.backups.in_vain.lock().unwrap().insert(b.id, now);
                    wait = PATIENCE;
                }
            }
            soonest = Some(soonest.map_or(wait, |s| s.min(wait)));
        }
        Ok(soonest.map(|ms| Duration::from_millis(ms.max(0) as u64).min(NAP)))
    }

    /// A run is over. Old dates go now, and not a moment before the new one is safe.
    pub(super) fn after_backup(&self, id: i64, live: &Live) {
        let Ok(b) = self.store.backup(id) else { return };
        let Some(folder) = b.folder.now() else { return };
        *live.now.lock().unwrap() =
            Some(Now { name: String::new(), size: 0, at: 0, phase: crate::run::Phase::Arranging });
        if let Err(e) = self.tidy(&b, &folder, &|| !live.control.stopped() && !self.ending.load(Ordering::Relaxed)) {
            eprintln!("old dates of {}: {e}", b.name);
        }
    }

    /// Whether somebody takes something out of this backup or reads it right now.
    fn is_read(&self, b: &Backup, folder: &Path) -> Result<bool, String> {
        let restores =
            self.store.jobs()?.iter().any(|j| j.backup == Some(b.id) && j.work == Work::Restore && !j.state.is_over());
        let checks = self.checks().iter().any(|c| {
            !c.check.state().is_over()
                && matches!(c.check.view().question, Question::Backup { folder: f, .. } if f == *folder)
        });
        Ok(restores || checks)
    }

    fn tidy(&self, b: &Backup, folder: &Path, go_on: &dyn Fn() -> bool) -> Result<(), String> {
        let shelf = Shelf::at(folder);
        let bad = |e: std::io::Error| e.to_string();
        let pinned = shelf.about().map_err(bad)?.map(|a| a.pinned).unwrap_or_default();
        let dates = shelf.dates().map_err(bad)?;
        if self.is_read(b, folder)? {
            return Ok(());
        }
        // A pinned date is not one of those that are counted.
        let counted: Vec<&Head> = dates.iter().filter(|d| !pinned.contains(&d.date)).collect();
        let times: Vec<platform::Local> = counted.iter().map(|d| platform::local(d.at)).collect();
        let stays = b.wishes.keep.stays(&times);
        let going: Vec<String> =
            counted.iter().zip(stays).filter(|(_, stays)| !stays).map(|(d, _)| d.date.clone()).collect();
        // The newest of all stays, whatever the rules say.
        let going: Vec<String> =
            going.into_iter().filter(|g| dates.first().is_none_or(|first| first.date != *g)).collect();
        self.shut(b.id);
        shelf.remove(&dates, &going, go_on).map_err(bad)
    }

    /// Nobody looks into it any more: what was read of it may be another one now.
    fn shut(&self, id: i64) {
        let mut open = self.backups.open.lock().unwrap();
        if open.as_ref().is_some_and(|(of, ..)| *of == id) {
            *open = None;
        }
    }

    /// Writes down how a run ended. True: nobody needs its job any more.
    pub(super) fn backup_ended(&self, id: i64, end: &End, cancelled: bool) -> Result<bool, String> {
        let mut b = self.store.backup(id)?;
        if let Some(folder) = b.folder.now()
            && let Ok(dates) = self.dates_of(&folder)
        {
            b.dates = dates;
        }
        let fine = matches!(end, End::Done | End::Problems);
        if fine && !cancelled {
            (b.done, b.problem) = (Some(crate::store::now()), String::new());
        }
        if let End::Broken(why) = end {
            b.problem = why.clone();
        }
        if !matches!(end, End::Stopped) || cancelled {
            b.tried = Some(crate::store::now());
        }
        self.store.save_backup(&b)?;
        Ok(cancelled || matches!(end, End::Done))
    }

    // Dates

    fn backup_pin(&self, id: i64, date: &str, on: bool) -> Result<BackupView, String> {
        let mut b = self.store.backup(id)?;
        let folder = b.folder.now().ok_or_else(|| format!("{} is not connected.", b.folder.drive()))?;
        let shelf = Shelf::at(&folder);
        let mut about = shelf.about().map_err(|e| e.to_string())?.ok_or("There is no backup any more.")?;
        about.pinned.retain(|d| d != date);
        if on {
            about.pinned.push(date.into());
        }
        shelf.set_about(&about).map_err(|e| e.to_string())?;
        b.dates = self.dates_of(&folder)?;
        self.store.save_backup(&b)?;
        self.tell_backup(id);
        self.backup_view(id)
    }

    /// Removes these dates because somebody asked for it. That can take a while, so nobody waits for it.
    fn backup_remove(&self, id: i64, dates: Vec<String>) -> Answer {
        let b = self.store.backup(id)?;
        self.is_free(id)?;
        if self.at_work(id)?.is_some() {
            return Err("Wait until this backup is done, or cancel it.".into());
        }
        let folder = b.folder.now().ok_or_else(|| format!("{} is not connected.", b.folder.drive()))?;
        if self.is_read(&b, &folder)? {
            return Err(
                "Something is being restored from this backup, or it is being checked. Wait for that, or cancel it."
                    .into(),
            );
        }
        let shelf = Shelf::at(&folder);
        let bad = |e: std::io::Error| e.to_string();
        shelf.settle().map_err(bad)?;
        let all = shelf.dates().map_err(bad)?;
        if let Some(none) = dates.iter().find(|d| !all.iter().any(|h| h.date == **d)) {
            return Err(format!("There is no date \"{none}\" in this backup."));
        }
        self.shut(id);
        let me = self.me.upgrade().ok_or("Kaeru ends.")?;
        self.backups.tidying.lock().unwrap().insert(id);
        self.tell_backup(id);
        let work = move || {
            let end = shelf.remove(&all, &dates, &|| !me.ending.load(Ordering::Relaxed));
            if let Ok(mut b) = me.store.backup(id) {
                b.dates = me.dates_of(&shelf.folder).unwrap_or(b.dates);
                b.problem = end.err().map_or(String::new(), |e| format!("Old dates could not be removed: {e}"));
                let _ = me.store.save_backup(&b);
            }
            // Only now, so that nobody sees that it is over and still the old list.
            me.backups.tidying.lock().unwrap().remove(&id);
            me.tell_backup(id);
            me.wake();
        };
        std::thread::Builder::new().name("tidy".into()).spawn(work).map_err(|e| e.to_string())?;
        Ok(Value::Null)
    }

    pub(super) fn tidies(&self) -> bool {
        !self.backups.tidying.lock().unwrap().is_empty()
    }

    /// What was in the backup at that date. The last one that was read stays open.
    fn opened(&self, b: &Backup, date: &str) -> Result<Arc<Base>, String> {
        if let Some((id, of, base)) = &*self.backups.open.lock().unwrap()
            && (*id, of.as_str()) == (b.id, date)
        {
            return Ok(base.clone());
        }
        let folder = b.folder.now().ok_or_else(|| format!("{} is not connected.", b.folder.drive()))?;
        let (head, entries) = Shelf::at(&folder).read(date).map_err(|e| format!("{date}: {e}"))?;
        let base = Arc::new(Base::new(head, entries));
        *self.backups.open.lock().unwrap() = Some((b.id, date.into(), base.clone()));
        Ok(base)
    }

    fn backup_browse(&self, id: i64, date: &str, path: &str, search: &str, (from, most): (usize, usize)) -> Answer {
        let base = self.opened(&self.store.backup(id)?, date)?;
        let search = search.trim().to_lowercase();
        let start = if path.is_empty() { String::new() } else { format!("{}\\", path.to_lowercase()) };
        let mut found: BTreeMap<(bool, String), Seen> = BTreeMap::new();
        for e in &base.entries {
            let low = e.path.to_lowercase();
            let Some(rest) = low.strip_prefix(&start).filter(|r| !r.is_empty()) else { continue };
            let below = rest.find('\\');
            if !search.is_empty() {
                if !low.rsplit('\\').next().is_some_and(|name| name.contains(&search)) {
                    continue;
                }
            } else if let Some(at) = below {
                // It counts for the folder that is seen here.
                let folder = e.path.get(..start.len() + at).unwrap_or(&e.path);
                let seen = found.entry((false, rest[..at].into())).or_default();
                if seen.path.is_empty() {
                    seen.path = folder.into();
                    seen.folder = true;
                }
                if e.sum.is_some() {
                    (seen.files, seen.size) = (seen.files + 1, seen.size + e.size);
                }
                continue;
            }
            let key = (!e.folder, if search.is_empty() { rest.into() } else { low.clone() });
            let seen = found.entry(key).or_default();
            (seen.path, seen.folder, seen.modified) = (e.path.clone(), e.folder, super::people(e.modified));
            (seen.text, seen.old) = (e.note.map(Note::explain), e.old.clone());
            if !e.folder {
                (seen.size, seen.missing) = (e.size, e.sum.is_none());
            }
        }
        let all = found.len();
        let list: Vec<Seen> = (found.into_values().skip(from).take(most))
            .map(|s| Seen { name: s.path.rsplit('\\').next().unwrap_or(&s.path).into(), ..s })
            .collect();
        Ok(json!({ "all": all, "entries": list }))
    }

    /// Where the bytes of these files are, for somebody who reads them there. For each path everything that is in it.
    fn backup_take(&self, id: i64, date: &str, paths: &[String]) -> Answer {
        const MOST: usize = 50_000;
        let b = self.store.backup(id)?;
        let base = self.opened(&b, date)?;
        let folder = b.folder.now().ok_or_else(|| format!("{} is not connected.", b.folder.drive()))?;
        let shelf = Shelf::at(&folder);
        let (mut all, mut count) = (Vec::new(), 0);
        for path in paths {
            let one = if path.is_empty() { vec![] } else { vec![path.clone()] };
            let entries: Vec<Value> = (base.below(&one).take(MOST + 1 - count))
                .map(|e| {
                    let place = e.is_there().then(|| shelf.place(date, e)).filter(|_| !e.folder);
                    let sum = e.sum.map(|s| blake3::Hash::from_bytes(s).to_string());
                    json!({ "path": e.path, "folder": e.folder, "modified": super::people(e.modified), "place": place, "sum": sum })
                })
                .collect();
            count += entries.len();
            if entries.is_empty() {
                return Err(format!("{path} is not in the backup of {date}."));
            }
            if count > MOST {
                return Err("These are too many files at once. Choose a smaller folder.".into());
            }
            all.push(entries);
        }
        Ok(json!({ "folder": folder, "all": all }))
    }

    // Taking something out

    fn backup_restore(&self, args: &Value) -> Result<Vec<View>, String> {
        let (id, date): (i64, String) = (given(args, "id")?, given(args, "date")?);
        let paths: Vec<String> = given::<Option<Vec<String>>>(args, "paths")?.unwrap_or_default();
        let target: Option<PathBuf> = given(args, "target")?;
        let how: Option<IfExists> = given(args, "if_exists")?;
        let b = self.store.backup(id)?;
        self.is_free(id)?;
        let base = self.opened(&b, &date)?;
        let folder = b.folder.now().ok_or_else(|| format!("{} is not connected.", b.folder.drive()))?;
        Shelf::at(&folder).settle().map_err(|e| e.to_string())?;
        let from = Place::of(&folder).map_err(|e| e.to_string())?;
        let mut paths: Vec<String> =
            if paths.is_empty() { base.within("").iter().map(|e| e.path.clone()).collect() } else { paths };
        for path in &mut paths {
            // As the list writes it.
            let (_, entry) = base.find(path).ok_or_else(|| format!("{path} is not in the backup of {date}."))?;
            path.clone_from(&entry.path);
        }
        // What lies in another one of them comes along with that.
        let all = paths.clone();
        paths.retain(|p| !all.iter().any(|a| a != p && inside(Path::new(p), Path::new(a))));
        paths.dedup();

        // Where each of them goes, and under which name.
        let mut trips: Vec<(PathBuf, Vec<(String, String)>)> = Vec::new();
        let last = |p: &str| p.rsplit('\\').next().unwrap_or(p).to_string();
        if let Some(target) = target {
            let target = std::path::absolute(platform::plain(&target)).map_err(|e| e.to_string())?;
            if inside(&target, &folder) {
                return Err("Choose a folder outside of the backup.".into());
            }
            let mut names: Vec<(String, String)> = Vec::new();
            for path in paths {
                let (plain, mut name) = (last(&path), last(&path));
                for n in 2.. {
                    if !names.iter().any(|(_, taken)| taken.eq_ignore_ascii_case(&name)) {
                        break;
                    }
                    name = match plain.rsplit_once('.') {
                        Some((stem, end)) if !stem.is_empty() => format!("{stem} ({n}).{end}"),
                        _ => format!("{plain} ({n})"),
                    };
                }
                names.push((path, name));
            }
            trips.push((target, names));
        } else {
            let mut queue = paths;
            while let Some(path) = queue.pop() {
                let of = path.split('\\').next().unwrap_or_default().to_string();
                let now = b.roots.iter().find(|r| r.name == of).and_then(|r| r.from.now());
                let then = base.head.sources.iter().find(|s| s.name == of).map(|s| s.path.clone());
                let root = now.or(then).ok_or_else(|| format!("Nobody knows where {of} was. Choose a folder."))?;
                let place = root.join(path[of.len()..].trim_start_matches('\\'));
                match (place.parent(), place.file_name()) {
                    (Some(parent), Some(name)) => {
                        let one = (path, name.to_string_lossy().into_owned());
                        match trips.iter_mut().find(|t| t.0 == parent) {
                            Some(trip) => trip.1.push(one),
                            None => trips.push((parent.into(), vec![one])),
                        }
                    }
                    // A whole drive: everything that was on it goes there by itself.
                    _ => queue.extend(base.within(&path).iter().map(|e| e.path.clone())),
                }
            }
        }
        let mut out = Vec::new();
        for (target, list) in trips {
            let to = Place::of(&target).map_err(|_| format!("The drive of {} is not connected.", target.display()))?;
            let (paths, names): (Vec<String>, Vec<String>) = list.into_iter().unzip();
            let roots: Vec<Root> = names.into_iter().map(|name| Root { from: from.clone(), name }).collect();
            let options = Options { if_exists: how.unwrap_or(IfExists::Ask), verify: true, ..Options::default() };
            let new = NewJob { work: Work::Restore, sources: Vec::new(), target, options };
            let (token, name) = (b.token.clone(), b.name.clone());
            let plan = Plan { token, name, date: date.clone(), paths, ..Plan::default() };
            let job = self.store.add_job(&new, &roots, &to, Some((id, &plan)))?;
            self.tell_job(job);
            out.push(self.view(job)?);
        }
        self.wake();
        Ok(out)
    }

    // How long it will take

    fn estimate_new(&self, args: &Value) -> Result<crate::estimate::View, String> {
        let id: Option<i64> = given(args, "id")?;
        let mut own = 0;
        let mut asked: Asked = match id {
            Some(id) => {
                let b = self.store.backup(id)?;
                own = b.wishes.limit;
                let folder = b.folder.now().ok_or_else(|| format!("{} is not connected.", b.folder.drive()))?;
                Asked {
                    sources: b.roots.iter().map(|r| r.from.now().unwrap_or_else(|| r.from.shown())).collect(),
                    names: b.roots.iter().map(|r| r.name.clone()).collect(),
                    target: folder.clone(),
                    leave_out: b.wishes.leave_out,
                    online: b.wishes.online,
                    backup: Some(folder),
                }
            }
            None => serde_json::from_value(args.clone()).map_err(|e| e.to_string())?,
        };
        asked.leave_out.push(self.data.to_string_lossy().into_owned());
        let places: Vec<Place> =
            asked.sources.iter().chain([&asked.target]).filter_map(|p| Place::of(p).ok()).collect();
        let limit = self.slowest(places.iter().map(|p| &p.volume), own);
        let estimate = Arc::new(Estimate::new(self.next_check.fetch_add(1, Ordering::Relaxed), asked, limit)?);
        let (me, one) = (self.me.upgrade().ok_or("Kaeru ends.")?, estimate.clone());
        let work = move || {
            one.run();
            if me.backups.estimate.lock().unwrap().as_ref().is_some_and(|e| e.id == one.id) {
                me.tell(&Happened::Estimate { estimate: Box::new(one.view()) });
            }
            me.wake();
        };
        let mut last = self.backups.estimate.lock().unwrap();
        if let Some(old) = last.take() {
            old.stop();
        }
        std::thread::Builder::new().name("estimate".into()).spawn(work).map_err(|e| e.to_string())?;
        *last = Some(estimate.clone());
        drop(last);
        self.wake();
        Ok(estimate.view())
    }

    /// One that is still at work.
    pub(super) fn estimating(&self) -> Option<Arc<Estimate>> {
        self.backups.estimate.lock().unwrap().clone().filter(|e| !e.is_over())
    }
}
