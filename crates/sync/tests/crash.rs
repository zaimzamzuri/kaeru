//! The program ends in the middle of its work, at every place where that could do harm.

mod lab;
use lab::*;
use serde_json::json;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// Not a test of its own: this is the program that is made to crash. It is B, in a process for itself.
#[test]
fn as_b() {
    let Ok(dir) = std::env::var("KAERU_LAB") else { return };
    let port: u16 = std::env::var("KAERU_LAB_PORT").unwrap().parse().unwrap();
    let setup = sync::Setup {
        data: PathBuf::from(dir).join("notes"),
        listen: Some(([127, 0, 0, 1], port).into()),
        computer: "B".into(),
        clipboard: None,
    };
    let _hub = sync::Hub::open(setup).unwrap();
    std::thread::sleep(Duration::from_secs(20));
}

/// B crashes at `place` while it takes over what happened on A, and then goes on. `fails`: a step that this drive cannot do.
fn crash(place: &str, fails: Option<&str>) {
    let dir = tempfile::tempdir().unwrap();
    let (a, mut b) = (Pc::new(dir.path(), "A"), Pc::new(dir.path(), "B"));
    a.write("changed.txt", "old");
    a.write("both.txt", "old");
    a.write("gone.txt", "gone");
    a.write("moved.bin", noise(3, 500_000));
    a.write("large.bin", noise(4, 5 << 20));
    a.pair(&b);
    a.give(&[&b], json!({}));
    b.start();
    all_same(&[&a, &b]);
    b.end();
    b.write("both.txt", "changed on b");
    std::thread::sleep(Duration::from_millis(30));
    a.write("changed.txt", "new");
    a.write("both.txt", "changed on a");
    a.write("large.bin", noise(5, 6 << 20));
    std::fs::remove_file(a.at("gone.txt")).unwrap();
    std::fs::create_dir(a.at("into")).unwrap();
    std::fs::rename(a.at("moved.bin"), a.at("into/moved.bin")).unwrap();
    std::thread::sleep(Duration::from_millis(1800));

    let mut child = Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", "as_b", "--nocapture"]).env("KAERU_LAB", &b.dir).env("KAERU_LAB_PORT", b.port().to_string());
    child.env("KAERU_BREAK", place);
    let flag = dir.path().join("fails");
    if let Some(step) = fails {
        std::fs::write(&flag, "").unwrap();
        child.env("KAERU_FAIL", format!("{step};1;{}", flag.display()));
    }
    let out = child.output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && said.contains("break: "), "{place}: it did not crash there: {said}");

    b.begin();
    let tree = all_same(&[&a, &b]);
    assert_eq!((&*tree["changed.txt"], &*tree["both.txt"]), ("new", "changed on a"), "{place}");
    assert!(!tree.contains_key("gone.txt") && !tree.contains_key("moved.bin"), "{place}: {tree:#?}");
    let seconds: Vec<_> = tree.iter().filter(|(k, _)| k.contains("(conflict ")).map(|(_, v)| &**v).collect();
    assert_eq!(seconds, ["changed on b"], "{place}: {tree:#?}");
    assert_eq!(tree.len(), 6, "{place}: {tree:#?}");
    // What was replaced or removed is still there, and nothing on A was touched by the crash on B.
    let old: Vec<String> = b.old_files().into_iter().map(|(_, v)| v).collect();
    assert!(old.contains(&"old".to_string()) && old.contains(&"gone".to_string()), "{place}: {old:?}");
    assert!(a.old().is_empty(), "{place}: {:?}", a.old());
    let left = std::fs::read_dir(b.at(".kaeru/in")).into_iter().flatten().count();
    assert_eq!(left, 0, "{place}: something unfinished lies around");
}

#[test]
fn before_a_file_has_its_name() {
    crash("fetched:1", None);
    crash("fetched:3", None);
}
#[test]
fn in_the_middle_of_a_file() {
    crash("block:4", None);
}
#[test]
fn after_a_file_has_its_name() {
    crash("placed:1", None);
    crash("placed:2", None);
}
#[test]
fn after_a_file_was_moved() {
    crash("moved:1", None);
}
#[test]
fn after_a_file_was_removed() {
    crash("removed:1", None);
}
#[test]
fn between_two_names() {
    crash("second:1", None);
}
#[test]
fn on_a_drive_without_second_names() {
    crash("between:1", Some("second_name"));
}

/// B crashes at `place` while something comes that was sent once, and then goes on.
fn crash_with_a_parcel(place: &str) {
    let dir = tempfile::tempdir().unwrap();
    let (a, mut b) = (Pc::new(dir.path(), "A"), Pc::new(dir.path(), "B"));
    let to = a.pair(&b);
    a.write("large.bin", noise(6, 80 << 20));
    for n in 0..40 {
        a.write(&format!("In/{n}.txt"), format!("number {n}"));
    }
    b.write("large.bin", "mine");
    a.call("send_new", json!({ "device": to, "paths": [a.at("large.bin"), a.at("In")] }));
    let view = b.wait("asked", |v| v["parcels"][0]["stage"] == "asked");
    // It says yes, and ends before anything has come.
    a.call("sync_set", json!({ "up": 1 }));
    b.call("send_take", json!({ "id": view["parcels"][0]["id"], "to": b.files() }));
    b.end();
    a.call("sync_set", json!({ "up": 0 }));

    let mut child = Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", "as_b", "--nocapture"]).env("KAERU_LAB", &b.dir).env("KAERU_LAB_PORT", b.port().to_string());
    let out = child.env("KAERU_BREAK", place).output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && said.contains("break: "), "{place}: it did not crash there: {said}");

    b.begin();
    b.wait("done", |v| v["parcels"][0]["stage"] == "done");
    let tree = b.tree();
    // Two folders and files: what was there, what came, and nothing twice.
    assert_eq!(tree.len(), 43, "{place}: {:?}", tree.keys().collect::<Vec<_>>());
    assert_eq!((&*tree["large.bin"], &*tree[r"In\39.txt"]), ("mine", "number 39"), "{place}");
    assert!(std::fs::read(b.at("large (2).bin")).unwrap() == noise(6, 80 << 20), "{place}");
    let left = std::fs::read_dir(b.files())
        .unwrap()
        .filter(|e| e.as_ref().unwrap().file_name().to_string_lossy().starts_with(".kaeru-"));
    assert_eq!(left.count(), 0, "{place}: something unfinished lies around");
}

#[test]
fn in_the_middle_of_a_parcel() {
    crash_with_a_parcel("part:30");
    crash_with_a_parcel("filled:20");
}
#[test]
fn between_the_files_of_a_parcel() {
    crash_with_a_parcel("named:1");
    crash_with_a_parcel("named:41");
}
