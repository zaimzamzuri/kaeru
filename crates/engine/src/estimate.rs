//! How much there is to copy, and how long that takes. It counts, and then it copies a little and reads it again, because
//! only that says how quick these two disks are together. What it wrote is removed at once.

use crate::copy::{self, BLOCK, Buffers, Control, Flow, Task, Trouble, Wish};
use crate::leave::Leave;
use crate::model::Place;
use crate::run::open_to_read;
use crate::shelf::{Base, Shelf, remove_tree};
use platform::{Kind, Stamp, Way, long};
use serde::{Deserialize, Serialize};
use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// At most so much is copied to find out how quick it is, and at most so long.
const MOST: u64 = 512 << 20;
const TIME: Duration = Duration::from_millis(2500);
/// So many small files are tried.
const FEW: usize = 512;
/// The first ones are slower than all that follow: threads begin, folders are new, and nothing is remembered yet.
const WARM: u32 = 64;
/// Milliseconds for each file that a sample does not show: its notes, its line in the list, and one more look at the end. It
/// was measured with 12,000 files.
const NOTES: f64 = 1.0;
/// Larger files are copied one by one, and there only the bytes count.
const SMALL: u64 = 4 << 20;

#[derive(Debug, Clone, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct Asked {
    pub sources: Vec<PathBuf>,
    /// The names that the sources have in the backup.
    #[serde(default)]
    pub names: Vec<String>,
    pub target: PathBuf,
    #[serde(default)]
    pub leave_out: Vec<String>,
    #[serde(default)]
    pub online: bool,
    /// The folder of a backup that has dates already. Then only what is new counts.
    #[serde(default)]
    pub backup: Option<PathBuf>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum State {
    Counting,
    Measuring,
    Done,
    Stopped,
    Failed,
}

#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub id: i64,
    pub state: State,
    pub reason: String,
    pub files: u64,
    pub bytes: u64,
    /// What has to be copied. For a first backup that is everything.
    pub new_files: u64,
    pub new_bytes: u64,
    /// Files that are only in the cloud. They are left out.
    pub online: u64,
    pub unread: u64,
    pub drive: String,
    pub free: Option<u64>,
    pub fits: bool,
    /// The folders are on the same disk as their backup.
    pub same_disk: bool,
    /// Bytes in a second, copied and read again. None: nothing was measured.
    pub speed: Option<u64>,
    /// Milliseconds that a small file costs on top of its bytes.
    pub each: Option<f64>,
    /// Milliseconds for all of it.
    pub time: Option<i64>,
}

pub struct Estimate {
    pub id: i64,
    asked: Asked,
    /// Bytes in a second that are allowed. Zero: as fast as it goes.
    most: u64,
    control: Control,
    view: Mutex<View>,
}

struct File {
    path: PathBuf,
    size: u64,
}

impl Estimate {
    pub fn new(id: i64, asked: Asked, limit: u32) -> Result<Estimate, String> {
        if asked.sources.is_empty() || asked.target.as_os_str().is_empty() {
            return Err("Choose what to back up and where to first.".into());
        }
        let target = std::path::absolute(platform::plain(&asked.target)).map_err(|e| e.to_string())?;
        let place = Place::of(&target).map_err(|_| format!("The drive of {} is not connected.", target.display()))?;
        let mut same_disk = false;
        for source in &asked.sources {
            let from = Place::of(source).map_err(|_| format!("{} is not there.", source.display()))?;
            same_disk |=
                from.volume.id == place.volume.id || from.volume.disks.iter().any(|d| place.volume.disks.contains(d));
        }
        let view = View {
            id,
            state: State::Counting,
            reason: String::new(),
            files: 0,
            bytes: 0,
            new_files: 0,
            new_bytes: 0,
            online: 0,
            unread: 0,
            drive: place.drive(),
            free: platform::free_space(&place.volume.root).ok(),
            fits: true,
            same_disk,
            speed: None,
            each: None,
            time: None,
        };
        let most = u64::from(limit) << 20;
        let asked = Asked { target, ..asked };
        Ok(Estimate { id, asked, most, control: Control::default(), view: Mutex::new(view) })
    }

    pub fn view(&self) -> View {
        self.view.lock().unwrap().clone()
    }
    pub fn is_over(&self) -> bool {
        !matches!(self.view.lock().unwrap().state, State::Counting | State::Measuring)
    }
    pub fn stop(&self) {
        self.control.want(Wish::Cancel);
    }

    pub fn run(&self) {
        let end = self.count().and_then(|(large, small)| {
            self.view.lock().unwrap().state = State::Measuring;
            self.measure(&large, &small)
        });
        let mut view = self.view.lock().unwrap();
        view.state = match end {
            _ if self.control.stopped() => State::Stopped,
            Ok(()) => State::Done,
            Err(why) => {
                view.reason = why;
                State::Failed
            }
        };
    }

    /// Some of the largest files and some small ones from everywhere, for the measurement.
    fn count(&self) -> Result<(Vec<File>, Vec<File>), String> {
        let leave = Leave::new(&self.asked.leave_out);
        let base = self.asked.backup.as_ref().and_then(|folder| {
            let shelf = Shelf::at(folder);
            let last = shelf.dates().ok()?.into_iter().next()?;
            shelf.read(&last.date).ok().map(|(head, entries)| Base::new(head, entries))
        });
        let mut large: BinaryHeap<Reverse<(u64, PathBuf)>> = BinaryHeap::new();
        // One of so many small files is taken. It doubles when there are too many.
        let (mut small, mut step, mut met): (Vec<File>, u64, u64) = (Vec::new(), 1, 0);
        let mut found = |path: PathBuf, name: &str, stamp: Stamp| {
            let mut view = self.view.lock().unwrap();
            if platform::is_online_only(stamp.attributes) && !self.asked.online {
                view.online += 1;
                return;
            }
            (view.files, view.bytes) = (view.files + 1, view.bytes + stamp.size);
            let old = base.as_ref().and_then(|b| b.find(name));
            if old.is_some_and(|(_, e)| e.sum.is_some() && e.stamp().same_content(&stamp, false)) {
                return;
            }
            (view.new_files, view.new_bytes) = (view.new_files + 1, view.new_bytes + stamp.size);
            drop(view);
            if stamp.size > SMALL {
                large.push(Reverse((stamp.size, path)));
                if large.len() > 8 {
                    large.pop();
                }
            } else if stamp.size > 0 {
                met += 1;
                if met.is_multiple_of(step) {
                    small.push(File { path, size: stamp.size });
                    if small.len() >= 4 * FEW {
                        let mut n = 0;
                        small.retain(|_| {
                            n += 1;
                            n % 2 == 0
                        });
                        step *= 2;
                    }
                }
            }
        };
        for (n, source) in self.asked.sources.iter().enumerate() {
            let last = source.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
            let name = self.asked.names.get(n).cloned().unwrap_or(last);
            let meta = std::fs::symlink_metadata(long(source)).map_err(|e| format!("{}: {e}", source.display()))?;
            if !meta.is_dir() {
                found(source.clone(), &name, platform::stamp(&meta));
                continue;
            }
            let mut folders = vec![(source.clone(), name)];
            while let Some((folder, name)) = folders.pop() {
                if self.control.stopped() {
                    return Ok((Vec::new(), Vec::new()));
                }
                let Ok(list) = std::fs::read_dir(long(&folder)) else {
                    self.view.lock().unwrap().unread += 1;
                    continue;
                };
                for entry in list.flatten() {
                    let (path, Ok(meta)) = (folder.join(entry.file_name()), entry.metadata()) else { continue };
                    let own = entry.file_name().to_string_lossy().into_owned();
                    let of_windows =
                        folder.parent().is_none() && crate::check::OF_WINDOWS.contains(&own.to_lowercase().as_str());
                    if platform::is_link(&meta) || of_windows || leave.takes(&path) {
                        continue;
                    }
                    if meta.is_dir() {
                        folders.push((path, format!("{name}\\{own}")));
                    } else {
                        found(path, &format!("{name}\\{own}"), platform::stamp(&meta));
                    }
                }
            }
        }
        let every = (small.len() / FEW).max(1);
        let small = small.into_iter().step_by(every).take(FEW).collect();
        let mut large: Vec<File> = large.into_iter().map(|Reverse((size, path))| File { path, size }).collect();
        large.sort_by_key(|f| Reverse(f.size));
        let mut view = self.view.lock().unwrap();
        view.fits = view.free.is_none_or(|free| free > view.new_bytes);
        Ok((large, small))
    }

    fn measure(&self, large: &[File], small: &[File]) -> Result<(), String> {
        if self.control.stopped() || self.view().new_files == 0 {
            self.view.lock().unwrap().time = Some(0);
            return Ok(());
        }
        let there = self.asked.target.ancestors().find(|p| long(p).is_dir()).ok_or("The target is not there.")?;
        let folder = there.join(format!(".kaeru-measure-{}-{}", std::process::id(), self.id));
        let say = |e: io::Error| format!("The speed of {} could not be measured: {e}", there.display());
        std::fs::create_dir(long(&folder)).map_err(say)?;
        let end = self.measure_in(&folder, large, small);
        let _ = remove_tree(&folder, &|| true);
        end.map_err(say)
    }

    fn measure_in(&self, folder: &Path, large: &[File], small: &[File]) -> io::Result<()> {
        let volume = platform::volume_of(folder)?;
        let from = platform::volume_of(&self.asked.sources[0])?;
        let quick = |v: &platform::Volume| v.spins == Some(false) || v.kind == Kind::Network;
        // The same number of hands as a real copy has.
        let hands = if quick(&volume) && quick(&from) { 8 } else { 1 };
        let mut buffers = Buffers::default();
        let (mut bytes, mut time) = (0u64, Duration::ZERO);
        for (n, file) in large.iter().enumerate() {
            if self.control.stopped() || time > 2 * TIME || bytes >= MOST {
                break;
            }
            // A file that cannot be read says nothing about the speed.
            if let Ok((b, t)) = self.one_large(&folder.join(format!("large {n}")), file, &volume, &mut buffers) {
                (bytes, time) = (bytes + b, time + t);
            }
        }
        let (mut each, mut little) = (None, None);
        if !small.is_empty() {
            let began = Instant::now();
            let next = std::sync::atomic::AtomicUsize::new(0);
            // How many, how many bytes, and when the first ones were behind it.
            let done = Mutex::new((0u32, 0u64, None));
            std::thread::scope(|threads| {
                for _ in 0..hands {
                    threads.spawn(|| {
                        loop {
                            let n = next.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                            let Some(file) = small.get(n).filter(|_| began.elapsed() < 2 * TIME) else { return };
                            if !self.control.stopped() && one_small(&folder.join(format!("small {n}")), file).is_ok() {
                                let mut done = done.lock().unwrap();
                                (done.0, done.1) = (done.0 + 1, done.1 + file.size);
                                if done.0 == WARM {
                                    done.2 = Some((began.elapsed(), done.1));
                                }
                            }
                        }
                    });
                }
            });
            let ((mut files, mut b, warm), mut t) = (*done.lock().unwrap(), began.elapsed());
            if let Some((until, so_many)) = warm.filter(|_| files >= 2 * WARM) {
                (files, b, t) = (files - WARM, b - so_many, t.saturating_sub(until));
            }
            if files > 0 {
                little = Some((b, t));
                let bytes_take = if time.is_zero() { 0.0 } else { b as f64 / bytes as f64 * time.as_secs_f64() };
                each = Some((t.as_secs_f64() - bytes_take).max(0.0) * 1000.0 / f64::from(files));
            }
        }
        let mut view = self.view.lock().unwrap();
        let speed = match (bytes, little) {
            (0, Some((b, t))) => b as f64 / t.as_secs_f64().max(1e-6),
            (0, None) => return Ok(()),
            _ => bytes as f64 / time.as_secs_f64().max(1e-6),
        };
        // It is measured as fast as it goes, but it is not allowed to go like that.
        let speed = if self.most > 0 { speed.min(self.most as f64) } else { speed };
        view.speed = Some(speed as u64);
        view.each = each;
        // Small files cost their bytes and a little more: a name, a time, a moment until the disk has them.
        let extra = (if bytes == 0 { 0.0 } else { each.unwrap_or(0.0) } + NOTES) * view.new_files as f64;
        view.time = Some((view.new_bytes as f64 / speed.max(1.0) * 1000.0 + extra) as i64);
        Ok(())
    }

    /// Copies the beginning of a file and reads it again, as a real backup does.
    fn one_large(
        &self,
        to: &Path,
        file: &File,
        volume: &platform::Volume,
        buffers: &mut Buffers,
    ) -> io::Result<(u64, Duration)> {
        let (source, way) = open_to_read(&file.path, Way::Direct)?;
        let size = file.size.min(MOST) / BLOCK as u64 * BLOCK as u64;
        if size == 0 {
            return Err(io::ErrorKind::InvalidInput.into());
        }
        let tail = platform::open_part(to, Way::Usual, true)?;
        let direct = (volume.kind != Kind::Network).then(|| platform::open_part(to, Way::Direct, false).ok()).flatten();
        let to_way = if direct.is_some() { Way::Direct } else { Way::Usual };
        let part = match direct {
            Some(part) => part,
            None => platform::open_part(to, Way::Usual, false)?,
        };
        platform::reserve(&part, size)?;
        let (mine, at, began) = (Control::default(), std::sync::atomic::AtomicU64::new(0), Instant::now());
        let order = std::sync::atomic::Ordering::Relaxed;
        let seen = |now: u64| {
            at.store(now, order);
            if began.elapsed() > TIME || self.control.stopped() {
                mine.want(Wish::Pause);
            }
        };
        let task = Task { source: &source, part: &part, tail: &tail, size, from: 0 };
        let flow = Flow { from: way, to: to_way, buffers: 8, turns: false };
        match copy::copy(&task, flow, buffers, &mine, &seen, &mut |_, _| Ok(())) {
            Ok(()) | Err(Trouble::Stopped) => {}
            Err(Trouble::Io(_, e)) => return Err(e),
            Err(_) => return Err(io::ErrorKind::Other.into()),
        }
        let copied = at.load(order) / BLOCK as u64 * BLOCK as u64;
        tail.sync_all()?;
        drop(part);
        if copied == 0 {
            return Err(io::ErrorKind::TimedOut.into());
        }
        let (back, way) = open_to_read(to, to_way)?;
        match copy::sum(&back, way, copied, buffers, &self.control, &|_| {}) {
            Ok(_) => Ok((copied, began.elapsed())),
            Err(Trouble::Io(_, e)) => Err(e),
            Err(_) => Err(io::ErrorKind::Interrupted.into()),
        }
    }
}

/// Everything that happens to a small file in a backup.
fn one_small(to: &Path, file: &File) -> io::Result<()> {
    let (source, _) = open_to_read(&file.path, Way::Usual)?;
    let mut data = vec![0u8; file.size as usize];
    let got = platform::read_at(&source, Way::Usual, &mut data, 0)?;
    data.truncate(got);
    let part = platform::open_part(to, Way::Usual, true)?;
    platform::write_at(&part, &data, 0)?;
    part.sync_all()?;
    drop(part);
    copy::is_on_disk(to, &data)?;
    platform::publish(to, &to.with_extension("named"), false)
}
