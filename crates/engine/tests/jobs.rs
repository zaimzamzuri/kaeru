//! Everything that happens on an ordinary day: taken names, open files, drives that go and come, odd names.
#![cfg(windows)]

mod common;

use common::{Place, bytes, tree, until, wait};
use engine::Engine;
use engine::copy::SEGMENT;
use engine::model::{State, Work};
use serde_json::{Value, json};
use std::os::windows::fs::OpenOptionsExt;
use std::process::Command;
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn program() {
    common::program();
}

fn start(engine: &Arc<Engine>, job: &Value) -> i64 {
    engine.call("create", job).unwrap()["id"].as_i64().unwrap()
}

fn text(place: &Place, name: &str) -> String {
    String::from_utf8(std::fs::read(platform::long(&place.at(name))).unwrap()).unwrap()
}

/// Five files, four of whose names are taken: by the very same, an older, a newer and a different one of the same size.
fn taken() -> Place {
    let place = Place::new();
    let time = |name: &str, day: u64| {
        let file = std::fs::OpenOptions::new().write(true).open(place.at(name)).unwrap();
        file.set_modified(std::time::UNIX_EPOCH + Duration::from_secs(day * 86_400)).unwrap();
    };
    for (name, here, day, there) in [
        ("free.txt", "free", 5, None),
        ("same.txt", "same", 5, Some(("same", 5))),
        ("old.txt", "new words", 9, Some(("old words", 3))),
        ("ahead.txt", "behind", 3, Some(("already ahead", 9))),
    ] {
        place.put(&format!("from/x/{name}"), here.as_bytes());
        time(&format!("from/x/{name}"), day);
        if let Some((words, day)) = there {
            place.put(&format!("to/x/{name}"), words.as_bytes());
            time(&format!("to/x/{name}"), day);
        }
    }
    place
}

#[test]
fn a_taken_name_waits_for_an_answer_while_the_rest_goes_on() {
    let place = taken();
    let engine = place.engine();
    let id = start(&engine, &place.job(Work::Copy, "x", json!({})));
    let job = until(&engine, id, State::WaitingAnswer);
    assert_eq!(text(&place, "to/x/free.txt"), "free");
    assert_eq!((&job["tally"]["same"]["files"], &job["tally"]["question"]["files"]), (&json!(1), &json!(2)));
    assert_eq!(
        (text(&place, "to/x/old.txt"), text(&place, "to/x/ahead.txt")),
        ("old words".into(), "already ahead".into())
    );
    let asked = engine.call("items", &json!({ "id": id, "state": "question" })).unwrap();
    let one = asked.as_array().unwrap().iter().find(|i| i["name"] == "x\\old.txt").unwrap();
    assert!(one["modified"].as_i64() > one["there"]["modified"].as_i64(), "{one:#}");
    // One by hand, the other by a rule.
    engine.call("answer", &json!({ "id": id, "how": "both", "items": [one["id"]] })).unwrap();
    let job = until(&engine, id, State::WaitingAnswer);
    assert_eq!(job["tally"]["question"]["files"], 1);
    assert_eq!(
        (text(&place, "to/x/old.txt"), text(&place, "to/x/old (2).txt")),
        ("old words".into(), "new words".into())
    );
    engine.call("answer", &json!({ "id": id, "how": "newer" })).unwrap();
    until(&engine, id, State::Completed);
    assert_eq!(text(&place, "to/x/ahead.txt"), "already ahead", "the older one must not win");
    engine.close();
}

#[test]
fn rules_for_taken_names() {
    for (how, old, ahead, more) in [
        ("skip", "old words", "already ahead", 4),
        ("replace", "new words", "behind", 4),
        ("newer", "new words", "already ahead", 4),
        ("both", "old words", "already ahead", 6),
    ] {
        let place = taken();
        // What is locked against changes can still be replaced, if that is what the user wants.
        let mut lock = std::fs::metadata(place.at("to/x/old.txt")).unwrap().permissions();
        lock.set_readonly(true);
        std::fs::set_permissions(place.at("to/x/old.txt"), lock).unwrap();
        let engine = place.engine();
        let id = start(&engine, &place.job(Work::Copy, "x", json!({ "if_exists": how })));
        until(&engine, id, State::Completed);
        assert_eq!((text(&place, "to/x/old.txt"), text(&place, "to/x/ahead.txt")), (old.into(), ahead.into()), "{how}");
        assert_eq!(tree(&place.at("to")).len(), more, "{how}");
        engine.close();
        let _ = platform::unlock(&place.at("to/x/old.txt"));
    }
}

#[test]
fn the_second_time_nothing_is_copied_again() {
    let place = Place::new();
    for i in 0..30 {
        place.put(&format!("from/x/{i}.bin"), &bytes(i, 9_000));
    }
    let engine = place.engine();
    for (round, name) in ["done", "same"].iter().enumerate() {
        let id = start(&engine, &place.job(Work::Copy, "x", json!({})));
        let job = until(&engine, id, State::Completed);
        assert_eq!(job["tally"][name]["files"], 30, "round {round}: {job:#}");
    }
    engine.close();
}

#[test]
fn an_open_file_gets_a_second_chance_and_does_not_hold_up_the_others() {
    let place = Place::new();
    for name in ["a", "b", "c"] {
        place.put(&format!("from/x/{name}"), name.as_bytes());
    }
    let alone = std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(place.at("from/x/b")).unwrap();
    let engine = place.engine();
    let id = start(&engine, &place.job(Work::Copy, "x", json!({})));
    wait(&engine, id, |j| j["tally"]["busy"]["files"] == 1 && j["tally"]["done"]["files"] == 2);
    drop(alone);
    until(&engine, id, State::Completed);
    assert_eq!(text(&place, "to/x/b"), "b");
    // One that stays open is named in the end, and one press tries it again.
    let id = {
        let alone =
            std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(place.at("from/x/c")).unwrap();
        std::fs::remove_file(place.at("to/x/c")).unwrap();
        let id = start(&engine, &place.job(Work::Copy, "x", json!({})));
        until(&engine, id, State::Problems);
        let bad = engine.call("items", &json!({ "id": id, "state": "busy" })).unwrap();
        assert_eq!((&bad[0]["name"], &bad[0]["note"]), (&json!("x\\c"), &json!("busy")));
        drop(alone);
        id
    };
    engine.call("retry", &json!({ "id": id })).unwrap();
    until(&engine, id, State::Completed);
    assert_eq!(text(&place, "to/x/c"), "c");
    engine.close();
}

#[test]
fn pause_goes_on_where_it_was_and_cancel_leaves_nothing_half_done() {
    let place = Place::new();
    place.put("from/x.bin", &bytes(1, 5 * SEGMENT as usize));
    let engine = place.engine();
    let job = place.job(Work::Copy, "x.bin", json!({ "limit": 40 }));
    let id = start(&engine, &job);
    wait(&engine, id, |j| j["now"]["at"].as_u64().unwrap_or(0) > SEGMENT + 9);
    engine.call("pause", &json!({ "id": id })).unwrap();
    let rests = until(&engine, id, State::Paused);
    assert!(rests["settled"].as_u64().unwrap() >= SEGMENT, "it hides what it has: {rests:#}");
    assert!(!place.at("to/x.bin").exists() && tree(&place.at("to")).len() == 1);
    engine.call("limit", &json!({ "id": id, "limit": 0 })).unwrap();
    engine.call("resume", &json!({ "id": id })).unwrap();
    let done = until(&engine, id, State::Completed);
    assert!(done["kept"].as_u64().unwrap() >= SEGMENT, "{done:#}");
    assert!(tree(&place.at("to")) == tree(&place.at("from")));

    std::fs::remove_file(place.at("to/x.bin")).unwrap();
    for paused in [false, true] {
        let id = start(&engine, &job);
        wait(&engine, id, |j| j["now"]["at"].as_u64().unwrap_or(0) > SEGMENT + 9);
        if paused {
            engine.call("pause", &json!({ "id": id })).unwrap();
            until(&engine, id, State::Paused);
        }
        engine.call("cancel", &json!({ "id": id })).unwrap();
        until(&engine, id, State::Cancelled);
        assert!(tree(&place.at("to")).is_empty(), "something was left behind");
        assert!(engine.call("resume", &json!({ "id": id })).is_err());
    }
    engine.close();
}

#[test]
fn when_the_program_ends_the_job_waits_for_the_next_time() {
    let place = Place::new();
    place.put("from/x.bin", &bytes(1, 4 * SEGMENT as usize));
    let engine = place.engine();
    let id = start(&engine, &place.job(Work::Copy, "x.bin", json!({ "limit": 40 })));
    wait(&engine, id, |j| j["now"]["at"].as_u64().unwrap_or(0) > SEGMENT + 9);
    engine.close();
    drop(engine);
    let engine = place.engine();
    engine.call("limit", &json!({ "id": id, "limit": 0 })).unwrap();
    until(&engine, id, State::Completed);
    assert!(tree(&place.at("to")) == tree(&place.at("from")));
    engine.close();
}

/// The two that need another drive, or a full one, are played: this step answers like Windows does then.
#[test]
fn a_drive_that_goes_and_comes_back_and_one_that_is_full() {
    std::thread::scope(|threads| {
        for (what, code, state) in [("drive", 1167, State::WaitingDevice), ("room", 112, State::WaitingSpace)] {
            threads.spawn(move || {
                let place = Place::new();
                place.put("from/x.bin", &bytes(1, 4 * SEGMENT as usize));
                let flag = place.at("flag");
                std::fs::write(&flag, "").unwrap();
                if what == "drive" {
                    std::fs::remove_file(&flag).unwrap();
                }
                let fail = format!("{what};{code};{}", flag.display());
                let limit = if what == "drive" { 100 } else { 0 };
                let job = place.job(Work::Copy, "x.bin", json!({ "limit": limit }));
                let mut program = place.program(Some(&job), &[("KAERU_FAIL", &fail), ("KAERU_POINTS", "every")]);
                // Reading the notes from here changes nothing.
                let notes = place.at("data/kaeru.db");
                let comes = |ask: &str| {
                    (0..800).any(|_| {
                        std::thread::sleep(Duration::from_millis(10));
                        let db =
                            rusqlite::Connection::open_with_flags(&notes, rusqlite::OpenFlags::SQLITE_OPEN_READ_ONLY);
                        db.is_ok_and(|db| db.query_row(ask, [], |r| r.get(0)).unwrap_or(false))
                    })
                };
                if what == "drive" {
                    assert!(comes(&format!("SELECT durable >= {SEGMENT} FROM items")));
                    std::fs::write(&flag, "").unwrap();
                }
                assert!(comes(&format!("SELECT state = '{}' FROM jobs", state.text())), "{what}: it never waited");
                assert!(!place.at("to/x.bin").exists());
                std::fs::remove_file(&flag).unwrap();
                assert!(program.ends());
                let job = place.first();
                assert_eq!(job["state"], "completed", "{job:#}");
                assert!(tree(&place.at("to")) == tree(&place.at("from")), "{what}");
                assert!(what != "drive" || job["kept"].as_u64().unwrap() >= SEGMENT, "{job:#}");
            });
        }
    });
}

#[test]
fn odd_names_times_marks_and_links() {
    let place = Place::new();
    let deep = format!("from/x/{}/{}/{}/end.txt", "d".repeat(120), "e".repeat(120), "ü".repeat(60));
    place.put(&deep, b"deep");
    place.put("from/x/empty", b"");
    place.put("from/x/名前 🐸.txt", "frog".as_bytes());
    place.put("from/x/ends with a dot.", b"dot");
    place.put("from/x/download.gguf", &bytes(3, 5 << 20));
    std::fs::create_dir_all(place.at("from/x/nothing inside")).unwrap();
    for file in ["from/x/download.gguf", "from/x/empty"] {
        std::fs::write(format!("{}:Zone.Identifier", place.at(file).display()), "[ZoneTransfer]\r\nZoneId=3").unwrap();
    }
    let like =
        platform::Stamp { size: 0, modified: 130_000_000_000_000_000, created: 129_000_000_000_000_000, attributes: 3 };
    for file in ["from/x/download.gguf", "from/x/名前 🐸.txt"] {
        let file = place.at(file);
        platform::set_times(&std::fs::OpenOptions::new().write(true).open(&file).unwrap(), &like).unwrap();
        platform::set_attributes(&file, &like).unwrap();
    }
    platform::set_folder_times(&place.at("from/x/nothing inside"), &like).unwrap();
    // A link to the folder above: whoever follows it never comes to an end.
    let (link, to) = (place.dir.path().join("from\\x\\loop"), place.at("from"));
    assert!(Command::new("cmd").args(["/c", "mklink", "/J"]).arg(link).arg(to).output().unwrap().status.success());

    let engine = place.engine();
    let id = start(&engine, &place.job(Work::Copy, "x", json!({ "verify": true })));
    let job = until(&engine, id, State::Completed);
    assert_eq!((&job["tally"]["done"]["files"], &job["tally"]["skipped"]["files"]), (&json!(5), &json!(1)), "{job:#}");
    std::fs::remove_dir(place.at("from/x/loop")).unwrap();
    assert!(tree(&place.at("to")) == tree(&place.at("from")));
    for file in ["to/x/download.gguf", "to/x/名前 🐸.txt", "to/x/nothing inside"] {
        let now = platform::look(&place.at(file)).unwrap();
        assert_eq!((now.modified, now.created), (like.modified, like.created), "{file}");
        assert!(file.contains("inside") || now.attributes & 3 == 3, "{file}: {:x}", now.attributes);
    }
    for file in ["to/x/download.gguf", "to/x/empty"] {
        let mark = std::fs::read_to_string(format!("{}:Zone.Identifier", place.at(file).display())).unwrap();
        assert!(mark.contains("ZoneId=3"));
    }
    engine.close();
    for file in ["from/x/download.gguf", "from/x/名前 🐸.txt", "to/x/download.gguf", "to/x/名前 🐸.txt"] {
        platform::unlock(&place.at(file)).unwrap();
    }
}

#[test]
fn on_the_same_drive_a_move_copies_nothing() {
    let place = Place::new();
    place.put("from/x/large.bin", &bytes(1, SEGMENT as usize));
    place.put("from/x/sub/small", b"small");
    let key = platform::key_of(&place.at("from/x/large.bin")).unwrap();
    let engine = place.engine();
    let id = start(&engine, &place.job(Work::Move, "x", json!({})));
    let job = until(&engine, id, State::Completed);
    assert_eq!(platform::key_of(&place.at("to/x/large.bin")).unwrap(), key, "it was copied: {job:#}");
    assert!(!place.at("from/x").exists());
    // Into a folder that is there already: file by file, and what is in the way waits.
    place.put("from/x/large.bin", b"another one");
    place.put("from/x/new", b"new");
    let id = start(&engine, &place.job(Work::Move, "x", json!({})));
    until(&engine, id, State::WaitingAnswer);
    assert_eq!((text(&place, "to/x/new"), text(&place, "from/x/large.bin")), ("new".into(), "another one".into()));
    engine.call("answer", &json!({ "id": id, "how": "skip" })).unwrap();
    until(&engine, id, State::Completed);
    assert_eq!(text(&place, "from/x/large.bin"), "another one", "what was left out must stay");
    engine.close();
}

/// `KAERU_TEST_DRIVE` names a folder on another drive.
#[test]
fn a_move_keeps_an_original_that_has_more_than_the_copy_can_take() {
    let Ok(other) = std::env::var("KAERU_TEST_DRIVE") else {
        return println!("not tried: KAERU_TEST_DRIVE is not set");
    };
    let (place, away) = (Place::new(), tempfile::tempdir_in(other).unwrap());
    place.put("from/x/plain", b"plain");
    place.put("from/x/rich", b"rich");
    place.put("from/x/heavy", b"heavy");
    std::fs::write(format!("{}:notes", place.at("from/x/rich").display()), "more").unwrap();
    std::fs::write(format!("{}:film", place.at("from/x/heavy").display()), bytes(1, 65 << 20)).unwrap();
    place.put("from/x/told/file", b"file");
    place.put("from/x/bare/file", b"file");
    std::fs::write(format!("{}:notes", place.at("from/x/told").display()), "more").unwrap();
    let engine = place.engine();
    let new = json!({ "work": "move", "sources": [place.at("from/x")], "target": away.path() });
    let id = start(&engine, &new);
    for _ in 0..2 {
        until(&engine, id, State::Problems);
        let bad = engine.call("items", &json!({ "id": id, "state": "failed" })).unwrap();
        assert_eq!(
            (bad.as_array().unwrap().len(), &bad[0]["name"], &bad[0]["note"]),
            (1, &json!("x\\heavy"), &json!("extra"))
        );
        assert!(
            place.at("from/x/heavy").exists()
                && !place.at("from/x/rich").exists()
                && !place.at("from/x/plain").exists()
        );
        assert_eq!(std::fs::read_to_string(format!("{}:notes", away.path().join("x/rich").display())).unwrap(), "more");
        assert_eq!(std::fs::read(away.path().join("x/heavy")).unwrap(), b"heavy");
        assert!(place.at("from/x/told").exists() && !place.at("from/x/told/file").exists());
        assert!(!place.at("from/x/bare").exists() && away.path().join("x/told/file").exists());
        engine.call("retry", &json!({ "id": id })).unwrap();
    }
    engine.close();
}

#[test]
fn wishes_that_make_no_sense_are_refused_with_a_reason() {
    let place = Place::new();
    place.put("from/x/a", b"a");
    place.put("from/y/a", b"other a");
    let engine = place.engine();
    let ask = |work: &str, sources: Vec<&str>, target: &str| {
        let sources: Vec<_> = sources.into_iter().map(|s| place.at(s)).collect();
        engine.call("create", &json!({ "work": work, "sources": sources, "target": place.at(target) }))
    };
    for (work, sources, target, why) in [
        ("copy", vec![], "to", "Choose what"),
        ("copy", vec!["from/x"], "from/x/inside", "into itself"),
        ("copy", vec!["from/none"], "to", "is not there"),
        ("copy", vec!["from/x"], "from/x/a", "is a file"),
        ("copy", vec!["from/y"], "from/x/a", "is a file"),
        ("move", vec!["from/x"], "from", "there already"),
    ] {
        let e = ask(work, sources, target).unwrap_err();
        assert!(e.contains(why), "{e}");
    }
    assert!(engine.call("create", &json!({ "work": "copy", "sources": ["Q:\\x"], "target": "Q:\\y" })).is_err());
    // Beside itself, and two of one name.
    let id = ask("copy", vec!["from/x"], "from").unwrap()["id"].as_i64().unwrap();
    until(&engine, id, State::Completed);
    assert_eq!(text(&place, "from/x (2)/a"), "a");
    let id = ask("copy", vec!["from/x/a", "from/y/a"], "to").unwrap()["id"].as_i64().unwrap();
    until(&engine, id, State::Completed);
    assert_eq!((text(&place, "to/a"), text(&place, "to/a (2)")), ("a".into(), "other a".into()));
    engine.close();
}

#[test]
fn a_file_that_somebody_writes_to_is_copied_when_it_holds_still_and_named_when_it_does_not() {
    let place = Place::new();
    place.put("from/x.log", &bytes(1, SEGMENT as usize));
    let mut writes = std::fs::OpenOptions::new().append(true).open(place.at("from/x.log")).unwrap();
    let engine = place.engine();
    // Open, but quiet.
    let id = start(&engine, &place.job(Work::Copy, "x.log", json!({})));
    until(&engine, id, State::Completed);
    // It grows all the time.
    std::fs::remove_file(place.at("to/x.log")).unwrap();
    let id = start(&engine, &place.job(Work::Copy, "x.log", json!({ "limit": 200 })));
    let job = wait(&engine, id, |j| {
        std::io::Write::write_all(&mut writes, b"more").unwrap();
        writes.sync_all().unwrap();
        j["state"] == "problems"
    });
    assert_eq!(job["tally"]["failed"]["files"], 1);
    assert!(!place.at("to/x.log").exists() && tree(&place.at("to")).is_empty());
    let bad = engine.call("items", &json!({ "id": id, "state": "failed" })).unwrap();
    assert_eq!(bad[0]["note"], "changing");
    engine.close();
}

#[test]
fn a_copy_with_a_name_starts_again_with_one_word() {
    let place = Place::new();
    place.put("from/work/plan.txt", b"one");
    let engine = place.engine();
    let ask = |what: &str, args: Value| engine.call(what, &args);
    let wish = |name: &str| {
        json!({
            "name": name, "work": "copy", "sources": [place.at("from/work")], "target": place.at("to"),
            "options": { "if_exists": "newer", "verify": true, "limit": 0, "online": false },
        })
    };
    let hears = engine.listen();
    let one = ask("saved_set", wish("  Work  ")).unwrap();
    assert_eq!(
        (&one["name"], &one["away"], &one["options"]["if_exists"]),
        (&json!("Work"), &json!([]), &json!("newer"))
    );
    assert!(hears.try_iter().any(|h| matches!(h, engine::Happened::Saved)));
    // What makes no sense is refused with a reason.
    for (bad, why) in [
        (wish("work"), "is called"),
        (wish(" "), "Give it a name"),
        (
            json!({ "name": "a", "work": "backup", "sources": [place.at("from")], "target": place.at("to") }),
            "Only a copy",
        ),
        (json!({ "name": "a", "work": "copy", "sources": [place.at("gone")], "target": place.at("to") }), "not there"),
        (
            json!({ "id": 77, "name": "a", "work": "copy", "sources": [place.at("from")], "target": place.at("to") }),
            "any more",
        ),
    ] {
        let said = ask("saved_set", bad).unwrap_err();
        assert!(said.contains(why), "{said}");
    }
    let job = ask("saved_start", json!({ "id": one["id"] })).unwrap();
    wait(&engine, job["id"].as_i64().unwrap(), |j| j["state"] == "completed");
    assert_eq!(text(&place, "to/work/plan.txt"), "one");
    // The second time only what is new.
    place.put("from/work/new.txt", b"two");
    let job = ask("saved_start", json!({ "id": one["id"] })).unwrap();
    let job = wait(&engine, job["id"].as_i64().unwrap(), |j| j["state"] == "completed");
    assert_eq!((&job["tally"]["done"]["files"], &job["tally"]["same"]["files"]), (&json!(1), &json!(1)));
    let mut other = wish("Letters");
    other["id"] = one["id"].clone();
    other["work"] = json!("move");
    ask("saved_set", other).unwrap();
    drop(engine);
    // It is still there the next time.
    let engine = place.engine();
    let all = engine.call("saved", &json!({})).unwrap();
    assert_eq!(
        (all.as_array().unwrap().len(), &all[0]["name"], &all[0]["work"]),
        (1, &json!("Letters"), &json!("move"))
    );
    engine.call("saved_remove", &json!({ "id": all[0]["id"] })).unwrap();
    assert_eq!(engine.call("saved", &json!({})).unwrap(), json!([]));
    assert!(engine.call("saved_start", &json!({ "id": 1 })).unwrap_err().contains("not saved any more"));
    engine.close();
}

#[test]
fn a_drive_has_rules_for_everything_that_goes_to_it() {
    let place = Place::new();
    place.put("from/large.bin", &bytes(7, 12 << 20));
    let engine = place.engine();
    let drive = platform::volume_of(&place.at("to")).unwrap().id;
    let rule = |limit: u32, verify: bool| {
        let rule = json!({ "limit": limit, "alone": true, "verify": verify });
        engine.call("set", &json!({ "drives": { &drive: rule } })).unwrap()
    };
    rule(2, true);
    let began = Instant::now();
    let id = start(&engine, &place.job(Work::Copy, "large.bin", json!({ "limit": 50 })));
    let job = wait(&engine, id, |j| j["speed"].as_u64() > Some(0) || j["state"] == "completed");
    assert_eq!((&job["pace"], &job["options"]["limit"]), (&json!(2), &json!(50)), "the slower one counts");
    // What runs already hears of it.
    std::thread::sleep(Duration::from_millis(300));
    rule(0, true);
    let job = wait(&engine, id, |j| j["state"] == "completed");
    assert_eq!(job["pace"], 50);
    assert!(began.elapsed() < Duration::from_millis(3500), "it never became faster: {:?}", began.elapsed());
    assert_eq!(std::fs::read(place.at("to/large.bin")).unwrap(), bytes(7, 12 << 20));
    // A rule that says nothing is no rule.
    let all =
        engine.call("set", &json!({ "drives": { &drive: { "limit": 0, "alone": false, "verify": false } } })).unwrap();
    assert_eq!(all["drives"], json!({}));
    engine.close();
}
