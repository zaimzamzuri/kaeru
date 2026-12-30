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
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = two(dir.path(), json!({}));
    // A program on B has the file open and lets nobody replace it. Only Windows has that.
    #[cfg(windows)]
    let held = {
        use std::os::windows::fs::OpenOptionsExt;
        std::fs::OpenOptions::new().read(true).share_mode(1).open(b.at("base.txt")).unwrap()
    };
    a.write("base.txt", "newer");
    let mut only = std::fs::metadata(a.at("other/x.txt")).unwrap().permissions();
    only.set_readonly(true);
    a.write("other/y.txt", "y");
    std::fs::set_permissions(a.at("other/y.txt"), only).unwrap();
    #[cfg(windows)]
    {
        let view = b.wait("trouble", |v| v["shares"][0]["problems"] == 1);
        let why = b.call("share_problems", json!({ "id": view["shares"][0]["id"] }));
        assert_eq!(why, json!([{ "path": "base.txt", "why": "It is open in another program." }]));
        assert_eq!(b.read("base.txt"), "base");
        drop(held);
    }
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
    let of_the_system = if cfg!(windows) { [r"C:\", r"C:\Windows\Temp"] } else { ["/", "/usr/lib"] };
    for path in of_the_system {
        assert!(no(std::path::Path::new(path)).contains(platform::SYSTEM));
    }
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

/// The problems of a folder: the names and why.
fn problems(pc: &Pc) -> Vec<(String, String)> {
    let all = pc.call("share_problems", json!({ "id": pc.share()["id"] }));
    let text = |v: &serde_json::Value| v.as_str().unwrap().to_string();
    all.as_array().unwrap().iter().map(|p| (text(&p["path"]), text(&p["why"]))).collect()
}

/// An ä can be one letter or two. For the Mac that is the same name, for Windows it is not.
#[test]
fn letters_that_are_written_in_two_ways() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = two(dir.path(), json!({}));
    let (one, two) = ("M\u{e4}rz.txt", "Ma\u{308}rz.txt");
    a.write(two, "from the Finder");
    std::fs::create_dir(a.at("U\u{308}bung")).unwrap();
    a.write("U\u{308}bung/A\u{30a}.txt", "deep");
    b.wait("it", |_| b.read(two) == "from the Finder" && b.read("U\u{308}bung/A\u{30a}.txt") == "deep");
    all_same(&[&a, &b]);
    // On the Mac everybody else gets the usual way to write it.
    if cfg!(target_os = "macos") {
        let names: Vec<_> = std::fs::read_dir(b.files()).unwrap().map(|e| e.unwrap().file_name()).collect();
        assert!(names.iter().any(|n| n == one) && names.iter().any(|n| n == "\u{dc}bung"), "{names:?}");
        b.write(one, "back again");
        a.wait("the change", |_| a.read(two) == "back again");
        assert_eq!(all_same(&[&a, &b]).len(), 6);
    } else {
        // Two files, but others can only have one of them: the second one stays here, and it is told.
        a.write(one, "another one");
        a.wait("the problem", |v| v["shares"][0]["problems"] == 1);
        let told = problems(&a);
        assert!(told[0].0 == one && told[0].1.contains("two of this name"), "{told:?}");
        std::thread::sleep(Duration::from_millis(1500));
        assert_eq!((a.read(one), a.read(two)), ("another one".into(), "from the Finder".into()));
        assert_eq!((b.read(one), b.read(two)), (String::new(), "from the Finder".into()));
        // It has the name for itself when the other one goes.
        std::fs::remove_file(a.at(two)).unwrap();
        a.call("share_look", json!({ "id": a.share()["id"] }));
        b.wait("the other one", |_| b.read(one) == "another one" && b.read(two).is_empty());
        all_same(&[&a, &b]);
        assert!(problems(&a).is_empty());
    }
}

/// Both have the same folder already, and one of them writes it as the Finder does. It does not become two folders.
#[test]
fn a_folder_that_is_written_in_two_ways() {
    let dir = tempfile::tempdir().unwrap();
    let (a, mut b) = two(dir.path(), json!({}));
    b.end();
    a.write("\u{dc}bung/same.txt", "same");
    a.write("\u{dc}bung/\u{e4}.txt", "only on a");
    std::fs::create_dir(b.at("U\u{308}bung")).unwrap();
    b.write("U\u{308}bung/same.txt", "same");
    b.write("U\u{308}bung/b.txt", "only on b");
    b.begin();
    let tree = all_same(&[&a, &b]);
    assert_eq!(tree.len(), 7, "{tree:#?}");
    // One of the two ways has won.
    let ways = ["\u{dc}bung/later.txt", "U\u{308}bung/later.txt"];
    a.write(ways.into_iter().find(|w| a.at(w).parent().unwrap().exists()).unwrap(), "later");
    assert_eq!(b.wait("the later one", |_| b.tree().len() == 8)["shares"][0]["problems"], 0);
    all_same(&[&a, &b]);
    for pc in [&a, &b] {
        assert_eq!(std::fs::read_dir(pc.files()).unwrap().count(), 4, "{}: {:#?}", pc.name, pc.tree());
        assert!(problems(pc).is_empty() && !pc.old().iter().any(|o| o.contains("only")), "{:?}", pc.old());
    }
}

/// The same with large and small letters, also for files, and for one that was changed on both.
#[test]
fn a_folder_that_is_written_in_other_letters() {
    let dir = tempfile::tempdir().unwrap();
    let (a, mut b) = two(dir.path(), json!({}));
    b.end();
    a.write("Docs/Deep/Same.txt", "same");
    a.write("Docs/Text.txt", "of a");
    b.write("docs/deep/same.TXT", "same");
    b.write("docs/deep/only b.txt", "only on b");
    b.write("docs/text.txt", "of b");
    b.begin();
    let tree = all_same(&[&a, &b]);
    // What was there, two folders, and five files: both kept what they had written into the text.
    assert_eq!(tree.len(), 9, "{tree:#?}");
    let texts: Vec<_> =
        tree.iter().filter(|(k, _)| k.to_lowercase().contains("text")).map(|(_, v)| v.as_str()).collect();
    assert!(texts.contains(&"of a") && texts.contains(&"of b"), "{tree:#?}");
    for pc in [&a, &b] {
        assert!(problems(pc).is_empty(), "{:?}", problems(pc));
    }
}

/// On Linux two folders can have names that are one for everybody else.
#[cfg(target_os = "linux")]
#[test]
fn two_folders_of_one_name() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = two(dir.path(), json!({}));
    a.write("docs/one.txt", "one");
    b.wait("the first", |_| b.read("docs/one.txt") == "one");
    a.write("Docs/two.txt", "two");
    a.wait("the problem", |v| v["shares"][0]["problems"] == 1);
    let told = problems(&a);
    assert!(told[0].0 == "Docs" && told[0].1.contains("two of this name"), "{told:?}");
    // It stays like that, however often everything is looked at, and nothing goes over again and again.
    let given = a.share()["given"].clone();
    for _ in 0..3 {
        a.call("share_look", json!({ "id": a.share()["id"] }));
        std::thread::sleep(Duration::from_millis(600));
    }
    assert_eq!((a.share()["given"].clone(), a.share()["problems"].clone()), (given, json!(1)));
    assert_eq!((a.read("Docs/two.txt"), a.read("docs/one.txt")), ("two".into(), "one".into()));
    assert!(!b.at("Docs").exists() && b.read("docs/one.txt") == "one");
    // With another name it goes over like everything else.
    std::fs::rename(a.at("Docs"), a.at("More")).unwrap();
    b.wait("the second", |_| b.read("More/two.txt") == "two");
    all_same(&[&a, &b]);
}

/// Somebody writes the name of a folder in another way, or with other letters. Nothing in it goes, not even for a moment.
#[test]
fn a_folder_that_gets_another_way_to_write_it() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = two(dir.path(), json!({}));
    a.write("\u{dc}bung/deep/one.txt", "one");
    a.write("\u{dc}bung/two.txt", "two");
    let before = all_same(&[&a, &b]);
    assert_eq!(before.len(), 7, "{before:#?}");
    std::fs::rename(a.at("\u{dc}bung"), a.at("U\u{308}bung")).unwrap();
    std::thread::sleep(Duration::from_secs(3));
    assert_eq!(all_same(&[&a, &b]), before);
    std::fs::rename(a.at("other"), a.at("OTHER")).unwrap();
    b.wait("other letters", |_| b.tree().contains_key("OTHER\\x.txt"));
    let after = all_same(&[&a, &b]);
    assert_eq!(after.len(), 7, "{after:#?}");
    for pc in [&a, &b] {
        assert!(problems(pc).is_empty() && pc.old().is_empty(), "{}: {:?}", pc.name, pc.old());
    }
}

/// What the Finder and Explorer put into a folder for themselves keeps no folder from going.
#[test]
fn a_folder_goes_with_what_the_finder_left_in_it() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = two(dir.path(), json!({}));
    b.write("other/.DS_Store", "how the Finder shows it");
    std::thread::sleep(Duration::from_millis(1500));
    assert!(!a.at("other/.DS_Store").exists());
    std::fs::remove_dir_all(a.at("other")).unwrap();
    b.wait("it goes", |_| !b.at("other").exists());
    assert_eq!(b.old(), [r"other\.DS_Store", r"other\x.txt"]);
    assert_eq!(all_same(&[&a, &b]).len(), 1);
}

/// Only a Mac has these: they stay where they are, and hold up nothing.
#[cfg(unix)]
#[test]
fn what_other_computers_cannot_have() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = two(dir.path(), json!({}));
    std::os::unix::fs::symlink("/etc/hosts", a.files().join("way")).unwrap();
    let made = std::process::Command::new("/usr/bin/mkfifo").arg(a.files().join("pipe")).status().unwrap();
    assert!(made.success());
    // Here this is one name, and on Windows it would be a file in a folder.
    std::fs::write(a.files().join(r"base\odd.txt"), "odd").unwrap();
    std::fs::write(a.files().join("what?.txt"), "odd").unwrap();
    a.write("run.sh", "#!/bin/sh");
    b.wait("the good one", |_| b.read("run.sh") == "#!/bin/sh");
    // It is said at once, and it is over when the folder goes that it is in.
    std::fs::create_dir(a.files().join("odd")).unwrap();
    std::fs::write(a.files().join("odd/a:b.txt"), "odd").unwrap();
    a.wait("said at once", |v| v["shares"][0]["problems"] == 2);
    std::fs::rename(a.files().join("odd"), dir.path().join("odd")).unwrap();
    a.wait("over", |v| v["shares"][0]["problems"] == 1);
    b.wait("it goes there too", |_| !b.at("odd").exists());
    a.call("share_look", json!({ "id": a.share()["id"] }));
    a.wait("two problems", |v| v["shares"][0]["problems"] == 2);
    let told = problems(&a);
    assert!(told.iter().all(|p| p.1.contains("does not work on every computer")), "{told:?}");
    assert_eq!(b.tree().len(), 4, "{:?}", b.tree());
    // A program stays one when a new version of it comes from somewhere else.
    use std::os::unix::fs::PermissionsExt;
    std::fs::set_permissions(b.at("run.sh"), PermissionsExt::from_mode(0o755)).unwrap();
    a.write("run.sh", "#!/bin/sh\necho 2");
    b.wait("the new one", |_| b.read("run.sh").ends_with('2'));
    assert_eq!(std::fs::metadata(b.at("run.sh")).unwrap().permissions().mode() & 0o777, 0o755);
}
