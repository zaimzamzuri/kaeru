//! What can happen to files on several computers at the same time.

mod lab;
use lab::*;
use serde_json::json;
use std::time::Duration;

/// Two that share a folder and are done with the beginning.
fn two(dir: &std::path::Path, more: serde_json::Value) -> (Pc, Pc) {
    let (a, b) = (Pc::new(dir, "A"), Pc::new(dir, "B"));
    a.write("base.txt", "base");
    a.write("other/x.txt", "x");
    a.pair(&b);
    a.give(&[&b], more);
    b.start();
    all_same(&[&a, &b]);
    (a, b)
}

#[test]
fn both_changed_while_apart() {
    let dir = tempfile::tempdir().unwrap();
    let (mut a, mut b) = two(dir.path(), json!({}));
    a.end();
    b.write("base.txt", "changed on b");
    std::fs::remove_file(b.at("other/x.txt")).unwrap();
    b.write("same.txt", "same");
    std::thread::sleep(Duration::from_millis(50));
    b.end();
    a.write("base.txt", "changed on a, later");
    a.write("other/x.txt", "a needs it");
    a.write("same.txt", "same");
    a.begin();
    b.begin();
    let tree = all_same(&[&a, &b]);
    assert_eq!(tree["base.txt"], "changed on a, later");
    let second = tree.iter().find(|(k, _)| k.starts_with("base (conflict") && k.ends_with("on B).txt")).unwrap();
    assert_eq!(second.1, "changed on b");
    // A change is worth more than a removal.
    assert_eq!(tree[r"other\x.txt"], "a needs it");
    assert_eq!(tree.len(), 5, "{tree:#?}");
    assert_eq!((a.share()["fetched"].as_u64(), b.share()["fetched"].as_u64()), (Some(12), Some(29)));
}

#[test]
fn a_chain_of_three() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b, c) = (Pc::new(dir.path(), "A"), Pc::new(dir.path(), "B"), Pc::new(dir.path(), "C"));
    a.write("a.txt", "a");
    c.write("c/c.txt", "c");
    // A and C do not know each other. Everything goes through B.
    a.pair(&b);
    c.pair(&b);
    a.give(&[&b], json!({}));
    b.start();
    all_same(&[&a, &b]);
    let c_there = b.device(&c);
    let id = b.share()["id"].clone();
    b.call("share_set", json!({ "id": id, "devices": [b.device(&a), c_there] }));
    c.take(&b, json!({}));
    // The others are not touched before C has pressed Start. The time is said, and stays when something is counted again.
    c.wait("how long", |v| v["shares"][0]["left_ms"].is_i64());
    c.write("d.txt", "d");
    let ready = c.wait("counted again", |v| v["shares"][0]["send"]["files"] == 2 && v["shares"][0]["left_ms"].is_i64());
    let ready = &ready["shares"][0];
    std::fs::remove_file(c.at("d.txt")).unwrap();
    c.wait("and again", |v| v["shares"][0]["send"]["files"] == 1);
    assert_eq!((&ready["get"]["files"], &ready["send"]["files"]), (&json!(1), &json!(2)), "{ready:#}");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!((a.tree().len(), b.tree().len(), c.tree().len()), (1, 1, 2));
    c.start();
    assert_eq!(all_same(&[&a, &b, &c]).len(), 3);
    c.write("a.txt", "from c");
    a.wait("the change", |_| a.read("a.txt") == "from c");
    a.write("c/more.txt", "more");
    std::fs::remove_file(a.at("a.txt")).unwrap();
    c.wait("the change", |_| c.read("c/more.txt") == "more" && !c.at("a.txt").exists());
    assert_eq!(all_same(&[&a, &b, &c]).len(), 3);
}

#[test]
fn only_what_changed_goes_over() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = two(dir.path(), json!({}));
    let mut large = noise(7, 24 << 20);
    a.write("film.bin", &large);
    all_same(&[&a, &b]);
    let before = b.share()["fetched"].as_u64().unwrap();
    // One byte in the middle and something at the end.
    large[9 << 20] ^= 1;
    large.extend(noise(8, 1000));
    a.write("film.bin", &large);
    b.wait("the change", |_| std::fs::metadata(b.at("film.bin")).is_ok_and(|m| m.len() == large.len() as u64));
    all_same(&[&a, &b]);
    let came = b.share()["fetched"].as_u64().unwrap() - before;
    assert_eq!(came, (256 << 10) + 1000);
    // A copy of a file costs nothing at all, and neither does a new name for a folder.
    std::fs::copy(a.at("film.bin"), a.at("copy.bin")).unwrap();
    std::fs::rename(a.at("other"), a.at("another")).unwrap();
    b.wait("the copy", |_| b.at("copy.bin").exists() && b.at("another/x.txt").exists() && !b.at("other").exists());
    all_same(&[&a, &b]);
    assert_eq!(b.share()["fetched"].as_u64().unwrap() - before, came);
}

#[test]
fn folders_come_and_go() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = two(dir.path(), json!({}));
    a.write("t/1/a.txt", "a");
    a.write("t/2/b.txt", "b");
    all_same(&[&a, &b]);
    // On B there is something in it that is not shared. It stays, and with it its folder, but only there.
    b.write("t/2/notes.tmp", "mine");
    std::fs::remove_dir_all(a.at("t")).unwrap();
    b.wait("it goes", |_| !b.at("t/1").exists() && !b.at("t/2/b.txt").exists());
    a.wait_state("same");
    b.wait_state("same");
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!a.at("t").exists() && b.read("t/2/notes.tmp") == "mine");
    // A file becomes a folder, and the other way round.
    std::fs::remove_file(b.at("t/2/notes.tmp")).unwrap();
    std::fs::remove_dir_all(b.at("t")).unwrap();
    std::fs::remove_file(a.at("base.txt")).unwrap();
    a.write("base.txt/in it.txt", "deep");
    std::fs::remove_dir_all(a.at("other")).unwrap();
    a.write("other", "a file now");
    b.wait("the change", |_| b.read("base.txt/in it.txt") == "deep" && b.read("other") == "a file now");
    let tree = all_same(&[&a, &b]);
    assert_eq!(tree.len(), 3, "{tree:#?}");
    // Only the way it is written changes.
    std::fs::rename(a.at("other"), a.at("OTHER")).unwrap();
    b.wait("the new name", |_| b.tree().contains_key("OTHER"));
    all_same(&[&a, &b]);
}

#[test]
fn one_way() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (Pc::new(dir.path(), "A"), Pc::new(dir.path(), "B"));
    a.write("a.txt", "a");
    a.write("c.txt", "c");
    b.write("own.txt", "only on b");
    a.pair(&b);
    let on_b = a.device(&b);
    a.call("share_new", json!({ "path": a.files(), "devices": [on_b] }));
    b.take(&a, json!({ "way": "take" }));
    let ready = b.wait_state("ready");
    assert_eq!((&ready["get"]["files"], &ready["send"]["files"]), (&json!(2), &json!(0)), "{ready:#}");
    b.start();
    a.wait_state("same");
    b.wait_state("same");
    assert_eq!((a.tree().len(), b.tree().len()), (2, 3));
    // What is changed on B stays there, until A changes the same file.
    b.write("a.txt", "changed on b");
    std::thread::sleep(Duration::from_millis(1800));
    b.wait_state("same");
    assert_eq!((a.read("a.txt"), b.read("a.txt")), ("a".into(), "changed on b".into()));
    a.write("a.txt", "new on a");
    b.wait("the new one", |_| b.read("a.txt") == "new on a");
    assert_eq!(b.old(), ["a.txt"]);
    // From now on B gives as well.
    let id = b.share()["id"].clone();
    b.call("share_set", json!({ "id": id, "way": "both" }));
    a.wait("the file of B", |_| a.read("own.txt") == "only on b");
    all_same(&[&a, &b]);
    // And now A only gives.
    a.call("share_set", json!({ "id": a.share()["id"], "way": "send" }));
    b.write("c.txt", "changed on b");
    std::thread::sleep(Duration::from_millis(2000));
    assert_eq!(a.read("c.txt"), "c");
}

#[test]
fn a_file_that_is_in_use_and_one_that_is_locked() {
    use std::os::windows::fs::OpenOptionsExt;
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = two(dir.path(), json!({}));
    // A program on B has the file open and lets nobody replace it.
    let held = std::fs::OpenOptions::new().read(true).share_mode(1).open(b.at("base.txt")).unwrap();
    a.write("base.txt", "newer");
    let mut only = std::fs::metadata(a.at("other/x.txt")).unwrap().permissions();
    only.set_readonly(true);
    a.write("other/y.txt", "y");
    std::fs::set_permissions(a.at("other/y.txt"), only).unwrap();
    let view = b.wait("trouble", |v| v["shares"][0]["problems"] == 1);
    let why = b.call("share_problems", json!({ "id": view["shares"][0]["id"] }));
    assert_eq!(why, json!([{ "path": "base.txt", "why": "It is open in another program." }]));
    assert_eq!(b.read("base.txt"), "base");
    drop(held);
    b.wait("the new one", |_| b.read("base.txt") == "newer");
    // Files that may only be read are replaced and removed like all others.
    b.wait("the locked one", |_| b.read("other/y.txt") == "y");
    all_same(&[&a, &b]);
    assert!(std::fs::metadata(b.at("other/y.txt")).unwrap().permissions().readonly());
    std::fs::remove_file(b.at("other/x.txt")).unwrap();
    let mut free = std::fs::metadata(a.at("other/y.txt")).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    free.set_readonly(false);
    std::fs::set_permissions(a.at("other/y.txt"), free).unwrap();
    a.write("other/y.txt", "y again");
    b.wait("the locked one", |_| b.read("other/y.txt") == "y again");
    all_same(&[&a, &b]);
}

#[test]
fn paused_and_forgotten() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = two(dir.path(), json!({ "days": 7 }));
    let (on_a, on_b) = (a.share()["id"].clone(), b.share()["id"].clone());
    b.call("share_set", json!({ "id": on_b, "paused": true }));
    a.write("base.txt", "later");
    a.wait("A waits", |v| v["shares"][0]["state"] == "waiting" || v["shares"][0]["state"] == "busy");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!((b.read("base.txt"), b.share()["state"].as_str()), ("base".into(), Some("paused")));
    b.call("share_set", json!({ "id": on_b, "paused": false }));
    b.wait("it goes on", |_| b.read("base.txt") == "later");
    all_same(&[&a, &b]);
    // Forgetting a folder touches no file.
    b.call("share_forget", json!({ "id": on_b }));
    assert_eq!(b.tree().len(), 3);
    assert!(b.at(".kaeru/old").exists() && !b.at(".kaeru/folder.json").exists());
    a.write("base.txt", "after b has gone");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(b.read("base.txt"), "later");
    // It is offered again, and taking it finds that nearly everything is there.
    b.take(&a, json!({}));
    let ready = b.wait_state("ready");
    assert_eq!((&ready["get"]["files"], &ready["conflicts"]), (&json!(1), &json!(1)), "{ready:#}");
    b.start();
    assert_eq!(all_same(&[&a, &b]).len(), 4);
    // Refused is refused.
    a.call("share_forget", json!({ "id": on_a }));
    b.call("share_forget", json!({ "id": b.share()["id"] }));
    let on_b = a.device(&b);
    a.call("share_new", json!({ "path": a.files(), "devices": [on_b] }));
    let view = b.wait("an offer", |v| v["offers"].as_array().unwrap().len() == 1);
    b.call("share_refuse", json!({ "device": view["offers"][0]["device"], "folder": view["offers"][0]["folder"] }));
    assert!(b.view()["offers"].as_array().unwrap().is_empty());
}

#[test]
fn a_folder_that_is_not_there() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = two(dir.path(), json!({}));
    // The whole folder has another name for a while, as if its drive had been pulled out.
    std::fs::rename(b.files(), b.dir.join("elsewhere")).unwrap();
    b.wait_state("missing");
    a.write("base.txt", "meanwhile");
    std::thread::sleep(Duration::from_millis(1500));
    assert_eq!(a.tree().len(), 3);
    // An empty folder in its place is not the same one.
    std::fs::create_dir(b.files()).unwrap();
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(b.share()["state"], "missing");
    assert_eq!(a.tree().len(), 3);
    std::fs::remove_dir(b.files()).unwrap();
    std::fs::rename(b.dir.join("elsewhere"), b.files()).unwrap();
    b.wait("it goes on", |_| b.read("base.txt") == "meanwhile");
    assert_eq!(all_same(&[&a, &b]).len(), 3);
}

#[test]
fn folders_that_are_not_shared() {
    let dir = tempfile::tempdir().unwrap();
    let (a, _b) = two(dir.path(), json!({}));
    let no = |path: &std::path::Path| a.try_call("share_new", json!({ "path": path, "devices": [1] })).unwrap_err();
    assert!(no(&a.at("other")).contains("inside the other"));
    assert!(no(&a.dir).contains("Kaeru keeps its own notes"));
    assert!(no(&a.at("base.txt")).contains("not a folder"));
    assert!(no(std::path::Path::new(r"C:\")).contains("Windows"));
    assert!(no(std::path::Path::new(r"C:\Windows\Temp")).contains("Windows"));
    assert!(no(std::path::Path::new("files")).contains("whole path"));
    assert!(a.try_call("share_new", json!({ "path": a.files(), "devices": [] })).unwrap_err().contains("at least one"));
}

/// Leaving a folder and coming back while the line stays: both lists begin anew.
#[test]
fn out_and_in_again() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (Pc::new(dir.path(), "A"), Pc::new(dir.path(), "B"));
    let c = Pc::new(dir.path(), "C");
    a.write("a.txt", "a");
    a.pair(&b);
    a.pair(&c);
    a.give(&[&b, &c], json!({}));
    b.start();
    c.start();
    all_same(&[&a, &b, &c]);
    let (id, to_b, to_c) = (a.share()["id"].clone(), a.device(&b), a.device(&c));
    a.call("share_set", json!({ "id": id, "devices": [to_c] }));
    b.wait("alone", |v| v["shares"][0]["partners"][0]["taken"] == false);
    a.write("one.txt", "one");
    b.write("two.txt", "two");
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!b.at("one.txt").exists() && !a.at("two.txt").exists());
    a.call("share_set", json!({ "id": id, "devices": [to_b, to_c] }));
    b.wait("back", |_| b.read("one.txt") == "one");
    assert_eq!(all_same(&[&a, &b, &c]).len(), 3);
}
