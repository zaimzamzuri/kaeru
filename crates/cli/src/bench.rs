//! `kaeru bench`: how fast this computer copies, compared with what Windows brings along.
//!
//! It only touches files that it made itself, in new folders inside the two that were named, and it removes them again.

use crate::{Trouble, usage};
use engine::Engine;
use engine::run::size;
use platform::Way;
use serde_json::{Value, json};
use std::io;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

/// Every way is tried this often, one after the other, so that a disk that warms up does not favour the last one.
const ROUNDS: usize = 3;
const BLOCK: usize = 8 << 20;

/// A new folder that is gone again when the work ends, however it ends.
struct Folder(PathBuf);

impl Folder {
    fn new(inside: &Path, name: &str) -> io::Result<Folder> {
        let at = std::path::absolute(inside)?.join(format!("kaeru-bench-{name}-{}", std::process::id()));
        // `create_dir` and not `create_dir_all`: if it is there already, it is not ours.
        std::fs::create_dir(platform::long(&at))?;
        Ok(Folder(at))
    }
}

impl Drop for Folder {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(platform::long(&self.0));
    }
}

/// Bytes that no disk can make smaller, and no two blocks alike. Written past Windows' memory, so that reading them later
/// really reads the disk.
fn make(file: &Path, long: u64) -> io::Result<()> {
    let mut x = 0x9E37_79B9_7F4A_7C15u64;
    // Room for a beginning at a whole sector.
    let mut room = vec![0u8; BLOCK + platform::STEP];
    let skip = room.as_ptr().align_offset(platform::STEP);
    let out = platform::open_part(file, Way::Direct, true).or_else(|_| platform::open_part(file, Way::Usual, true))?;
    let block = &mut room[skip..skip + BLOCK];
    for at in (0..long).step_by(BLOCK) {
        for word in block.as_chunks_mut::<8>().0 {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            *word = x.to_le_bytes();
        }
        platform::write_at(&out, block, at)?;
    }
    out.sync_all()
}

/// Lets Windows forget what it remembers of a file: opening it for direct reading does that.
fn forget(file: &Path) {
    let _ = platform::open_source(file, Way::Direct, false);
}

fn on_disk(file: &Path) -> io::Result<()> {
    std::fs::OpenOptions::new().write(true).open(platform::long(file))?.sync_all()
}

#[cfg(windows)]
fn like_explorer(from: &Path, to: &Path) -> io::Result<()> {
    use std::os::windows::ffi::OsStrExt;
    use windows_sys::Win32::Storage::FileSystem::CopyFileExW;
    let wide = |p: &Path| platform::long(p).as_os_str().encode_wide().chain([0]).collect::<Vec<u16>>();
    let (from, to) = (wide(from), wide(to));
    let none = std::ptr::null_mut();
    // SAFETY: both names end with a zero and live until the call is over; nothing else is given.
    #[allow(unsafe_code)]
    let done = unsafe { CopyFileExW(from.as_ptr(), to.as_ptr(), None, none, std::ptr::null_mut(), 0) };
    if done == 0 { Err(io::Error::last_os_error()) } else { Ok(()) }
}

fn robocopy(from: &Path, to: &Path) -> io::Result<()> {
    let folder = |p: &Path| p.parent().unwrap_or(Path::new(".")).to_path_buf();
    let name = from.file_name().unwrap_or_default();
    let mut command = Command::new("robocopy");
    command.arg(folder(from)).arg(folder(to)).arg(name).args(["/J", "/NJH", "/NJS", "/NDL", "/NFL", "/NP", "/R:0"]);
    let end = command.stdout(Stdio::null()).stderr(Stdio::null()).status()?;
    // Below 8 everything was copied.
    if end.code().is_some_and(|c| c < 8) { Ok(()) } else { Err(io::Error::other(format!("robocopy ended with {end}"))) }
}

fn kaeru(engine: &Engine, from: &Path, to: &Path, verify: bool) -> io::Result<()> {
    let new = json!({ "work": "copy", "sources": [from], "target": to.parent(), "options": { "verify": verify } });
    let id = engine.call("create", &new).map_err(io::Error::other)?["id"].clone();
    loop {
        std::thread::sleep(Duration::from_millis(10));
        let job = engine.call("job", &json!({ "id": id })).map_err(io::Error::other)?;
        match job["state"].as_str() {
            Some("completed") => return Ok(()),
            Some("queued" | "scanning" | "running") => {}
            _ => return Err(io::Error::other(format!("the job became {}: {}", job["state"], job["reason"]))),
        }
    }
}

pub fn run(folders: &[String], gigabytes: Option<&str>, as_json: bool) -> Result<u8, Trouble> {
    let [from, to] = folders else {
        return usage("kaeru bench needs two folders: one to read from and one to write to.");
    };
    let gigabytes = match gigabytes.map(str::parse::<f64>) {
        None => 2.0,
        Some(Ok(n)) if (0.05..=500.0).contains(&n) => n,
        _ => return usage("--size is a number of gigabytes, from 0.05 to 500."),
    };
    let long = ((gigabytes * (1u64 << 30) as f64) as u64).next_multiple_of(BLOCK as u64);
    measure(Path::new(from), Path::new(to), long, as_json).map_err(|e| Trouble::Other(e.to_string()))?;
    Ok(0)
}

fn measure(from: &Path, to: &Path, long: u64, as_json: bool) -> io::Result<()> {
    for (folder, needed) in [(from, long), (to, long)] {
        if platform::free_space(folder)? < needed * 2 + (1 << 30) {
            return Err(io::Error::other(format!("{} has too little room for this.", folder.display())));
        }
    }
    let (source, target, notes) =
        (Folder::new(from, "from")?, Folder::new(to, "to")?, Folder::new(&std::env::temp_dir(), "notes")?);
    let (file, copy) = (source.0.join("test.bin"), target.0.join("copy").join("test.bin"));
    std::fs::create_dir(copy.parent().expect("it has one"))?;
    if !as_json {
        println!("Makes a file of {} in {} …", size(long), source.0.display());
    }
    make(&file, long)?;
    let engine = Engine::open(&notes.0).map_err(io::Error::other)?;
    let ways: [(&str, Box<dyn Fn() -> io::Result<()>>); 4] = [
        ("Kaeru", Box::new(|| kaeru(&engine, &file, &copy, false))),
        ("Kaeru, every copy read again", Box::new(|| kaeru(&engine, &file, &copy, true))),
        ("Windows (CopyFileEx)", Box::new(|| like_explorer(&file, &copy))),
        ("robocopy /J", Box::new(|| robocopy(&file, &copy))),
    ];
    let mut times: Vec<Vec<f64>> = vec![Vec::new(); ways.len()];
    for round in 0..ROUNDS {
        // Each round begins with another one.
        for n in (0..ways.len()).map(|i| (i + round) % ways.len()) {
            forget(&file);
            let began = Instant::now();
            ways[n].1()?;
            // Only what is really on the disk counts, for everybody.
            on_disk(&copy)?;
            times[n].push(began.elapsed().as_secs_f64());
            std::fs::remove_file(platform::long(&copy))?;
        }
    }
    engine.close();
    let rows: Vec<Value> = ways
        .iter()
        .zip(&mut times)
        .map(|((name, _), times)| {
            times.sort_by(f64::total_cmp);
            let middle = times[times.len() / 2];
            json!({ "way": name, "seconds": middle, "all": times, "bytes_per_second": (long as f64 / middle) as u64 })
        })
        .collect();
    if as_json {
        println!("{}", json!({ "bytes": long, "rounds": ROUNDS, "from": from, "to": to, "ways": rows }));
        return Ok(());
    }
    println!("The middle one of {ROUNDS} times, until everything was on the disk:");
    for row in rows {
        let (name, speed) =
            (row["way"].as_str().unwrap_or_default(), size(row["bytes_per_second"].as_u64().unwrap_or(0)));
        println!("  {name:<30} {:>7.2} s  {:>8}/s", row["seconds"].as_f64().unwrap_or(0.0), speed);
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn it_measures_and_leaves_nothing_behind() {
        let place = tempfile::tempdir().unwrap();
        let (from, to) = (place.path().join("a"), place.path().join("b"));
        std::fs::create_dir(&from).unwrap();
        std::fs::create_dir(&to).unwrap();
        measure(&from, &to, 2 * BLOCK as u64, true).unwrap();
        for folder in [from, to] {
            assert_eq!(std::fs::read_dir(folder).unwrap().count(), 0);
        }
    }
}
