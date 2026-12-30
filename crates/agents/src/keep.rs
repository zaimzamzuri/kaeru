//! What stays between two starts: whether it is on, the folders, and what agents did. All of it is in one sealed file.

use crate::locked;
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// So many things that agents did are remembered.
const LOG: usize = 500;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum May {
    /// See names, sizes and times, let them be checked, and copy from there.
    Look,
    /// Also ask for copies that go there, and for moves from there.
    Change,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Folder {
    pub id: i64,
    pub path: PathBuf,
    pub may: May,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum How {
    /// It only looked.
    Looked,
    /// It wanted something that is not in its folders.
    Denied,
    /// The user said yes, and it was begun.
    Allowed,
    Refused,
    /// Nobody answered in time, or the agent went away.
    Lapsed,
    /// The user said yes, but it could not be done.
    Failed,
}

/// Something that an agent did.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Entry {
    pub at: i64,
    /// What it calls itself. Nobody can prove it.
    pub agent: String,
    pub tool: String,
    pub about: String,
    pub how: How,
    /// The same one after the other is one line.
    pub times: u32,
    #[serde(default)]
    pub job: Option<i64>,
    /// So that a question that is asked twice is not done twice.
    #[serde(default)]
    pub key: Option<String>,
    #[serde(default)]
    pub came: Option<serde_json::Value>,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct Kept {
    pub on: bool,
    pub folders: Vec<Folder>,
    pub next: i64,
    /// The newest is the last.
    pub log: VecDeque<Entry>,
}

impl Default for Kept {
    fn default() -> Self {
        Kept { on: false, folders: Vec::new(), next: 1, log: VecDeque::new() }
    }
}

impl Kept {
    pub fn note(&mut self, new: Entry) {
        if let Some(last) = self.log.back_mut()
            && matches!(new.how, How::Looked | How::Denied)
            && (last.how, &last.agent, &last.tool, &last.about) == (new.how, &new.agent, &new.tool, &new.about)
        {
            last.times += 1;
            last.at = new.at;
            return;
        }
        self.log.push_back(new);
        while self.log.len() > LOG {
            self.log.pop_front();
        }
    }
}

pub struct Store {
    file: PathBuf,
    kept: Mutex<Kept>,
}

impl Store {
    pub fn open(data: &Path) -> Result<Store, String> {
        let file = data.join("agents.dat");
        let kept = match std::fs::read(&file) {
            Ok(sealed) => {
                platform::unseal(&sealed).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| {
                    format!("The notes about AI agents cannot be read. Remove {} to begin anew.", file.display())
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn looking_again_and_again_is_one_line() {
        let entry = |tool: &str, how| Entry {
            at: 1,
            agent: "A".into(),
            tool: tool.into(),
            about: "x".into(),
            how,
            times: 1,
            job: None,
            key: None,
            came: None,
        };
        let mut kept = Kept::default();
        for _ in 0..3 {
            kept.note(entry("overview", How::Looked));
        }
        // Twice the same request is two lines: each of them was answered by somebody.
        kept.note(entry("copy", How::Refused));
        kept.note(entry("copy", How::Refused));
        assert_eq!(kept.log.iter().map(|e| e.times).collect::<Vec<_>>(), [3, 1, 1]);
        for i in 0..600 {
            kept.note(entry(&i.to_string(), How::Looked));
        }
        assert_eq!((kept.log.len(), kept.log.back().unwrap().tool.as_str()), (LOG, "599"));
    }
}
