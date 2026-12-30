//! Things that are sent once, between two computers in one that talk over 127.0.0.1.

mod lab;

use lab::{Pc, noise};
use serde_json::{Value, json};
use std::path::Path;

fn send(from: &Pc, to: i64, paths: &[&str]) -> i64 {
    let paths: Vec<_> = paths.iter().map(|p| from.at(p)).collect();
    from.call("send_new", json!({ "device": to, "paths": paths }))["id"].as_i64().unwrap()
}
fn one(view: &Value) -> &Value {
    &view["parcels"][0]
}
fn stage(pc: &Pc, stage: &str) -> Value {
    one(&pc.wait(stage, |v| one(v)["stage"] == stage)).clone()
}
fn take(pc: &Pc) -> Value {
    let asked = stage(pc, "asked");
    pc.call("send_take", json!({ "id": asked["id"], "to": pc.files() }));
    asked
}
fn times(at: &Path) -> (u64, u64) {
    let s = platform::look(at).unwrap();
    (s.size, s.modified / 20_000_000)
}
/// Nothing of the unfinished files is left.
fn is_tidy(pc: &Pc) -> bool {
    std::fs::read_dir(pc.files()).unwrap().all(|e| !e.unwrap().file_name().to_string_lossy().starts_with(".kaeru-"))
}

#[test]
fn files_and_folders_go_over() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (Pc::new(dir.path(), "Desk"), Pc::new(dir.path(), "Laptop"));
    let to = a.pair(&b);
    let film = noise(1, 9 << 20);
    a.write("film.mp4", &film);
    a.write("Trip/Day 1/a.txt", "one");
    a.write("Trip/Day 2/ä 漢.txt", "two");
    std::fs::create_dir_all(a.at("Trip/empty")).unwrap();
    for n in 0..300 {
        a.write(&format!("Trip/many/{n}.txt"), format!("number {n}"));
    }
    let long_ago =
        platform::Stamp { modified: 132_000_000_000_000_000, ..platform::look(&a.at("Trip/Day 1/a.txt")).unwrap() };
    platform::set_folder_times(&a.at("Trip/Day 1/a.txt"), &long_ago).unwrap();
    platform::set_folder_times(&a.at("Trip/empty"), &long_ago).unwrap();
    // Laptop has something with the same name already, and it stays.
    b.write("film.mp4", "mine");
    send(&a, to, &["film.mp4", "Trip"]);
    let asked = take(&b);
    assert_eq!(
        (&asked["label"], &asked["files"], &asked["name"]),
        (&json!("film.mp4 and 1 more"), &json!(303), &json!("Desk"))
    );
    assert_eq!(asked["bytes"], json!(one(&a.view())["bytes"]));
    let (there, here) = (stage(&b, "done"), stage(&a, "done"));
    for end in [&there, &here] {
        assert_eq!(
            (&end["here_files"], &end["here_bytes"], &end["missed"]),
            (&json!(303), &asked["bytes"], &json!(0)),
            "{end}"
        );
    }
    assert_eq!(b.read("film.mp4"), "mine");
    assert!(std::fs::read(b.at("film (2).mp4")).unwrap() == film);
    assert_eq!((b.read("Trip/Day 1/a.txt"), b.read("Trip/Day 2/ä 漢.txt")), ("one".into(), "two".into()));
    assert_eq!(b.read("Trip/many/299.txt"), "number 299");
    for path in ["Trip/Day 1/a.txt", "Trip/empty", "Trip/many/7.txt"] {
        assert_eq!(times(&a.at(path)).1, times(&b.at(path)).1, "{path}");
    }
    assert!(is_tidy(&b));
    assert!(a.read("Trip/Day 1/a.txt") == "one", "the original stays");
    // Once more: everything gets a name of its own, and nothing is replaced.
    send(&a, to, &["Trip"]);
    take(&b);
    stage(&b, "done");
    assert_eq!(b.read("Trip (2)/Day 1/a.txt"), "one");
    b.call("send_clear", json!({}));
    assert_eq!(b.view()["parcels"], json!([]));
}

#[test]
fn nobody_gets_what_is_not_theirs() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (Pc::new(dir.path(), "Desk"), Pc::new(dir.path(), "Laptop"));
    let to = a.pair(&b);
    a.write("a.txt", "one");
    // No is no.
    send(&a, to, &["a.txt"]);
    let asked = stage(&b, "asked");
    assert_eq!(b.tree().len(), 0, "nothing comes before somebody said yes");
    b.call("send_stop", json!({ "id": asked["id"] }));
    stage(&a, "refused");
    assert!(b.try_call("send_take", json!({ "id": asked["id"] })).is_err());
    // Taken back before the answer.
    let id = send(&a, to, &["a.txt"]);
    stage(&b, "asked");
    a.call("send_stop", json!({ "id": id }));
    let end = stage(&b, "stopped");
    assert!(end["why"].as_str().unwrap().contains("taken back"));
    assert!(b.try_call("send_take", json!({ "id": end["id"] })).is_err());
    // What cannot be sent at all.
    for bad in
        [json!([]), json!([dir.path().join("nothing")]), json!(["a.txt"]), json!([a.dir.join("notes")]), json!([a.dir])]
    {
        assert!(a.try_call("send_new", json!({ "device": to, "paths": bad })).is_err(), "{bad}");
    }
    assert!(a.try_call("send_new", json!({ "device": 99, "paths": [a.at("a.txt")] })).is_err());
    // A computer that needs no answer.
    b.call("device_set", json!({ "id": b.device(&a), "takes": true }));
    b.call("sync_set", json!({ "inbox": b.files() }));
    send(&a, to, &["a.txt"]);
    b.wait("it came by itself", |v| one(v)["stage"] == "done");
    assert_eq!(b.read("a.txt"), "one");
    // Whoever is forgotten takes along what was waiting.
    b.call("device_forget", json!({ "id": b.device(&a) }));
    assert_eq!(b.view()["parcels"], json!([]));
}

#[test]
fn a_break_is_only_a_pause() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, mut b) = (Pc::new(dir.path(), "Desk"), Pc::new(dir.path(), "Laptop"));
    let to = a.pair(&b);
    let big = noise(2, 150 << 20);
    a.write("big.bin", &big);
    a.write("small.txt", "small");
    // Slowly, so that there is something to interrupt.
    b.call("sync_set", json!({ "down": 60 }));
    send(&a, to, &["big.bin", "small.txt"]);
    take(&b);
    let on_its_way = |v: &Value| one(v)["here_bytes"].as_u64().unwrap() > 70 << 20;
    b.wait("some of it", on_its_way);
    b.end();
    a.wait("alone", |v| v["devices"][0]["connected"] == false);
    assert_eq!(one(&a.view())["stage"], "going");
    b.begin();
    b.wait("it goes on", |v| one(v)["here_bytes"].as_u64().unwrap() >= 64 << 20);
    b.call("sync_set", json!({ "down": 0 }));
    a.end();
    a.begin();
    let (there, here) = (stage(&b, "done"), stage(&a, "done"));
    assert_eq!((&there["here_files"], &here["here_files"]), (&json!(2), &json!(2)));
    assert!(std::fs::read(b.at("big.bin")).unwrap() == big);
    assert_eq!(b.tree().len(), 2, "nothing came twice");
    assert!(is_tidy(&b));
    // Stopped in the middle: what was half there goes.
    b.call("sync_set", json!({ "down": 20 }));
    let id = send(&a, to, &["big.bin"]);
    take(&b);
    b.wait("some of it", |v| one(v)["here_bytes"].as_u64().unwrap() > 4 << 20);
    a.call("send_stop", json!({ "id": id }));
    stage(&b, "stopped");
    b.wait("it is tidy", |_| is_tidy(&b));
    assert!(!b.at("big (2).bin").exists());
}

#[test]
fn one_file_that_does_not_come() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (Pc::new(dir.path(), "Desk"), Pc::new(dir.path(), "Laptop"));
    let to = a.pair(&b);
    for name in ["In/changed.txt", "In/gone.txt", "In/good.txt"] {
        a.write(name, "before");
    }
    send(&a, to, &["In"]);
    let asked = stage(&b, "asked");
    a.write("In/changed.txt", "something longer");
    std::fs::remove_file(a.at("In/gone.txt")).unwrap();
    b.call("send_take", json!({ "id": asked["id"], "to": b.files() }));
    let end = stage(&b, "done");
    assert_eq!((&end["here_files"], &end["missed"]), (&json!(1), &json!(2)));
    let why = b.call("send_problems", json!({ "id": asked["id"] })).to_string();
    assert!(why.contains("changed after it was sent") && why.contains("not there any more"), "{why}");
    assert_eq!(b.tree().keys().cloned().collect::<Vec<_>>(), ["In", r"In\good.txt"]);
    assert_eq!(stage(&a, "done")["missed"], json!(2));
    assert!(is_tidy(&b));
}

/// Notes from before anything could be sent.
#[test]
fn older_notes_are_taken_over() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, b) = (Pc::new(dir.path(), "Desk"), Pc::new(dir.path(), "Laptop"));
    a.pair(&b);
    a.end();
    let db = rusqlite::Connection::open(a.dir.join("notes").join("sync.db")).unwrap();
    db.execute_batch(
        "DROP TABLE parcel; DROP TABLE piece; ALTER TABLE device DROP COLUMN takes; ALTER TABLE device DROP COLUMN clips_out;
         ALTER TABLE device DROP COLUMN clips_in; PRAGMA user_version=1;",
    )
    .unwrap();
    drop(db);
    a.begin();
    a.wait("it knows the other one", |v| v["devices"][0]["connected"] == true && v["devices"][0]["takes"] == false);
}
