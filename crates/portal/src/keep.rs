//! What stays between two starts: the wishes, the shared folders, and who was let in. All of it is in one sealed file.

use crate::cert::Pass;
use crate::locked;
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

pub const PORT: u16 = 22838;

/// What somebody may do. Each one includes those before it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum May {
    /// Look at files and fetch them.
    Look,
    /// Also bring new files and make folders. Nothing that is there changes.
    Add,
    /// Also give other names, move, replace and remove.
    Change,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum What {
    Folder(PathBuf),
    /// The number of a backup. It can only be looked at.
    Backup(i64),
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Shared {
    pub id: i64,
    pub name: String,
    pub what: What,
    pub may: May,
}

/// A phone, or another device with a browser, that was let in.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Guest {
    pub id: i64,
    pub name: String,
    /// Only the sum of the word by which it is known. The word itself is nowhere but on the device.
    pub word: String,
    pub since: i64,
    pub seen: i64,
    /// Never more than this, whatever a folder allows.
    pub may: May,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    /// Nothing listens before the user has switched it on.
    pub on: bool,
    pub port: u16,
    /// A device that has not come for so many days has to be let in again.
    pub days: u32,
    pub pass: Option<Pass>,
    pub guests: Vec<Guest>,
    pub shared: Vec<Shared>,
    pub next: i64,
}

impl Default for Kept {
    fn default() -> Self {
        Kept { on: false, port: PORT, days: 30, pass: None, guests: Vec::new(), shared: Vec::new(), next: 1 }
    }
}

impl Kept {
    pub fn number(&mut self) -> i64 {
        self.next += 1;
        self.next - 1
    }
}

pub struct Store {
    file: PathBuf,
    kept: Mutex<Kept>,
}

impl Store {
    pub fn open(data: &Path) -> Result<Store, String> {
        let file = data.join("page.dat");
        let kept = match std::fs::read(&file) {
            Ok(sealed) => {
                platform::unseal(&sealed).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| {
                    format!("The notes of the page cannot be read. Remove {} to begin anew.", file.display())
                })?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => Kept::default(),
            Err(e) => return Err(format!("{}: {e}", file.display())),
        };
        Ok(Store { file, kept: Mutex::new(kept) })
    }

    pub fn read<T>(&self, work: impl FnOnce(&Kept) -> T) -> T {
        work(&locked(&self.kept))
    }

    /// What was changed counts when it is written down, or not at all.
    pub fn change<T>(&self, work: impl FnOnce(&mut Kept) -> Result<T, String>) -> Result<T, String> {
        let mut kept = locked(&self.kept);
        let mut new = kept.clone();
        let done = work(&mut new)?;
        self.write(&new).map_err(|e| format!("{}: {e}", self.file.display()))?;
        *kept = new;
        Ok(done)
    }

    /// For what is not worth a write of its own.
    pub fn note(&self, work: impl FnOnce(&mut Kept)) {
        work(&mut locked(&self.kept));
    }

    fn write(&self, kept: &Kept) -> std::io::Result<()> {
        let sealed = platform::seal(&serde_json::to_vec(kept)?)?;
        let new = self.file.with_extension("new");
        let mut file = std::fs::File::create(&new)?;
        file.write_all(&sealed)?;
        file.sync_all()?;
        drop(file);
        platform::publish(&new, &self.file, true)
    }
}
