//! Three computers, changes by chance, and lines that break. In the end all have the same, and nothing was lost that the user
//! did not remove.

mod lab;
use lab::*;
use serde_json::json;
use std::collections::BTreeSet;
use std::time::Duration;

struct Chance(u64);

impl Chance {
    fn next(&mut self, most: u64) -> u64 {
        // A row of numbers that is the same for the same beginning.
        self.0 ^= self.0 << 13;
        self.0 ^= self.0 >> 7;
        self.0 ^= self.0 << 17;
        self.0 % most
    }
    fn of<'a>(&mut self, all: &[&'a str]) -> &'a str {
        all[self.next(all.len() as u64) as usize]
    }
}

const FILES: [&str; 8] = ["a.txt", "b.txt", "x/a.txt", "x/b.txt", "x/y/c.txt", "z/d.txt", "x", "z/new/e.txt"];

fn play(seed: u64) {
    let dir = tempfile::tempdir().unwrap();
    let mut pcs: Vec<Pc> = ["A", "B", "C"].map(|n| Pc::new(dir.path(), n)).into();
    pcs[0].write("a.txt", "the beginning");
    pcs[1].pair(&pcs[0]);
    pcs[2].pair(&pcs[0]);
    // Every second time the circle is closed as well.
    if seed.is_multiple_of(2) {
        pcs[2].pair(&pcs[1]);
    }
    pcs[0].give(&[&pcs[1], &pcs[2]], json!({}));
    pcs[1].start();
    pcs[2].start();
    if seed.is_multiple_of(2) {
        let (b, c) = (&pcs[1], &pcs[2]);
        let both = [b.device(&pcs[0]), b.device(c)];
        b.call("share_set", json!({ "id": b.share()["id"], "devices": both }));
        c.take(b, json!({}));
    }
    all_same(&[&pcs[0], &pcs[1], &pcs[2]]);

    let mut chance = Chance(seed * 7919 + 1);
    // What was written, and what the user has knowingly removed or replaced.
    let (mut written, mut removed) = (BTreeSet::new(), BTreeSet::new());
    let gone = |pc: &Pc, path: &str, removed: &mut BTreeSet<String>| {
        let tree = pc.tree();
        let path = path.replace('/', "\\");
        removed.extend(
            tree.iter().filter(|(k, _)| **k == path || k.starts_with(&format!("{path}\\"))).map(|(_, v)| v.clone()),
        );
    };
    for n in 0..70 {
        let which = chance.next(3) as usize;
        let path = chance.of(&FILES);
        match chance.next(12) {
            0..=5 => {
                let pc = &pcs[which];
                let text = format!("{n} on {} for {path}", pc.name);
                gone(pc, path, &mut removed);
                let at = pc.at(path);
                // Where a folder or file is in the way the user would see that it does not work.
                if std::fs::create_dir_all(at.parent().unwrap()).is_ok() && std::fs::write(&at, &text).is_ok() {
                    written.insert(text);
                }
            }
            6 | 7 => {
                gone(&pcs[which], path, &mut removed);
                let at = pcs[which].at(path);
                let _ = if at.is_dir() { std::fs::remove_dir_all(at) } else { std::fs::remove_file(at) };
            }
            8 | 9 => {
                let to = chance.of(&FILES);
                let at = pcs[which].at(to);
                if !at.exists() && at.parent().unwrap().is_dir() {
                    let _ = std::fs::rename(pcs[which].at(path), at);
                }
            }
            10 => {
                let paused = chance.next(2) == 0;
                let other = pcs[which].view()["devices"][0]["id"].clone();
                pcs[which].call("device_set", json!({ "id": other, "paused": paused }));
            }
            _ => {
                pcs[which].end();
                std::thread::sleep(Duration::from_millis(chance.next(400)));
                pcs[which].begin();
            }
        }
        std::thread::sleep(Duration::from_millis(chance.next(300)));
    }
    for pc in &pcs {
        for device in pc.view()["devices"].as_array().unwrap() {
            pc.call("device_set", json!({ "id": device["id"], "paused": false }));
        }
    }
    let tree = all_same(&[&pcs[0], &pcs[1], &pcs[2]]);
    let mut there: BTreeSet<String> = tree.values().cloned().collect();
    there.extend(pcs.iter().flat_map(Pc::old_files).map(|(_, v)| v));
    let lost: Vec<_> = written.iter().filter(|w| !there.contains(*w) && !removed.contains(*w)).collect();
    assert!(lost.is_empty(), "seed {seed}: lost {lost:#?}\n{tree:#?}");
    assert!(written.len() > 15, "{}", written.len());
}

fn seed() -> u64 {
    std::env::var("KAERU_SEED").ok().and_then(|s| s.parse().ok()).unwrap_or(1)
}

#[test]
fn in_a_row() {
    play(seed());
}
#[test]
fn in_a_circle() {
    play(seed() + 1);
}
#[test]
fn in_a_row_again() {
    play(seed() + 2);
}
#[test]
fn in_a_circle_again() {
    play(seed() + 3);
}
