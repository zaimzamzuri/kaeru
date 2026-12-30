//! The program ends in the middle of its work, at every place where that could do harm.

mod lab;
use lab::*;
use serde_json::json;
use std::path::PathBuf;
use std::process::Command;
use std::time::Duration;

/// Not a test of its own: this is the program that is made to crash.
#[test]
fn as_the_program() {
    let Ok(dir) = std::env::var("KAERU_LAB") else { return };
    let hub = offsite::Hub::open(offsite::Setup { data: PathBuf::from(dir).join("notes") }).unwrap();
    hub.call("offsite_now", &json!({ "id": 1 })).unwrap();
    std::thread::sleep(Duration::from_secs(20));
}

/// It crashes at `place` while it makes the third date and removes the first one, and then goes on.
fn crash(place: &str) {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    let keep = json!({ "every": 0, "keep": { "latest": 2, "hours": 0, "days": 0, "weeks": 0, "months": 0 } });
    pc.write("stays.bin", noise(1, 2 << 20));
    pc.write("changes.bin", noise(2, 2 << 20));
    pc.backup(keep);
    pc.write("changes.bin", noise(3, 2 << 20));
    pc.good();
    pc.end();
    let second = pc.tree();
    pc.write("changes.bin", noise(4, 20 << 20));
    pc.write("new.txt", "new");
    std::fs::remove_file(pc.at("stays.bin")).unwrap();
    let third = pc.tree();
    std::thread::sleep(Duration::from_millis(1050));

    let mut child = Command::new(std::env::current_exe().unwrap());
    child.args(["--exact", "as_the_program", "--nocapture"]).env("KAERU_LAB", &pc.dir).env("KAERU_BREAK", place);
    let out = child.output().unwrap();
    let said = String::from_utf8_lossy(&out.stderr);
    assert!(!out.status.success() && said.contains("break: "), "{place}: it did not crash there: {said}");

    // The date from before is whole, whatever happened.
    let view = pc.ask("offsite_view", json!({ "id": 1 }));
    let before =
        dates(&view).into_iter().find(|d| pc.place.join(format!("dates/{}.age", d.as_str().unwrap())).is_file());
    assert!(before.is_some(), "{place}: {view:#}");
    let view = pc.good();
    let all = dates(&view);
    assert_eq!(all.len(), 2, "{place}: {view:#}");
    assert_eq!(view["last"]["note"], "", "{place}: its own date was taken for one of somebody else");
    pc.is_back(&all[0], &third);
    pc.is_back(&all[1], &second);
    assert_eq!((&view["dates"][0]["files"], &view["dates"][0]["gone"]), (&json!(2), &json!(1)), "{place}: {view:#}");

    // Nothing is left over, and nothing is missing.
    pc.ask("offsite_check", json!({ "id": 1 }));
    assert_eq!(pc.wait(1)["came"]["done"]["lost"], 0, "{place}");
    let known = view["stored"].as_u64().unwrap();
    assert_eq!(pc.packs().iter().map(|p| p.1).sum::<u64>(), known, "{place}: something is there that nobody knows");
}

#[test]
fn before_anything_is_sent() {
    crash("walked:1");
}
#[test]
fn a_pack_is_on_its_way() {
    crash("pack noted:1");
    crash("pack noted:2");
}
#[test]
fn a_pack_has_arrived_and_nobody_knows() {
    crash("pack sent:1");
    crash("pack sent:2");
}
#[test]
fn between_two_packs() {
    crash("pack there:1");
}
#[test]
fn before_the_date() {
    crash("list there:1");
    crash("date noted:1");
}
#[test]
fn the_date_has_arrived_and_nobody_knows() {
    crash("date sent:1");
}
#[test]
fn before_old_dates_go() {
    crash("date there:1");
    crash("date removed:1");
}
#[test]
fn between_two_old_packs() {
    crash("pack removed:1");
}
