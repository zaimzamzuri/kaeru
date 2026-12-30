//! The places where a backup can lie. Each of them only has to do five things.

mod folder;
mod s3;
mod ssh;

use crate::locked;
use serde::{Deserialize, Serialize};
use std::fmt;
use std::io::{self, Read};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::time::{Duration, Instant};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// It cannot be reached right now. Trying again later can help.
    Away(String),
    /// It lets nobody in with these data, or allows no more.
    Refused(String),
    Full(String),
    /// There is nothing of this name.
    Gone,
    /// Nobody wants it any more.
    Stopped,
    Other(String),
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::Away(why) | Trouble::Refused(why) | Trouble::Full(why) | Trouble::Other(why) => f.write_str(why),
            Trouble::Gone => f.write_str("It is not there."),
            Trouble::Stopped => f.write_str("Stopped."),
        }
    }
}

/// What nobody expects.
impl From<String> for Trouble {
    fn from(why: String) -> Trouble {
        Trouble::Other(why)
    }
}

pub type Result<T> = std::result::Result<T, Trouble>;

/// Names are written with `/` and begin at the folder of the backup.
pub trait Store: Send + Sync {
    /// Makes the place ready for a new backup.
    fn begin(&self) -> Result<()> {
        Ok(())
    }
    /// Afterwards it is there as a whole, or not at all. What had this name before is replaced.
    fn put(&self, name: &str, data: &[u8], flow: &Flow) -> Result<()>;
    /// Not more than `most` bytes, so that a place cannot fill the memory.
    fn get(&self, name: &str, most: u64) -> Result<Vec<u8>>;
    /// Everything below a folder, with its size. A folder that is not there is empty.
    fn list(&self, folder: &str) -> Result<Vec<(String, u64)>>;
    /// If it is not there, that is fine as well.
    fn remove(&self, name: &str) -> Result<()>;
}

/// Where a backup lies. What has to stay secret is kept apart from it.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Place {
    Folder {
        path: String,
    },
    S3 {
        /// Such as `https://s3.eu-central-1.amazonaws.com`.
        endpoint: String,
        region: String,
        bucket: String,
        #[serde(default)]
        folder: String,
        /// The number of the key. The key itself is the secret.
        key: String,
    },
    /// A server that `ssh` reaches without a question. Its keys stay with `ssh`.
    Ssh {
        host: String,
        #[serde(default)]
        user: String,
        #[serde(default)]
        port: u16,
        folder: String,
        #[serde(default)]
        identity: String,
    },
}

impl Place {
    pub fn open(&self, secret: &str) -> std::result::Result<Box<dyn Store>, String> {
        Ok(match self {
            Place::Folder { path } => Box::new(folder::Folder::new(path)?),
            Place::S3 { endpoint, region, bucket, folder, key } => {
                Box::new(s3::S3::new(endpoint, region, bucket, folder, key, secret)?)
            }
            Place::Ssh { host, user, port, folder, identity } => {
                Box::new(ssh::Ssh::new(host, user, *port, folder, identity)?)
            }
        })
    }

    /// How many packs can go at the same time. With `ssh` everything goes over one line.
    pub fn lines(&self) -> usize {
        match self {
            Place::Folder { .. } => 2,
            Place::S3 { .. } => 4,
            Place::Ssh { .. } => 1,
        }
    }

    /// As people would call it.
    pub fn name(&self) -> String {
        match self {
            Place::Folder { path } => path.clone(),
            Place::S3 { endpoint, bucket, folder, .. } => {
                let host = endpoint.split("://").last().unwrap_or(endpoint).trim_end_matches('/');
                let folder = folder.trim_matches('/');
                format!("{bucket}{}{folder} at {host}", if folder.is_empty() { "" } else { "/" })
            }
            Place::Ssh { host, user, folder, .. } => {
                format!("{user}{}{host}:{folder}", if user.is_empty() { "" } else { "@" })
            }
        }
    }
}

/// How bytes go out: counted, not faster than wished, and at an end as soon as nobody wants them any more.
#[derive(Default)]
pub struct Flow {
    pub gone: AtomicU64,
    /// Bytes in a second. 0: as fast as it goes.
    pub most: AtomicU64,
    pub stop: AtomicBool,
    next: Mutex<Option<Instant>>,
}

const STEP: usize = 64 << 10;

impl Flow {
    pub fn is_over(&self) -> bool {
        self.stop.load(Ordering::SeqCst)
    }

    /// `bytes` want to go. Waits for their turn.
    fn step(&self, bytes: usize) -> io::Result<()> {
        let most = self.most.load(Ordering::Relaxed);
        if most > 0 {
            let turn = {
                let mut next = locked(&self.next);
                let now = Instant::now();
                let turn = next.map_or(now, |n| n.max(now));
                *next = Some(turn + Duration::from_secs_f64(bytes as f64 / most as f64));
                turn
            };
            while let Some(left) = turn.checked_duration_since(Instant::now()).filter(|_| !self.is_over()) {
                std::thread::sleep(left.min(Duration::from_millis(200)));
            }
        }
        if self.is_over() {
            return Err(io::Error::other("stopped"));
        }
        self.gone.fetch_add(bytes as u64, Ordering::Relaxed);
        Ok(())
    }

    /// Reads what goes out, piece by piece.
    fn out<'a>(&'a self, data: &'a [u8]) -> Out<'a> {
        Out { left: data, flow: self }
    }
}

struct Out<'a> {
    left: &'a [u8],
    flow: &'a Flow,
}

impl Read for Out<'_> {
    fn read(&mut self, room: &mut [u8]) -> io::Result<usize> {
        let n = room.len().min(self.left.len()).min(STEP);
        if n > 0 {
            self.flow.step(n)?;
            room[..n].copy_from_slice(&self.left[..n]);
            self.left = &self.left[n..];
        }
        Ok(n)
    }
}

/// What every place has to do right. A real one is tried with it too.
#[cfg(test)]
fn does_it_all(store: &dyn Store) {
    let flow = Flow::default();
    assert_eq!(store.list("packs").unwrap(), []);
    assert_eq!(store.get("kaeru.json", 100), Err(Trouble::Gone));
    let large: Vec<u8> = (0..3_000_000u32).map(|n| (n * 7 / 5) as u8).collect();
    store.put("packs/ab/abc.age", &large, &flow).unwrap();
    store.put("packs/cd/cde.age", b"small", &flow).unwrap();
    store.put("packs/cd/none.age", b"", &flow).unwrap();
    store.put("kaeru.json", b"one", &flow).unwrap();
    store.put("kaeru.json", b"and two", &flow).unwrap();
    assert_eq!(flow.gone.load(Ordering::Relaxed), 3_000_000 + 5 + 3 + 7);
    assert!(store.get("packs/ab/abc.age", 3_000_000).unwrap() == large);
    assert!(store.get("packs/ab/abc.age", 2_999_999).is_err(), "it is larger than was said");
    assert_eq!(store.get("kaeru.json", 100).unwrap(), b"and two");
    let mut all = store.list("packs").unwrap();
    all.sort();
    let size = |name: &str, size| (name.to_string(), size);
    assert_eq!(all, [size("packs/ab/abc.age", 3_000_000), size("packs/cd/cde.age", 5), size("packs/cd/none.age", 0)]);
    assert_eq!(store.list("dates").unwrap(), []);
    for _ in 0..2 {
        store.remove("packs/ab/abc.age").unwrap();
    }
    assert_eq!(store.list("packs").unwrap().len(), 2);
    flow.stop.store(true, Ordering::SeqCst);
    assert_eq!(store.put("packs/ef/efg.age", &large, &flow), Err(Trouble::Stopped));
    assert_eq!(store.get("packs/ef/efg.age", 4_000_000), Err(Trouble::Gone), "half of it is there");
    // Something unfinished may lie there. It never has the name of something whole.
    let all = store.list("packs").unwrap();
    assert_eq!(all.iter().filter(|f| !f.0.ends_with(".part")).count(), 2);
    for (name, _) in all {
        store.remove(&name).unwrap();
    }
    store.remove("kaeru.json").unwrap();
    assert_eq!((store.list("packs").unwrap(), store.get("kaeru.json", 9)), (Vec::new(), Err(Trouble::Gone)));
}

#[test]
fn not_faster_than_wished() {
    let flow = Flow::default();
    flow.most.store(1 << 20, Ordering::Relaxed);
    let began = Instant::now();
    let mut out = Vec::new();
    flow.out(&vec![1; 600 << 10]).read_to_end(&mut out).unwrap();
    let took = began.elapsed().as_millis();
    assert!((450..1500).contains(&took), "{took} ms");
    assert_eq!((out.len(), flow.gone.load(Ordering::Relaxed)), (600 << 10, 600 << 10));
}
