//! One line to another computer: what was asked and not answered yet, and what the other one said about its folders.

use crate::line::Sender;
use crate::locked;
use crate::words::{Folder, Want, Word};
use std::collections::HashMap;
use std::io;
use std::net::{Shutdown, TcpStream};
use std::sync::Mutex;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender as Give, channel};
use std::time::{Duration, Instant};

pub type Answer = Result<Vec<u8>, String>;

pub struct Conn {
    pub device: i64,
    /// This computer has called. If two lines come up at once both sides keep the same one.
    pub called: bool,
    /// Another number each time the program there starts.
    pub run: AtomicU64,
    /// The other one has a clipboard.
    pub clips: AtomicBool,
    sender: Mutex<Sender>,
    handle: TcpStream,
    waiting: Mutex<HashMap<u64, Give<Answer>>>,
    next: AtomicU64,
    closed: AtomicBool,
    spoke: Mutex<Instant>,
    /// What the other one has told about the folders that both share.
    pub folders: Mutex<HashMap<String, Folder>>,
    pub has_told: AtomicBool,
    /// Up to where the other one knows the lists of this computer.
    pub told: Mutex<HashMap<String, i64>>,
    /// Bytes in a second, as measured before the first start. 0: not yet.
    pub speed: AtomicU64,
}

impl Conn {
    pub fn new(device: i64, called: bool, sender: Sender) -> io::Result<Conn> {
        let handle = sender.handle()?;
        Ok(Conn {
            device,
            called,
            run: AtomicU64::new(0),
            clips: AtomicBool::new(false),
            sender: Mutex::new(sender),
            handle,
            waiting: Mutex::default(),
            next: AtomicU64::new(1),
            closed: AtomicBool::new(false),
            spoke: Mutex::new(Instant::now()),
            folders: Mutex::default(),
            has_told: AtomicBool::new(false),
            told: Mutex::default(),
            speed: AtomicU64::new(0),
        })
    }

    pub fn say(&self, word: &Word, data: &[u8]) -> io::Result<()> {
        let done = locked(&self.sender).send(word, data);
        *locked(&self.spoke) = Instant::now();
        // Half a message is worse than none: nothing behind it could be read.
        done.inspect_err(|_| self.close())
    }

    /// A sign of life, if nothing was said for a while. Whoever is writing right now is one.
    pub fn ping(&self, after: Duration) {
        if locked(&self.spoke).elapsed() < after {
            return;
        }
        if let Ok(mut sender) = self.sender.try_lock() {
            if sender.send(&Word::Ping, &[]).is_err() {
                self.close();
            }
            *locked(&self.spoke) = Instant::now();
        }
    }

    pub fn ask(&self, want: Want) -> Receiver<Answer> {
        let (give, take) = channel();
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        locked(&self.waiting).insert(id, give);
        // If it is closed now, nobody will answer and nobody clears the list any more.
        if self.is_closed() || self.say(&Word::Ask { id, want }, &[]).is_err() {
            locked(&self.waiting).remove(&id);
        }
        take
    }

    pub fn answered(&self, id: u64, answer: Answer) {
        if let Some(give) = locked(&self.waiting).remove(&id) {
            let _ = give.send(answer);
        }
    }

    pub fn close(&self) {
        self.closed.store(true, Ordering::SeqCst);
        let _ = self.handle.shutdown(Shutdown::Both);
        locked(&self.waiting).clear();
    }

    pub fn is_closed(&self) -> bool {
        self.closed.load(Ordering::SeqCst)
    }

    pub fn folder(&self, id: &str) -> Option<Folder> {
        locked(&self.folders).get(id).cloned()
    }
}

/// Lets only so many bytes through in a second.
#[derive(Default)]
pub struct Limit {
    /// 0: as many as there are.
    rate: AtomicU64,
    /// When the next one may go.
    free: Mutex<Option<Instant>>,
}

impl Limit {
    pub fn set(&self, bytes: u64) {
        self.rate.store(bytes, Ordering::Relaxed);
    }

    pub fn wait(&self, bytes: u64, stop: &AtomicBool) {
        let rate = self.rate.load(Ordering::Relaxed);
        if rate == 0 {
            return;
        }
        let until = {
            let (mut free, now) = (locked(&self.free), Instant::now());
            let from = free.map_or(now, |f| f.max(now));
            *free = Some(from + Duration::from_secs_f64(bytes as f64 / rate as f64));
            from
        };
        while !stop.load(Ordering::Relaxed) && self.rate.load(Ordering::Relaxed) == rate {
            let left = until.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return;
            }
            std::thread::sleep(left.min(Duration::from_millis(200)));
        }
    }
}

#[test]
fn a_limit_is_kept() {
    let (limit, stop) = (Limit::default(), AtomicBool::new(false));
    let began = Instant::now();
    limit.wait(1 << 40, &stop);
    limit.set(1 << 20);
    for _ in 0..4 {
        limit.wait(128 << 10, &stop);
    }
    // The first goes at once, each of the others waits for the one before.
    let took = began.elapsed().as_millis();
    assert!((370..700).contains(&took), "{took}");
}
