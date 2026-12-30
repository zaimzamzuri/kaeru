//! Looking at files and fetching them.

use crate::places::{No, Root};
use serde::Serialize;
use std::fs::File;
use std::io::{self, Write};
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use sync::names;

/// More than this nobody scrolls through, and a phone could not show it.
const MOST: usize = 20_000;
const FOUND: usize = 300;
const PATIENCE: Duration = Duration::from_secs(6);
/// So many files one archive may have.
const PACKED: usize = 50_000;

#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Entry {
    pub name: String,
    /// Only when it was searched for: the folder that it is in.
    #[serde(skip_serializing_if = "String::is_empty")]
    pub within: String,
    pub folder: bool,
    pub size: u64,
    /// Milliseconds since 1970.
    pub modified: i64,
    /// Its content is in the cloud, and reading it would download it.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub online: bool,
}

#[derive(Debug, Default, Serialize)]
pub struct Listing {
    pub entries: Vec<Entry>,
    /// There are more than are shown.
    pub more: bool,
}

/// From the steps of the file system to milliseconds since 1970, and back.
pub fn people(ticks: u64) -> i64 {
    (ticks / 10_000) as i64 - 11_644_473_600_000
}
pub fn ticks(ms: i64) -> u64 {
    (ms.max(0) as u64 + 11_644_473_600_000) * 10_000
}

/// What the page shows of something in a folder. None: it stays out of sight.
fn seen(entry: &std::fs::DirEntry) -> Option<(Entry, PathBuf)> {
    let name = platform::composed(entry.file_name().to_str()?).into_owned();
    let meta = entry.metadata().ok()?;
    let stamp = platform::stamp(&meta);
    // What has a name that no address can hold could not be fetched either.
    if !names::is_sound(&name) || platform::is_link(&meta) || platform::is_hidden(stamp.attributes) {
        return None;
    }
    let folder = meta.is_dir();
    if !folder && !meta.is_file() {
        return None;
    }
    let size = if folder { 0 } else { stamp.size };
    let online = platform::is_online_only(stamp.attributes);
    Some((Entry { name, within: String::new(), folder, size, modified: people(stamp.modified), online }, entry.path()))
}

pub fn list(root: &Root, told: &str) -> Result<Listing, No> {
    let at = root.find(told)?;
    let mut out = Listing::default();
    for entry in std::fs::read_dir(platform::long(&at))? {
        let Some((entry, _)) = seen(&entry?) else { continue };
        if out.entries.len() >= MOST {
            out.more = true;
            break;
        }
        out.entries.push(entry);
    }
    Ok(out)
}

/// Everything below a folder whose name has these letters in it.
pub fn find(root: &Root, told: &str, letters: &str) -> Result<Listing, No> {
    let letters = names::key(letters.trim());
    let (began, mut out) = (Instant::now(), Listing::default());
    let mut folders = std::collections::VecDeque::from([(root.find(told)?, String::new())]);
    while let Some((at, within)) = folders.pop_front() {
        // A folder that cannot be read has nothing to show. The others still do.
        for entry in std::fs::read_dir(platform::long(&at)).into_iter().flatten().flatten() {
            if out.entries.len() >= FOUND || began.elapsed() > PATIENCE {
                out.more = true;
                return Ok(out);
            }
            let Some((entry, path)) = seen(&entry) else { continue };
            let here = if within.is_empty() { entry.name.clone() } else { format!("{within}/{}", entry.name) };
            if entry.folder {
                folders.push_back((path, here));
            }
            if names::key(&entry.name).contains(&letters) {
                out.entries.push(Entry { within: within.clone(), ..entry });
            }
        }
    }
    Ok(out)
}

/// A file that is about to be sent.
pub struct Open {
    pub file: File,
    pub size: u64,
    /// Changes whenever the file does, so that no download goes on with the rest of another file.
    pub tag: String,
}

pub fn open(root: &Root, told: &str) -> Result<Open, No> {
    let at = root.find(told)?;
    let open = open_at(&at)?;
    // Between the look and the opening somebody could have put a link there.
    root.is_inside(&at)?;
    Ok(open)
}

/// The same for a file whose place is known already.
pub fn open_at(at: &Path) -> Result<Open, No> {
    let before = std::fs::symlink_metadata(platform::long(at))?;
    if !before.is_file() || platform::is_link(&before) {
        return Err(No::Bad);
    }
    if platform::is_online_only(platform::stamp(&before).attributes) {
        return Err(No::Trouble("This file is only online. Open it once on the computer first.".into()));
    }
    let file = platform::open_source(at, platform::Way::Usual, false)?;
    let stamp = platform::stamp(&file.metadata()?);
    Ok(Open { file, size: stamp.size, tag: format!("\"{:x}-{:x}\"", stamp.modified, stamp.size) })
}

#[derive(Debug, PartialEq)]
pub enum Part {
    Whole,
    /// From here up to there, without the last one.
    Some(u64, u64),
    /// There is nothing at that place.
    Never,
}

/// Which part of a file a browser asks for. Whoever asks for several parts at once gets the whole file, as the rules allow.
pub fn part(asked: Option<&str>, size: u64) -> Part {
    let Some(range) = asked.and_then(|a| a.trim().strip_prefix("bytes=")).filter(|r| !r.contains(',')) else {
        return Part::Whole;
    };
    let Some((from, to)) = range.split_once('-') else { return Part::Whole };
    match (from.trim().parse::<u64>(), to.trim().parse::<u64>()) {
        (Ok(from), _) if from >= size => Part::Never,
        (Ok(from), Ok(to)) if to >= from => Part::Some(from, to.saturating_add(1).min(size)),
        (Ok(from), Err(_)) if to.trim().is_empty() => Part::Some(from, size),
        (Err(_), Ok(0)) if from.trim().is_empty() => Part::Never,
        (Err(_), Ok(last)) if from.trim().is_empty() && size > 0 => Part::Some(size.saturating_sub(last), size),
        _ => Part::Whole,
    }
}

/// What a file is for a browser, and whether it may show it. Everything else is only ever saved: a page or a drawing with a
/// program in it would run as if it came from Kaeru.
pub fn kind(name: &str) -> Option<&'static str> {
    let ending = name.rsplit_once('.').map(|(_, e)| e.to_ascii_lowercase()).unwrap_or_default();
    Some(match ending.as_str() {
        "jpg" | "jpeg" => "image/jpeg",
        "png" => "image/png",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "avif" => "image/avif",
        "heic" => "image/heic",
        "bmp" => "image/bmp",
        "mp4" | "m4v" => "video/mp4",
        "mov" => "video/quicktime",
        "webm" => "video/webm",
        "mp3" => "audio/mpeg",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "wav" => "audio/wav",
        "ogg" | "oga" | "opus" => "audio/ogg",
        "flac" => "audio/flac",
        "pdf" => "application/pdf",
        "txt" | "md" | "log" | "csv" | "json" | "ini" | "srt" | "yml" | "yaml" | "toml" => "text/plain; charset=utf-8",
        _ => return None,
    })
}

/// Several files and folders as one archive, written while it is read. `on`: whether anybody is still waiting for it.
pub fn pack(root: &Root, told: &[String], out: impl Write, on: &dyn Fn() -> bool) -> Result<(), No> {
    let mut zip = zip::ZipWriter::new_stream(out);
    let broken = |e: zip::result::ZipError| No::Trouble(e.to_string());
    let mut count = 0;
    let mut todo: Vec<(PathBuf, String)> = Vec::new();
    for one in told.iter().rev() {
        let name = one.rsplit('/').next().unwrap_or(one);
        todo.push((root.find(one)?, if name.is_empty() { "Files".into() } else { name.into() }));
    }
    while let Some((at, name)) = todo.pop() {
        let meta = std::fs::symlink_metadata(platform::long(&at))?;
        let stamp = platform::stamp(&meta);
        count += 1;
        if count > PACKED || !on() {
            return Err(No::Trouble("too many files for one archive".into()));
        }
        let t = platform::local(people(stamp.modified));
        let (month, day, hour) = (t.month as u8, t.day as u8, t.hour as u8);
        let time = zip::DateTime::from_date_and_time(t.year as u16, month, day, hour, t.minute as u8, t.second as u8);
        let how = zip::write::SimpleFileOptions::default()
            .compression_method(zip::CompressionMethod::Deflated)
            .compression_level(Some(1))
            .last_modified_time(time.unwrap_or_default())
            .large_file(stamp.size > u64::from(u32::MAX / 2));
        if meta.is_dir() {
            zip.add_directory(format!("{name}/"), how).map_err(broken)?;
            let mut inside: Vec<_> = std::fs::read_dir(platform::long(&at))?
                .filter_map(|e| seen(&e.ok()?))
                .filter(|(e, _)| !e.online)
                .map(|(e, path)| (path, format!("{name}/{}", e.name)))
                .collect();
            inside.sort_by(|a, b| b.1.cmp(&a.1));
            todo.extend(inside);
            continue;
        }
        root.is_inside(&at)?;
        let mut open = open_at(&at)?;
        zip.start_file(name, how).map_err(broken)?;
        io::copy(&mut open.file, &mut zip)?;
    }
    zip.finish().map_err(broken)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn which_part() {
        let of = |r: &str| part(Some(r), 100);
        assert_eq!(part(None, 100), Part::Whole);
        assert_eq!(
            (of("bytes=0-9"), of("bytes=90-"), of("bytes=-10")),
            (Part::Some(0, 10), Part::Some(90, 100), Part::Some(90, 100))
        );
        assert_eq!(
            (of("bytes=50-999"), of("bytes=-999"), of("bytes=99-99")),
            (Part::Some(50, 100), Part::Some(0, 100), Part::Some(99, 100))
        );
        assert_eq!(
            (of("bytes=100-"), of("bytes=-0"), part(Some("bytes=0-"), 0)),
            (Part::Never, Part::Never, Part::Never)
        );
        for odd in ["bytes=9-1", "bytes=a-b", "bytes=0-1,5-6", "lines=1-2", "bytes=", "bytes=-", "bytes=1-x"] {
            assert_eq!(of(odd), Part::Whole, "{odd}");
        }
        assert_eq!(of(&format!("bytes=0-{}", u64::MAX)), Part::Some(0, 100));
    }

    #[test]
    fn looking_and_fetching() {
        let dir = tempfile::tempdir().unwrap();
        let at = |p: &str| dir.path().join(p);
        std::fs::create_dir_all(at("Bilder/Übung")).unwrap();
        std::fs::create_dir(at(".kaeru")).unwrap();
        std::fs::write(at("Bilder/a.jpg"), "picture").unwrap();
        std::fs::write(at("Bilder/Übung/ÄPFEL.txt"), "apples").unwrap();
        std::fs::write(at("page.html"), "<script>").unwrap();
        std::fs::write(at("secret.txt"), "hidden").unwrap();
        platform::set_hidden(&at("secret.txt"), true).unwrap();
        let root = Root::new(dir.path()).unwrap();
        let names = |l: Listing| {
            let mut all: Vec<_> = l.entries.into_iter().map(|e| (e.name, e.within, e.folder, e.size)).collect();
            all.sort();
            all
        };
        let one = |n: &str, w: &str, folder, size| (n.to_string(), w.to_string(), folder, size);
        assert_eq!(names(list(&root, "").unwrap()), [one("Bilder", "", true, 0), one("page.html", "", false, 8)]);
        assert_eq!(names(find(&root, "", "äpf").unwrap()), [one("ÄPFEL.txt", "Bilder/Übung", false, 6)]);
        assert!(list(&root, "nowhere").is_err() && list(&root, "page.html").is_err());
        let first = open(&root, "Bilder/a.jpg").unwrap();
        assert_eq!(first.size, 7);
        std::fs::write(at("Bilder/a.jpg"), "another").unwrap();
        platform::set_folder_times(
            &at("Bilder/a.jpg"),
            &platform::Stamp { modified: ticks(1_600_000_000_000), ..platform::look(&at("Bilder/a.jpg")).unwrap() },
        )
        .unwrap();
        assert!(open(&root, "Bilder/a.jpg").unwrap().tag != first.tag);
        assert_eq!(people(platform::look(&at("Bilder/a.jpg")).unwrap().modified), 1_600_000_000_000);
        assert!(open(&root, "Bilder").is_err() && kind("page.html").is_none() && kind("a.svg").is_none());
        let mut packed = Vec::new();
        pack(&root, &["Bilder".into(), "page.html".into()], &mut packed, &|| true).unwrap();
        let mut zip = zip::ZipArchive::new(io::Cursor::new(packed)).unwrap();
        let mut inside: Vec<_> = zip.file_names().map(|n| n.unwrap().into_owned()).collect();
        inside.sort();
        assert_eq!(inside, ["Bilder/", "Bilder/a.jpg", "Bilder/Übung/", "Bilder/Übung/ÄPFEL.txt", "page.html"]);
        assert_eq!(io::read_to_string(zip.by_name("Bilder/Übung/ÄPFEL.txt").unwrap()).unwrap(), "apples");
        assert!(pack(&root, &["../x".into()], Vec::new(), &|| true).is_err());
    }
}
