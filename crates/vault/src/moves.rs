//! Brings files into a vault and out of it. One file that fails does not stop the others: it is named at the end.

use crate::locked;
use crate::tree::{self, Kind, Node, Result, Trouble, Vault, is_name, join};
use platform::{Stamp, Way, long};
use serde::{Deserialize, Serialize};
use std::collections::{HashMap, HashSet};
use std::io::{self, Read};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// What happens when a name is taken already.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum Taken {
    /// What is there stays, and the new one gets a number: `letter (2).txt`.
    Both,
    Skip,
    Replace,
}

/// How far it is, for whoever looks.
#[derive(Default)]
pub struct Show {
    pub stop: AtomicBool,
    pub files: AtomicU64,
    pub all_files: AtomicU64,
    pub done: AtomicU64,
    pub all: AtomicU64,
    pub name: Mutex<String>,
}

impl Show {
    pub fn is_over(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }
    fn go(&self, bytes: u64) -> bool {
        self.done.fetch_add(bytes, Ordering::Relaxed);
        !self.is_over()
    }
    fn now(&self, name: &str) {
        name.clone_into(&mut locked(&self.name));
    }
}

/// What came of it.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Came {
    pub files: u64,
    pub bytes: u64,
    pub skipped: u64,
    pub failed: u64,
    /// Some of those that failed, and why.
    pub named: Vec<(String, String)>,
    /// So many originals went to the Recycle Bin.
    pub binned: u64,
    pub stopped: bool,
}

impl Came {
    pub fn fail(&mut self, name: &str, why: impl ToString) {
        self.failed += 1;
        if self.named.len() < 200 {
            self.named.push((name.into(), why.to_string()));
        }
    }
    /// Ok: it goes on with the next one.
    fn or_end(&mut self, name: &str, e: Trouble) -> Result<()> {
        match e {
            Trouble::Other(why) => {
                self.fail(name, why);
                Ok(())
            }
            e => Err(e),
        }
    }
}

/// The names in one folder. Windows and the Mac take two that only differ in their letters' size for the same one.
#[derive(Default)]
pub struct Names(HashSet<String>);

fn key(name: &str) -> String {
    let name = platform::composed(name);
    if platform::TWO_CASES { name.into_owned() } else { name.to_lowercase() }
}

impl Names {
    pub fn has(&self, name: &str) -> bool {
        self.0.contains(&key(name))
    }
    pub fn add(&mut self, name: &str) {
        self.0.insert(key(name));
    }
    pub fn remove(&mut self, name: &str) {
        self.0.remove(&key(name));
    }
    /// `letter (2).txt`
    pub fn free(&self, name: &str) -> String {
        let (stem, end) = name.rfind('.').filter(|n| *n > 0).map_or((name, ""), |n| name.split_at(n));
        (2..).map(|n| format!("{stem} ({n}){end}")).find(|n| !self.has(n)).unwrap_or_default()
    }
}

pub fn names_in(vault: &Vault, folder: &str) -> Result<Names> {
    let mut out = Names::default();
    vault.list(folder)?.nodes.iter().for_each(|n| out.add(&n.name));
    Ok(out)
}

/// Something outside that goes in.
struct Item {
    from: PathBuf,
    /// Its place below the folder that it goes to, and the number of what the user has chosen.
    to: String,
    of: usize,
    stamp: Stamp,
}

/// Which of these names there is already in the folder.
pub fn taken(vault: &Vault, sources: &[PathBuf], to: &str) -> Result<Vec<String>> {
    let names = names_in(vault, to)?;
    let mut all: Vec<String> = sources.iter().filter_map(|s| Some(s.file_name()?.to_str()?.to_string())).collect();
    all.retain(|n| names.has(n));
    Ok(all)
}

/// Puts files and folders into a folder of the vault. `bin`: the originals go to the Recycle Bin when all of it is safe.
pub fn add(vault: &Vault, sources: &[PathBuf], to: &str, if_taken: Taken, bin: bool, show: &Show) -> Result<Came> {
    let (mut came, mut files, mut folders) = (Came::default(), Vec::new(), Vec::new());
    let mut bad: HashSet<usize> = HashSet::new();
    for (of, source) in sources.iter().enumerate() {
        let name = source.file_name().and_then(|n| n.to_str()).filter(|n| !n.is_empty());
        let Some(name) = name else {
            came.fail(&source.to_string_lossy(), "A whole drive does not go into a vault. Choose folders on it.");
            continue;
        };
        let mut todo = vec![(source.clone(), name.to_string())];
        while let Some((from, to)) = todo.pop() {
            if show.is_over() {
                return Err(Trouble::Stopped);
            }
            let told = from.to_string_lossy().into_owned();
            let mut look = || -> io::Result<()> {
                let meta = std::fs::symlink_metadata(long(&from))?;
                let stamp = platform::stamp(&meta);
                if platform::is_link(&meta) || !(meta.is_dir() || meta.is_file()) {
                    came.fail(&told, "Links stay outside.");
                    bad.insert(of);
                } else if platform::is_online_only(stamp.attributes) && meta.is_file() {
                    came.fail(&told, "It is only online. Let it come to this computer first.");
                    bad.insert(of);
                } else if meta.is_dir() {
                    for entry in std::fs::read_dir(long(&from))? {
                        let entry = entry?;
                        match entry.file_name().to_str() {
                            Some(name) => todo.push((from.join(name), join(&to, name))),
                            None => {
                                came.fail(&entry.path().to_string_lossy(), "Its name is no text.");
                                bad.insert(of);
                            }
                        }
                    }
                    folders.push(Item { from: from.clone(), to: to.clone(), of, stamp });
                } else {
                    show.all.fetch_add(stamp.size, Ordering::Relaxed);
                    show.all_files.fetch_add(1, Ordering::Relaxed);
                    files.push(Item { from: from.clone(), to: to.clone(), of, stamp });
                }
                Ok(())
            };
            if let Err(e) = look() {
                came.fail(&told, e);
                bad.insert(of);
            }
        }
    }
    let need: u64 = files.iter().map(|f| crate::file::size_of(f.stamp.size)).sum();
    vault.has_room(need)?;

    // Outer folders first. Those that are there already take in what is new.
    let mut names: HashMap<String, Names> = HashMap::from([(to.to_string(), names_in(vault, to)?)]);
    // Where a folder went, if it had to get another name.
    let mut went: HashMap<(usize, String), String> = HashMap::new();
    folders.sort_by_key(|f| f.to.matches('/').count());
    for folder in &folders {
        let (above, name) = tree::split(&folder.to);
        let above = if above.is_empty() {
            to.to_string()
        } else {
            went.get(&(folder.of, above.into())).cloned().unwrap_or_default()
        };
        let mut path = join(&above, name);
        let known = names.entry(above.clone()).or_default();
        if known.has(name) {
            let old = vault.list(&above)?.nodes.into_iter().find(|n| key(&n.name) == key(name));
            match old {
                Some(old) if old.kind == Kind::Folder && (if_taken != Taken::Both || !above_is_new(&folder.to)) => {
                    path = join(&above, &old.name);
                    names.insert(path.clone(), names_in(vault, &path)?);
                    went.insert((folder.of, folder.to.clone()), path);
                    continue;
                }
                _ => path = join(&above, &known.free(name)),
            }
        }
        vault.make_folder(&path)?;
        names.entry(above).or_default().add(tree::split(&path).1);
        names.insert(path.clone(), Names::default());
        went.insert((folder.of, folder.to.clone()), path);
    }
    for file in files {
        let (above, name) = tree::split(&file.to);
        let above = if above.is_empty() {
            to.to_string()
        } else {
            went.get(&(file.of, above.into())).cloned().unwrap_or_default()
        };
        let known = names.entry(above.clone()).or_default();
        let (mut name, mut replace) = (name.to_string(), false);
        if known.has(&name) {
            match if_taken {
                Taken::Skip => {
                    came.skipped += 1;
                    bad.insert(file.of);
                    show.go(file.stamp.size);
                    continue;
                }
                Taken::Both => name = known.free(&name),
                Taken::Replace => {
                    let old = vault.list(&above)?.nodes.into_iter().find(|n| key(&n.name) == key(&name));
                    match old {
                        Some(old) if old.kind == Kind::File => (name, replace) = (old.name, true),
                        _ => name = known.free(&name),
                    }
                }
            }
        }
        let path = join(&above, &name);
        show.now(&path);
        match bring(vault, &file, &path, replace, show) {
            Ok(()) => {
                known.add(&name);
                (came.files, came.bytes) = (came.files + 1, came.bytes + file.stamp.size);
                show.files.fetch_add(1, Ordering::Relaxed);
            }
            Err(e) => {
                bad.insert(file.of);
                came.or_end(&file.from.to_string_lossy(), e)?;
            }
        }
    }
    if bin {
        // Only what is in the vault as a whole, and nothing that has come to it since.
        for (of, source) in sources.iter().enumerate().filter(|(of, _)| !bad.contains(of)) {
            let same = folders.iter().filter(|f| f.of == of).all(|f| {
                std::fs::read_dir(long(&f.from)).is_ok_and(|mut all| all.all(|e| e.is_ok_and(|e| e.metadata().is_ok())))
                    && platform::look(&f.from).is_ok_and(|now| now.modified == f.stamp.modified)
            });
            if !same {
                came.fail(&source.to_string_lossy(), "Something in it has changed meanwhile, so it stays where it is.");
                continue;
            }
            match platform::to_bin(source) {
                Ok(()) => came.binned += 1,
                Err(e) => {
                    came.fail(&source.to_string_lossy(), format!("It is in the vault, and stays here as well: {e}"))
                }
            }
        }
    }
    Ok(came)
}

/// What the user has chosen itself, and not something in it.
fn above_is_new(to: &str) -> bool {
    !to.contains('/')
}

fn bring(vault: &Vault, file: &Item, path: &str, replace: bool, show: &Show) -> Result<()> {
    let mut from = platform::open_source(&file.from, Way::Usual, false)?;
    let size = vault.put(path, &mut from, &file.stamp, replace, |n| show.go(n))?;
    let now = platform::look(&file.from)?;
    if size != file.stamp.size || !now.same_content(&file.stamp, false) {
        // It is there as it was at some moment. The next time it comes as it is now.
        return Err(Trouble::Other("It was changed while it was read. Put it in once more.".into()));
    }
    Ok(())
}

/// Brings files and folders out of the vault. Whoever is there can read them afterwards.
pub fn take(vault: &Vault, chosen: &[String], to: &Path, if_taken: Taken, show: &Show) -> Result<Came> {
    let (mut came, mut files, mut folders) = (Came::default(), Vec::<(Node, PathBuf, String)>::new(), Vec::new());
    let mut outer: HashMap<PathBuf, Names> = HashMap::new();
    let names_of = |folder: &Path| -> Names {
        let mut out = Names::default();
        let all = std::fs::read_dir(long(folder)).into_iter().flatten().flatten();
        all.for_each(|e| out.add(&e.file_name().to_string_lossy()));
        out
    };
    let whole: Vec<String> = match chosen {
        [] => vault.list("")?.nodes.into_iter().map(|n| n.name).collect(),
        some => some.into(),
    };
    for path in &whole {
        let Some(node) = vault.find(path)? else {
            came.fail(path, "It is not in the vault any more.");
            continue;
        };
        let mut see = |here: &str, node: &Node| -> Result<()> {
            if show.is_over() {
                return Err(Trouble::Stopped);
            }
            // Below what was chosen, without the folders that it was in.
            let rest = &here[tree::split(path).0.len()..];
            let mut at = to.to_path_buf();
            rest.split('/').filter(|n| !n.is_empty()).for_each(|n| at.push(n));
            if cfg!(windows) && !rest.split('/').filter(|n| !n.is_empty()).all(is_name) {
                came.fail(here, "This system does not allow a name like this.");
            } else {
                match node.kind {
                    Kind::Link => came.fail(here, "Links stay in the vault."),
                    Kind::Folder => folders.push((at, node.modified)),
                    Kind::File => {
                        show.all.fetch_add(node.size, Ordering::Relaxed);
                        show.all_files.fetch_add(1, Ordering::Relaxed);
                        files.push((node.clone(), at, here.to_string()));
                    }
                }
            }
            Ok(())
        };
        see(path, &node)?;
        if node.kind == Kind::Folder {
            vault.walk(path, &mut see)?;
        }
    }
    let need: u64 = files.iter().map(|f| f.0.size).sum();
    std::fs::create_dir_all(long(to))?;
    if platform::free_space(to).is_ok_and(|free| free < need) {
        let size = engine::speed::size(need);
        return Err(Trouble::Full(format!("It needs {size}, and there is not so much room at {}.", to.display())));
    }
    for (folder, _) in &folders {
        if let Err(e) = std::fs::create_dir_all(long(folder)) {
            came.or_end(&folder.to_string_lossy(), e.into())?;
        }
    }
    for (node, mut at, here) in files {
        let folder = at.parent().unwrap_or(to).to_path_buf();
        let names = outer.entry(folder.clone()).or_insert_with(|| names_of(&folder));
        let name = at.file_name().unwrap_or_default().to_string_lossy().into_owned();
        if names.has(&name) {
            match if_taken {
                Taken::Skip => {
                    came.skipped += 1;
                    show.go(node.size);
                    continue;
                }
                Taken::Both => at.set_file_name(names.free(&name)),
                Taken::Replace => {}
            }
        }
        show.now(&here);
        match out_of(vault, &node, &at, if_taken == Taken::Replace, show) {
            Ok(()) => {
                names.add(&at.file_name().unwrap_or_default().to_string_lossy());
                (came.files, came.bytes) = (came.files + 1, came.bytes + node.size);
                show.files.fetch_add(1, Ordering::Relaxed);
            }
            Err(e) => came.or_end(&here, e)?,
        }
    }
    for (folder, modified) in folders.iter().rev() {
        let _ = platform::set_folder_times(folder, &stamp_of(0, *modified));
    }
    Ok(came)
}

pub fn stamp_of(size: u64, modified: u64) -> Stamp {
    Stamp { size, modified, created: modified, attributes: 0 }
}

/// One file goes out. It has its name only when all of it is there and is the same.
pub fn out_of(vault: &Vault, node: &Node, at: &Path, replace: bool, show: &Show) -> Result<()> {
    let mut part = at.as_os_str().to_os_string();
    part.push(".kaeru-part");
    let part = PathBuf::from(part);
    let done = (|| -> Result<()> {
        let mut to = platform::open_part(&part, Way::Usual, true)?;
        // What comes out of a vault is not open to others while it comes.
        platform::set_mode(&part, if cfg!(unix) { 0o600 } else { 0 })?;
        let sum = vault.read_node(node)?.all(&mut to, |n| show.go(n))?;
        platform::settle(&to)?;
        platform::finish(&to, &stamp_of(node.size, node.modified))?;
        drop(to);
        let (mut again, mut all, mut some) =
            (platform::open_source(&part, Way::Usual, false)?, blake3::Hasher::new(), vec![0; 1 << 20]);
        loop {
            match again.read(&mut some)? {
                0 => break,
                n => drop(all.update(&some[..n])),
            }
            if show.is_over() {
                return Err(Trouble::Stopped);
            }
        }
        if all.finalize() != sum {
            return Err(Trouble::Other("What was written does not come back the same. Is the drive all right?".into()));
        }
        if replace && let Ok(meta) = std::fs::symlink_metadata(long(at)) {
            if !meta.is_file() {
                return Err(Trouble::Other("A folder of this name is there already.".into()));
            }
            let _ = platform::unlock(at);
        }
        Ok(platform::publish(&part, at, replace)?)
    })();
    if done.is_err() {
        let _ = std::fs::remove_file(long(&part));
    }
    done
}
