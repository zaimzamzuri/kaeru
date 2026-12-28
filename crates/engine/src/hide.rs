//! Folders that are out of sight. This is order and no protection: the folder only gets the mark "hidden", as in its
//! properties, and whoever lets Explorer show hidden files sees it. Nothing in it is changed.

use crate::model::Place;
use platform::{Moment, Moments, long};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

/// When folders that were shown for a while are hidden again.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wishes {
    /// When Kaeru starts, and so with Windows if Kaeru does.
    pub start: bool,
    pub lock: bool,
    /// When Windows ends.
    pub ends: bool,
    /// After so many minutes without anybody. 0: never.
    pub idle: u32,
}

impl Default for Wishes {
    fn default() -> Self {
        Wishes { start: true, lock: false, ends: false, idle: 0 }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct Kept {
    id: i64,
    place: Place,
    /// Which folder it is, whatever is called like it.
    key: String,
    /// It was hidden before Kaeru knew it, and stays so when Kaeru forgets it.
    was_hidden: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Is {
    Hidden,
    Shown,
    /// Its drive is not connected.
    Away,
    /// There is none of this name any more.
    Gone,
    /// Another folder has this name now. Only the user can say whether that is meant.
    Another,
}

#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub id: i64,
    pub path: PathBuf,
    pub drive: String,
    pub is: Is,
}

type Result<T> = std::result::Result<T, String>;

impl Kept {
    /// How it is right now, and where.
    fn look(&self) -> (Is, PathBuf) {
        let Some(path) = self.place.now() else { return (Is::Away, self.place.shown()) };
        let is = match (platform::look(&path), platform::key_of(&path)) {
            (Ok(stamp), Ok(key)) if key == self.key => {
                if platform::is_hidden(stamp.attributes) {
                    Is::Hidden
                } else {
                    Is::Shown
                }
            }
            (Ok(_), Ok(_)) => Is::Another,
            _ => Is::Gone,
        };
        (is, path)
    }

    fn put(&self, hidden: bool) -> Result<()> {
        match self.look() {
            (Is::Hidden | Is::Shown, path) => {
                platform::set_hidden(&path, hidden).map_err(|e| format!("{}: {e}", path.display()))
            }
            (Is::Away, path) => Err(format!("The drive of {} is not connected.", path.display())),
            (Is::Gone, path) => Err(format!("{} is not there any more.", path.display())),
            (Is::Another, path) => Err(format!("Another folder is called {} now.", path.display())),
        }
    }
}

/// Writes the list down.
type Keep = Box<dyn Fn(&str) -> Result<()> + Send + Sync>;

pub struct Hidden {
    all: Mutex<Vec<Kept>>,
    wishes: Mutex<Wishes>,
    watch: Mutex<Option<Moments>>,
    keep: Keep,
    changed: Box<dyn Fn() + Send + Sync>,
    me: Weak<Hidden>,
}

impl Hidden {
    pub fn new(
        kept: Option<&str>,
        wishes: Wishes,
        keep: impl Fn(&str) -> Result<()> + Send + Sync + 'static,
        changed: impl Fn() + Send + Sync + 'static,
    ) -> Arc<Hidden> {
        let all: Vec<Kept> = kept.and_then(|t| serde_json::from_str(t).ok()).unwrap_or_default();
        Arc::new_cyclic(|me| Hidden {
            all: Mutex::new(all),
            wishes: Mutex::new(wishes),
            watch: Mutex::default(),
            keep: Box::new(keep),
            changed: Box::new(changed),
            me: me.clone(),
        })
    }

    /// Kaeru starts: what was shown for a while is hidden again if that is wanted, and from now on it watches.
    pub fn begin(&self) {
        if self.wishes.lock().unwrap().start {
            self.again();
        }
        self.watch();
    }

    pub fn follow(&self, wishes: &Wishes) {
        let mut now = self.wishes.lock().unwrap();
        if *now != *wishes {
            *now = wishes.clone();
            drop(now);
            self.watch();
        }
    }

    /// Listens only when there is something to do in such a moment.
    fn watch(&self) {
        let wishes = self.wishes.lock().unwrap().clone();
        let any = !self.all.lock().unwrap().is_empty() && (wishes.lock || wishes.ends || wishes.idle > 0);
        let mut watch = self.watch.lock().unwrap();
        *watch = None;
        if any {
            let me = self.me.clone();
            let idle = (wishes.idle > 0).then(|| Duration::from_secs(u64::from(wishes.idle) * 60));
            let hear = move |moment| {
                if let Some(me) = Weak::<Hidden>::upgrade(&me) {
                    me.moment(moment);
                }
            };
            *watch = Moments::start(idle, hear).inspect_err(|e| eprintln!("nobody says when it is locked: {e}")).ok();
        }
    }

    pub fn moment(&self, moment: Moment) {
        let wishes = self.wishes.lock().unwrap().clone();
        let wanted = match moment {
            Moment::Locked => wishes.lock,
            Moment::Ends => wishes.ends,
            Moment::Idle => wishes.idle > 0,
        };
        if wanted {
            self.again();
        }
    }

    /// Hides everything that is there and visible. What is not certain is left alone.
    pub fn again(&self) {
        let mut any = false;
        for one in self.all.lock().unwrap().iter() {
            if let (Is::Shown, path) = one.look() {
                match platform::set_hidden(&path, true) {
                    Ok(()) => any = true,
                    Err(e) => eprintln!("a folder could not be hidden again: {e}"),
                }
            }
        }
        if any {
            (self.changed)();
        }
    }

    pub fn list(&self) -> Vec<View> {
        let all = self.all.lock().unwrap();
        let view = |k: &Kept| {
            let (is, path) = k.look();
            View { id: k.id, path, drive: k.place.drive(), is }
        };
        let mut out: Vec<View> = all.iter().map(view).collect();
        out.sort_by_key(|v| v.path.to_string_lossy().to_lowercase());
        out
    }

    fn save(&self, all: &[Kept]) -> Result<()> {
        (self.keep)(&serde_json::to_string(all).map_err(|e| e.to_string())?)
    }

    pub fn add(&self, path: &Path) -> Result<()> {
        let path = std::path::absolute(platform::plain(path)).map_err(|e| format!("{}: {e}", path.display()))?;
        let meta = std::fs::symlink_metadata(long(&path)).map_err(|_| format!("{} is not there.", path.display()))?;
        if !meta.is_dir() || platform::is_link(&meta) {
            return Err(format!("{} is no folder. Kaeru hides folders.", path.display()));
        }
        let real = platform::true_path(&path).unwrap_or_else(|_| path.clone());
        if path.parent().is_none() || real.parent().is_none() {
            return Err("A whole drive cannot be hidden. Choose a folder on it.".into());
        }
        // Without these nothing would be found any more.
        let needed = ["SystemRoot", "ProgramFiles", "ProgramData", "USERPROFILE", "PUBLIC"];
        let needed = needed.iter().filter_map(std::env::var_os).map(PathBuf::from);
        if needed.into_iter().any(|n| platform::is_within(&n, &real))
            || std::env::var_os("SystemRoot").is_some_and(|w| platform::is_within(&real, Path::new(&w)))
        {
            return Err(format!("Windows needs {}. Choose a folder of your own.", path.display()));
        }
        let say = |e: std::io::Error| format!("{}: {e}", path.display());
        let (key, place) = (platform::key_of(&path).map_err(say)?, Place::of(&path).map_err(say)?);
        let mut all = self.all.lock().unwrap();
        if let Some(old) = all.iter_mut().find(|k| k.key == key) {
            // It was moved or renamed, or it is only shown at the moment.
            old.place = place;
        } else {
            // An entry of this place that means a folder that is gone makes room for the new one.
            all.retain(|k| k.look().1 != path);
            let id = all.iter().map(|k| k.id).max().unwrap_or(0) + 1;
            let was_hidden = platform::is_hidden(platform::stamp(&meta).attributes);
            all.push(Kept { id, place, key, was_hidden });
        }
        // The list first: a folder that is hidden and in no list would be hard to find again.
        self.save(&all)?;
        platform::set_hidden(&path, true).map_err(say)?;
        drop(all);
        self.watch();
        (self.changed)();
        Ok(())
    }

    pub fn set(&self, id: i64, hidden: bool) -> Result<()> {
        let all = self.all.lock().unwrap();
        all.iter().find(|k| k.id == id).ok_or("This folder is not in the list any more.")?.put(hidden)?;
        drop(all);
        (self.changed)();
        Ok(())
    }

    /// Forgets a folder, and shows it if it was not hidden before. `sure`: also if that cannot be done now.
    pub fn remove(&self, id: i64, sure: bool) -> Result<()> {
        let mut all = self.all.lock().unwrap();
        let one = all.iter().find(|k| k.id == id).ok_or("This folder is not in the list any more.")?;
        match one.look().0 {
            Is::Away if !sure => return Err("Its drive is not connected, so the folder would stay hidden.".into()),
            Is::Hidden if !one.was_hidden => one.put(false)?,
            _ => {}
        }
        all.retain(|k| k.id != id);
        self.save(&all)?;
        drop(all);
        self.watch();
        (self.changed)();
        Ok(())
    }

    /// Everything as it was before, for whoever removes Kaeru. Gives what could not be shown.
    pub fn clear(&self) -> Result<Vec<PathBuf>> {
        let mut left = Vec::new();
        for View { id, path, is, .. } in self.list() {
            if is == Is::Away || self.remove(id, true).is_err() {
                left.push(path);
            }
        }
        Ok(left)
    }
}
