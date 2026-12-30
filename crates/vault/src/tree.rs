//! Where everything in a vault lies. All folders lie beside each other in `d`, by a name that nobody can read, and each one has a
//! number by which its things are found:
//!
//! ```text
//! vault.cryptomator, masterkey.cryptomator
//! d/BZ/R4VZ…/5Tyv….c9r            a file
//! d/BZ/R4VZ…/FHTa….c9r/dir.c9r    a folder: the number of the folder is in this small file
//! d/BZ/R4VZ…/IjTs….c9s/name.c9s   something with a very long name, which is in this small file
//! ```
//!
//! What is new is made in `.kaeru/parts` and gets its name when all of it is there and was read again.

use crate::file::{self, Reader, seal};
use crate::keys::{self, CONFIG, Keys, MASTER};
use crate::{locked, new_id};
use engine::breaks;
use platform::{Stamp, Way, long};
use serde::Serialize;
use std::collections::HashMap;
use std::fmt;
use std::fs::File;
use std::io::{self, Cursor, Read, Write};
use std::path::{Path, PathBuf};
use std::sync::Mutex;

/// Small files in the vault are never larger than this.
const SMALL: u64 = 64 << 10;
/// Nobody works on something for so long without changing it.
const LEFT_BEHIND: i64 = 24 * 3600 * 1000;
const README: &str = "Read me.txt";

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    Stopped,
    /// There is no room left, so nothing more can come.
    Full(String),
    Other(String),
}

pub type Result<T> = std::result::Result<T, Trouble>;

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::Stopped => f.write_str("It was stopped."),
            Trouble::Full(why) | Trouble::Other(why) => f.write_str(why),
        }
    }
}

impl From<io::Error> for Trouble {
    fn from(e: io::Error) -> Self {
        if e.kind() == io::ErrorKind::Interrupted {
            Trouble::Stopped
        } else if e.raw_os_error().is_some_and(|c| platform::NO_ROOM.contains(&c)) {
            Trouble::Full("There is no room left on this drive.".into())
        } else {
            Trouble::Other(e.to_string())
        }
    }
}

fn other<T>(why: impl Into<String>) -> Result<T> {
    Err(Trouble::Other(why.into()))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    File,
    Folder,
    Link,
}

/// Something in a vault.
#[derive(Debug, Clone, PartialEq)]
pub struct Node {
    pub name: String,
    pub kind: Kind,
    /// What is in it, without what the sealing adds.
    pub size: u64,
    /// In the steps of the file system.
    pub modified: u64,
    at: PathBuf,
}

/// What a folder has in it.
#[derive(Debug, Default)]
pub struct Listing {
    pub nodes: Vec<Node>,
    /// So many have a name that this key does not open: often the second version that a sync has made.
    pub strange: usize,
}

pub struct Vault {
    root: PathBuf,
    keys: Keys,
    /// The number by which it is known, wherever it lies.
    pub id: String,
    shorten: usize,
    /// The numbers of the folders that were looked into.
    ids: Mutex<HashMap<String, String>>,
}

/// The folder that something is in, and its name.
pub fn split(path: &str) -> (&str, &str) {
    path.rsplit_once('/').unwrap_or(("", path))
}

pub fn join(folder: &str, name: &str) -> String {
    if folder.is_empty() { name.into() } else { format!("{folder}/{name}") }
}

/// Whether every system can have a file of this name, so that a vault opens the same everywhere.
pub fn is_name(name: &str) -> bool {
    if name.is_empty() || name.encode_utf16().count() > 255 || name.ends_with(['.', ' ']) {
        return false;
    }
    let bare = name.split('.').next().unwrap_or_default().trim_end().to_lowercase();
    let numbered = |of: &str| bare.strip_prefix(of).is_some_and(|n| n.len() == 1 && n.as_bytes()[0].is_ascii_digit());
    !name.chars().any(|c| c < ' ' || r#"<>:"/\|?*"#.contains(c))
        && !["con", "prn", "aux", "nul"].contains(&bare.as_str())
        && !numbered("com")
        && !numbered("lpt")
}

fn small(at: &Path) -> io::Result<Vec<u8>> {
    let mut out = Vec::new();
    File::open(long(at))?.take(SMALL).read_to_end(&mut out)?;
    Ok(out)
}

/// Writes a small file and comes back when the disk has it.
fn write(at: &Path, data: &[u8]) -> io::Result<()> {
    let mut file = File::create(long(at))?;
    file.write_all(data)?;
    platform::settle(&file)
}

/// How `masterkey.cryptomator` is found, also when only its second copy is left.
fn master_of(root: &Path) -> io::Result<Vec<u8>> {
    let first = small(&root.join(MASTER));
    if first.as_ref().is_ok_and(|m| serde_json::from_slice::<serde_json::Value>(m).is_ok()) {
        return first;
    }
    for entry in std::fs::read_dir(long(root))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.starts_with(MASTER) && name.ends_with(".bkup") {
            return small(&root.join(name));
        }
    }
    first
}

/// Whether there is a vault in this folder.
pub fn is_vault(root: &Path) -> bool {
    root.join(CONFIG).is_file()
}

impl Vault {
    /// Makes a new one in a folder that is empty or not there yet.
    pub fn new(root: &Path, password: &str) -> Result<Vault> {
        let was_there = long(root).is_dir();
        if was_there && std::fs::read_dir(long(root))?.next().is_some() {
            return other("There is something in this folder already. Choose an empty one, or a new name.");
        }
        std::fs::create_dir_all(long(root))?;
        let keys = Keys::new();
        let master = keys.lock(password).map_err(Trouble::Other)?;
        let id = new_id();
        let vault = Vault { root: root.into(), keys, id, shorten: 220, ids: Mutex::default() };
        vault.make_home("")?;
        write(&root.join(README), include_bytes!("Read me.txt"))?;
        write(&root.join(MASTER), &master)?;
        write(&root.join(keys::spare(&master)), &master)?;
        // This one makes it a vault.
        write(&root.join(CONFIG), vault.keys.config(&vault.id).as_bytes())?;
        Ok(vault)
    }

    /// Ok(None): it is another password. A recovery key is taken as well.
    pub fn open(root: &Path, password: &str) -> Result<Option<Vault>> {
        let config = small(&root.join(CONFIG)).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound => Trouble::Other(format!("There is no vault in {}.", root.display())),
            _ => Trouble::Other(format!("{}: {e}", root.join(CONFIG).display())),
        })?;
        let keys = match Keys::from_recovery(password) {
            Some(keys) => keys.map_err(Trouble::Other)?,
            None => {
                let master = master_of(root).map_err(|e| Trouble::Other(format!("{MASTER} cannot be read: {e}")))?;
                match Keys::open(&master, password).map_err(Trouble::Other)? {
                    Some(keys) => keys,
                    None => return Ok(None),
                }
            }
        };
        let config = keys.read_config(&String::from_utf8_lossy(&config)).map_err(Trouble::Other)?;
        let (id, shorten) = (config.id, config.shorten);
        let vault = Vault { root: root.into(), keys, id, shorten, ids: Mutex::default() };
        vault.tidy();
        Ok(Some(vault))
    }

    /// Another password. The keys stay, so nothing has to be sealed again.
    pub fn password(&self, new: &str) -> Result<()> {
        let old = master_of(&self.root).ok();
        let master = self.keys.lock(new).map_err(Trouble::Other)?;
        let part = self.root.join(format!("{MASTER}.new"));
        write(&part, &master)?;
        // Nobody would get in any more if this were wrong.
        if small(&part)? != master || !matches!(Keys::open(&master, new), Ok(Some(_))) {
            let _ = std::fs::remove_file(long(&part));
            return other("The new password could not be written down. The old one still opens the vault.");
        }
        platform::publish(&part, &self.root.join(MASTER), true)?;
        write(&self.root.join(keys::spare(&master)), &master)?;
        // The second copy for the old password would still open it.
        if let Some(old) = old.filter(|o| *o != master) {
            let _ = std::fs::remove_file(long(&self.root.join(keys::spare(&old))));
        }
        Ok(())
    }

    pub fn recovery(&self) -> zeroize::Zeroizing<String> {
        self.keys.recovery()
    }

    // Finding

    fn home(&self, id: &str) -> PathBuf {
        let (a, b) = self.keys.place(id);
        self.root.join("d").join(a).join(b)
    }

    /// Where something with this name lies, and its sealed name if that is a long one.
    fn spot(&self, id: &str, name: &str) -> (PathBuf, Option<String>) {
        let sealed = self.keys.seal_name(name, id);
        if sealed.len() > self.shorten {
            (self.home(id).join(keys::short(&sealed)), Some(sealed))
        } else {
            (self.home(id).join(&sealed), None)
        }
    }

    /// The number of a folder.
    pub fn folder(&self, path: &str) -> Result<String> {
        if path.is_empty() {
            return Ok(String::new());
        }
        if let Some(id) = locked(&self.ids).get(path) {
            return Ok(id.clone());
        }
        let (above, name) = split(path);
        let (at, _) = self.spot(&self.folder(above)?, name);
        let id = small(&at.join("dir.c9r")).map_err(|e| match e.kind() {
            io::ErrorKind::NotFound | io::ErrorKind::NotADirectory => {
                Trouble::Other(format!("There is no folder {path} in this vault."))
            }
            _ => e.into(),
        })?;
        let id = String::from_utf8(id).ok().filter(|id| !id.is_empty() && id.len() <= 36 && id.is_ascii());
        let id = id.ok_or_else(|| Trouble::Other(format!("The folder {path} is damaged.")))?;
        locked(&self.ids).insert(path.into(), id.clone());
        Ok(id)
    }

    /// What was known of a folder and everything in it does not hold any more.
    fn forget(&self, path: &str) {
        let below = format!("{path}/");
        locked(&self.ids).retain(|p, _| p != path && !p.starts_with(&below));
    }

    fn look(&self, name: String, at: PathBuf) -> io::Result<Node> {
        let meta = std::fs::symlink_metadata(long(&at))?;
        let (kind, meta) = if meta.is_file() {
            (Kind::File, meta)
        } else if let Ok(meta) = std::fs::symlink_metadata(long(&at.join("dir.c9r"))) {
            (Kind::Folder, meta)
        } else if let Ok(meta) = std::fs::symlink_metadata(long(&at.join("contents.c9r"))) {
            (Kind::File, meta)
        } else {
            (Kind::Link, std::fs::symlink_metadata(long(&at.join("symlink.c9r")))?)
        };
        let stamp = platform::stamp(&meta);
        let size = if kind == Kind::File { file::size_in(stamp.size).unwrap_or(0) } else { 0 };
        Ok(Node { name, kind, size, modified: stamp.modified, at })
    }

    pub fn list(&self, path: &str) -> Result<Listing> {
        let id = self.folder(path)?;
        let entries = match std::fs::read_dir(long(&self.home(&id))) {
            Err(e) if e.kind() == io::ErrorKind::NotFound => {
                // It was moved or removed by somebody else, or not everything of the vault is here.
                self.forget(path);
                return other(if path.is_empty() {
                    "What is in this vault is missing: the folder \"d\" does not have it.".into()
                } else {
                    format!("What is in {path} is not here. Is the vault still on its way from another computer?")
                });
            }
            entries => entries?,
        };
        let mut out = Listing::default();
        for entry in entries {
            let entry = entry?;
            let (file, at) = (entry.file_name().to_string_lossy().into_owned(), entry.path());
            if file == "dirid.c9r" || !(file.ends_with(".c9r") || file.ends_with(".c9s")) {
                continue;
            }
            let sealed = if file.ends_with(".c9s") {
                small(&at.join("name.c9s")).ok().and_then(|n| String::from_utf8(n).ok()).unwrap_or_default()
            } else {
                file
            };
            let node = self.keys.open_name(&sealed, &id).map(|name| self.look(name, at));
            match node {
                Some(Ok(node)) => out.nodes.push(node),
                // It has a name and nothing else. Something was on its way there, and is still where it was.
                Some(Err(e)) if e.kind() == io::ErrorKind::NotFound => {}
                _ => out.strange += 1,
            }
        }
        Ok(out)
    }

    /// None: there is nothing of this name.
    pub fn find(&self, path: &str) -> Result<Option<Node>> {
        let (above, name) = split(path);
        let (at, _) = self.spot(&self.folder(above)?, name);
        match self.look(name.into(), at) {
            Ok(node) => Ok(Some(node)),
            Err(e) if matches!(e.kind(), io::ErrorKind::NotFound | io::ErrorKind::NotADirectory) => Ok(None),
            Err(e) => Err(e.into()),
        }
    }

    fn there(&self, path: &str) -> Result<Node> {
        self.find(path)?.ok_or_else(|| Trouble::Other(format!("{path} is not in the vault any more.")))
    }

    pub fn read(&self, path: &str) -> Result<(Reader<File>, Node)> {
        let node = self.there(path)?;
        if node.kind != Kind::File {
            return other(format!("{path} is no file."));
        }
        Ok((self.read_node(&node)?, node))
    }

    pub fn read_node(&self, node: &Node) -> Result<Reader<File>> {
        let inner = node.at.join("contents.c9r");
        let at = if inner.is_file() { &inner } else { &node.at };
        Ok(Reader::new(platform::open_source(at, Way::Usual, false)?, &self.keys)?)
    }

    /// Everything below a folder. `see` says whether it goes on, and may stop it for good with an error.
    pub fn walk(&self, path: &str, see: &mut dyn FnMut(&str, &Node) -> Result<()>) -> Result<()> {
        let mut folders = vec![path.to_string()];
        while let Some(folder) = folders.pop() {
            let mut nodes = self.list(&folder)?.nodes;
            nodes.sort_by_cached_key(|n| n.name.to_lowercase());
            for node in &nodes {
                let here = join(&folder, &node.name);
                see(&here, node)?;
                if node.kind == Kind::Folder {
                    folders.push(here);
                }
            }
        }
        Ok(())
    }

    // Changing

    pub fn has_room(&self, need: u64) -> Result<()> {
        if platform::free_space(&self.root).is_ok_and(|free| free < need) {
            let size = engine::speed::size(need);
            return Err(Trouble::Full(format!("It needs {size}, and there is not so much room where the vault is.")));
        }
        Ok(())
    }

    fn parts(&self) -> Result<PathBuf> {
        let own = self.root.join(".kaeru");
        let parts = own.join("parts");
        if !parts.is_dir() {
            std::fs::create_dir_all(long(&parts))?;
            let _ = platform::set_hidden(&own, true);
        }
        Ok(parts)
    }

    fn new_part(&self) -> Result<PathBuf> {
        Ok(self.parts()?.join(format!("{}.part", crate::hex(&platform::random(8)))))
    }

    /// Takes away what a crash has left behind. Another computer may work on the same vault right now.
    fn tidy(&self) {
        let own = self.root.join(".kaeru");
        let parts = own.join("parts");
        for entry in std::fs::read_dir(long(&parts)).into_iter().flatten().flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            let age = platform::now() - (platform::stamp(&meta).modified / 10_000) as i64 + 11_644_473_600_000;
            if age > LEFT_BEHIND {
                if let Some(id) = small(&entry.path().join("dir.c9r")).ok().and_then(|id| String::from_utf8(id).ok()) {
                    self.remove_home(&id);
                }
                let _ = if meta.is_dir() {
                    std::fs::remove_dir_all(entry.path())
                } else {
                    std::fs::remove_file(entry.path())
                };
            }
        }
        // They only go if there is nothing in them.
        let _ = std::fs::remove_dir(long(&parts));
        let _ = std::fs::remove_dir(long(&own));
    }

    /// The place for what is in the folder with this number.
    fn make_home(&self, id: &str) -> Result<()> {
        let home = self.home(id);
        std::fs::create_dir_all(long(&home))?;
        // If the small file with the number gets lost, the names in the folder can still be opened with this one.
        let mut sealed = Vec::new();
        seal(&self.keys, &mut Cursor::new(id), &mut sealed, |_| true)?;
        write(&home.join("dirid.c9r"), &sealed)?;
        Ok(())
    }

    /// Takes the place of a folder away, if there is nothing in it.
    fn remove_home(&self, id: &str) {
        let home = self.home(id);
        let is_empty = |e: std::fs::ReadDir| e.flatten().all(|e| e.file_name() == "dirid.c9r");
        if !id.is_empty() && std::fs::read_dir(long(&home)).is_ok_and(is_empty) {
            let _ = std::fs::remove_dir_all(long(&home));
            let _ = home.parent().map(|p| std::fs::remove_dir(long(p)));
        }
    }

    /// The small folder that something with a very long name lies in. As long as nothing else is in it, nobody sees it.
    fn make_long(&self, at: &Path, sealed: &str) -> Result<()> {
        std::fs::create_dir_all(long(at))?;
        write(&at.join("name.c9s"), sealed.as_bytes())?;
        breaks::here("vault-long");
        Ok(())
    }

    /// Makes a folder. Its place comes first: a folder that is there can always be looked into.
    pub fn make_folder(&self, path: &str) -> Result<()> {
        let (above, name) = split(path);
        if self.find(path)?.is_some() {
            return other(format!("There is something with the name {name} already."));
        }
        let (at, sealed) = self.spot(&self.folder(above)?, name);
        let id = new_id();
        let part = self.new_part()?;
        std::fs::create_dir(long(&part))?;
        write(&part.join("dir.c9r"), id.as_bytes())?;
        self.make_home(&id)?;
        breaks::here("vault-folder");
        let done = match sealed {
            None => platform::publish(&part, &at, false).map_err(Trouble::from),
            Some(sealed) => self.make_long(&at, &sealed).and_then(|()| {
                platform::publish(&part.join("dir.c9r"), &at.join("dir.c9r"), false)?;
                Ok(std::fs::remove_dir(long(&part))?)
            }),
        };
        if done.is_err() {
            self.remove_home(&id);
            let _ = std::fs::remove_dir_all(long(&part));
        } else {
            locked(&self.ids).insert(path.into(), id);
        }
        self.tidy();
        done
    }

    /// Puts a file in. It has its name only when all of it is there, was read again, and is the same.
    pub fn put(
        &self,
        path: &str,
        from: &mut dyn Read,
        like: &Stamp,
        replace: bool,
        mut go: impl FnMut(u64) -> bool,
    ) -> Result<u64> {
        let (above, name) = split(path);
        let (at, sealed) = self.spot(&self.folder(above)?, name);
        let old = self.find(path)?;
        if let Some(old) = &old {
            if !replace {
                return other(format!("There is something with the name {name} already."));
            }
            if old.kind != Kind::File {
                return other(format!("{name} is no file, so no file takes its place."));
            }
        }
        let part = self.new_part()?;
        let done = self.write_part(&part, from, like, &mut go).and_then(|size| {
            breaks::here("vault-part");
            match &sealed {
                None => platform::publish(&part, &at, replace)?,
                Some(sealed) => {
                    self.make_long(&at, sealed)?;
                    platform::publish(&part, &at.join("contents.c9r"), replace)?;
                }
            }
            Ok(size)
        });
        if done.is_err() {
            let _ = std::fs::remove_file(long(&part));
        }
        self.tidy();
        done
    }

    fn write_part(
        &self,
        part: &Path,
        from: &mut dyn Read,
        like: &Stamp,
        go: &mut dyn FnMut(u64) -> bool,
    ) -> Result<u64> {
        let mut to = platform::open_part(part, Way::Usual, true)?;
        let (size, sum) = seal(&self.keys, from, &mut to, &mut *go)?;
        platform::settle(&to)?;
        // What is hidden outside is not hidden in here: nobody sees these names anyway.
        platform::finish(&to, &Stamp { attributes: 0, ..*like })?;
        drop(to);
        let mut again = Reader::new(platform::open_source(part, Way::Usual, false)?, &self.keys)?;
        if again.all(&mut io::sink(), |_| go(0))? != sum {
            return other("What was written does not come back the same. Is the drive all right?");
        }
        Ok(size)
    }

    /// Another name, or another folder.
    pub fn rename(&self, from: &str, to: &str) -> Result<()> {
        if from == to {
            return Ok(());
        }
        if to.strip_prefix(from).is_some_and(|rest| rest.starts_with('/')) {
            return other("A folder cannot be moved into itself.");
        }
        let node = self.there(from)?;
        let (above, name) = split(to);
        if self.find(to)?.is_some() {
            return other(format!("There is something with the name {name} already."));
        }
        let (at, sealed) = self.spot(&self.folder(above)?, name);
        let inner = match node.kind {
            Kind::File => "contents.c9r",
            Kind::Folder => "dir.c9r",
            Kind::Link => "symlink.c9r",
        };
        let is_folder = node.at.is_dir();
        match sealed {
            Some(sealed) => {
                self.make_long(&at, &sealed)?;
                let old = if is_folder { &node.at.join(inner) } else { &node.at };
                platform::publish(old, &at.join(inner), false)?;
                breaks::here("vault-renamed");
                if is_folder {
                    std::fs::remove_dir_all(long(&node.at))?;
                }
            }
            None if is_folder && node.kind == Kind::File => {
                platform::publish(&node.at.join(inner), &at, false)?;
                breaks::here("vault-renamed");
                std::fs::remove_dir_all(long(&node.at))?;
            }
            None => {
                platform::publish(&node.at, &at, false)?;
                breaks::here("vault-renamed");
                // It says a name that is over now.
                let _ = std::fs::remove_file(long(&at.join("name.c9s")));
            }
        }
        self.forget(from);
        Ok(())
    }

    /// Removes it for good. What is in a folder goes first, so that nothing stays behind that nobody can find.
    pub fn remove(&self, path: &str, go: &mut dyn FnMut(&str) -> bool) -> Result<()> {
        let node = self.there(path)?;
        if !go(path) {
            return Err(Trouble::Stopped);
        }
        if node.kind == Kind::Folder {
            let id = self.folder(path)?;
            match self.list(path) {
                Ok(list) => {
                    for one in list.nodes {
                        self.remove(&join(path, &one.name), go)?;
                    }
                }
                // Its place is gone already.
                Err(_) if !self.home(&id).exists() => {}
                Err(e) => return Err(e),
            }
            if self.home(&id).exists() {
                std::fs::remove_dir_all(long(&self.home(&id)))?;
            }
            // The folder above it, if there is nothing else in it.
            let _ = self.home(&id).parent().map(|p| std::fs::remove_dir(long(p)));
            breaks::here("vault-remove");
        }
        if node.at.is_dir() {
            std::fs::remove_dir_all(long(&node.at))?;
        } else {
            std::fs::remove_file(long(&node.at))?;
        }
        self.forget(path);
        Ok(())
    }
}
