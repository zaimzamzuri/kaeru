//! Ends the program at the worst moments and looks at what is left. The rule: at every moment each file is whole in at
//! least one place, no unfinished copy ever has a real name, and in the end everything is where it belongs.
#![cfg(windows)]

mod common;

use common::{Place, bytes, tree};
use engine::copy::{BLOCK, SEGMENT};
use engine::model::Work;
use serde_json::json;
use std::collections::BTreeMap;
use std::time::{Duration, Instant};

/// Not a test: the engine that the tests below start and kill.
#[test]
fn program() {
    common::program();
}

/// A folder with one file that has several points, and small ones of all kinds.
fn fill(place: &Place) -> BTreeMap<String, Vec<u8>> {
    place.put("from/mix/large.gguf", &bytes(1, 2 * SEGMENT as usize + BLOCK + 4321));
    for i in 0..90u64 {
        place.put(&format!("from/mix/sub {}/ä {i}.txt", i % 3), &bytes(100 + i, i as usize * 37));
    }
    place.put("from/mix/medium.bin", &bytes(7, 5 << 20));
    tree(&place.at("from"))
}

fn no_parts(place: &Place) {
    let left: Vec<String> = tree(&place.at("to")).into_keys().filter(|n| n.ends_with(".kaeru")).collect();
    assert!(left.is_empty(), "left behind: {left:?}");
}

/// What a real name says is true, and nothing is lost, right after the program was killed.
fn nothing_is_lost(place: &Place, all: &BTreeMap<String, Vec<u8>>, at: &str) {
    let (from, to) = (tree(&place.at("from")), tree(&place.at("to")));
    for (name, data) in all {
        let copy = to.get(name);
        assert!(copy.is_none_or(|c| c == data), "{at}: {name} has its name but is not whole");
        assert!(copy.is_some() || from.get(name) == Some(data), "{at}: {name} is lost");
    }
}

fn killed_at(work: Work, points: &[&str]) {
    std::thread::scope(|threads| {
        for point in points {
            threads.spawn(move || {
                let place = Place::new();
                let all = fill(&place);
                let job = place.job(work, "mix", json!({ "verify": work == Work::Copy }));
                let fine = place.finish(Some(&job), &[("KAERU_BREAK", point)]);
                assert!(!fine, "it never came to {point}");
                nothing_is_lost(&place, &all, point);
                assert!(place.finish(None, &[]), "{point}: it did not go on");
                assert!(tree(&place.at("to")) == all, "{point}: not everything arrived");
                no_parts(&place);
                let job = place.first();
                assert_eq!(job["state"], "completed", "{point}: {job:#}");
                assert_eq!(job["tally"]["done"]["files"].as_u64(), Some(all.len() as u64), "{point}: {job:#}");
                if work == Work::Move {
                    assert!(!place.at("from/mix").exists(), "{point}: the original is still there");
                } else {
                    assert!(tree(&place.at("from")) == all);
                }
            });
        }
    });
}

#[test]
fn a_copy_survives_a_crash_at_every_step() {
    killed_at(
        Work::Copy,
        &[
            "scanned",
            "written:1",
            "written:6",
            "stored",
            "noted",
            "copied",
            "checked",
            "committing:1",
            "committing:3",
            "named:1",
        ],
    );
}

#[test]
fn groups_of_small_files_survive_a_crash_at_every_step() {
    killed_at(
        Work::Copy,
        &["group written:1", "group written:2", "group stored:1", "group stored:2", "named:40", "named:92"],
    );
}

/// Another drive is needed for a real move. `KAERU_TEST_DRIVE` names a folder on one.
#[test]
fn a_move_to_another_drive_never_loses_an_original() {
    let Ok(other) = std::env::var("KAERU_TEST_DRIVE") else {
        return println!("not tried: KAERU_TEST_DRIVE is not set");
    };
    let points = [
        "written:3",
        "noted",
        "checked",
        "committing:1",
        "named:1",
        "named:50",
        "removing:1",
        "removed:1",
        "removed:60",
    ];
    std::thread::scope(|threads| {
        for point in points {
            let other = &other;
            threads.spawn(move || {
                let place = Place::new();
                let away = tempfile::tempdir_in(other).unwrap();
                let all = fill(&place);
                let job = json!({ "work": "move", "sources": [place.at("from/mix")], "target": away.path() });
                assert!(!place.finish(Some(&job), &[("KAERU_BREAK", point)]), "it never came to {point}");
                let (from, to) = (tree(&place.at("from")), tree(away.path()));
                for (name, data) in &all {
                    assert!(to.get(name).is_none_or(|c| c == data), "{point}: {name} is not whole");
                    assert!(to.contains_key(name) || from.get(name) == Some(data), "{point}: {name} is lost");
                }
                assert!(place.finish(None, &[]));
                assert!(tree(away.path()) == all, "{point}: not everything arrived");
                assert!(!place.at("from/mix").exists(), "{point}: something of the original is left");
                assert_eq!(place.first()["state"], "completed");
            });
        }
    });
}

#[test]
fn killed_again_and_again_at_random_it_still_comes_to_the_end() {
    let place = Place::new();
    place.put("from/huge.bin", &bytes(5, 9 * SEGMENT as usize + 99));
    let all = tree(&place.at("from"));
    let job = place.job(Work::Copy, "huge.bin", json!({ "limit": 120 }));
    let (mut new, mut kills) = (Some(&job), 0);
    // The drive is slowed down, so that there is something to interrupt.
    for wait in [700u64, 1100, 900, 1300, 800] {
        let mut program = place.program(new.take(), &[]);
        // On a busy computer it takes a while until the job is written down. Before that there is nothing to go on with.
        let began = Instant::now();
        while std::fs::read_dir(place.at("to")).unwrap().next().is_none() {
            assert!(began.elapsed() < Duration::from_secs(60), "it never began");
            std::thread::sleep(Duration::from_millis(5));
        }
        std::thread::sleep(Duration::from_millis(wait));
        if program.0.try_wait().unwrap().is_none() {
            program.0.kill().unwrap();
            kills += 1;
        }
        program.0.wait().unwrap();
        assert!(!tree(&place.at("to")).contains_key("huge.bin") || tree(&place.at("to")) == all);
    }
    assert!(place.finish(None, &[]));
    let there = tree(&place.at("to"));
    if there != all {
        let sizes: Vec<_> = there.iter().map(|(name, data)| (name, data.len())).collect();
        let engine = place.engine();
        let jobs = engine.call("jobs", &json!({})).unwrap();
        assert!(jobs[0].is_object(), "after {kills} kills there is {sizes:?} and no job at all");
        let id = jobs[0]["id"].clone();
        let job = engine.call("job", &json!({ "id": id })).unwrap();
        let bad = ["failed", "busy", "skipped"].map(|s| engine.call("items", &json!({ "id": id, "state": s })));
        let events = engine.call("events", &json!({ "id": id })).unwrap();
        panic!("after {kills} kills there is {sizes:?}\n{job:#}\n{bad:#?}\n{events:#}");
    }
    assert!(kills > 2, "{kills}");
}

/// After a power cut the end of a file can hold anything. Only what was noted counts.
#[test]
fn garbage_after_the_last_point_does_not_matter_and_garbage_before_it_is_found() {
    for (at, starts_again) in [(SEGMENT + 5, false), (SEGMENT - 5, true)] {
        let place = Place::new();
        place.put("from/x.bin", &bytes(3, 3 * SEGMENT as usize));
        // It stops after the first point, in the middle of the second segment.
        let job = place.job(Work::Copy, "x.bin", json!({}));
        assert!(!place.finish(Some(&job), &[("KAERU_BREAK", "written:6"), ("KAERU_POINTS", "every")]));
        let part = tree(&place.at("to")).into_keys().next().unwrap();
        assert!(part.ends_with(".kaeru"));
        let path = place.at("to").join(part);
        let file = std::fs::OpenOptions::new().write(true).open(path).unwrap();
        platform::write_at(&file, &[0xAA; 3], at).unwrap();
        drop(file);
        assert!(place.finish(None, &[]));
        assert!(tree(&place.at("to")) == tree(&place.at("from")), "{at}");
        let kept = place.first()["kept"].as_u64().unwrap();
        assert_eq!(kept == 0, starts_again, "{at}: {kept} bytes were kept");
    }
}

#[test]
fn an_original_that_changed_meanwhile_is_not_mixed_with_its_old_self() {
    let place = Place::new();
    place.put("from/x.bin", &bytes(3, 3 * SEGMENT as usize));
    let job = place.job(Work::Copy, "x.bin", json!({}));
    assert!(!place.finish(Some(&job), &[("KAERU_BREAK", "written:9"), ("KAERU_POINTS", "every")]));
    std::thread::sleep(Duration::from_millis(20));
    place.put("from/x.bin", &bytes(4, 3 * SEGMENT as usize));
    assert!(place.finish(None, &[]));
    assert!(tree(&place.at("to")) == tree(&place.at("from")));
    assert_eq!(place.first()["kept"], 0);
}
