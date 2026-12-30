//! Which file somebody means. Whatever a browser says, it never gets out of the folder that was shared.

use std::io;
use std::path::{Path, PathBuf};
use sync::names;

#[derive(Debug, PartialEq)]
pub enum No {
    /// The name can never be right, or leads somewhere else.
    Bad,
    /// It is not there.
    Gone,
    Trouble(String),
}

impl From<io::Error> for No {
    fn from(e: io::Error) -> No {
        match e.kind() {
            io::ErrorKind::NotFound => No::Gone,
            io::ErrorKind::PermissionDenied => No::Bad,
            _ => No::Trouble(e.to_string()),
        }
    }
}

/// A shared folder that is there right now.
pub struct Root {
    pub path: PathBuf,
    /// The same as the system calls it.
    real: PathBuf,
}

impl Root {
    pub fn new(path: &Path) -> Result<Root, No> {
        let real = platform::true_path(path).map_err(|_| No::Gone)?;
        if !std::fs::metadata(platform::long(path)).is_ok_and(|m| m.is_dir()) {
            return Err(No::Gone);
        }
        Ok(Root { path: path.into(), real })
    }

    /// Where something is that is there. `told` is written as in an address: `a/b.txt`. Empty: the folder itself.
    pub fn find(&self, told: &str) -> Result<PathBuf, No> {
        let at = self.place(told)?;
        let meta = std::fs::symlink_metadata(platform::long(&at))?;
        if platform::is_link(&meta) {
            return Err(No::Bad);
        }
        self.is_inside(&at)?;
        Ok(at)
    }

    /// Where something new goes. The folder that it is put into has to be there.
    pub fn free(&self, told: &str) -> Result<PathBuf, No> {
        if told.is_empty() {
            return Err(No::Bad);
        }
        let at = self.place(told)?;
        let folder = at.parent().ok_or(No::Bad)?;
        if !std::fs::symlink_metadata(platform::long(folder))?.is_dir() {
            return Err(No::Bad);
        }
        self.is_inside(folder)?;
        // What has this name may be replaced later, but never something that leads somewhere else.
        if std::fs::symlink_metadata(platform::long(&at)).is_ok_and(|m| platform::is_link(&m)) {
            return Err(No::Bad);
        }
        Ok(at)
    }

    fn place(&self, told: &str) -> Result<PathBuf, No> {
        if told.is_empty() {
            return Ok(self.path.clone());
        }
        // A `\` is part of no name. Taken for one it would be a second way to write the same path.
        if told.contains('\\') {
            return Err(No::Bad);
        }
        names::below(&self.path, &told.replace('/', "\\")).map_err(|_| No::Bad)
    }

    /// The system is asked where this really is. A name alone proves nothing: a folder on the way can lead somewhere else.
    pub fn is_inside(&self, at: &Path) -> Result<(), No> {
        let real = platform::true_path(at)?;
        if real == self.real || platform::is_within(&real, &self.real) { Ok(()) } else { Err(No::Bad) }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn link(at: &Path, to: &Path) {
        #[cfg(unix)]
        std::os::unix::fs::symlink(to, at).unwrap();
        #[cfg(windows)]
        {
            // A junction needs no special rights, so this is the one that anybody could make.
            let done = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap();
            assert!(done.status.success(), "{done:?}");
        }
    }

    #[test]
    fn nobody_gets_out() {
        let dir = tempfile::tempdir().unwrap();
        let (mine, other) = (dir.path().join("shared"), dir.path().join("shared too"));
        for folder in [&mine.join("deep"), &other] {
            std::fs::create_dir_all(folder).unwrap();
        }
        std::fs::write(mine.join("deep/a.txt"), "a").unwrap();
        std::fs::write(other.join("secret.txt"), "secret").unwrap();
        std::fs::create_dir(mine.join(".kaeru")).unwrap();
        std::fs::write(mine.join(".kaeru/folder.json"), "{}").unwrap();
        link(&mine.join("way"), &other);
        let root = Root::new(&mine).unwrap();
        assert_eq!(root.find("deep/a.txt").unwrap(), mine.join("deep").join("a.txt"));
        assert_eq!(root.find("").unwrap(), mine);
        assert_eq!(root.find("deep/b.txt"), Err(No::Gone));
        let outside = other.join("secret.txt").to_string_lossy().replace('\\', "/");
        let bad = [
            "..",
            "../shared too/secret.txt",
            "deep/../../shared too/secret.txt",
            "deep/..",
            "./deep",
            "deep//a.txt",
            "/deep/a.txt",
            "deep/",
            r"..\shared too\secret.txt",
            r"deep\a.txt",
            "way",
            "way/secret.txt",
            ".kaeru",
            ".KAERU/folder.json",
            "deep/a.txt::$DATA",
            "deep/a.txt:other",
            "deep/a.txt.",
            "deep/a.txt ",
            "deep/a.txt\0.png",
            "C:/Windows/win.ini",
            "//localhost/c$/Windows/win.ini",
            "//?/C:/Windows/win.ini",
            "NUL",
            "deep/con.txt",
            &outside,
        ];
        for bad in bad {
            assert_eq!(root.find(bad), Err(No::Bad), "{bad:?}");
            assert_eq!(root.free(bad), Err(No::Bad), "{bad:?}");
        }
        assert_eq!(root.free("deep/new.txt").unwrap(), mine.join("deep").join("new.txt"));
        assert_eq!(root.free("way/new.txt"), Err(No::Bad));
        assert_eq!(root.free("nowhere/new.txt"), Err(No::Gone));
        assert!(root.free("deep/a.txt/new.txt").is_err() && root.free("").is_err());
        // Another folder whose name only begins in the same way is another folder.
        assert_eq!(root.is_inside(&other), Err(No::Bad));
        assert!(Root::new(&dir.path().join("nowhere")).is_err() && Root::new(&mine.join("deep/a.txt")).is_err());
    }
}
