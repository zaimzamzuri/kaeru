//! What a job is made of, and which state may follow which.

use platform::{Stamp, Volume};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// An enumeration with one name for the database, the window and the command line.
macro_rules! named {
    ($(#[$about:meta])* $name:ident { $($(#[$note:meta])* $one:ident = $text:literal),+ $(,)? }) => {
        $(#[$about])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        pub enum $name { $($(#[$note])* #[serde(rename = $text)] $one),+ }
        impl $name {
            pub fn text(self) -> &'static str { match self { $(Self::$one => $text),+ } }
            pub fn parse(text: &str) -> Option<Self> { match text { $($text => Some(Self::$one),)+ _ => None } }
        }
    };
}

named!(Work {
    Copy = "copy",
    Move = "move",
    /// Into a new date of a backup.
    Backup = "backup",
    /// Out of a backup.
    Restore = "restore",
});

named!(State {
    Queued = "queued",
    Scanning = "scanning",
    Running = "running",
    /// It finishes what cannot be left half done, then it is paused or cancelled.
    Stopping = "stopping",
    Paused = "paused",
    WaitingDevice = "waiting_device",
    WaitingSpace = "waiting_space",
    /// Everything else is done. What is left needs a decision of the user.
    WaitingAnswer = "waiting_answer",
    Completed = "completed",
    /// It is over, but not everything could be done.
    Problems = "problems",
    Cancelled = "cancelled",
    Failed = "failed",
});

impl State {
    pub fn is_over(self) -> bool {
        matches!(self, State::Completed | State::Problems | State::Cancelled | State::Failed)
    }
    pub fn is_at_work(self) -> bool {
        matches!(self, State::Scanning | State::Running | State::Stopping)
    }
    pub fn waits(self) -> bool {
        matches!(self, State::WaitingDevice | State::WaitingSpace)
    }
    pub fn may_become(self, next: State) -> bool {
        use State::*;
        match self {
            Queued => matches!(next, Scanning | Running | Paused | Cancelled | Failed | WaitingDevice),
            Scanning | Running => next != Scanning || self == Running,
            Stopping => !matches!(next, Scanning | Running),
            Paused | WaitingDevice | WaitingSpace | WaitingAnswer => {
                matches!(next, Queued | Paused | Cancelled | Completed) && next != self
            }
            // Once more, only for what was left.
            Problems | Failed => next == Queued,
            Completed | Cancelled => false,
        }
    }
}

named!(IfExists { Ask = "ask", Skip = "skip", Replace = "replace", Newer = "newer", Both = "both" });
named!(Decision { Replace = "replace", Both = "both" });
named!(ItemKind {
    File = "file",
    Folder = "folder",
    /// A whole folder or file that only got another place on the same drive.
    Whole = "whole",
});

named!(ItemState {
    Waiting = "waiting",
    Copying = "copying",
    /// The copy is whole and about to get its name.
    Committing = "committing",
    /// The copy has its name, the original is about to go.
    Removing = "removing",
    Done = "done",
    /// The very same file was there already.
    Same = "same",
    Skipped = "skipped",
    Question = "question",
    /// Another program has it open. It is tried again.
    Busy = "busy",
    Failed = "failed",
});

named!(Note {
    Busy = "busy",
    Denied = "denied",
    Protected = "protected",
    Missing = "missing",
    Unreadable = "unreadable",
    TooBig = "too_big",
    Name = "name",
    Online = "online",
    Link = "link",
    Changing = "changing",
    FolderThere = "folder_there",
    Damaged = "damaged",
    Stays = "stays",
    Extra = "extra",
    There = "there",
    /// What a backup holds is not what was put into it.
    Spoiled = "spoiled",
    Other = "other",
});

impl Note {
    /// For people: what happened, and what to do.
    pub fn explain(self) -> &'static str {
        match self {
            Note::Busy => "Another program has this file open. Close it there and try again.",
            Note::Denied => "Windows does not let Kaeru use this file.",
            Note::Protected => {
                "Windows protects this folder. Allow kaeru-service.exe in Windows Security, under \"Controlled folder access\", and try again."
            }
            Note::Missing => "It is no longer there.",
            Note::Unreadable => {
                "The disk cannot read this file any more. The disk may be failing: copy what matters to you first."
            }
            Note::TooBig => "This drive cannot hold files over 4 GB. Format it as exFAT or NTFS for that.",
            Note::Name => "The drive does not accept this name.",
            Note::Online => "It is only in the cloud, not on this PC.",
            Note::Link => "It is a link to another place, so it was left out.",
            Note::Changing => {
                "It keeps changing while it is copied. Close the program that writes to it and try again."
            }
            Note::FolderThere => "There is a folder with this name.",
            Note::Damaged => "What was written is not what was read. Do not trust this drive or its cable.",
            Note::Stays => "The copy is fine, but the original could not be removed.",
            Note::Extra => {
                "The copy is fine. The original has extra data that could not be copied along, so it was not removed."
            }
            Note::There => "A file with this name was there.",
            Note::Spoiled => {
                "This file is damaged in the backup. Look into another date for it, and do not trust that drive."
            }
            Note::Other => "Something went wrong.",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Options {
    pub if_exists: IfExists,
    /// Read every copy again from the disk. Moving to another drive always does that.
    pub verify: bool,
    /// Megabytes in a second. Zero: as fast as it goes.
    pub limit: u32,
    /// Also files that first have to be downloaded from the cloud.
    pub online: bool,
}

impl Default for Options {
    fn default() -> Self {
        Options { if_exists: IfExists::Ask, verify: false, limit: 0, online: false }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct NewJob {
    pub work: Work,
    pub sources: Vec<PathBuf>,
    pub target: PathBuf,
    #[serde(default)]
    pub options: Options,
}

/// A place that is found again when its drive comes back with another letter.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Place {
    pub volume: Volume,
    pub rest: PathBuf,
}

impl Place {
    pub fn of(path: &Path) -> std::io::Result<Place> {
        let volume = platform::volume_of(path)?;
        let rest = path.strip_prefix(&volume.root).unwrap_or(Path::new("")).to_path_buf();
        Ok(Place { volume, rest })
    }
    /// As it was when the job was made.
    pub fn shown(&self) -> PathBuf {
        self.volume.root.join(&self.rest)
    }
    /// Where it is now. None: its drive is not connected.
    pub fn now(&self) -> Option<PathBuf> {
        crate::breaks::fails("drive").ok()?;
        platform::find_volume(&self.volume.id).map(|root| root.join(&self.rest))
    }
    /// How people call the drive.
    pub fn drive(&self) -> String {
        let letter = self.volume.root.to_string_lossy().trim_end_matches('\\').to_string();
        if self.volume.label.is_empty() { letter } else { format!("{} ({letter})", self.volume.label) }
    }
}

/// One of the things that the user chose, and its name in the target.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Root {
    pub from: Place,
    pub name: String,
}

/// What a backup or a restore has to know next to its files.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Plan {
    /// Of the backup: what tells it from all others.
    pub token: String,
    pub name: String,
    /// When it began to look at the files. The new date is named after it.
    pub at: i64,
    /// The date it is compared with, or the one that is restored.
    pub date: String,
    pub leave_out: Vec<String>,
    /// Restore only these. Each of them is one of the roots.
    pub paths: Vec<String>,
    /// The date that came of it. Empty: nothing had changed.
    pub made: String,
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: i64,
    pub token: String,
    pub work: Work,
    pub state: State,
    pub reason: String,
    pub roots: Vec<Root>,
    pub target: Place,
    pub options: Options,
    pub place: i64,
    pub scanned: bool,
    pub created: i64,
    pub started: Option<i64>,
    pub finished: Option<i64>,
    pub active: i64,
    /// Bytes that did not have to be copied again after an interruption.
    pub kept: u64,
    pub history: Vec<u32>,
    pub backup: Option<i64>,
    pub plan: Plan,
}

/// What somebody wants of a backup.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Wishes {
    /// Minutes from one to the next. Zero: only by hand.
    pub every: u32,
    pub keep: crate::keep::Keep,
    pub leave_out: Vec<String>,
    /// Megabytes in a second. Zero: as fast as it goes.
    pub limit: u32,
    /// Also files that first have to be downloaded from the cloud.
    pub online: bool,
}

impl Default for Wishes {
    fn default() -> Self {
        Wishes { every: 60, keep: Default::default(), leave_out: crate::leave::usual(), limit: 0, online: false }
    }
}

/// Folders that are backed up again and again, and where to.
#[derive(Debug, Clone)]
pub struct Backup {
    pub id: i64,
    pub token: String,
    pub name: String,
    /// Empty: it was opened from its drive, to take something out of it.
    pub roots: Vec<Root>,
    /// The folder that holds its dates.
    pub folder: Place,
    pub wishes: Wishes,
    pub created: i64,
    pub tried: Option<i64>,
    pub done: Option<i64>,
    pub problem: String,
    /// The newest first, as they were on the drive the last time it was there.
    pub dates: Vec<Date>,
}

/// One date of a backup, as others see it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Date {
    pub date: String,
    pub at: i64,
    pub files: u64,
    pub bytes: u64,
    pub new_files: u64,
    pub new_bytes: u64,
    pub gone: u64,
    pub missed: u64,
    pub pinned: bool,
}

#[derive(Debug, Clone)]
pub struct Item {
    pub id: i64,
    pub root: usize,
    /// Below its root. Empty: the root itself.
    pub path: String,
    pub kind: ItemKind,
    pub stamp: Stamp,
    pub state: ItemState,
    pub durable: u64,
    pub source_key: Option<String>,
    pub part_key: Option<String>,
    pub last: Option<String>,
    pub decision: Option<Decision>,
    pub note: Option<Note>,
    pub detail: Option<String>,
    /// The BLAKE3 of the whole file, as far as it is known.
    pub sum: Option<crate::copy::Sum>,
    /// Where its content is, if not at its own place: a path in the backup.
    pub origin: Option<String>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Count {
    pub files: u64,
    pub bytes: u64,
}

impl Count {
    fn add(&mut self, bytes: u64) {
        self.files += 1;
        self.bytes += bytes;
    }
    fn take(&mut self, bytes: u64) {
        self.files = self.files.saturating_sub(1);
        self.bytes = self.bytes.saturating_sub(bytes);
    }
}

/// The files of a job by what became of them.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize)]
pub struct Tally {
    pub all: Count,
    pub left: Count,
    pub done: Count,
    pub same: Count,
    pub skipped: Count,
    pub question: Count,
    pub busy: Count,
    pub failed: Count,
}

impl Tally {
    pub fn of(&mut self, state: ItemState) -> &mut Count {
        match state {
            ItemState::Waiting | ItemState::Copying | ItemState::Committing | ItemState::Removing => &mut self.left,
            ItemState::Done => &mut self.done,
            ItemState::Same => &mut self.same,
            ItemState::Skipped => &mut self.skipped,
            ItemState::Question => &mut self.question,
            ItemState::Busy => &mut self.busy,
            ItemState::Failed => &mut self.failed,
        }
    }
    pub fn found(&mut self, state: ItemState, bytes: u64) {
        self.all.add(bytes);
        self.of(state).add(bytes);
    }
    pub fn shift(&mut self, (was, bytes): (ItemState, u64), (is, now): (ItemState, u64)) {
        self.of(was).take(bytes);
        self.of(is).add(now);
        self.all.bytes = self.all.bytes.saturating_sub(bytes) + now;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_is_over_stays_over() {
        use State::*;
        let all = [
            Queued,
            Scanning,
            Running,
            Stopping,
            Paused,
            WaitingDevice,
            WaitingSpace,
            WaitingAnswer,
            Completed,
            Problems,
            Cancelled,
            Failed,
        ];
        for next in all {
            assert!(!Completed.may_become(next) && !Cancelled.may_become(next));
            assert_eq!(Problems.may_become(next), next == Queued);
            // Nothing is ever completed without having run.
            assert!(next != Completed || !Queued.may_become(next));
        }
        for state in all {
            assert_eq!(State::parse(state.text()), Some(state));
            assert!(state.is_over() || state.may_become(Cancelled), "{state:?} cannot be cancelled");
        }
    }

    #[test]
    fn a_place_is_found_again() {
        let dir = tempfile::tempdir().unwrap();
        let place = Place::of(&dir.path().join("x")).unwrap();
        assert_eq!(place.shown(), dir.path().join("x"));
        assert_eq!(place.now().unwrap(), dir.path().join("x"));
    }
}
