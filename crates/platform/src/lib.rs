//! What each system does in its own way. The engine only knows the functions named here, so another system needs another
//! module with the same names and nothing else.

#[cfg(windows)]
mod windows;
#[cfg(windows)]
pub use windows::*;

#[cfg(not(windows))]
compile_error!("Kaeru runs on Windows for now. Another system needs its own module here, see docs/ARCHITECTURE.md.");

use serde::{Deserialize, Serialize};
use std::path::PathBuf;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Fixed,
    Removable,
    Network,
    Other,
}

/// A drive as it is right now. Its letter can change, its `id` cannot.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Volume {
    pub id: String,
    pub root: PathBuf,
    pub label: String,
    pub format: String,
    pub kind: Kind,
    /// The physical disks below it. Empty: the system does not say.
    pub disks: Vec<u32>,
    /// A disk with a moving head. None: the system does not say.
    pub spins: Option<bool>,
    pub usb: bool,
    /// Files can carry extra streams, such as the note that they came from the internet.
    pub streams: bool,
}

impl Volume {
    /// What FAT32 cannot hold.
    pub fn largest_file(&self) -> u64 {
        if self.format.eq_ignore_ascii_case("FAT32") || self.format.eq_ignore_ascii_case("FAT") {
            u64::from(u32::MAX)
        } else {
            u64::MAX
        }
    }

    /// FAT keeps times in steps of two seconds.
    pub fn coarse_times(&self) -> bool {
        !self.format.eq_ignore_ascii_case("NTFS") && !self.format.eq_ignore_ascii_case("ReFS")
    }
}

/// How a file looks from outside. Times are in the system's own steps of 100 nanoseconds.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Stamp {
    pub size: u64,
    pub modified: u64,
    pub created: u64,
    pub attributes: u32,
}

impl Stamp {
    /// The same content as far as size and time tell.
    pub fn same_content(&self, other: &Stamp, coarse: bool) -> bool {
        let steps = if coarse { 20_000_000 } else { 0 };
        self.size == other.size && self.modified.abs_diff(other.modified) <= steps
    }
}

/// A moment as a clock and a calendar show it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Local {
    pub year: u32,
    pub month: u32,
    pub day: u32,
    pub hour: u32,
    pub minute: u32,
    pub second: u32,
}

impl Local {
    /// Days since the 1st of March of the year 0, for counting days and weeks.
    pub fn days(&self) -> u32 {
        // A year that begins in March has its odd day at the end.
        let (year, month) = if self.month > 2 { (self.year, self.month - 3) } else { (self.year - 1, self.month + 9) };
        year * 365 + year / 4 - year / 100 + year / 400 + (month * 153 + 2) / 5 + self.day - 1
    }
}

/// How a file is opened for copying.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Way {
    /// Past the system's cache. Every position, length and buffer has to be a multiple of `STEP`.
    Direct,
    Usual,
}

/// The largest sector of any disk in use, so that direct reading and writing works everywhere.
pub const STEP: usize = 4096;
