//! What a date holds. The list has one line of JSON for each folder and file, in the order of their paths. It is cut, packed and
//! sealed like every file, so that a day on which little changed sends little of it. The file of the date only says where the
//! parts of the list are. Nothing else is needed to bring everything back.

use crate::cut::{Spot, Sum};
use crate::notes::Known;
use crate::seal::Marker;
use crate::{hex, unhex};
use platform::Stamp;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;

pub const FORMAT: u32 = 1;

/// Its pack, where it begins in there, how much it takes there, its own size, and its BLAKE3.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part(pub String, pub u32, pub u32, pub u32, pub String);

impl Part {
    pub fn new(pack: &str, spot: Spot, sum: &Sum) -> Part {
        Part(pack.into(), spot.at, spot.size, spot.raw, hex(sum))
    }
}

/// A folder that is kept.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Source {
    /// Every path in the list begins with it.
    pub name: String,
    /// Where it was on the computer.
    pub path: String,
}

/// The file of a date.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Head {
    pub format: u32,
    /// The number of the backup.
    pub backup: String,
    pub date: String,
    /// Milliseconds since 1970.
    pub made: i64,
    pub computer: String,
    pub name: String,
    pub sources: Vec<Source>,
    pub files: u64,
    pub bytes: u64,
    /// Since the date before.
    pub new_files: u64,
    pub new_bytes: u64,
    pub gone: u64,
    /// These could not be read and are not in it.
    pub missed: u64,
    /// These could not be read, and an older version of them is in it.
    pub older: u64,
    /// The list: its size, its BLAKE3, and its parts.
    pub size: u64,
    pub sum: String,
    pub parts: Vec<Part>,
}

/// One line. Attributes and times are written as Windows counts them, on every system.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
struct Line {
    path: String,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    folder: bool,
    #[serde(default, skip_serializing_if = "is_none")]
    size: u64,
    /// In steps of 100 nanoseconds since 1601.
    modified: u64,
    #[serde(default, skip_serializing_if = "is_none")]
    created: u64,
    #[serde(default, skip_serializing_if = "is_none")]
    attributes: u64,
    /// The BLAKE3 of the whole file. If it has only one part, that is the one of the part, and stands there.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    sum: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    parts: Vec<Part>,
    /// Who may read, write and run it, as Unix counts that. Only from a Mac and from Linux.
    #[serde(default, skip_serializing_if = "is_none")]
    mode: u64,
    /// It is a link, and leads there.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    link: String,
    /// The date from which this version is, because the one of that moment could not be read.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    old: String,
}

fn is_none(n: &u64) -> bool {
    *n == 0
}

/// A file or a folder of a date.
#[derive(Debug, Clone, PartialEq)]
pub struct Item {
    /// From the name of the folder that is kept: `Documents\letters\a.txt`.
    pub path: String,
    pub folder: bool,
    pub stamp: Stamp,
    pub sum: Sum,
    /// The number of a pack in `Date::packs`, the place in it, and the checksum of the part.
    pub parts: Vec<(u32, Spot, Sum)>,
    /// Zero: nobody has noted it.
    pub mode: u32,
    /// Where it leads, if it is a link.
    pub link: String,
    pub old: String,
}

/// A whole date, as it is read.
#[derive(Debug, Default)]
pub struct Date {
    pub head: Head,
    pub packs: Vec<String>,
    pub items: Vec<Item>,
}

/// One line of the list, with its end. `parts` are those of the file, named by their packs.
pub fn line(known: &Known, parts: Vec<Part>) -> Vec<u8> {
    let stamp = &known.stamp;
    let line = Line {
        path: known.path.clone(),
        folder: known.folder,
        size: if known.folder { 0 } else { stamp.size },
        modified: stamp.modified,
        created: stamp.created,
        attributes: stamp.attributes.into(),
        sum: known.sum.as_ref().filter(|_| parts.len() != 1).map(|s| hex(s)).unwrap_or_default(),
        parts,
        mode: known.mode.into(),
        link: known.link.clone(),
        old: known.old.clone(),
    };
    let mut out = serde_json::to_vec(&line).unwrap_or_default();
    out.push(b'\n');
    out
}

impl Head {
    /// The file of a date, ready to be sealed.
    pub fn write(&self, marker: &Marker) -> Vec<u8> {
        marker.mark(&serde_json::to_vec(self).unwrap_or_default())
    }

    /// Reads the file of a date after it was opened. `backup` is the number of the backup that it has to belong to.
    pub fn read(data: &[u8], marker: &Marker, backup: &str) -> Result<Head, String> {
        let any: serde_json::Value = serde_json::from_slice(marker.check(data)?).map_err(|e| damaged(&e))?;
        if any["format"].as_u64().is_some_and(|f| f > FORMAT.into()) {
            return Err("This backup was made by a newer Kaeru. Bring this one up to date first.".into());
        }
        let head: Head = serde_json::from_value(any).map_err(|e| damaged(&e))?;
        if head.backup != backup {
            return Err("This date belongs to another backup.".into());
        }
        Ok(head)
    }

    /// Reads the list. `part` gives the parts, one after the other.
    pub fn items(self, mut part: impl FnMut(&Part) -> Result<Vec<u8>, String>) -> Result<Date, String> {
        let mut out = Date { head: self, ..Date::default() };
        let (mut numbers, mut whole, mut size) = (HashMap::new(), blake3::Hasher::new(), 0);
        let mut left: Vec<u8> = Vec::new();
        for one in std::mem::take(&mut out.head.parts) {
            let data = part(&one)?;
            whole.update(&data);
            size += data.len() as u64;
            left.extend(data);
            // A line can go on in the next part.
            let end = left.iter().rposition(|b| *b == b'\n').map_or(0, |at| at + 1);
            for line in left[..end].split(|b| *b == b'\n').filter(|l| !l.is_empty()) {
                let item = read_line(line, &mut out.packs, &mut numbers)?;
                out.items.push(item);
            }
            left.drain(..end);
            out.head.parts.push(one);
        }
        if !left.is_empty() || size != out.head.size || whole.finalize().to_hex().as_str() != out.head.sum {
            return Err(damaged(&"something in it is missing"));
        }
        Ok(out)
    }
}

fn damaged(why: &dyn std::fmt::Display) -> String {
    format!("The list of this date is damaged: {why}")
}

fn read_line(line: &[u8], packs: &mut Vec<String>, numbers: &mut HashMap<String, u32>) -> Result<Item, String> {
    let line: Line = serde_json::from_slice(line).map_err(|e| damaged(&e))?;
    let odd = || damaged(&"it names something that cannot be");
    if !is_sound(&line.path) {
        return Err(odd());
    }
    let (mut parts, mut raw) = (Vec::with_capacity(line.parts.len()), 0);
    for Part(pack, at, size, own, sum) in line.parts {
        if !is_pack(&pack) {
            return Err(odd());
        }
        let number = *numbers.entry(pack).or_insert_with_key(|name| {
            packs.push(name.clone());
            packs.len() as u32 - 1
        });
        raw += u64::from(own);
        parts.push((number, Spot { at, size, raw: own }, unhex(&sum).ok_or_else(odd)?));
    }
    if raw != line.size || line.link.contains('\0') {
        return Err(odd());
    }
    let sum = match (&parts[..], line.sum.as_str()) {
        ([one], "") => one.2,
        ([], "") => *blake3::hash(b"").as_bytes(),
        (_, sum) => unhex(sum).ok_or_else(odd)?,
    };
    let (size, modified, created) = (line.size, line.modified, line.created);
    let stamp = Stamp { size, modified, created, attributes: line.attributes as u32 };
    let mode = line.mode as u32;
    Ok(Item { path: line.path, folder: line.folder, stamp, sum, parts, mode, link: line.link, old: line.old })
}

/// The name of a pack becomes a part of a path at the place.
pub fn is_pack(name: &str) -> bool {
    name.len() == 64 && name.bytes().all(|b| b.is_ascii_digit() || (b'a'..=b'f').contains(&b))
}

/// The same for the name of a date: `2026-12-30_14-30-05`, and perhaps `-2` after it.
pub fn is_date(name: &str) -> bool {
    let shape = |text: &str| text.bytes().map(|b| if b.is_ascii_digit() { b'0' } else { b }).collect::<Vec<_>>();
    let Some((date, more)) = name.split_at_checked(19) else { return false };
    let more = more
        .strip_prefix('-')
        .map_or(more.is_empty(), |n| (1..=4).contains(&n.len()) && shape(n).iter().all(|b| *b == b'0'));
    shape(date) == b"0000-00-00_00-00-00" && more
}

/// A list can come from a place that somebody else has changed. Nothing in it may lead out of the folder it is brought to.
fn is_sound(path: &str) -> bool {
    path.split('\\').all(|name| !matches!(name, "" | "." | "..") && !name.contains(['/', '\0']))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn stamp(size: u64) -> Stamp {
        Stamp { size, modified: 7, created: 0, attributes: 16 }
    }

    /// A date whose list is given in two parts, cut in the middle of a line.
    fn date(text: &[u8]) -> Result<Date, String> {
        let (one, two) = text.split_at(text.len() / 3);
        let part = |n: &str| Part("ab".into(), 0, 0, 0, n.into());
        let head = Head {
            format: FORMAT,
            size: text.len() as u64,
            sum: blake3::hash(text).to_hex().to_string(),
            parts: vec![part("1"), part("2")],
            ..Head::default()
        };
        head.items(|p| Ok(if p.4 == "1" { one.into() } else { two.into() }))
    }

    #[test]
    fn a_list_is_whole_or_it_is_none() {
        let (pack, sum) = ("ab".repeat(32), [7; 32]);
        let spot = Spot { at: 5, size: 3, raw: 3 };
        let part = || Part::new(&pack, spot, &sum);
        let file = |path: &str, size: u64, sum: Option<Sum>| Known {
            path: path.into(),
            folder: sum.is_none(),
            stamp: stamp(size),
            sum,
            parts: Vec::new(),
            mode: 0,
            link: String::new(),
            old: String::new(),
        };
        let none = Some(*blake3::hash(b"").as_bytes());
        let mut text = line(&file("work", 4096, None), Vec::new());
        text.extend(line(&file(r"work\ä.txt", 3, Some(sum)), vec![part()]));
        let old = Known { old: "2026-12-30_14-30-05".into(), ..file(r"work\b", 6, Some([8; 32])) };
        text.extend(line(&old, vec![part(), part()]));
        text.extend(line(&file(r"work\none", 0, none), Vec::new()));
        let link = Known { link: "../there".into(), mode: 0o755, ..file(r"work\z", 0, none) };
        text.extend(line(&link, Vec::new()));
        let all = date(&text).unwrap();
        assert_eq!((all.packs.len(), all.items.len()), (1, 5));
        assert_eq!(
            (all.items[4].link.as_str(), all.items[4].mode, all.items[3].link.as_str()),
            ("../there", 0o755, "")
        );
        assert!(all.items[0].folder && all.items[0].stamp.size == 0 && !all.items[1].folder);
        assert_eq!((all.items[1].path.as_str(), all.items[1].sum, all.items[1].parts.len()), (r"work\ä.txt", sum, 1));
        assert_eq!((all.items[2].sum, all.items[2].parts[1].1, all.items[2].old.len()), ([8; 32], spot, 19));
        assert_eq!(&all.items[3].sum, blake3::hash(b"").as_bytes());

        // Something is missing at its end, or was changed.
        let cut = |text: &[u8]| {
            let head = Head { size: text.len() as u64, sum: "x".into(), parts: vec![part()], ..Head::default() };
            head.items(|_| Ok(text.into()))
        };
        assert!(cut(&text[..text.len() - 1]).is_err() && cut(&text).is_err());
        for path in [r"..\x", r"work\..\..\x", "/etc/x", r"\x", "", r"work\\x", "work/x", r"work\."] {
            assert!(date(&line(&file(path, 0, none), Vec::new())).is_err(), "{path}");
        }
        for pack in ["../../x", "AB", ""] {
            let bad = Part::new(pack, spot, &sum);
            assert!(date(&line(&file("x", 3, None), vec![bad])).is_err(), "{pack}");
        }
        assert!(date(&line(&file("x", 4, none), vec![part()])).is_err(), "less than it should be");
    }

    #[test]
    fn only_dates_of_this_backup() {
        let head = Head { format: 1, backup: "one".into(), ..Head::default() };
        let marker = Marker([5; 32]);
        let text = head.write(&marker);
        assert_eq!(Head::read(&text, &marker, "one").unwrap(), head);
        assert!(Head::read(&text, &marker, "two").unwrap_err().contains("another backup"));
        assert!(Head::read(&text, &Marker([6; 32]), "one").unwrap_err().contains("Somebody else"));
        let newer = Head { format: 2, ..head }.write(&marker);
        assert!(Head::read(&newer, &marker, "one").unwrap_err().contains("newer Kaeru"));
        for good in ["2026-12-30_14-30-05", "2026-12-30_14-30-05-2"] {
            assert!(is_date(good), "{good}");
        }
        for bad in [
            "",
            "2026-12-30",
            "2026-12-30_14-30-05-",
            "2026-12-30_14-30-05.x",
            "../../-30_14-30-05",
            "2026-12-30_14-30-05-x",
        ] {
            assert!(!is_date(bad), "{bad}");
        }
    }
}
