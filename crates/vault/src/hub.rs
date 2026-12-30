//! Knows the vaults of this computer, opens and locks them, and does what the window and the command line ask for.
//!
//! The keys of a vault are only in memory, and only while it is open. It locks by itself when nobody uses it for a while, when the
//! screen is locked, and when Kaeru or the computer ends. While a program has a file of it open, it waits for that program.

use crate::lent::{self, End, Lent};
use crate::moves::{self, Came, Show, Taken, names_in};
use crate::tree::{self, Kind, Trouble, Vault, is_name, is_vault, join, split};
use crate::{hex, locked};
use engine::place::Place;
use engine::speed::Speed;
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, String>;

/// Shorter ones are found by trying.
const SHORTEST: usize = 8;
/// So often it is looked whether something was saved in a copy, and whether a vault should lock.
const TICK: Duration = Duration::from_secs(1);
/// What did not work is tried again after this.
const REST: Duration = Duration::from_secs(20);
/// So much of a file is given at once.
const MOST: usize = 4 << 20;
/// A search does not take longer.
const SEARCH: Duration = Duration::from_secs(5);

pub struct Setup {
    pub data: PathBuf,
    /// Hears when the screen is locked and when the computer ends.
    pub moments: bool,
}

/// A vault that this computer knows. There is nothing secret in it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
struct Known {
    id: String,
    name: String,
    place: Place,
    added: i64,
    /// Locks when the screen is locked.
    lock: bool,
    /// Locks after so many minutes in which nobody used it. 0: never.
    idle: u32,
}

struct Open {
    vault: Vault,
    used: Mutex<Instant>,
    /// It should be locked, and waits for a program or for something that is being done.
    closing: AtomicBool,
    lent: Mutex<Vec<Lent>>,
    /// The same for others, so that nobody waits while a large file goes in.
    shown: Mutex<Vec<Value>>,
    /// Goes up when something in it has changed.
    turn: AtomicU64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
enum What {
    Add,
    Take,
    Remove,
}

struct Work {
    what: What,
    show: Show,
    began: i64,
    speed: Mutex<Speed>,
    thread: Mutex<Option<JoinHandle<()>>>,
}

struct Inner {
    setup: Setup,
    known: Mutex<Vec<Known>>,
    open: Mutex<HashMap<String, Arc<Open>>>,
    works: Mutex<HashMap<String, Arc<Work>>>,
    /// How the last thing ended that was done.
    came: Mutex<HashMap<String, Value>>,
    /// Changed copies from before a crash, until their vault is opened.
    left: Mutex<Vec<Lent>>,
    end: AtomicBool,
    bell: (Mutex<bool>, Condvar),
    listeners: Mutex<Vec<Sender<Value>>>,
}

pub struct Hub {
    inner: Arc<Inner>,
    keeper: Mutex<Option<JoinHandle<()>>>,
    #[cfg(windows)]
    moments: Mutex<Option<platform::Moments>>,
}

fn given<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("\"{name}\" is not right: {e}"))
}

/// The commands that belong here.
pub fn knows(what: &str) -> bool {
    what == "vault" || what.starts_with("vault_")
}

fn say(e: impl std::fmt::Display) -> String {
    e.to_string()
}

fn is_long_enough(password: &str) -> Result<()> {
    if password.chars().count() >= SHORTEST {
        Ok(())
    } else {
        Err(format!("The password needs {SHORTEST} letters or more."))
    }
}

/// Milliseconds since 1970, from the steps of the file system.
fn people(ticks: u64) -> i64 {
    (ticks / 10_000) as i64 - 11_644_473_600_000
}

fn whole(path: &Path) -> Result<PathBuf> {
    std::path::absolute(platform::plain(path)).map_err(|e| format!("{}: {e}", path.display()))
}

fn inside(inner: &Path, outer: &Path) -> bool {
    let small = |p: &Path| {
        let text = p.to_string_lossy().replace('\\', "/").trim_end_matches('/').to_string();
        if platform::TWO_CASES { text } else { text.to_lowercase() }
    };
    let (inner, outer) = (small(inner), small(outer));
    inner == outer || inner.starts_with(&format!("{outer}/"))
}

impl Known {
    fn path(&self) -> PathBuf {
        self.place.now().unwrap_or_else(|| self.place.shown())
    }
}

impl Hub {
    pub fn open(setup: Setup) -> Result<Hub> {
        std::fs::create_dir_all(&setup.data).map_err(|e| format!("{}: {e}", setup.data.display()))?;
        let list = setup.data.join("vaults.json");
        let known = match std::fs::read(&list) {
            Ok(text) => serde_json::from_slice(&text).map_err(|e| format!("{}: {e}", list.display()))?,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Vec::new(),
            Err(e) => return Err(format!("{}: {e}", list.display())),
        };
        let left = lent::left(&setup.data);
        let inner = Arc::new(Inner {
            setup,
            known: Mutex::new(known),
            open: Mutex::default(),
            works: Mutex::default(),
            came: Mutex::default(),
            left: Mutex::new(left),
            end: AtomicBool::new(false),
            bell: Default::default(),
            listeners: Mutex::default(),
        });
        let me = inner.clone();
        let keeper = std::thread::Builder::new().name("vault".into()).spawn(move || me.keep()).map_err(say)?;
        Ok(Hub {
            inner,
            keeper: Mutex::new(Some(keeper)),
            #[cfg(windows)]
            moments: Mutex::default(),
        })
    }

    pub fn listen(&self) -> Receiver<Value> {
        let (tell, hear) = channel();
        locked(&self.inner.listeners).push(tell);
        hear
    }

    /// An open vault has to be locked by somebody.
    pub fn is_on(&self) -> bool {
        !locked(&self.inner.open).is_empty() || !locked(&self.inner.works).is_empty()
    }

    /// Locks everything. A copy that a program still has open stays, and is looked at when Kaeru begins again.
    pub fn close(&self) {
        let i = &self.inner;
        i.end.store(true, Ordering::SeqCst);
        i.wake();
        if let Some(keeper) = locked(&self.keeper).take() {
            let _ = keeper.join();
        }
        i.lock_all();
    }

    /// Nobody sits here any more. Those that should be locked then are locked, as soon as no program needs them.
    pub fn screen_locked(&self) {
        self.inner.screen_locked();
    }

    /// From the first open vault on it is heard when nobody sits here any more.
    fn hear_moments(&self) {
        #[cfg(windows)]
        if self.inner.setup.moments {
            let mut moments = locked(&self.moments);
            if moments.is_none() {
                let me = self.inner.clone();
                let hear = move |moment| match moment {
                    platform::Moment::Locked => me.screen_locked(),
                    // Windows waits a few seconds.
                    platform::Moment::Ends => me.lock_all(),
                    platform::Moment::Idle => {}
                };
                *moments = platform::Moments::start(None, hear).inspect_err(|e| eprintln!("moments: {e}")).ok();
            }
        }
    }

    pub fn call(&self, what: &str, args: &Value) -> Result<Value> {
        let i = &self.inner;
        let id = || given::<String>(args, "id");
        let text = |name: &str| given::<String>(args, name);
        let view = |id: &str| i.view(&i.one(id)?);
        match what {
            "vault" => Ok(Value::Array(locked(&i.known).clone().iter().map(|k| i.view(k)).collect::<Result<_>>()?)),
            "vault_view" => view(&id()?),
            "vault_new" => {
                self.hear_moments();
                view(&i.new_one(args)?)
            }
            "vault_open" => view(&i.open_one(args)?),
            "vault_unlock" => {
                self.hear_moments();
                i.unlock(&id()?, &text("password")?)?;
                view(&id()?)
            }
            "vault_lock" => {
                i.lock(&id()?)?;
                view(&id()?)
            }
            "vault_set" => {
                i.set(&id()?, args)?;
                view(&id()?)
            }
            "vault_forget" => {
                i.forget(&id()?)?;
                Ok(Value::Null)
            }
            "vault_browse" => i.browse(&id()?, args),
            "vault_read" => i.read(&id()?, args),
            "vault_add" => i.add(&id()?, args),
            "vault_take" => i.take(&id()?, args),
            "vault_remove" => i.remove(&id()?, args),
            "vault_stop" => {
                if let Some(work) = locked(&i.works).get(&id()?) {
                    work.show.stop.store(true, Ordering::SeqCst);
                }
                view(&id()?)
            }
            "vault_folder" => {
                let (open, path) = (i.is_open(&id()?)?, text("path")?);
                i.is_free(&id()?)?;
                i.is_new_name(&open, &path, None)?;
                open.vault.make_folder(&path).map_err(say)?;
                i.turned(&id()?, &open);
                view(&id()?)
            }
            "vault_rename" => {
                i.rename(&id()?, &text("from")?, &text("to")?)?;
                view(&id()?)
            }
            "vault_lend" => i.lend(&id()?, &text("path")?),
            "vault_done" => {
                i.done(&id()?, &text("copy")?)?;
                view(&id()?)
            }
            "vault_password" => {
                i.password(&id()?, &text("old")?, &text("new")?)?;
                view(&id()?)
            }
            "vault_key" => i.recovery(&id()?, &text("password")?, given(args, "to")?),
            _ => Err(format!("\"{what}\" is not known.")),
        }
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.close();
    }
}

impl Inner {
    fn wake(&self) {
        *locked(&self.bell.0) = true;
        self.bell.1.notify_all();
    }

    fn tell(&self, event: &Value) {
        locked(&self.listeners).retain(|l| l.send(event.clone()).is_ok());
    }

    fn changed(&self, id: &str) {
        if let Ok(view) = self.one(id).and_then(|k| self.view(&k)) {
            self.tell(&json!({ "event": "vault", "vault": view }));
        }
    }

    /// Something in it is not as it was.
    fn turned(&self, id: &str, open: &Open) {
        open.turn.fetch_add(1, Ordering::SeqCst);
        self.changed(id);
    }

    fn one(&self, id: &str) -> Result<Known> {
        locked(&self.known).iter().find(|k| k.id == id).cloned().ok_or_else(|| "There is no such vault.".into())
    }

    /// Changes the list and writes it down. If that fails, nothing has changed.
    fn note<T>(&self, change: impl FnOnce(&mut Vec<Known>) -> T) -> Result<T> {
        let mut known = locked(&self.known);
        let mut new = known.clone();
        let out = change(&mut new);
        let (at, part) = (self.setup.data.join("vaults.json"), self.setup.data.join("vaults.json.new"));
        let write = || {
            let mut file = std::fs::File::create(&part)?;
            file.write_all(&serde_json::to_vec_pretty(&new)?)?;
            platform::settle(&file)?;
            drop(file);
            platform::publish(&part, &at, true)
        };
        write().map_err(|e| format!("{}: {e}", at.display()))?;
        *known = new;
        Ok(out)
    }

    fn view(&self, k: &Known) -> Result<Value> {
        let path = k.path();
        let work = locked(&self.works).get(&k.id).cloned();
        let open = locked(&self.open).get(&k.id).cloned();
        let left: Vec<String> =
            locked(&self.left).iter().filter(|l| l.vault() == k.id).map(|l| l.path().to_string()).collect();
        let state = match &open {
            None => "locked",
            Some(open) if open.closing.load(Ordering::SeqCst) => "closing",
            Some(_) => "open",
        };
        let idle = Duration::from_secs(u64::from(k.idle) * 60);
        let quiet = open.as_ref().filter(|_| k.idle > 0 && work.is_none());
        Ok(json!({
            "id": k.id,
            "name": k.name,
            "path": path,
            "drive": k.place.drive(),
            "here": is_vault(&path),
            "added": k.added,
            "wishes": { "lock": k.lock, "idle": k.idle },
            "state": state,
            "left_open": quiet.map(|o| idle.saturating_sub(locked(&o.used).elapsed()).as_secs()),
            "turn": open.as_ref().map(|o| o.turn.load(Ordering::SeqCst)),
            "copies": open.as_ref().map(|o| locked(&o.shown).clone()).unwrap_or_default(),
            "waiting": left,
            "work": work.map(|w| w.view()),
            "came": locked(&self.came).get(&k.id),
        }))
    }

    // Time

    fn keep(self: &Arc<Self>) {
        while !self.end.load(Ordering::SeqCst) {
            let all: Vec<(String, Arc<Open>)> =
                locked(&self.open).iter().map(|(id, o)| (id.clone(), o.clone())).collect();
            for (id, open) in &all {
                self.tend(id, open);
            }
            let working: Vec<String> = locked(&self.works).keys().cloned().collect();
            working.iter().for_each(|id| self.changed(id));
            let wait = match (working.is_empty(), all.is_empty()) {
                (false, _) => TICK / 2,
                (true, false) => TICK,
                (true, true) => Duration::from_secs(3600),
            };
            drop(all);
            let bell = self.bell.1.wait_timeout_while(locked(&self.bell.0), wait, |b| !*b);
            *bell.unwrap_or_else(std::sync::PoisonError::into_inner).0 = false;
        }
    }

    /// Takes over what was saved in the copies, and locks a vault whose time has come.
    fn tend(&self, id: &str, open: &Arc<Open>) {
        let Ok(known) = self.one(id) else { return };
        let mut news = false;
        for lent in locked(&open.lent).iter_mut().filter(|l| l.rests.is_none_or(|r| r < Instant::now())) {
            let (done, was) = (lent.look(&open.vault, false), lent.problem.clone());
            lent.problem = done.as_ref().err().map(say).unwrap_or_default();
            lent.rests = done.is_err().then(|| Instant::now() + REST);
            if done == Ok(true) {
                *locked(&open.used) = Instant::now();
                open.turn.fetch_add(1, Ordering::SeqCst);
            }
            news |= done == Ok(true) || was != lent.problem;
        }
        if news {
            open.show_copies();
            self.changed(id);
        }
        let busy = locked(&self.works).contains_key(id);
        if busy {
            *locked(&open.used) = Instant::now();
        }
        let quiet = locked(&open.used).elapsed();
        if known.idle > 0 && quiet >= Duration::from_secs(u64::from(known.idle) * 60) {
            open.closing.store(true, Ordering::SeqCst);
        }
        if open.closing.load(Ordering::SeqCst) {
            self.try_lock(id, open);
        }
    }

    fn screen_locked(&self) {
        let wanted: Vec<String> = locked(&self.known).iter().filter(|k| k.lock).map(|k| k.id.clone()).collect();
        for (_, open) in locked(&self.open).iter().filter(|(id, _)| wanted.contains(id)) {
            open.closing.store(true, Ordering::SeqCst);
        }
        self.wake();
    }

    /// Locks it if nobody works with it any more. While something is done, the end of that comes first.
    fn try_lock(&self, id: &str, open: &Arc<Open>) {
        if locked(&self.works).contains_key(id) {
            return;
        }
        let before = locked(&open.shown).clone();
        let mut lent = locked(&open.lent);
        lent.retain_mut(|l| match l.end(&open.vault) {
            Ok(End::Gone) => false,
            Ok(End::Held(by)) => {
                l.problem = String::new();
                l.held = Some(by);
                true
            }
            Err(e) => {
                l.problem = e.to_string();
                l.held = None;
                true
            }
        });
        let empty = lent.is_empty();
        drop(lent);
        open.show_copies();
        if empty {
            let mut all = locked(&self.open);
            // It may have been opened again meanwhile.
            if open.closing.load(Ordering::SeqCst) {
                all.remove(id);
            }
        }
        if empty || before != *locked(&open.shown) {
            self.changed(id);
        }
    }

    /// Now, whatever is going on.
    fn lock_all(&self) {
        let works: Vec<Arc<Work>> = locked(&self.works).values().cloned().collect();
        for work in &works {
            work.show.stop.store(true, Ordering::SeqCst);
        }
        for work in works {
            let thread = locked(&work.thread).take();
            if let Some(thread) = thread {
                let _ = thread.join();
            }
        }
        let all: Vec<(String, Arc<Open>)> = locked(&self.open).drain().collect();
        for (id, open) in all {
            for lent in locked(&open.lent).iter_mut() {
                let _ = lent.end(&open.vault);
            }
            self.changed(&id);
        }
    }

    // The list

    fn stranger(&self, path: &Path) -> Result<()> {
        if inside(path, &self.setup.data) {
            return Err("Kaeru keeps its own notes there. Choose another folder.".into());
        }
        let others: Vec<Known> = locked(&self.known).clone();
        match others.iter().find(|k| inside(path, &k.path())) {
            Some(k) => Err(format!("The vault \"{}\" is there already.", k.name)),
            None => Ok(()),
        }
    }

    fn enter(&self, path: &Path, name: Option<String>) -> Result<String> {
        let place = Place::of(path).map_err(|e| format!("{}: {e}", path.display()))?;
        let own = path.file_name().map(|n| n.to_string_lossy().into_owned());
        let name = name.map(|n| n.trim().to_string()).filter(|n| !n.is_empty()).or(own).unwrap_or("Vault".into());
        let id = hex(&platform::random(6));
        let known = Known { id: id.clone(), name, place, added: platform::now(), lock: true, idle: 15 };
        self.note(|all| all.push(known))?;
        Ok(id)
    }

    fn new_one(&self, args: &Value) -> Result<String> {
        let path = whole(&given::<PathBuf>(args, "path")?)?;
        let password: String = given(args, "password")?;
        is_long_enough(&password)?;
        self.stranger(&path)?;
        let was_there = platform::look(&path).is_ok();
        let vault = Vault::new(&path, &password).map_err(|e| {
            if !was_there {
                let _ = std::fs::remove_dir_all(platform::long(&path));
            }
            format!("{}: {e}", path.display())
        })?;
        let id = self.enter(&path, given(args, "name")?)?;
        self.opened(&id, vault);
        Ok(id)
    }

    fn open_one(&self, args: &Value) -> Result<String> {
        let mut path = whole(&given::<PathBuf>(args, "path")?)?;
        if path.is_file() {
            path = path.parent().map(Path::to_path_buf).unwrap_or(path);
        }
        let all = locked(&self.known).clone();
        if let Some(k) = all.iter().find(|k| inside(&path, &k.path())) {
            return Ok(k.id.clone());
        }
        if !is_vault(&path) {
            return Err(format!(
                "There is no vault in {}. Its folder has a file \"vault.cryptomator\".",
                path.display()
            ));
        }
        self.stranger(&path)?;
        let id = self.enter(&path, given(args, "name")?)?;
        self.changed(&id);
        Ok(id)
    }

    fn set(&self, id: &str, args: &Value) -> Result<()> {
        let (name, lock, idle): (Option<String>, Option<bool>, Option<u32>) =
            (given(args, "name")?, given(args, "lock")?, given(args, "idle")?);
        if name.as_ref().is_some_and(|n| n.trim().is_empty()) {
            return Err("It needs a name.".into());
        }
        if idle.is_some_and(|i| i > 24 * 60) {
            return Err("At most a day.".into());
        }
        self.note(|all| {
            for k in all.iter_mut().filter(|k| k.id == id) {
                k.name = name.clone().map_or_else(|| k.name.clone(), |n| n.trim().into());
                (k.lock, k.idle) = (lock.unwrap_or(k.lock), idle.unwrap_or(k.idle));
            }
        })?;
        self.changed(id);
        Ok(())
    }

    /// The vault itself stays where it is.
    fn forget(&self, id: &str) -> Result<()> {
        self.one(id)?;
        self.is_free(id)?;
        if locked(&self.left).iter().any(|l| l.vault() == id) {
            return Err("Changed copies of files still wait to go into this vault. Open it once, then they do.".into());
        }
        self.lock(id)?;
        if locked(&self.open).contains_key(id) {
            return Err("A program still has a file of this vault open. Close that first.".into());
        }
        self.note(|all| all.retain(|k| k.id != id))?;
        locked(&self.came).remove(id);
        self.tell(&json!({ "event": "vault", "gone": id }));
        Ok(())
    }

    // Opening and locking

    fn is_open(&self, id: &str) -> Result<Arc<Open>> {
        self.one(id)?;
        let open = locked(&self.open).get(id).cloned().ok_or("This vault is locked.")?;
        if open.closing.load(Ordering::SeqCst) {
            return Err("This vault is about to be locked.".into());
        }
        *locked(&open.used) = Instant::now();
        Ok(open)
    }

    fn is_free(&self, id: &str) -> Result<()> {
        if locked(&self.works).contains_key(id) {
            Err("Kaeru works on this vault right now. Stop that first, or wait.".into())
        } else {
            Ok(())
        }
    }

    fn opened(&self, id: &str, vault: Vault) {
        let mut waiting = Vec::new();
        {
            let mut left = locked(&self.left);
            for lent in std::mem::take(&mut *left) {
                if lent.vault() == id { waiting.push(lent) } else { left.push(lent) }
            }
        }
        // What was changed before a crash goes in now.
        waiting.retain_mut(|l| match l.end(&vault) {
            Ok(End::Gone) => false,
            Ok(End::Held(by)) => {
                l.held = Some(by);
                true
            }
            Err(e) => {
                l.problem = e.to_string();
                true
            }
        });
        let open = Open {
            vault,
            used: Mutex::new(Instant::now()),
            closing: AtomicBool::new(false),
            lent: Mutex::new(waiting),
            shown: Mutex::default(),
            turn: AtomicU64::new(0),
        };
        open.show_copies();
        locked(&self.open).insert(id.into(), Arc::new(open));
        self.wake();
        self.changed(id);
    }

    fn with(&self, k: &Known, password: &str) -> Result<Vault> {
        let path = k.path();
        if !is_vault(&path) {
            return Err(match k.place.now() {
                None => format!("The drive {} is not connected.", k.place.drive()),
                Some(_) => format!("The vault is not in {} any more.", path.display()),
            });
        }
        Vault::open(&path, password).map_err(say)?.ok_or_else(|| "That is not the password of this vault.".into())
    }

    fn unlock(&self, id: &str, password: &str) -> Result<()> {
        let vault = self.with(&self.one(id)?, password)?;
        if let Some(open) = locked(&self.open).get(id) {
            // It was about to be locked, and somebody who may do that wants to go on.
            open.closing.store(false, Ordering::SeqCst);
            *locked(&open.used) = Instant::now();
            return Ok(());
        }
        self.opened(id, vault);
        Ok(())
    }

    fn lock(&self, id: &str) -> Result<()> {
        self.one(id)?;
        let open = locked(&self.open).get(id).cloned();
        if let Some(open) = open {
            open.closing.store(true, Ordering::SeqCst);
            self.try_lock(id, &open);
        }
        Ok(())
    }

    fn password(&self, id: &str, old: &str, new: &str) -> Result<()> {
        is_long_enough(new)?;
        self.with(&self.one(id)?, old)?.password(new).map_err(say)
    }

    fn recovery(&self, id: &str, password: &str, to: Option<PathBuf>) -> Result<Value> {
        let k = self.one(id)?;
        let key = self.with(&k, password)?.recovery();
        let Some(to) = to else { return Ok(json!({ "key": *key })) };
        let to = whole(&to)?;
        if inside(&to, &k.path()) {
            return Err("Not into the vault itself: whoever has it would have the key as well.".into());
        }
        let name: String = k.name.chars().filter(|c| !r#"<>:"/\|?*"#.contains(*c) && !c.is_control()).collect();
        let file = to.join(format!("Recovery key of {}.txt", name.trim()));
        let text = format!(
            "Recovery key of the vault \"{}\"\nWhere it is: {}\n\nWhoever has this key can open the vault without the password. Keep it where nobody finds it, and not beside the\nvault: a printed page is good.\n\nIn Kaeru: open the vault, and give this instead of the password. Then you can choose a new password.\n\n{}\n",
            k.name,
            k.path().display(),
            *key,
        );
        let write = || {
            let mut new = std::fs::File::create_new(platform::long(&file))?;
            platform::set_mode(&file, 0o600)?;
            new.write_all(text.as_bytes())?;
            platform::settle(&new)
        };
        write().map_err(|e| format!("{}: {e}", file.display()))?;
        Ok(json!({ "file": file }))
    }

    // What is in it

    fn browse(&self, id: &str, args: &Value) -> Result<Value> {
        let (path, search): (Option<String>, Option<String>) = (given(args, "path")?, given(args, "search")?);
        let (from, most): (Option<usize>, Option<usize>) = (given(args, "from")?, given(args, "most")?);
        let (path, search) = (path.unwrap_or_default(), search.unwrap_or_default().trim().to_lowercase());
        let (from, most) = (from.unwrap_or(0), most.unwrap_or(500).min(20_000));
        let open = self.is_open(id)?;
        let node = |path: &str, n: &tree::Node| json!({ "name": n.name, "path": path, "kind": n.kind, "size": n.size, "modified": people(n.modified) });
        if !search.is_empty() {
            let (mut found, began, mut cut) = (Vec::new(), Instant::now(), false);
            let end = open.vault.walk(&path, &mut |at, n| {
                if n.name.to_lowercase().contains(&search) {
                    found.push(node(at, n));
                }
                cut = found.len() >= most || began.elapsed() > SEARCH;
                if cut { Err(Trouble::Stopped) } else { Ok(()) }
            });
            if !cut {
                end.map_err(say)?;
            }
            return Ok(json!({ "path": path, "all": found.len(), "nodes": found, "cut": cut, "strange": 0 }));
        }
        let mut list = open.vault.list(&path).map_err(say)?;
        list.nodes.sort_by_cached_key(|n| (n.kind != Kind::Folder, n.name.to_lowercase()));
        let nodes: Vec<Value> =
            list.nodes.iter().skip(from).take(most).map(|n| node(&join(&path, &n.name), n)).collect();
        let size: u64 = list.nodes.iter().map(|n| n.size).sum();
        Ok(json!({
            "path": path, "all": list.nodes.len(), "size": size, "nodes": nodes, "cut": false, "strange": list.strange,
        }))
    }

    /// A part of a file, for showing it. It never touches the disk.
    fn read(&self, id: &str, args: &Value) -> Result<Value> {
        let (path, at, size): (String, Option<u64>, Option<usize>) =
            (given(args, "path")?, given(args, "at")?, given(args, "size")?);
        let open = self.is_open(id)?;
        let (mut reader, node) = open.vault.read(&path).map_err(say)?;
        let left = reader.size.saturating_sub(at.unwrap_or(0));
        let mut some = zeroize::Zeroizing::new(vec![0; size.unwrap_or(MOST).min(MOST).min(left as usize)]);
        let n = reader.read_at(at.unwrap_or(0), &mut some).map_err(say)?;
        let data = data_encoding::BASE64.encode(&some[..n]);
        Ok(json!({ "data": data, "size": reader.size, "modified": people(node.modified) }))
    }

    fn is_new_name(&self, open: &Open, path: &str, old: Option<&str>) -> Result<()> {
        let (above, name) = split(path);
        if !is_name(name) {
            return Err(format!("\"{name}\" cannot be a name. None of < > : \" / \\ | ? * may be in it."));
        }
        let mut names = names_in(&open.vault, above).map_err(say)?;
        if let Some(old) = old.filter(|o| split(o).0 == above) {
            names.remove(split(old).1);
        }
        if names.has(name) { Err(format!("There is something with the name {name} already.")) } else { Ok(()) }
    }

    fn rename(&self, id: &str, from: &str, to: &str) -> Result<()> {
        let open = self.is_open(id)?;
        self.is_free(id)?;
        self.is_new_name(&open, to, Some(from))?;
        open.vault.rename(from, to).map_err(say)?;
        locked(&open.lent).iter_mut().for_each(|l| l.moved(from, to));
        open.show_copies();
        self.turned(id, &open);
        Ok(())
    }

    // Work

    fn start(
        self: &Arc<Self>,
        id: &str,
        what: What,
        open: Arc<Open>,
        work: impl FnOnce(&Open, &Show) -> tree::Result<Came> + Send + 'static,
    ) -> Result<()> {
        let one = Arc::new(Work {
            what,
            show: Show::default(),
            began: platform::now(),
            speed: Mutex::new(Speed::from(0)),
            thread: Mutex::default(),
        });
        {
            let mut works = locked(&self.works);
            if self.end.load(Ordering::SeqCst) {
                return Err("Kaeru is about to end.".into());
            }
            if works.contains_key(id) {
                drop(works);
                return self.is_free(id);
            }
            works.insert(id.into(), one.clone());
        }
        locked(&self.came).remove(id);
        let (me, key, mine) = (self.clone(), id.to_string(), one.clone());
        let thread = std::thread::Builder::new().name("vault work".into()).spawn(move || {
            // Whatever happens in there, nobody may wait for it for ever.
            let done = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| work(&open, &mine.show)));
            let (came, problem) = match done {
                Ok(Ok(came)) => (came, None),
                Ok(Err(Trouble::Stopped)) => (Came { stopped: true, ..mine.so_far() }, None),
                Ok(Err(e)) => (mine.so_far(), Some(e.to_string())),
                Err(_) => (mine.so_far(), Some("Something went wrong in Kaeru itself.".into())),
            };
            let came = json!({ "what": what, "at": platform::now(), "came": came, "problem": problem });
            locked(&me.came).insert(key.clone(), came);
            *locked(&open.used) = Instant::now();
            open.turn.fetch_add(1, Ordering::SeqCst);
            locked(&me.works).remove(&key);
            me.changed(&key);
            me.wake();
        });
        match thread {
            Ok(thread) => *locked(&one.thread) = Some(thread),
            Err(e) => {
                locked(&self.works).remove(id);
                return Err(say(e));
            }
        }
        self.wake();
        Ok(())
    }

    fn add(self: &Arc<Self>, id: &str, args: &Value) -> Result<Value> {
        let open = self.is_open(id)?;
        let to = given::<Option<String>>(args, "to")?.unwrap_or_default();
        let if_taken: Option<Taken> = given(args, "if_taken")?;
        let bin = given::<Option<bool>>(args, "bin")?.unwrap_or(false);
        if bin && !platform::HAS_BIN {
            return Err("Kaeru cannot put files into the trash of this system. Remove the originals yourself.".into());
        }
        let root = self.one(id)?.path();
        let mut sources = Vec::new();
        for source in given::<Vec<PathBuf>>(args, "sources")? {
            let source = whole(&source)?;
            if inside(&root, &source) || inside(&source, &root) {
                return Err(format!("{} has to do with the vault itself.", source.display()));
            }
            if inside(&self.setup.data, &source) || inside(&source, &self.setup.data) {
                return Err(format!("Kaeru keeps its own notes in {}.", source.display()));
            }
            if platform::look(&source).is_err() {
                return Err(format!("{} is not there.", source.display()));
            }
            sources.push(source);
        }
        if sources.is_empty() {
            return Err("Choose what should go in first.".into());
        }
        let taken = moves::taken(&open.vault, &sources, &to).map_err(say)?;
        if !taken.is_empty() && if_taken.is_none() {
            return Ok(json!({ "taken": taken }));
        }
        let if_taken = if_taken.unwrap_or(Taken::Both);
        self.start(id, What::Add, open, move |open, show| moves::add(&open.vault, &sources, &to, if_taken, bin, show))?;
        self.view(&self.one(id)?)
    }

    fn take(self: &Arc<Self>, id: &str, args: &Value) -> Result<Value> {
        let open = self.is_open(id)?;
        let paths: Vec<String> = given(args, "paths")?;
        let to = whole(&given::<PathBuf>(args, "to")?)?;
        let if_taken: Option<Taken> = given(args, "if_taken")?;
        if inside(&to, &self.one(id)?.path()) {
            return Err("That folder is in the vault itself. Choose another one.".into());
        }
        let names: Vec<String> = match &paths[..] {
            [] => open.vault.list("").map_err(say)?.nodes.into_iter().map(|n| n.name).collect(),
            some => some.iter().map(|p| split(p).1.to_string()).collect(),
        };
        let taken: Vec<&String> = names.iter().filter(|n| platform::look(&to.join(n)).is_ok()).collect();
        if !taken.is_empty() && if_taken.is_none() {
            return Ok(json!({ "taken": taken }));
        }
        let if_taken = if_taken.unwrap_or(Taken::Both);
        self.start(id, What::Take, open, move |open, show| moves::take(&open.vault, &paths, &to, if_taken, show))?;
        self.view(&self.one(id)?)
    }

    fn remove(self: &Arc<Self>, id: &str, args: &Value) -> Result<Value> {
        let open = self.is_open(id)?;
        let paths: Vec<String> = given(args, "paths")?;
        if !given::<Option<bool>>(args, "sure")?.unwrap_or(false) {
            return Err("What is removed from a vault is gone for good. Say \"sure\" if you want that.".into());
        }
        let below = |lent: &Lent| paths.iter().any(|p| lent.path() == p || lent.path().starts_with(&format!("{p}/")));
        if let Some(lent) = locked(&open.lent).iter().find(|l| below(l)) {
            return Err(format!("{} is open in another program. Say that you are done with it first.", lent.path()));
        }
        self.start(id, What::Remove, open, move |open, show| {
            let mut came = Came::default();
            for path in &paths {
                let mut go = |at: &str| {
                    at.clone_into(&mut locked(&show.name));
                    came.files += 1;
                    show.files.fetch_add(1, Ordering::Relaxed);
                    !show.is_over()
                };
                match open.vault.remove(path, &mut go) {
                    Err(Trouble::Other(why)) => came.fail(path, why),
                    done => done?,
                }
            }
            Ok(came)
        })?;
        self.view(&self.one(id)?)
    }

    // Copies for other programs

    fn lend(&self, id: &str, path: &str) -> Result<Value> {
        let open = self.is_open(id)?;
        let mut lent = locked(&open.lent);
        if let Some(there) = lent.iter().find(|l| l.path() == path && l.file.exists()) {
            return Ok(json!({ "copy": there.id, "file": there.file }));
        }
        let new = Lent::new(&self.setup.data, &open.vault, id, path, &Show::default()).map_err(say)?;
        let out = json!({ "copy": new.id, "file": new.file });
        lent.push(new);
        drop(lent);
        open.show_copies();
        self.changed(id);
        Ok(out)
    }

    fn done(&self, id: &str, copy: &str) -> Result<()> {
        let open = self.is_open(id)?;
        let mut lent = locked(&open.lent);
        let n = lent.iter().position(|l| l.id == copy).ok_or("This copy is gone already.")?;
        match lent[n].end(&open.vault).map_err(say)? {
            End::Gone => drop(lent.remove(n)),
            End::Held(by) if by.is_empty() => return Err("A program still has it open. Close it there first.".into()),
            End::Held(by) => return Err(format!("{} still has it open. Close it there first.", by.join(", "))),
        }
        drop(lent);
        open.show_copies();
        self.turned(id, &open);
        Ok(())
    }
}

impl Open {
    fn show_copies(&self) {
        let view =
            |l: &Lent| json!({ "id": l.id, "path": l.path(), "file": l.file, "held": l.held, "problem": l.problem });
        let shown = locked(&self.lent).iter().map(view).collect();
        *locked(&self.shown) = shown;
    }
}

impl Work {
    fn so_far(&self) -> Came {
        let show = &self.show;
        Came { files: show.files.load(Ordering::Relaxed), bytes: show.done.load(Ordering::Relaxed), ..Came::default() }
    }

    fn view(&self) -> Value {
        let show = &self.show;
        let (all, done) = (show.all.load(Ordering::Relaxed), show.done.load(Ordering::Relaxed));
        let mut speed = locked(&self.speed);
        speed.look(done);
        let now = speed.now();
        let left = (now > 0 && all > done).then(|| (all - done) as f64 / now as f64 * 1000.0);
        json!({
            "what": self.what,
            "name": *locked(&show.name),
            "files": show.files.load(Ordering::Relaxed),
            "all_files": show.all_files.load(Ordering::Relaxed),
            "all": all,
            "done": done,
            "speed": now,
            "left": left.map(|l| l as i64),
            "began": self.began,
            "stopping": show.is_over(),
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_locks_by_itself() {
        let dir = tempfile::tempdir().unwrap();
        let hub = Hub::open(Setup { data: dir.path().join("data"), moments: false }).unwrap();
        let new = |name: &str| {
            let args = json!({ "path": dir.path().join(name), "password": "a flat green frog" });
            hub.call("vault_new", &args).unwrap()["id"].as_str().unwrap().to_string()
        };
        let state = |id: &str| hub.call("vault_view", &json!({ "id": id })).unwrap()["state"].clone();
        let locks = |id: &str| {
            (0..100).any(|_| {
                std::thread::sleep(Duration::from_millis(50));
                state(id) == "locked"
            })
        };
        let (a, b) = (new("a"), new("b"));
        hub.call("vault_set", &json!({ "id": b, "lock": false, "idle": 1 })).unwrap();
        hub.screen_locked();
        assert!(locks(&a) && state(&b) == "open");

        // Nobody has used it for a minute.
        let open = locked(&hub.inner.open)[&b].clone();
        let Some(before) = Instant::now().checked_sub(Duration::from_secs(61)) else { return };
        *locked(&open.used) = before;
        // Whoever only looks at the list does not use it.
        assert!(locks(&b) && !hub.is_on());
    }
}
