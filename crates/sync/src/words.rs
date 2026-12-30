//! What the computers tell each other. All of it comes from outside, so whoever reads it looks whether it can be right.

use crate::versions::Versions;
use serde::{Deserialize, Serialize};

/// What a computer does with a folder.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Way {
    #[default]
    Both,
    /// Only gives its own files.
    Send,
    /// Only takes what the others have.
    Take,
}

impl Way {
    pub fn takes(self) -> bool {
        self != Way::Send
    }
    pub fn gives(self) -> bool {
        self != Way::Take
    }
}

/// One file or folder, as a computer has it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Item {
    /// Below the shared folder, with `\` between the names.
    #[serde(rename = "p")]
    pub path: String,
    #[serde(rename = "d", skip_serializing_if = "is_not")]
    pub folder: bool,
    /// It was removed.
    #[serde(rename = "g", skip_serializing_if = "is_not")]
    pub gone: bool,
    #[serde(rename = "s")]
    pub size: u64,
    #[serde(rename = "m")]
    pub modified: u64,
    #[serde(rename = "c")]
    pub created: u64,
    #[serde(rename = "a")]
    pub attributes: u32,
    /// The checksum of the list of its blocks. Empty for folders and for what is gone.
    #[serde(rename = "h")]
    pub sum: String,
    #[serde(rename = "v")]
    pub versions: Versions,
}

fn is_not(b: &bool) -> bool {
    !b
}

impl Item {
    pub fn is_sound(&self) -> bool {
        let sum = if self.folder || self.gone {
            self.sum.is_empty()
        } else {
            self.sum.len() == 64 && self.sum.bytes().all(|b| matches!(b, b'0'..=b'9' | b'a'..=b'f'))
        };
        sum && self.size <= crate::index::LARGEST
            && self.modified <= i64::MAX as u64
            && self.created <= i64::MAX as u64
            && self.versions.is_sound()
            && !self.versions.is_empty()
            && crate::names::is_sound(&self.path)
    }

    /// Nothing has to be fetched to make one out of the other.
    pub fn same_content(&self, other: &Item) -> bool {
        self.gone == other.gone && (self.gone || (self.folder == other.folder && self.sum == other.sum))
    }

    /// Which of two versions stays when neither knew of the other. Every computer comes to the same answer: what is there
    /// wins over what was removed, a folder over a file, the later change over the earlier.
    pub fn wins(&self, other: &Item) -> bool {
        let rank = |i: &Item| (!i.gone, i.folder, i.modified, i.sum.clone(), i.path.clone());
        rank(self) > rank(other)
    }
}

/// A shared folder, as one computer tells the other about it.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Folder {
    pub id: String,
    pub label: String,
    pub way: Way,
    pub started: bool,
    pub paused: bool,
    /// Everything in it was read at least once.
    pub looked: bool,
    /// It was first shared by this computer.
    pub maker: bool,
    /// Which list of files this is. After a power cut it is a new one.
    pub epoch: u64,
    /// How long that list is right now.
    pub last: i64,
    /// Up to where the other one's list is known here: which list, and how far.
    pub have: (u64, i64),
    pub files: u64,
    pub bytes: u64,
}

/// How far something is that is sent once.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Stage {
    /// Only where it comes from: what is in the folders is being looked at.
    Counting,
    /// The other side has not said yes yet.
    Asked,
    Going,
    Done,
    Refused,
    Stopped,
}

impl Stage {
    pub fn is_over(self) -> bool {
        matches!(self, Stage::Done | Stage::Refused | Stage::Stopped)
    }
}

/// What two computers say about something that is sent once.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "say", rename_all = "snake_case")]
pub enum Say {
    /// Whoever sends: this is waiting here for you.
    Offer { label: String, files: u64, bytes: u64 },
    /// Whoever takes: so much of it is here.
    At { stage: Stage, files: u64, bytes: u64, missed: u64 },
    /// Whoever sends: it was taken back.
    Stop,
}

/// A file or folder in something that is sent once.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Listed {
    pub n: i64,
    #[serde(rename = "p")]
    pub path: String,
    #[serde(rename = "d", skip_serializing_if = "is_not")]
    pub folder: bool,
    #[serde(rename = "s")]
    pub size: u64,
    #[serde(rename = "m")]
    pub modified: u64,
    #[serde(rename = "c")]
    pub created: u64,
    #[serde(rename = "a")]
    pub attributes: u32,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "want", rename_all = "snake_case")]
pub enum Want {
    /// The list of the blocks of a file.
    Blocks { folder: String, path: String, sum: String },
    /// A part of a file.
    Data { folder: String, path: String, sum: String, at: u64, size: u32 },
    /// What is in something that is sent once, after this number.
    List { parcel: String, after: i64 },
    /// A part of a file in it.
    Piece { parcel: String, n: i64, at: u64, size: u32 },
    /// So many bytes that mean nothing, to see how fast the line is.
    Trial { size: u32 },
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "word", rename_all = "snake_case")]
pub enum Word {
    /// `run` is another number each time the program starts.
    Hello {
        name: String,
        version: String,
        run: u64,
        port: u16,
        /// There is a clipboard that something can be sent to.
        #[serde(default)]
        clips: bool,
    },
    /// All folders that are shared with the one who hears this.
    Folders {
        folders: Vec<Folder>,
    },
    /// What has changed in a folder up to `upto`.
    Items {
        folder: String,
        epoch: u64,
        first: bool,
        upto: i64,
        items: Vec<Item>,
    },
    Parcel {
        id: String,
        say: Say,
    },
    /// Something that was copied, with its data. `auto`: nobody has clicked for this one.
    Clip {
        auto: bool,
    },
    Ask {
        id: u64,
        want: Want,
    },
    Here {
        id: u64,
    },
    Sorry {
        id: u64,
        why: String,
    },
    Ping,
}
