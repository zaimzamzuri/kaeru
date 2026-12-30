//! A folder: on another drive, on a NAS, or in what some program carries into a cloud by itself.

use super::{Flow, Result, Store, Trouble};
use platform::long;
use std::io::{self, Read, Write};
use std::path::{Path, PathBuf};

pub struct Folder(PathBuf);

impl Folder {
    pub fn new(path: &str) -> std::result::Result<Folder, String> {
        let path = Path::new(path);
        if path.is_absolute() { Ok(Folder(path.into())) } else { Err("Give the whole path of the folder.".into()) }
    }

    fn at(&self, name: &str) -> PathBuf {
        name.split('/').fold(self.0.clone(), |at, part| at.join(part))
    }

    fn trouble(&self, e: &io::Error) -> Trouble {
        let code = e.raw_os_error().unwrap_or(0);
        if platform::NO_ROOM.contains(&code) {
            Trouble::Full("There is no room left.".into())
        } else if !long(&self.0).is_dir() {
            Trouble::Away(format!("{} is not there right now.", self.0.display()))
        } else if e.kind() == io::ErrorKind::NotFound {
            Trouble::Gone
        } else if e.kind() == io::ErrorKind::PermissionDenied {
            Trouble::Refused(format!("{}: {e}", self.0.display()))
        } else {
            Trouble::Other(format!("{}: {e}", self.0.display()))
        }
    }
}

impl Store for Folder {
    /// Only the last folder is made: a path that is wrong, or a drive that is not there, should be heard of.
    fn begin(&self) -> Result<()> {
        match std::fs::create_dir(long(&self.0)) {
            Err(e) if e.kind() != io::ErrorKind::AlreadyExists => Err(self.trouble(&e)),
            _ => Ok(()),
        }
    }

    fn put(&self, name: &str, data: &[u8], flow: &Flow) -> Result<()> {
        if !long(&self.0).is_dir() {
            return Err(Trouble::Away(format!("{} is not there right now.", self.0.display())));
        }
        let at = self.at(name);
        let part = self.at(&format!("{name}.part"));
        let write = || -> io::Result<()> {
            std::fs::create_dir_all(long(at.parent().unwrap_or(&self.0)))?;
            let mut file = std::fs::File::create(long(&part))?;
            let (mut from, mut room) = (flow.out(data), vec![0; super::STEP]);
            loop {
                let n = from.read(&mut room)?;
                if n == 0 {
                    break;
                }
                file.write_all(&room[..n])?;
            }
            file.sync_all()?;
            drop(file);
            platform::publish(&part, &at, true)
        };
        write().map_err(|e| {
            let trouble = if flow.is_over() { Trouble::Stopped } else { self.trouble(&e) };
            let _ = std::fs::remove_file(long(&part));
            trouble
        })
    }

    fn get(&self, name: &str, most: u64) -> Result<Vec<u8>> {
        let mut out = Vec::new();
        let read = |out: &mut Vec<u8>| std::fs::File::open(long(&self.at(name)))?.take(most + 1).read_to_end(out);
        read(&mut out).map_err(|e| self.trouble(&e))?;
        if out.len() as u64 > most { Err(Trouble::Other(format!("{name} is larger than it can be."))) } else { Ok(out) }
    }

    fn list(&self, folder: &str) -> Result<Vec<(String, u64)>> {
        let mut out = Vec::new();
        let mut open = vec![folder.to_string()];
        while let Some(folder) = open.pop() {
            let all = match std::fs::read_dir(long(&self.at(&folder))) {
                Ok(all) => all,
                Err(e) => match self.trouble(&e) {
                    Trouble::Gone => continue,
                    trouble => return Err(trouble),
                },
            };
            for entry in all {
                let entry = entry.map_err(|e| self.trouble(&e))?;
                let name = format!("{folder}/{}", entry.file_name().to_string_lossy());
                let meta = entry.metadata().map_err(|e| self.trouble(&e))?;
                if meta.is_dir() {
                    open.push(name);
                } else {
                    out.push((name, meta.len()));
                }
            }
        }
        Ok(out)
    }

    fn remove(&self, name: &str) -> Result<()> {
        match std::fs::remove_file(long(&self.at(name))).map_err(|e| self.trouble(&e)) {
            Err(Trouble::Gone) => Ok(()),
            other => other,
        }
    }
}

#[test]
fn a_folder_does_it_all() {
    let dir = tempfile::tempdir().unwrap();
    let store = Folder::new(dir.path().to_str().unwrap()).unwrap();
    super::does_it_all(&store);
    // A drive that is not connected is not an empty one.
    let away = Folder::new(dir.path().join("away").to_str().unwrap()).unwrap();
    assert!(matches!(away.list("dates"), Err(Trouble::Away(_))));
    assert!(matches!(away.get("kaeru.json", 9), Err(Trouble::Away(_))));
    assert!(matches!(away.put("kaeru.json", b"x", &Flow::default()), Err(Trouble::Away(_))));
    assert!(matches!(away.remove("kaeru.json"), Err(Trouble::Away(_))) && !dir.path().join("away").exists());
    away.begin().unwrap();
    assert_eq!(away.list("dates").unwrap(), []);
    let deeper = Folder::new(dir.path().join("no/way").to_str().unwrap()).unwrap();
    assert!(matches!(deeper.begin(), Err(Trouble::Away(_))));
    assert!(Folder::new("some/where").is_err());
}
