//! Where something is, whatever letter its drive has today.

use platform::Volume;
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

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
