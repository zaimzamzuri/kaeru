//! Backups: what is in each date, what a crash leaves behind, and whether everything comes back. The rule: a date that is
//! there is whole, whatever happened while it or the next one was made.
#![cfg(windows)]

mod common;

use common::{Place, bytes, tree, until, wait};
use engine::Engine;
use engine::copy::{BLOCK, SEGMENT};
use engine::model::State;
use engine::shelf::{Entry, Head, Shelf};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::os::windows::fs::OpenOptionsExt;
use std::sync::Arc;
use std::time::{Duration, Instant};

type Tree = BTreeMap<String, Vec<u8>>;

#[test]
fn program() {
    common::program();
}

fn new(place: &Place) -> Value {
    json!({ "name": "B", "sources": [place.at("from/docs")], "target": place.at("to"), "wishes": { "every": 0 } })
}

fn shelf(place: &Place) -> Shelf {
    Shelf::at(&place.at("to/B"))
}

/// Everything of one date, as its list says, and each file against its checksum.
fn read(place: &Place, date: &str) -> (Head, Vec<Entry>, Tree) {
    let (head, entries) = shelf(place).read(date).unwrap();
    let mut out = Tree::new();
    for e in entries.iter().filter(|e| e.sum.is_some()) {
        let data =
            std::fs::read(platform::long(&shelf(place).place(date, e))).unwrap_or_else(|x| panic!("{}: {x}", e.path));
        assert_eq!(e.size, data.len() as u64, "{date} {}", e.path);
        assert!(blake3_of(&data) == e.sum.unwrap(), "{date} {} is not what its list says", e.path);
        out.insert(e.path.clone(), data);
    }
    (head, entries, out)
}

fn blake3_of(data: &[u8]) -> [u8; 32] {
    // The engine's own, over a file, so that no other crate is needed.
    let file = tempfile::NamedTempFile::new().unwrap();
    std::fs::write(file.path(), data).unwrap();
    let open = std::fs::File::open(file.path()).unwrap();
    let mut buffers = Default::default();
    let control = Default::default();
    engine::copy::sum(&open, platform::Way::Usual, data.len() as u64, &mut buffers, &control, &|_| {}).unwrap()
}

fn from(place: &Place) -> Tree {
    tree(&place.at("from"))
}

fn dates(place: &Place) -> Vec<String> {
    shelf(place).dates().unwrap().into_iter().map(|h| h.date).collect()
}

/// Waits until nothing of this backup is at work.
fn rests(engine: &Engine, id: &Value) -> Value {
    let began = Instant::now();
    loop {
        let b = engine.call("backup", &json!({ "id": id })).unwrap();
        // One that did all it should is not in the list any more.
        let over = |j: &Value| ["problems", "failed"].iter().any(|s| j["state"] == *s) || j.is_null();
        if over(&b["job"]) && b["tidying"] == false {
            return b;
        }
        assert!(began.elapsed() < Duration::from_secs(60), "it never came to an end: {b:#}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

fn first(place: &Place, engine: &Arc<Engine>) -> Value {
    let b = engine.call("backup_create", &new(place)).unwrap();
    rests(engine, &b["id"])
}

fn again(engine: &Arc<Engine>, id: &Value) -> Value {
    engine.call("backup_now", &json!({ "id": id })).unwrap();
    rests(engine, id)
}

/// The same drive entry for two paths: one file on the disk.
fn one_file(a: &std::path::Path, b: &std::path::Path) -> bool {
    platform::key_of(a).unwrap() == platform::key_of(b).unwrap()
}

#[test]
fn each_date_is_whole_and_costs_only_what_is_new() {
    let place = Place::new();
    for i in 0..20u64 {
        place.put(&format!("from/docs/a/{i}.txt"), &bytes(i, 3_000));
    }
    place.put("from/docs/large.bin", &bytes(50, SEGMENT as usize + 77));
    place.put("from/docs/film.mkv", &bytes(51, 5 << 20));
    place.put("from/docs/~$letter.docx", b"left out");
    std::fs::create_dir(place.at("from/docs/empty")).unwrap();
    let mut all = from(&place);
    all.remove("docs\\~$letter.docx").unwrap();
    let engine = place.engine();
    let b = first(&place, &engine);
    let id = &b["id"];
    assert_eq!(
        (b["dates"].as_array().unwrap().len(), &b["job"], &b["problem"]),
        (1, &Value::Null, &json!("")),
        "{b:#}"
    );
    assert_eq!((&b["dates"][0]["new_files"], &b["dates"][0]["files"]), (&json!(22), &json!(22)));
    let one = dates(&place)[0].clone();
    assert!(read(&place, &one).2 == all);
    // The files lie there as ordinary files, and nobody changes them by accident.
    let plain = shelf(&place).date(&one).join("docs\\a\\3.txt");
    assert!(std::fs::metadata(&plain).unwrap().permissions().readonly());
    assert!(shelf(&place).date(&one).join("docs\\empty").is_dir());
    let (a, z) = (platform::look(&plain).unwrap(), platform::look(&place.at("from/docs/a/3.txt")).unwrap());
    assert_eq!((a.modified, a.created), (z.modified, z.created));

    // Nothing changed: no new date, but it is known that all is well.
    let b = again(&engine, id);
    assert_eq!((dates(&place).len(), &b["job"]), (1, &Value::Null));
    assert!(platform::look(&shelf(&place).new_one()).is_err());

    // One changed, one new, one gone, one with another name.
    place.put("from/docs/a/3.txt", &bytes(3, 4_000));
    place.put("from/docs/new.txt", b"new");
    std::fs::remove_file(place.at("from/docs/a/4.txt")).unwrap();
    std::fs::rename(place.at("from/docs/large.bin"), place.at("from/docs/a/renamed.bin")).unwrap();
    let mut now = from(&place);
    now.remove("docs\\~$letter.docx").unwrap();
    let b = again(&engine, id);
    let two = dates(&place)[0].clone();
    let (head, _, there) = read(&place, &two);
    assert!(there == now && read(&place, &one).2 == all, "{b:#}");
    assert_eq!((head.new_files, head.new_bytes, head.gone, head.missed), (2, 4_003, 2, 0));
    let at = |date: &str, path: &str| shelf(&place).date(date).join(path);
    assert!(one_file(&at(&one, "docs\\film.mkv"), &at(&two, "docs\\film.mkv")));
    assert!(one_file(&at(&one, "docs\\large.bin"), &at(&two, "docs\\a\\renamed.bin")), "it only has another name");
    assert!(!one_file(&at(&one, "docs\\a\\3.txt"), &at(&two, "docs\\a\\3.txt")));
    // In Explorer the new date looks just like the folder did.
    assert!(tree(&shelf(&place).date(&two)) == now);
    engine.close();
}

/// Two dates, the second of them killed at `point`. Whatever happened, a date that is there is whole, and it goes on.
fn killed_at(point: &str, more: &[(&str, &str)]) {
    let place = Place::new();
    for i in 0..70u64 {
        place.put(&format!("from/docs/sub {}/{i}.txt", i % 3), &bytes(i, 100 * i as usize));
    }
    place.put("from/docs/large.bin", &bytes(50, SEGMENT as usize + BLOCK + 77));
    place.put("from/docs/old.bin", &bytes(51, 6 << 20));
    let one = from(&place);
    let create = json!({ "call": "backup_create", "args": new(&place) });
    assert!(place.finish(Some(&create), more), "{point}: the first date");
    for i in 0..66u64 {
        place.put(&format!("from/docs/sub 9/{i}.txt"), &bytes(200 + i, 5_000));
    }
    place.put("from/docs/large.bin", &bytes(52, 2 * SEGMENT as usize + 5));
    std::fs::rename(place.at("from/docs/old.bin"), place.at("from/docs/new name.bin")).unwrap();
    std::fs::remove_file(place.at("from/docs/sub 1/1.txt")).unwrap();
    let two = from(&place);
    let now = json!({ "call": "backup_now", "args": { "id": 1 } });
    let extra: Vec<(&str, &str)> = [("KAERU_BREAK", point)].iter().chain(more).copied().collect();
    assert!(!place.finish(Some(&now), &extra), "it never came to {point}");
    let there = dates(&place);
    assert!(read(&place, there.last().unwrap()).2 == one, "{point}: the first date is not what it was");
    if there.len() == 2 {
        assert!(read(&place, &there[0]).2 == two, "{point}: the second date is there and not whole");
    }
    assert!(place.finish(None, more), "{point}: it did not go on");
    let there = dates(&place);
    assert_eq!(there.len(), 2, "{point}");
    assert!(
        read(&place, &there[0]).2 == two && read(&place, &there[1]).2 == one,
        "{point}: something is not as it was"
    );
    let own: Vec<String> = std::fs::read_dir(shelf(&place).own())
        .unwrap()
        .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
        .filter(|n| !n.ends_with(".list.gz") && n != "backup.json")
        .collect();
    assert!(own.is_empty(), "{point}: left behind: {own:?}");
    assert!(tree(&shelf(&place).date(&there[0])).keys().all(|k| !k.ends_with(".kaeru")));
    let engine = place.engine();
    assert_eq!(engine.call("jobs", &json!({})).unwrap(), json!([]), "{point}: its job is still there");
    assert!(engine.call("backup", &json!({ "id": 1 })).unwrap()["done"].is_i64());
    engine.close();
}

fn all_at_once(points: &[&str], more: &[(&str, &str)]) {
    std::thread::scope(|threads| {
        for point in points {
            threads.spawn(move || killed_at(point, more));
        }
    });
}

#[test]
fn a_crash_while_copying_never_spoils_a_date() {
    let points =
        ["scanned", "written:3", "copied", "checked", "committing:1", "named:1", "group written:1", "group stored:2"];
    all_at_once(&points, &[]);
}

#[test]
fn a_crash_while_the_date_is_put_together_never_spoils_one() {
    all_at_once(&["linked", "arranged", "list written", "date named", "date listed"], &[]);
}

#[test]
fn drives_without_second_names_hold_only_what_is_new() {
    // Any file that is there makes the step fail as exFAT does.
    let exe = std::env::current_exe().unwrap();
    let fails = format!("links;1;{}", exe.display());
    let more = [("KAERU_FAIL", fails.as_str())];
    all_at_once(&["scanned", "named:30", "arranged", "date named"], &more);

    let place = Place::new();
    place.put("from/docs/old/same.txt", b"same");
    place.put("from/docs/b.txt", b"one");
    let call = |what: &str, args: Value| json!({ "call": what, "args": args });
    assert!(place.finish(Some(&call("backup_create", new(&place))), &more));
    let one = from(&place);
    place.put("from/docs/b.txt", b"two!");
    std::fs::rename(place.at("from/docs/old/same.txt"), place.at("from/docs/old/moved.txt")).unwrap();
    let two = from(&place);
    assert!(place.finish(Some(&call("backup_now", json!({ "id": 1 }))), &more));
    place.put("from/docs/b.txt", b"three");
    let three = from(&place);
    assert!(place.finish(Some(&call("backup_now", json!({ "id": 1 }))), &more));
    let there = dates(&place);
    let names: Vec<String> = tree(&shelf(&place).date(&there[0])).into_keys().collect();
    assert_eq!(names, ["docs\\b.txt"], "only what is new");
    assert!(read(&place, &there[0]).2 == three && read(&place, &there[1]).2 == two && read(&place, &there[2]).2 == one);
    // The oldest one goes, killed on the way. What the others need of it stays.
    for (n, point) in ["rescue noted", "rescued", "date unlisted"].iter().enumerate() {
        let gone = there[2 - n.min(1)].clone();
        if !dates(&place).contains(&gone) {
            continue;
        }
        let remove = call("backup_remove", json!({ "id": 1, "dates": [gone] }));
        let extra: Vec<(&str, &str)> = [("KAERU_BREAK", *point)].iter().chain(&more).copied().collect();
        let _ = place.finish(Some(&remove), &extra);
        let shelf = shelf(&place);
        shelf.settle().unwrap();
        assert!(read(&place, &there[0]).2 == three, "after {point}");
        if dates(&place).contains(&gone) {
            assert!(place.finish(Some(&remove), &more));
        }
        assert!(read(&place, &there[0]).2 == three, "after {point} and the rest");
    }
    assert_eq!(dates(&place), [there[0].clone()]);
}

#[test]
fn what_cannot_be_read_is_not_gone() {
    let place = Place::new();
    place.put("from/docs/open.pst", b"first");
    place.put("from/docs/other.txt", b"other");
    place.put("from/docs/x/deep.txt", b"deep");
    let engine = place.engine();
    let id = first(&place, &engine)["id"].clone();
    let one = dates(&place)[0].clone();
    // Changed, and then another program does not let anybody look into it.
    place.put("from/docs/open.pst", b"second");
    place.put("from/docs/other.txt", b"other 2");
    place.put("from/docs/never seen.pst", b"x");
    let lock =
        |name: &str| std::fs::OpenOptions::new().read(true).write(true).share_mode(0).open(place.at(name)).unwrap();
    let held = [lock("from/docs/open.pst"), lock("from/docs/never seen.pst")];
    let b = again(&engine, &id);
    assert_eq!((&b["job"]["state"], &b["dates"][0]["missed"]), (&json!("problems"), &json!(2)), "{b:#}");
    let two = dates(&place)[0].clone();
    let (head, entries, there) = read(&place, &two);
    assert_eq!(
        (there["docs\\open.pst"].as_slice(), there["docs\\other.txt"].as_slice()),
        (&b"first"[..], &b"other 2"[..])
    );
    assert_eq!((there.len(), head.older, head.gone), (3, 1, 0));
    let open = entries.iter().find(|e| e.path == "docs\\open.pst").unwrap();
    assert_eq!(open.old.as_ref(), Some(&one));
    drop(held);
    let b = again(&engine, &id);
    assert_eq!((&b["job"], &b["dates"][0]["missed"]), (&Value::Null, &json!(0)));
    assert!(read(&place, &dates(&place)[0]).2 == from(&place));

    // The whole folder is away. That is no reason to call its files deleted.
    let before = from(&place);
    std::fs::rename(place.at("from/docs"), place.at("from/away")).unwrap();
    let b = again(&engine, &id);
    assert_eq!((dates(&place).len(), &b["job"]["state"]), (3, &json!("problems")), "{b:#}");
    std::fs::rename(place.at("from/away"), place.at("from/docs")).unwrap();
    let b = again(&engine, &id);
    assert_eq!((dates(&place).len(), &b["job"]), (3, &Value::Null), "it is all as it was");
    assert!(read(&place, &dates(&place)[0]).2 == before);
    engine.close();
}

#[test]
fn everything_comes_back() {
    let place = Place::new();
    place.put("from/docs/a/one.txt", b"one");
    place.put("from/docs/a/two.txt", b"two");
    place.put("from/docs/large.bin", &bytes(9, SEGMENT as usize + 5));
    let old = platform::look(&place.at("from/docs/a/one.txt")).unwrap();
    let engine = place.engine();
    let id = first(&place, &engine)["id"].clone();
    let one = dates(&place)[0].clone();
    let before = from(&place);
    place.put("from/docs/a/one.txt", b"spoiled");
    std::fs::remove_file(place.at("from/docs/large.bin")).unwrap();
    again(&engine, &id);

    let go = |args: Value| -> Vec<i64> {
        let mut all = json!({ "id": id, "date": one });
        all.as_object_mut().unwrap().extend(args.as_object().unwrap().clone());
        let jobs = engine.call("backup_restore", &all).unwrap();
        jobs.as_array().unwrap().iter().map(|j| j["id"].as_i64().unwrap()).collect()
    };
    // Everything, into a folder of its own.
    let jobs = go(json!({ "target": place.at("back") }));
    let job = until(&engine, jobs[0], State::Completed);
    assert_eq!((&job["work"], &job["date"]), (&json!("restore"), &json!(one)));
    assert!(tree(&place.at("back")) == before);
    let new = platform::look(&place.at("back/docs/a/one.txt")).unwrap();
    assert_eq!((new.modified, new.created, new.attributes & 1), (old.modified, old.created, 0), "as it was");

    // One folder and one file.
    let jobs = go(json!({ "target": place.at("some"), "paths": ["docs\\A", "docs\\a\\one.txt", "docs\\large.bin"] }));
    until(&engine, jobs[0], State::Completed);
    let some: Vec<String> = tree(&place.at("some")).into_keys().collect();
    assert_eq!(some, ["a\\one.txt", "a\\two.txt", "large.bin"]);

    // Where it was: what is there now is not replaced without a word.
    let jobs = go(json!({ "paths": ["docs"] }));
    let job = until(&engine, jobs[0], State::WaitingAnswer);
    assert_eq!((&job["tally"]["question"]["files"], &job["tally"]["done"]["files"]), (&json!(1), &json!(1)), "{job:#}");
    assert_eq!(std::fs::read(place.at("from/docs/a/one.txt")).unwrap(), b"spoiled");
    engine.call("answer", &json!({ "id": jobs[0], "how": "replace" })).unwrap();
    until(&engine, jobs[0], State::Completed);
    assert!(from(&place) == before);

    // What is in there can be looked at.
    let browse = |args: Value| {
        let mut all = json!({ "id": id, "date": one });
        all.as_object_mut().unwrap().extend(args.as_object().unwrap().clone());
        engine.call("backup_browse", &all).unwrap()
    };
    let top = browse(json!({}));
    assert_eq!((&top["entries"][0]["name"], &top["entries"][0]["files"]), (&json!("docs"), &json!(3)), "{top:#}");
    let docs = browse(json!({ "path": "docs" }));
    let names: Vec<&str> = docs["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!(names, ["a", "large.bin"], "{docs:#}");
    assert_eq!(browse(json!({ "search": "ONE" }))["entries"][0]["path"], "docs\\a\\one.txt");
    engine.close();
}

#[test]
fn a_damaged_backup_is_noticed_and_never_given_out_as_whole() {
    let place = Place::new();
    place.put("from/docs/small.txt", b"small and right");
    place.put("from/docs/large.bin", &bytes(9, SEGMENT as usize + 5));
    place.put("from/docs/fine.txt", b"fine");
    let engine = place.engine();
    let id = first(&place, &engine)["id"].clone();
    let date = dates(&place)[0].clone();
    let check = || {
        let c = engine.call("backup_check", &json!({ "id": id, "date": date })).unwrap()["id"].clone();
        let began = Instant::now();
        loop {
            let c = engine.call("check_view", &json!({ "id": c })).unwrap();
            if c["state"] == "done" {
                return c;
            }
            assert!(began.elapsed() < Duration::from_secs(60) && c["state"] != "failed", "{c:#}");
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    assert_eq!(check()["counts"], json!({ "match": 3 }));
    for name in ["small.txt", "large.bin"] {
        let path = shelf(&place).date(&date).join("docs").join(name);
        let was = platform::look(&path).unwrap();
        platform::unlock(&path).unwrap();
        let file = std::fs::OpenOptions::new().write(true).open(&path).unwrap();
        platform::write_at(&file, b"X", 3).unwrap();
        platform::set_times(&file, &was).unwrap();
    }
    assert_eq!(check()["counts"], json!({ "match": 1, "wrong": 2 }));
    let backup = id.clone();
    let jobs = engine.call("backup_restore", &json!({ "id": id, "date": date, "target": place.at("back") })).unwrap();
    let id = jobs[0]["id"].as_i64().unwrap();
    let job = until(&engine, id, State::Problems);
    assert_eq!((&job["tally"]["failed"]["files"], &job["tally"]["done"]["files"]), (&json!(2), &json!(1)));
    let bad = engine.call("items", &json!({ "id": id, "state": "failed" })).unwrap();
    assert!(bad.as_array().unwrap().iter().all(|i| i["note"] == "spoiled"), "{bad:#}");
    assert_eq!(tree(&place.at("back")).into_keys().collect::<Vec<_>>(), ["docs\\fine.txt"]);
    // The originals did not change, and all the same the next run copies them again.
    let b = again(&engine, &backup);
    assert_eq!((&b["dates"][0]["new_files"], b["dates"].as_array().unwrap().len()), (&json!(2), 2), "{b:#}");
    let newest = b["dates"][0]["date"].as_str().unwrap();
    assert!(tree(&shelf(&place).date(newest).join("docs")) == tree(&place.at("from/docs")));
    assert_eq!(shelf(&place).about().unwrap().unwrap().damaged, Vec::<String>::new());
    assert_eq!(again(&engine, &backup)["dates"].as_array().unwrap().len(), 2, "nothing is new");
    engine.close();
}

#[test]
fn another_computer_can_open_it_and_the_same_one_goes_on() {
    let place = Place::new();
    place.put("from/docs/a.txt", b"one");
    let engine = place.engine();
    first(&place, &engine);
    let e = engine.call("backup_create", &new(&place)).unwrap_err();
    assert!(e.contains("already"), "{e}");
    engine.close();
    // Windows was installed anew: Kaeru's own notes are gone.
    let fresh = Engine::open(&place.at("other data")).unwrap();
    // Any folder of it will do.
    let inner = shelf(&place).date(&dates(&place)[0]);
    let b = fresh.call("backup_open", &json!({ "folder": inner })).unwrap();
    assert_eq!((&b["name"], b["dates"].as_array().unwrap().len(), &b["next"]), (&json!("B"), 1, &Value::Null), "{b:#}");
    assert_eq!(fresh.call("backup_open", &json!({ "folder": place.at("to") })).unwrap()["id"], b["id"], "the same one");
    place.put("from/docs/a.txt", b"two");
    let b = again(&fresh, &b["id"]);
    assert_eq!(b["dates"].as_array().unwrap().len(), 2);
    fresh.close();
    // Its folders are not here: only to take something out.
    std::fs::rename(place.at("from/docs"), place.at("from/elsewhere")).unwrap();
    let third = Engine::open(&place.at("third")).unwrap();
    let b = third.call("backup_open", &json!({ "folder": place.at("to/B") })).unwrap();
    assert_eq!(b["sources"], json!([]));
    assert!(third.call("backup_now", &json!({ "id": b["id"] })).unwrap_err().contains("Choose first"));
    let (id, date) = (&b["id"], &b["dates"][1]["date"]);
    let jobs = third.call("backup_restore", &json!({ "id": id, "date": date, "target": place.at("back") })).unwrap();
    until(&third, jobs[0]["id"].as_i64().unwrap(), State::Completed);
    assert_eq!(tree(&place.at("back"))["docs\\a.txt"], b"one");
    third.close();
}

#[test]
fn old_dates_go_and_pinned_ones_stay() {
    let place = Place::new();
    place.put("from/docs/same.txt", b"same");
    place.put("from/docs/a.txt", b"0");
    let engine = place.engine();
    let id = first(&place, &engine)["id"].clone();
    let oldest = dates(&place)[0].clone();
    engine.call("backup_pin", &json!({ "id": id, "date": oldest, "on": true })).unwrap();
    engine.call("backup_set", &json!({ "id": id, "wishes": { "keep": { "latest": 0 } } })).unwrap();
    for i in 1..4 {
        place.put("from/docs/a.txt", format!("{i}").repeat(i + 1).as_bytes());
        again(&engine, &id);
    }
    assert_eq!(dates(&place).len(), if one_hour(&place) { 2 } else { 3 }, "of one hour only the last one stays");
    let keep = json!({ "latest": 1, "hours": 0, "days": 0, "weeks": 0, "months": 0 });
    engine.call("backup_set", &json!({ "id": id, "wishes": { "keep": keep } })).unwrap();
    place.put("from/docs/a.txt", b"the last one");
    let b = again(&engine, &id);
    let there = dates(&place);
    assert_eq!((there.len(), &there[1]), (2, &oldest), "{b:#}");
    assert_eq!((&b["dates"][1]["pinned"], &b["dates"][0]["pinned"]), (&json!(true), &json!(false)));
    assert!(read(&place, &there[0]).2 == from(&place));
    assert_eq!(read(&place, &oldest).2["docs\\a.txt"], b"0");
    engine.call("backup_remove", &json!({ "id": id, "dates": [oldest] })).unwrap();
    let b = rests(&engine, &id);
    assert_eq!((dates(&place).len(), b["dates"].as_array().unwrap().len()), (1, 1));
    assert!(read(&place, &there[0]).2 == from(&place));
    engine.close();
}

/// Whether all dates are of the same hour. The clock may have gone on to the next one while the test ran.
fn one_hour(place: &Place) -> bool {
    let hour = |d: &String| d[..13].to_string();
    let all = dates(place);
    all.iter().all(|d| hour(d) == hour(&all[0]))
}

#[test]
fn a_cancelled_run_is_not_for_nothing() {
    let place = Place::new();
    for i in 0..6u64 {
        place.put(&format!("from/docs/{i}.bin"), &bytes(i, 12 << 20));
    }
    let engine = place.engine();
    let mut slow = new(&place);
    slow["wishes"]["limit"] = json!(30);
    let b = engine.call("backup_create", &slow).unwrap();
    let id = b["job"]["id"].as_i64().unwrap();
    wait(&engine, id, |j| j["tally"]["done"]["files"].as_u64() >= Some(2));
    engine.call("cancel", &json!({ "id": id })).unwrap();
    let b = rests(&engine, &b["id"]);
    assert_eq!(
        (&b["done"], &b["dates"], &b["job"]),
        (&Value::Null, &json!([]), &Value::Null),
        "nothing is backed up yet"
    );
    let kept = tree(&shelf(&place).new_one()).len();
    assert!(kept >= 2);
    engine.call("backup_set", &json!({ "id": b["id"], "wishes": { "limit": 0 } })).unwrap();
    engine.call("backup_now", &json!({ "id": b["id"] })).unwrap();
    rests(&engine, &b["id"]);
    assert!(read(&place, &dates(&place)[0]).2 == from(&place));
    engine.close();
}

#[test]
fn a_file_with_too_many_names_is_copied_again() {
    let place = Place::new();
    place.put("from/docs/a.txt", b"many names");
    place.put("from/docs/b.txt", b"0");
    let engine = place.engine();
    let id = first(&place, &engine)["id"].clone();
    let file = shelf(&place).date(&dates(&place)[0]).join("docs\\a.txt");
    for i in 0..1023 {
        std::fs::hard_link(&file, place.at("data").join(format!("name {i}"))).unwrap();
    }
    place.put("from/docs/b.txt", b"11");
    // Somebody took one away as well.
    let b = again(&engine, &id);
    let two = dates(&place)[0].clone();
    assert!(read(&place, &two).2 == from(&place), "{b:#}");
    assert!(!one_file(&file, &shelf(&place).date(&two).join("docs\\a.txt")));
    std::fs::remove_file(shelf(&place).date(&two).join("docs\\a.txt")).unwrap();
    place.put("from/docs/b.txt", b"222");
    again(&engine, &id);
    assert!(read(&place, &dates(&place)[0]).2 == from(&place));
    engine.close();
}

#[test]
fn it_comes_by_itself_when_it_is_time() {
    let place = Place::new();
    place.put("from/docs/a.txt", b"0");
    let engine = place.engine();
    let id = first(&place, &engine)["id"].clone();
    let b = engine.call("backup_set", &json!({ "id": id, "wishes": { "every": 60 } })).unwrap();
    let next = b["next"].as_i64().unwrap() - b["tried"].as_i64().unwrap();
    assert_eq!(next, 3_600_000);
    engine.close();
    place.put("from/docs/a.txt", b"11");
    // The computer was off for two hours.
    let db = rusqlite::Connection::open(place.at("data/kaeru.db")).unwrap();
    db.execute("UPDATE backups SET tried=tried-7200000", []).unwrap();
    drop(db);
    let engine = place.engine();
    let began = Instant::now();
    while dates(&place).len() < 2 {
        assert!(began.elapsed() < Duration::from_secs(30), "it did not begin");
        std::thread::sleep(Duration::from_millis(10));
    }
    let b = rests(&engine, &id);
    assert!(b["next"].as_i64().unwrap() > b["done"].as_i64().unwrap() + 3_000_000);
    engine.close();
}

#[test]
fn how_much_and_how_long_is_said_before_it_begins() {
    let place = Place::new();
    place.put("from/docs/large.bin", &bytes(1, 40 << 20));
    for i in 0..60u64 {
        place.put(&format!("from/docs/{i}.txt"), &bytes(i, 9_000));
    }
    place.put("from/docs/x.tmp", b"left out");
    let engine = place.engine();
    let ask = |args: Value| {
        engine.call("estimate", &args).unwrap();
        let began = Instant::now();
        loop {
            let e = engine.call("estimate_view", &json!({})).unwrap();
            if e["state"] != "counting" && e["state"] != "measuring" {
                assert_eq!(e["state"], "done", "{e:#}");
                return e;
            }
            assert!(began.elapsed() < Duration::from_secs(30));
            std::thread::sleep(Duration::from_millis(5));
        }
    };
    let e = ask(
        json!({ "sources": [place.at("from/docs")], "target": place.at("to/not there yet"), "leave_out": ["*.tmp"] }),
    );
    assert_eq!(
        (&e["files"], &e["new_files"], &e["same_disk"], &e["fits"]),
        (&json!(61), &json!(61), &json!(true), &json!(true))
    );
    assert!(
        e["speed"].as_u64().unwrap() > 1 << 20 && e["time"].as_i64().unwrap() > 0 && e["each"].as_f64().unwrap() > 0.0
    );
    assert!(tree(&place.at("to")).is_empty(), "nothing of the measurement stays");
    let id = first(&place, &engine)["id"].clone();
    place.put("from/docs/3.txt", b"changed");
    let e = ask(json!({ "id": id }));
    assert_eq!((&e["files"], &e["new_files"], &e["new_bytes"]), (&json!(61), &json!(1), &json!(7)), "{e:#}");
    engine.close();
}

#[test]
fn what_makes_no_sense_is_refused() {
    let place = Place::new();
    place.put("from/docs/a.txt", b"0");
    let engine = place.engine();
    let no = |args: Value, why: &str| {
        let e = engine.call("backup_create", &args).unwrap_err();
        assert!(e.contains(why), "{e}");
    };
    let (docs, to) = (place.at("from/docs"), place.at("to"));
    no(json!({ "sources": [], "target": to }), "what to back up");
    no(json!({ "sources": [docs], "target": docs }), "inside of");
    no(json!({ "sources": [docs], "target": to, "name": "a/b" }), "cannot have these letters");
    no(json!({ "sources": [place.at("nothing")], "target": to }), "is not there");
    place.put("to/full/x.txt", b"mine");
    no(json!({ "sources": [docs], "target": to, "name": "full" }), "not empty");
    assert_eq!(engine.call("backups", &json!({})).unwrap(), json!([]));
    assert_eq!(tree(&to).len(), 1);
    engine.close();
}
