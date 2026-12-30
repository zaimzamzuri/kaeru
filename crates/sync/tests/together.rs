//! Two and three computers keep a folder the same.

mod lab;
use lab::*;
use serde_json::json;
use std::time::Duration;

#[test]
fn nothing_without_the_user() {
    let dir = tempfile::tempdir().unwrap();
    let setup = sync::Setup {
        data: dir.path().join("notes"),
        listen: Some("127.0.0.1:0".parse().unwrap()),
        computer: "A".into(),
        clipboard: None,
    };
    let hub = sync::Hub::open(setup).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    let view = hub.view().unwrap();
    assert!(!view.listening && !view.wishes.on && view.addresses.is_empty() && !hub.is_on());
    assert!(hub.call("pair_show", &json!({})).unwrap_err().contains("Switch on"));
    assert!(hub.call("sync_nonsense", &json!({})).is_err());
    assert!(hub.call("sync_set", &json!({ "nonsense": 1 })).is_err());
}

#[test]
fn codes_and_strangers() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b, c) = (Pc::new(dir.path(), "A"), Pc::new(dir.path(), "B"), Pc::new(dir.path(), "C"));
    // Without a code that is shown nobody comes in.
    let at = a.wait("the door", |v| v["listening"] == true)["addresses"][0].clone();
    let code = "2222-3333-4444";
    assert!(b.try_call("pair_with", json!({ "code": code, "at": at })).unwrap_err().contains("No code is shown"));
    // A wrong one can be tried five times.
    let shown = a.call("pair_show", json!({}));
    for _ in 0..5 {
        assert!(b.try_call("pair_with", json!({ "code": code, "at": at })).unwrap_err().contains("not right"));
    }
    let right = json!({ "code": shown["code"], "at": at });
    assert!(b.try_call("pair_with", right).unwrap_err().contains("too often"));
    // The right one works once.
    let shown = a.call("pair_show", json!({}));
    let typed = shown["code"].as_str().unwrap().to_lowercase().replace('-', " ");
    let right = json!({ "code": typed, "at": at });
    assert_eq!(b.call("pair_with", right.clone())["name"], "A");
    assert!(c.try_call("pair_with", right).unwrap_err().contains("No code is shown"));
    a.wait("B is there", |v| v["devices"][0]["name"] == "B" && v["devices"][0]["connected"] == true);
    assert!(a.try_call("pair_with", json!({ "code": "abc", "at": at })).unwrap_err().contains("twelve"));
    let far = a.try_call("pair_with", json!({ "code": code, "at": "8.8.8.8" })).unwrap_err();
    assert!(far.contains("internet"), "{far}");
    let own = a.call("pair_show", json!({}));
    let own = a.try_call("pair_with", json!({ "code": own["code"], "at": at })).unwrap_err();
    assert!(own.contains("same computer"), "{own}");
    // Whoever was forgotten is a stranger again.
    a.call("device_forget", json!({ "id": a.device(&b) }));
    b.wait("the line is cut", |v| v["devices"][0]["connected"] == false);
    std::thread::sleep(Duration::from_millis(1500));
    assert!(a.view()["devices"].as_array().unwrap().is_empty());
    assert_eq!(b.view()["devices"][0]["connected"], false);
}

#[test]
fn a_folder_on_two() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (Pc::new(dir.path(), "A"), Pc::new(dir.path(), "B"));
    a.write("one.txt", "one");
    a.write("deep/er/two.txt", "two");
    a.write("empty.txt", "");
    a.write("large.bin", noise(1, 3 << 20));
    a.write("left.tmp", "not this");
    std::fs::create_dir(a.at("bare")).unwrap();
    // The same on both sides already, and the same name with other content.
    a.write("both.txt", "both");
    b.write("both.txt", "both");
    a.write("odd.txt", "older");
    std::thread::sleep(Duration::from_millis(30));
    b.write("odd.txt", "newer");
    b.write("mine.txt", "from b");
    a.pair(&b);
    a.give(&[&b], json!({}));
    // Before anything happens it is said how much it is.
    let share = b.wait_state("ready");
    assert_eq!(share["get"], json!({ "files": 4, "bytes": 6 + (3 << 20) }), "{share:#}");
    assert_eq!(share["send"], json!({ "files": 2, "bytes": 6 + 5 }));
    assert_eq!(share["conflicts"], 1);
    b.wait("how long", |v| v["shares"][0]["left_ms"].is_i64());
    assert_eq!(b.tree().len(), 3);
    assert_eq!(a.tree().len(), 10);
    b.start();
    // What is left out stays where it is.
    b.wait_state("same");
    a.wait_state("same");
    assert_eq!(a.read("left.tmp"), "not this");
    std::fs::remove_file(a.at("left.tmp")).unwrap();
    let tree = all_same(&[&a, &b]);
    assert_eq!(tree.len(), 11, "{tree:#?}");
    assert_eq!(
        (&*tree["odd.txt"], &*tree["mine.txt"], &*tree["bare"], &*tree[r"deep\er\two.txt"]),
        ("newer", "from b", "/", "two")
    );
    let second = tree.iter().find(|(k, _)| k.starts_with("odd (conflict 20") && k.ends_with("on A).txt")).unwrap();
    assert_eq!(second.1, "older");
    assert!(a.old().is_empty() && b.old().is_empty());

    // From now on every change goes over by itself.
    b.write("deep/er/two.txt", "two, changed");
    a.write("new/three.txt", "three");
    std::fs::remove_file(a.at("mine.txt")).unwrap();
    std::fs::rename(b.at("large.bin"), b.at("moved.bin")).unwrap();
    let there = |p: &Pc| {
        p.read(r"deep\er\two.txt") == "two, changed"
            && p.read(r"new\three.txt") == "three"
            && !p.at("mine.txt").exists()
            && !p.at("large.bin").exists()
            && p.at("moved.bin").exists()
    };
    a.wait("the changes", |_| there(&a));
    b.wait("the changes", |_| there(&b));
    let tree = all_same(&[&a, &b]);
    assert_eq!(tree.len(), 12, "{tree:#?}");
    // What was replaced or removed is still there. What was only moved was not sent again.
    assert_eq!(a.old(), [r"deep\er\two.txt"]);
    assert_eq!(b.old(), ["mine.txt"]);
    // Times go along.
    let time = |p: &Pc| std::fs::metadata(p.at("moved.bin")).unwrap().modified().unwrap();
    assert_eq!(time(&a), time(&b));
}

/// Longer than the greeting may take, and shorter than the first sign of life.
#[test]
fn a_quiet_line_stays() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (Pc::new(dir.path(), "A"), Pc::new(dir.path(), "B"));
    a.pair(&b);
    a.wait("B is there", |v| v["devices"][0]["connected"] == true);
    b.wait("A is there", |v| v["devices"][0]["connected"] == true);
    let began = std::time::Instant::now();
    while began.elapsed() < Duration::from_secs(11) {
        for pc in [&a, &b] {
            assert_eq!(pc.view()["devices"][0]["connected"], true, "after {:?}", began.elapsed());
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}
