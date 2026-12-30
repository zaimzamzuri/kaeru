//! Where an agent may look, and where something may go. Whatever it writes, it never gets out of the chosen folders.

use crate::keep::{Folder, May};
use crate::{No, no};
use portal::places::{self, Root};
use std::path::{Path, PathBuf};

pub struct Scope<'a> {
    pub folders: &'a [Folder],
    /// Where Kaeru keeps its own notes and keys. Never for anybody.
    pub own: &'a Path,
}

fn outside(told: &str) -> No {
    let why = format!("{told} is in none of the folders that the user chose for agents. `overview` lists them.");
    No { place: told.into(), ..no("not_allowed", why) }
}

/// The part of a path below a folder, as `a/b`. None: it is somewhere else.
fn below(folder: &Path, told: &str) -> Option<String> {
    let flat = |t: &str| if cfg!(windows) { t.replace('\\', "/") } else { t.to_string() };
    let (root, told) = (flat(&folder.to_string_lossy()), flat(told));
    let root = root.trim_end_matches('/');
    let rest = told.get(root.len()..)?;
    let same = if cfg!(windows) {
        told[..root.len()].to_lowercase() == root.to_lowercase()
    } else {
        told[..root.len()] == *root
    };
    if !same {
        return None;
    }
    match rest.strip_prefix('/') {
        Some(rest) => Some(rest.trim_end_matches('/').to_string()),
        None => rest.is_empty().then(String::new),
    }
}

impl Scope<'_> {
    /// Something that is there, if somebody with these rights may name it.
    pub fn find(&self, told: &str, may: May) -> Result<PathBuf, No> {
        let mut seen = false;
        // The rights of one folder inside another one are those that go further.
        for folder in self.folders {
            let Some(rest) = below(&folder.path, told) else { continue };
            let root = Root::new(&folder.path).map_err(|_| No {
                later: true,
                ..no("not_there", format!("{} is not there right now.", folder.path.display()))
            })?;
            let at = root.find(&rest).map_err(|e| match e {
                places::No::Bad => outside(told),
                places::No::Gone => no("not_there", format!("{told} is not there.")),
                places::No::Trouble(why) => no("did_not_work", format!("{told}: {why}")),
            })?;
            let real = platform::true_path(&at).map_err(|e| no("did_not_work", format!("{told}: {e}")))?;
            let own = platform::true_path(self.own).unwrap_or_else(|_| self.own.to_path_buf());
            if real == own || platform::is_within(&real, &own) {
                return Err(outside(told));
            }
            seen = true;
            if folder.may >= may {
                return Ok(at);
            }
        }
        Err(if seen {
            let why = format!("Agents may only look at {told}. The user can change that in Kaeru's settings.");
            No { place: told.into(), ..no("only_look", why) }
        } else {
            outside(told)
        })
    }

    pub fn find_folder(&self, told: &str, may: May) -> Result<PathBuf, No> {
        let at = self.find(told, may)?;
        if std::fs::metadata(platform::long(&at)).is_ok_and(|m| m.is_dir()) {
            Ok(at)
        } else {
            Err(no("not_a_folder", format!("{told} is not a folder.")))
        }
    }

    /// Whether something may be named to an agent. It does not have to be there any more.
    pub fn sees(&self, path: &Path) -> bool {
        let told = path.to_string_lossy();
        self.folders.iter().any(|f| below(&f.path, &told).is_some_and(|rest| !rest.split('/').any(|n| n == "..")))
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
            let done = std::process::Command::new("cmd").args(["/c", "mklink", "/J"]).arg(at).arg(to).output().unwrap();
            assert!(done.status.success(), "{done:?}");
        }
    }

    #[test]
    fn an_agent_never_gets_out() {
        let dir = tempfile::tempdir().unwrap();
        let at = |name: &str| name.split('/').fold(dir.path().to_path_buf(), |at, part| at.join(part));
        for folder in ["work/deep", "work too", "safe", "work/kaeru/keys"] {
            std::fs::create_dir_all(at(folder)).unwrap();
        }
        for file in ["work/a.txt", "work/deep/b.txt", "work too/secret.txt", "work/kaeru/page.dat"] {
            std::fs::write(at(file), "x").unwrap();
        }
        link(&at("work/way"), &at("work too"));
        let folders =
            [Folder { id: 1, path: at("work"), may: May::Look }, Folder { id: 2, path: at("safe"), may: May::Change }];
        let own = at("work/kaeru");
        let scope = Scope { folders: &folders, own: &own };
        let told = |name: &str| at(name).to_string_lossy().into_owned();
        assert_eq!(scope.find(&told("work/deep/b.txt"), May::Look).unwrap(), at("work").join("deep").join("b.txt"));
        assert_eq!(scope.find(&told("work"), May::Look).unwrap(), at("work"));
        assert_eq!(scope.find_folder(&format!("{}/", told("safe")), May::Change).unwrap(), at("safe"));
        if cfg!(windows) {
            assert!(scope.find(&told("work/a.txt").replace('/', "\\").to_uppercase(), May::Look).is_ok());
        }
        assert_eq!(scope.find(&told("work/a.txt"), May::Change).unwrap_err().code, "only_look");
        assert_eq!(scope.find(&told("work/none.txt"), May::Look).unwrap_err().code, "not_there");
        assert_eq!(scope.find_folder(&told("work/a.txt"), May::Look).unwrap_err().code, "not_a_folder");
        let mut bad = ["work too/secret.txt", "work/../work too/secret.txt", "work/way/secret.txt", "work/way"]
            .map(told)
            .to_vec();
        bad.extend(["work/deep/../../work too", "work/kaeru/page.dat", "work/kaeru", "work/kaeru/keys"].map(told));
        bad.extend(["", ".", "work/a.txt", "C:", "C:\\", "\\\\?\\C:\\Windows", "/", "/etc/passwd"].map(String::from));
        bad.push(format!("{}::$DATA", told("work/a.txt")));
        for bad in bad {
            assert_eq!(scope.find(&bad, May::Look).unwrap_err().code, "not_allowed", "{bad:?}");
        }
        assert!(scope.sees(&at("work/long gone.txt")) && !scope.sees(&at("work too/secret.txt")));
        assert!(!scope.sees(&at("work/../work too")));
    }
}
