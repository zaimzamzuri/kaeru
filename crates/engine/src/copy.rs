//! One large file: read, checked and written at the same time, with points from which it can go on after a crash.
//!
//! The rule behind all of it: a point is only written down after the disk has said that everything before it is stored. So
//! what the database says is never ahead of what is on the disk.

use crate::breaks;
use platform::{STEP, Way, read_at, write_at};
use sha2::{Digest, Sha256};
use std::collections::VecDeque;
use std::fs::File;
use std::io;
use std::sync::atomic::{AtomicU8, AtomicU64, Ordering};
use std::sync::mpsc::{Receiver, Sender, SyncSender, channel, sync_channel};
use std::time::{Duration, Instant};

/// So much is read and written in one go.
pub const BLOCK: usize = 8 << 20;
/// Every part of this length has a checksum of its own. A copy goes on at the beginning of one.
pub const SEGMENT: u64 = 32 << 20;
/// A crash costs at most this much work.
const POINT_TIME: Duration = Duration::from_secs(3);
const POINT_BYTES: u64 = 2 << 30;

pub type Sum = [u8; 32];

/// What the user wants of a job that is running.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Wish {
    Go,
    Pause,
    Cancel,
    /// The program ends. The job goes on by itself the next time.
    Quit,
}

#[derive(Default)]
pub struct Control {
    wish: AtomicU8,
    /// Bytes in a second. Zero: as fast as it goes.
    pub limit: AtomicU64,
}

impl Control {
    pub fn wish(&self) -> Wish {
        match self.wish.load(Ordering::Relaxed) {
            0 => Wish::Go,
            1 => Wish::Pause,
            2 => Wish::Cancel,
            _ => Wish::Quit,
        }
    }

    pub fn want(&self, wish: Wish) {
        // Somebody who cancels means it, also when the program ends a moment later.
        if self.wish() != Wish::Cancel {
            self.wish.store(wish as u8, Ordering::Relaxed);
        }
    }

    pub fn stopped(&self) -> bool {
        self.wish() != Wish::Go
    }

    /// Waits, but not longer than the user does. False: it was stopped.
    pub fn sleep(&self, time: Duration) -> bool {
        let end = Instant::now() + time;
        while !self.stopped() {
            let left = end.saturating_duration_since(Instant::now());
            if left.is_zero() {
                return true;
            }
            std::thread::sleep(left.min(Duration::from_millis(50)));
        }
        false
    }
}

/// Holds work to the speed that is allowed. A new limit counts at once, and only for what comes after it.
pub struct Pace {
    limit: u64,
    since: Instant,
    from: u64,
}

impl Pace {
    pub fn new(control: &Control, from: u64) -> Pace {
        Pace { limit: control.limit.load(Ordering::Relaxed), since: Instant::now(), from }
    }

    /// How much is written at once: with a limit less than a whole block, so that it flows and does not come in gushes.
    fn step(&self) -> usize {
        const LEAST: usize = 256 << 10;
        if self.limit == 0 { BLOCK } else { (self.limit as usize / 4 / LEAST * LEAST).clamp(LEAST, BLOCK) }
    }

    /// Waits as long as the work is ahead of its time.
    pub fn hold(&mut self, control: &Control, at: u64) {
        while !control.stopped() {
            let limit = control.limit.load(Ordering::Relaxed);
            if limit != self.limit {
                *self = Pace { limit, since: Instant::now(), from: at };
            }
            if limit == 0 {
                return;
            }
            let due = Duration::from_secs_f64((at - self.from) as f64 / limit as f64);
            let left = due.saturating_sub(self.since.elapsed());
            if left.is_zero() {
                return;
            }
            std::thread::sleep(left.min(Duration::from_millis(50)));
        }
    }
}

/// How these two disks are used best.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Flow {
    pub from: Way,
    pub to: Way,
    pub buffers: usize,
    /// First fill all buffers, then write all of them. For one disk with a moving head that has to do both.
    pub turns: bool,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Side {
    Source,
    Target,
}

#[derive(Debug)]
pub enum Trouble {
    Stopped,
    Io(Side, io::Error),
    /// The original is no longer what it was at the beginning.
    Changed,
    /// The database cannot write down how far it is.
    Notes(String),
}

struct Block {
    room: Vec<u8>,
    start: usize,
    at: u64,
    long: usize,
    /// The checksum of the segment that ends with this block.
    sum: Option<Sum>,
}

impl Block {
    fn new() -> Block {
        let room = vec![0u8; BLOCK + STEP];
        // Direct reading and writing wants memory that begins at a multiple of STEP.
        let start = room.as_ptr().align_offset(STEP);
        Block { room, start, at: 0, long: 0, sum: None }
    }
    fn whole(&mut self) -> &mut [u8] {
        &mut self.room[self.start..self.start + BLOCK]
    }
    fn data(&self) -> &[u8] {
        &self.room[self.start..self.start + self.long]
    }
}

/// Memory for copying. It is used again for the next file.
#[derive(Default)]
pub struct Buffers(Vec<Block>);

impl Buffers {
    fn hand_out(&mut self, count: usize) -> (Sender<Block>, Receiver<Block>) {
        self.0.resize_with(count, Block::new);
        let (give, take) = channel();
        for block in self.0.drain(..) {
            let _ = give.send(block);
        }
        (give, take)
    }
}

pub struct Task<'a> {
    pub source: &'a File,
    pub part: &'a File,
    /// The same unfinished copy, opened the usual way: the end of a file rarely fits what direct writing demands.
    pub tail: &'a File,
    pub size: u64,
    /// Everything before this is on the disk already.
    pub from: u64,
}

/// Reads blocks one after the other until the end, or until nobody wants them any more.
fn read_all(
    file: &File,
    way: Way,
    (from, size): (u64, u64),
    control: &Control,
    free: &Receiver<Block>,
    next: &SyncSender<Result<Block, Trouble>>,
) {
    let mut at = from;
    while at < size && !control.stopped() {
        let Ok(mut block) = free.recv() else { return };
        let left = usize::try_from(size - at).unwrap_or(usize::MAX).min(BLOCK);
        let answer = match read_at(file, way, block.whole(), at) {
            Ok(got) if got >= left => {
                (block.at, block.long, block.sum) = (at, left, None);
                Ok(block)
            }
            Ok(_) => Err(Trouble::Changed),
            Err(e) => Err(Trouble::Io(Side::Source, e)),
        };
        let bad = answer.is_err();
        if next.send(answer).is_err() || bad {
            return;
        }
        at += left as u64;
    }
}

/// Adds the checksum to the last block of every segment.
fn sum_all(size: u64, take: &Receiver<Result<Block, Trouble>>, next: &SyncSender<Result<Block, Trouble>>) {
    let mut sum = blake3::Hasher::new();
    for item in take {
        let item = item.map(|mut block| {
            sum.update(block.data());
            let end = block.at + block.long as u64;
            if end.is_multiple_of(SEGMENT) || end == size {
                block.sum = Some(*sum.finalize().as_bytes());
                sum.reset();
            }
            block
        });
        if next.send(item).is_err() {
            return;
        }
    }
}

/// Copies the rest of a file. `seen` hears about every block, `safe` about every point from which it could go on: how far
/// that is, and the checksums since the last one. When this comes back without trouble, all of it is on the disk.
pub fn copy(
    task: &Task,
    flow: Flow,
    buffers: &mut Buffers,
    control: &Control,
    seen: &dyn Fn(u64),
    safe: &mut dyn FnMut(u64, &[(u64, Sum)]) -> Result<(), String>,
) -> Result<(), Trouble> {
    debug_assert!(task.from.is_multiple_of(SEGMENT) || task.from == task.size);
    let count = flow.buffers.max(2);
    let (give, free) = buffers.hand_out(count);
    let (result, free) = std::thread::scope(|threads| {
        let (to_sum, from_read) = sync_channel(count);
        let (to_write, blocks) = sync_channel(count);
        let reader = threads.spawn(move || {
            read_all(task.source, flow.from, (task.from, task.size), control, &free, &to_sum);
            free
        });
        threads.spawn(move || sum_all(task.size, &from_read, &to_write));
        // Everything that the other two wait for goes away with the end of this call, so they end as well.
        let result = write_all(task, flow, control, blocks, give, seen, safe);
        (result, reader.join())
    });
    if let Ok(free) = free {
        buffers.0.extend(free.try_iter());
    }
    result
}

fn write_all(
    task: &Task,
    flow: Flow,
    control: &Control,
    blocks: Receiver<Result<Block, Trouble>>,
    give: Sender<Block>,
    seen: &dyn Fn(u64),
    safe: &mut dyn FnMut(u64, &[(u64, Sum)]) -> Result<(), String>,
) -> Result<(), Trouble> {
    let target = |e| Trouble::Io(Side::Target, e);
    let (mut pace, mut last_point) = (Pace::new(control, task.from), Instant::now());
    let (mut at, mut point) = (task.from, task.from);
    let mut sums: Vec<(u64, Sum)> = Vec::new();
    let mut waiting: VecDeque<Block> = VecDeque::new();
    let mut trouble = None;
    let mut open = true;
    'all: while open || !waiting.is_empty() {
        // With turns, the reader gets no buffer back before all of them are written, so the two never overlap.
        while open && (waiting.is_empty() || flow.turns && waiting.len() < flow.buffers.max(2)) {
            match blocks.recv() {
                Ok(Ok(block)) => waiting.push_back(block),
                Ok(Err(e)) => {
                    trouble = Some(e);
                    open = false;
                }
                Err(_) => open = false,
            }
        }
        let mut used = Vec::new();
        while let Some(block) = waiting.pop_front() {
            if control.stopped() {
                break 'all;
            }
            let data = block.data();
            let even = if flow.to == Way::Direct { data.len() / STEP * STEP } else { data.len() };
            let mut put = 0;
            let written = breaks::fails("drive").and_then(|()| {
                while put < even {
                    let step = pace.step().min(even - put);
                    write_at(task.part, &data[put..put + step], block.at + put as u64)?;
                    put += step;
                    if put < even {
                        seen(block.at + put as u64);
                        pace.hold(control, block.at + put as u64);
                    }
                }
                write_at(task.tail, &data[even..], block.at + even as u64)
            });
            if let Err(e) = written {
                trouble = Some(target(e));
                break 'all;
            }
            breaks::here("written");
            at = block.at + block.long as u64;
            seen(at);
            if let Some(sum) = block.sum {
                sums.push((block.at / SEGMENT, sum));
                let due = last_point.elapsed() >= POINT_TIME
                    || at - point >= POINT_BYTES
                    || at == task.size
                    || breaks::often();
                if due {
                    task.part.sync_all().map_err(target)?;
                    breaks::here("stored");
                    safe(at, &sums).map_err(Trouble::Notes)?;
                    breaks::here("noted");
                    (point, last_point) = (at, Instant::now());
                    sums.clear();
                }
            }
            used.push(block);
            if !flow.turns {
                used.drain(..).for_each(|b| drop(give.send(b)));
            }
            pace.hold(control, at);
        }
        used.drain(..).for_each(|b| drop(give.send(b)));
    }
    if at == task.size && trouble.is_none() {
        return Ok(());
    }
    // It stops here, for whatever reason. What is whole gets its point, so that nothing of it is done twice. If the disk is
    // the trouble, this fails too, and the last point counts.
    if !sums.is_empty() && task.part.sync_all().is_ok() {
        let _ = safe((sums[sums.len() - 1].0 + 1) * SEGMENT, &sums);
    }
    Err(trouble.unwrap_or(Trouble::Stopped))
}

/// Reads a stretch of a file from the disk, block after block. False: `work` has seen enough.
fn each(
    file: &File,
    way: Way,
    (from, size): (u64, u64),
    buffers: &mut Buffers,
    control: &Control,
    seen: &dyn Fn(u64),
    work: &mut dyn FnMut(&Block) -> bool,
) -> Result<bool, Trouble> {
    let (give, free) = buffers.hand_out(4);
    let (result, free) = std::thread::scope(|threads| {
        let (next, blocks) = sync_channel(4);
        let reader = threads.spawn(move || {
            read_all(file, way, (from, size), control, &free, &next);
            free
        });
        let work = move || {
            let mut at = from;
            for block in blocks {
                let block = block?;
                if !work(&block) {
                    return Ok(false);
                }
                at = block.at + block.long as u64;
                seen(at);
                let _ = give.send(block);
            }
            if at == size { Ok(true) } else { Err(Trouble::Stopped) }
        };
        (work(), reader.join())
    });
    if let Ok(free) = free {
        buffers.0.extend(free.try_iter());
    }
    result
}

/// The checksum of every segment, one after the other. False: `next` does not want any more.
pub fn segments(
    file: &File,
    way: Way,
    size: u64,
    buffers: &mut Buffers,
    control: &Control,
    seen: &dyn Fn(u64),
    next: &mut dyn FnMut(u64, Sum) -> bool,
) -> Result<bool, Trouble> {
    segments_of(file, way, (0, size), buffers, control, seen, next)
}

fn segments_of(
    file: &File,
    way: Way,
    (from, size): (u64, u64),
    buffers: &mut Buffers,
    control: &Control,
    seen: &dyn Fn(u64),
    next: &mut dyn FnMut(u64, Sum) -> bool,
) -> Result<bool, Trouble> {
    let mut sum = blake3::Hasher::new();
    each(file, way, (from, size), buffers, control, seen, &mut |block| {
        sum.update(block.data());
        let end = block.at + block.long as u64;
        if !end.is_multiple_of(SEGMENT) && end != size {
            return true;
        }
        let whole = *sum.finalize().as_bytes();
        sum.reset();
        next(block.at / SEGMENT, whole)
    })
}

/// Reads a stretch of a file from the disk and compares it with its checksums. False: something in it is different.
pub fn check(
    file: &File,
    way: Way,
    stretch: (u64, u64),
    sums: &dyn Fn(u64) -> Option<Sum>,
    buffers: &mut Buffers,
    control: &Control,
    seen: &dyn Fn(u64),
) -> Result<bool, Trouble> {
    match segments_of(file, way, stretch, buffers, control, seen, &mut |n, sum| sums(n) == Some(sum)) {
        // It is shorter than it should be.
        Err(Trouble::Changed) => Ok(false),
        other => other,
    }
}

/// The same for a whole file, and its own BLAKE3 while it is read anyway. None: something in it is different.
pub fn check_whole(
    file: &File,
    way: Way,
    size: u64,
    sums: &dyn Fn(u64) -> Option<Sum>,
    buffers: &mut Buffers,
    control: &Control,
    seen: &dyn Fn(u64),
) -> Result<Option<Sum>, Trouble> {
    let (mut part, mut whole) = (blake3::Hasher::new(), blake3::Hasher::new());
    let fine = each(file, way, (0, size), buffers, control, seen, &mut |block| {
        part.update(block.data());
        whole.update(block.data());
        let end = block.at + block.long as u64;
        if !end.is_multiple_of(SEGMENT) && end != size {
            return true;
        }
        let sum = *part.finalize().as_bytes();
        part.reset();
        sums(block.at / SEGMENT) == Some(sum)
    });
    match fine {
        Ok(true) => Ok(Some(*whole.finalize().as_bytes())),
        Ok(false) | Err(Trouble::Changed) => Ok(None),
        Err(e) => Err(e),
    }
}

/// The checksums of a whole file that people compare with those of others: SHA-256 and BLAKE3.
pub fn sums(
    file: &File,
    way: Way,
    size: u64,
    buffers: &mut Buffers,
    control: &Control,
    seen: &dyn Fn(u64),
) -> Result<(Sum, Sum), Trouble> {
    let (mut sha, mut blake) = (Sha256::new(), blake3::Hasher::new());
    each(file, way, (0, size), buffers, control, seen, &mut |block| {
        std::thread::scope(|threads| {
            threads.spawn(|| blake.update(block.data()));
            sha.update(block.data());
        });
        true
    })?;
    Ok((sha.finalize().into(), *blake.finalize().as_bytes()))
}

/// The BLAKE3 of a whole file.
pub fn sum(
    file: &File,
    way: Way,
    size: u64,
    buffers: &mut Buffers,
    control: &Control,
    seen: &dyn Fn(u64),
) -> Result<Sum, Trouble> {
    let mut sum = blake3::Hasher::new();
    each(file, way, (0, size), buffers, control, seen, &mut |block| {
        sum.update(block.data());
        true
    })?;
    Ok(*sum.finalize().as_bytes())
}

/// Reads a small file from the disk itself, past the cache, and compares it with what was written.
pub fn is_on_disk(path: &std::path::Path, data: &[u8]) -> io::Result<bool> {
    let (file, way) = match platform::open_source(path, Way::Direct, false) {
        Ok(file) => (file, Way::Direct),
        Err(_) => (platform::open_source(path, Way::Usual, false)?, Way::Usual),
    };
    let long = (data.len() + 1).next_multiple_of(STEP);
    let mut room = vec![0u8; long + STEP];
    let start = room.as_ptr().align_offset(STEP);
    let got = read_at(&file, way, &mut room[start..start + long], 0)?;
    Ok(room[start..start + got] == *data)
}

#[cfg(test)]
mod tests {
    use super::*;
    use platform::{open_part, open_source, reserve};
    use std::cell::{Cell, RefCell};
    use std::collections::HashMap;
    use std::path::Path;

    fn bytes(size: usize) -> Vec<u8> {
        let mut x = 0x9E37_79B9_7F4A_7C15u64;
        let mut out = Vec::with_capacity(size + 8);
        while out.len() < size {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            out.extend_from_slice(&x.to_le_bytes());
        }
        out.truncate(size);
        out
    }

    struct Box_ {
        dir: tempfile::TempDir,
        sums: RefCell<HashMap<u64, Sum>>,
        safe: Cell<u64>,
        control: Control,
        buffers: RefCell<Buffers>,
    }

    impl Box_ {
        fn new(data: &[u8]) -> Box_ {
            let dir = tempfile::tempdir().unwrap();
            std::fs::write(dir.path().join("from"), data).unwrap();
            let (sums, safe) = (RefCell::default(), Cell::new(0));
            Box_ { dir, sums, safe, control: Control::default(), buffers: RefCell::default() }
        }
        fn at(&self, name: &str) -> std::path::PathBuf {
            self.dir.path().join(name)
        }
        fn go(&self, flow: Flow, stop_at: u64) -> Result<(), Trouble> {
            let size = std::fs::metadata(self.at("from")).unwrap().len();
            let new = self.safe.get() == 0;
            let tail = open_part(&self.at("part"), Way::Usual, new).unwrap();
            tail.set_len(self.safe.get()).unwrap();
            let part = open_part(&self.at("part"), flow.to, false).unwrap();
            reserve(&part, size).unwrap();
            let source = open_source(&self.at("from"), flow.from, true).unwrap();
            let task = Task { source: &source, part: &part, tail: &tail, size, from: self.safe.get() };
            let seen = |at| {
                if at >= stop_at {
                    self.control.want(Wish::Pause)
                }
            };
            copy(&task, flow, &mut self.buffers.borrow_mut(), &self.control, &seen, &mut |at, sums| {
                self.safe.set(at);
                self.sums.borrow_mut().extend(sums.iter().copied());
                Ok(())
            })
        }
        fn is_fine(&self, way: Way) -> bool {
            let part = open_source(&self.at("part"), way, false).unwrap();
            let size = part.metadata().unwrap().len();
            let sums = |n| self.sums.borrow().get(&n).copied();
            check(&part, way, (0, size), &sums, &mut self.buffers.borrow_mut(), &Control::default(), &|_| {}).unwrap()
        }
    }

    const FLOWS: [Flow; 3] = [
        Flow { from: Way::Direct, to: Way::Direct, buffers: 4, turns: false },
        Flow { from: Way::Usual, to: Way::Usual, buffers: 2, turns: false },
        Flow { from: Way::Direct, to: Way::Direct, buffers: 6, turns: true },
    ];

    #[test]
    fn every_length_arrives_whole_in_every_way() {
        for flow in FLOWS {
            for size in [1, STEP - 1, STEP, BLOCK + 1, SEGMENT as usize, SEGMENT as usize + 12_345] {
                let data = bytes(size);
                let box_ = Box_::new(&data);
                box_.go(flow, u64::MAX).unwrap();
                assert!(std::fs::read(box_.at("part")).unwrap() == data, "{size} {flow:?}");
                assert_eq!(box_.safe.get(), size as u64);
                assert!(box_.is_fine(Way::Direct) && box_.is_fine(Way::Usual), "{size} {flow:?}");
            }
        }
    }

    #[test]
    fn a_stopped_copy_goes_on_at_a_whole_segment() {
        let data = bytes(3 * SEGMENT as usize + 777);
        for flow in FLOWS {
            let mut box_ = Box_::new(&data);
            let stop = SEGMENT + 2 * BLOCK as u64;
            assert!(matches!(box_.go(flow, stop), Err(Trouble::Stopped)));
            assert_eq!(box_.safe.get(), SEGMENT, "{flow:?}");
            box_.control = Control::default();
            box_.go(flow, u64::MAX).unwrap();
            assert!(std::fs::read(box_.at("part")).unwrap() == data && box_.is_fine(Way::Direct));
        }
    }

    #[test]
    fn one_wrong_bit_on_the_disk_is_found() {
        let box_ = Box_::new(&bytes(2 * SEGMENT as usize + 100));
        box_.go(FLOWS[0], u64::MAX).unwrap();
        let path = box_.at("part");
        for at in [5, SEGMENT + 9, 2 * SEGMENT + 99] {
            let file = open_part(&path, Way::Usual, false).unwrap();
            let mut one = [0u8];
            read_at(&file, Way::Usual, &mut one, at).unwrap();
            write_at(&file, &[one[0] ^ 1], at).unwrap();
            assert!(!box_.is_fine(Way::Usual), "{at}");
            write_at(&file, &one, at).unwrap();
        }
        assert!(box_.is_fine(Way::Usual));
        std::fs::OpenOptions::new().write(true).open(Path::new(&path)).unwrap().set_len(SEGMENT + 1).unwrap();
        assert!(!box_.is_fine(Way::Usual), "it is too short");
    }

    #[test]
    fn a_source_that_became_shorter_is_noticed() {
        let box_ = Box_::new(&bytes(BLOCK));
        let part = open_part(&box_.at("part"), Way::Usual, true).unwrap();
        let source = open_source(&box_.at("from"), Way::Direct, false).unwrap();
        let task = Task { source: &source, part: &part, tail: &part, size: 2 * BLOCK as u64, from: 0 };
        let flow = Flow { to: Way::Usual, ..FLOWS[0] };
        let end = copy(&task, flow, &mut Buffers::default(), &Control::default(), &|_| {}, &mut |_, _| Ok(()));
        assert!(matches!(end, Err(Trouble::Changed)), "{end:?}");
    }
}
