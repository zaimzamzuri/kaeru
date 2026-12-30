//! New folders, other names, other places, and what has to go. Nothing is ever overwritten or deleted here: what goes is moved
//! to the Recycle Bin, or into `.kaeru\old` of its folder, where it stays for a month.

use crate::places::{No, Root};
use std::path::{Path, PathBuf};
use sync::names::OURS;

/// So many days something stays that was removed or replaced.
pub const DAYS: u32 = 30;

fn taken(name: &str) -> No {
    No::Trouble(format!("\"{name}\" is there already."))
}

fn last(told: &str) -> &str {
    told.rsplit('/').next().unwrap_or(told)
}

pub fn joined(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.into() } else { format!("{folder}/{name}") }
}

fn is_there(at: &Path) -> bool {
    std::fs::symlink_metadata(platform::long(at)).is_ok()
}

pub fn make_folder(root: &Root, told: &str) -> Result<(), No> {
    let at = root.free(told)?;
    match std::fs::create_dir(platform::long(&at)) {
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => Err(taken(last(told))),
        done => Ok(done?),
    }
}

/// Whether both are one and the same file, only written in another way: then a new name with other capitals is no clash.
fn is_same(a: &Path, b: &Path) -> bool {
    platform::key_of(a).is_ok_and(|a| platform::key_of(b).is_ok_and(|b| a == b))
}

pub fn rename(root: &Root, told: &str, name: &str) -> Result<(), No> {
    if told.is_empty() || name.contains('/') {
        return Err(No::Bad);
    }
    let from = root.find(told)?;
    let folder = told.rsplit_once('/').map_or("", |(f, _)| f);
    let to = root.free(&joined(folder, name))?;
    if is_there(&to) && !is_same(&from, &to) {
        return Err(taken(name));
    }
    Ok(platform::publish(&from, &to, false)?)
}

#[derive(Debug, PartialEq)]
pub enum Moved {
    Done,
    /// It has to go to another drive. That is copying, and a job of its own.
    Far(PathBuf, PathBuf),
}

/// Into another folder, which can be in another shared one.
pub fn shift(from: &Root, told: &str, to: &Root, folder: &str) -> Result<Moved, No> {
    if told.is_empty() {
        return Err(No::Bad);
    }
    let (source, target) = (from.find(told)?, to.find(folder)?);
    let real = |at: &Path| platform::true_path(at).map_err(No::from);
    if platform::is_within(&real(&target)?, &real(&source)?) {
        return Err(No::Trouble("A folder cannot go into itself.".into()));
    }
    let name = last(told);
    let new = to.free(&joined(folder, name))?;
    if is_there(&new) {
        return Err(taken(name));
    }
    let drive = |at: &Path| platform::volume_of(at).map(|v| v.id).map_err(No::from);
    if drive(&source)? != drive(&target)? {
        return Ok(Moved::Far(source, target));
    }
    platform::publish(&source, &new, false)?;
    Ok(Moved::Done)
}

/// Out of sight, but still there. Whether it is in the Recycle Bin, and not in Kaeru's own folder.
pub fn remove(root: &Root, told: &str, bin: bool) -> Result<bool, No> {
    if told.is_empty() {
        return Err(No::Bad);
    }
    let at = root.find(told)?;
    // Not every drive has a bin, and what is too large for one would be gone for good. Then it is kept here.
    if bin && platform::to_bin(&at).is_ok() && !is_there(&at) {
        return Ok(true);
    }
    put_away(root, told, &at).map(|()| false)
}

pub fn put_away(root: &Root, told: &str, at: &Path) -> Result<(), No> {
    own_folder(root)?;
    let old = sync::old::place(&root.path, &told.replace('/', "\\"))?;
    match platform::publish(at, &old, false) {
        Err(_) if platform::is_in_use(at) => Err(No::Trouble("It is open in another program.".into())),
        done => Ok(done?),
    }
}

/// Kaeru's own folder inside a shared one. Nobody sees it, and nobody gets at it through the page.
pub fn own_folder(root: &Root) -> Result<PathBuf, No> {
    let own = root.path.join(OURS);
    if !is_there(&own) {
        std::fs::create_dir(platform::long(&own))?;
        let _ = platform::set_hidden(&own, true);
    }
    root.is_inside(&own)?;
    Ok(own)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nothing_is_lost() {
        let dir = tempfile::tempdir().unwrap();
        let (one, two) = (dir.path().join("one"), dir.path().join("two"));
        std::fs::create_dir_all(one.join("a/b")).unwrap();
        std::fs::create_dir(&two).unwrap();
        std::fs::write(one.join("a/x.txt"), "x").unwrap();
        std::fs::write(one.join("y.txt"), "y").unwrap();
        std::fs::write(two.join("y.txt"), "other").unwrap();
        let (r1, r2) = (Root::new(&one).unwrap(), Root::new(&two).unwrap());
        make_folder(&r1, "new").unwrap();
        assert!(matches!(make_folder(&r1, "new"), Err(No::Trouble(_))) && make_folder(&r1, "no/where").is_err());
        rename(&r1, "a/x.txt", "z.txt").unwrap();
        rename(&r1, "a/z.txt", "Z.txt").unwrap();
        assert!(std::fs::read_dir(one.join("a")).unwrap().any(|e| e.unwrap().file_name() == "Z.txt"));
        assert!(matches!(rename(&r1, "y.txt", "a"), Err(No::Trouble(_))));
        for bad in ["../z.txt", "b/z.txt", "", ".kaeru", "con", "a:b"] {
            assert_eq!(rename(&r1, "y.txt", bad), Err(No::Bad), "{bad}");
        }
        // Into itself, over something else, and into another shared folder.
        assert!(matches!(shift(&r1, "a", &r1, "a/b"), Err(No::Trouble(_))) && shift(&r1, "", &r2, "").is_err());
        assert!(matches!(shift(&r1, "y.txt", &r2, ""), Err(No::Trouble(_))));
        assert_eq!(std::fs::read_to_string(two.join("y.txt")).unwrap(), "other");
        assert_eq!(shift(&r1, "a", &r2, ""), Ok(Moved::Done));
        assert_eq!(std::fs::read_to_string(two.join("a/Z.txt")).unwrap(), "x");
        // What is removed is still there, also a second time in the same minute.
        remove(&r1, "y.txt", false).unwrap();
        std::fs::write(one.join("y.txt"), "y again").unwrap();
        remove(&r1, "y.txt", false).unwrap();
        remove(&r2, "a", false).unwrap();
        assert!(!one.join("y.txt").exists() && !two.join("a").exists());
        let old = |of: &Path| {
            std::fs::read_dir(of.join(".kaeru/old")).unwrap().map(|e| e.unwrap().path()).collect::<Vec<_>>()
        };
        let kept: usize = old(&one).iter().map(|d| std::fs::read_dir(d).unwrap().count()).sum();
        assert_eq!(kept, 2);
        assert_eq!(std::fs::read_to_string(old(&two)[0].join("a/Z.txt")).unwrap(), "x");
        assert!(
            remove(&r1, "", false).is_err()
                && remove(&r1, ".kaeru", false).is_err()
                && remove(&r1, "gone", false).is_err()
        );
    }
}
