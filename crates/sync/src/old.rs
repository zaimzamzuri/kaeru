//! Where things go that are replaced or removed: `.kaeru\old` in the shared folder, with the date of that minute. Nothing is
//! deleted before the days are over that the user wants to keep it.

use crate::names::{self, OURS};
use platform::long;
use std::io;
use std::path::{Path, PathBuf};

/// A free place among the old versions.
pub fn place(root: &Path, name: &str) -> io::Result<PathBuf> {
    let at = platform::local(platform::now());
    let date = format!("{:04}-{:02}-{:02} {:02}-{:02}", at.year, at.month, at.day, at.hour, at.minute);
    let old = root.join(OURS).join("old");
    let mut place = names::at(&old.join(&date), name);
    for n in 2.. {
        match std::fs::create_dir_all(long(place.parent().unwrap_or(&old))) {
            Ok(()) => break,
            // In the same minute a file went there that has the name of a folder of this one.
            Err(e) if n > 20 => return Err(e),
            Err(_) => place = names::at(&old.join(format!("{date} ({n})")), name),
        }
    }
    let file = place.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let mut free = place;
    for n in 2.. {
        if std::fs::symlink_metadata(long(&free)).is_err() {
            break;
        }
        free.set_file_name(format!("{file} ({n})"));
    }
    Ok(free)
}

/// Removes what is older than so many days. 0: never. Before each date it is asked whether the folder is still there.
pub fn tidy(root: &Path, days: u32, is_there: &dyn Fn() -> bool) {
    if days == 0 {
        return;
    }
    let today = platform::local(platform::now()).days();
    for entry in std::fs::read_dir(long(&root.join(OURS).join("old"))).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let name = name.split(" (").next().unwrap_or_default();
        let numbers: Vec<u32> = name.split(['-', ' ']).filter_map(|n| n.parse().ok()).collect();
        // Only folders that carry a date of Kaeru's own.
        let [year, month @ 1..=12, day @ 1..=31, hour, minute] = numbers[..] else { continue };
        let date = platform::Local { year, month, day, hour, minute, second: 0 };
        let ours = name == format!("{year:04}-{month:02}-{day:02} {hour:02}-{minute:02}");
        if ours && year >= 2020 && date.days() + days < today && is_there() {
            clear(&entry.path());
        }
    }
}

/// A whole folder of old versions, without following links.
fn clear(folder: &Path) {
    for entry in std::fs::read_dir(long(folder)).into_iter().flatten().flatten() {
        let Ok(meta) = entry.metadata() else { continue };
        if meta.is_dir() && !platform::is_link(&meta) {
            clear(&entry.path());
        } else {
            let _ = platform::unlock(&entry.path());
            let _ = std::fs::remove_file(long(&entry.path()));
        }
    }
    let _ = std::fs::remove_dir(long(folder));
}
