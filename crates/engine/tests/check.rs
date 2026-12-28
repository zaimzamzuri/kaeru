//! Checking files that are there already: sums, lists of sums, and two folders. Nothing is ever changed by it.

mod common;

use common::{Place, bytes, tree};
use engine::Engine;
use serde_json::{Value, json};
use std::os::windows::fs::OpenOptionsExt;
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
const ABC_BLAKE3: &str = "6437b3ac38465133ffb63b75273a8db548c558465d79db03fd359c6cd5bd9d85";
const NOTHING: &str = "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855";

fn over(engine: &Arc<Engine>, question: Value) -> Value {
    let id = engine.call("check", &question).unwrap()["id"].clone();
    let began = Instant::now();
    loop {
        let view = engine.call("check_view", &json!({ "id": id })).unwrap();
        if ["done", "stopped", "failed"].contains(&view["state"].as_str().unwrap()) {
            return view;
        }
        assert!(began.elapsed() < Duration::from_secs(60), "{view:#}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

/// Names and kinds, in the order of their names.
fn found(engine: &Arc<Engine>, view: &Value) -> Vec<(String, String)> {
    let all = engine.call("check_found", &json!({ "id": view["id"] })).unwrap();
    let text = |v: &Value| v.as_str().unwrap().to_string();
    let mut all: Vec<_> = all.as_array().unwrap().iter().map(|f| (text(&f["name"]), text(&f["kind"]))).collect();
    all.sort();
    all
}

fn pairs(list: &[(&str, &str)]) -> Vec<(String, String)> {
    list.iter().map(|(a, b)| (a.to_string(), b.to_string())).collect()
}

#[test]
fn a_file_has_the_sums_that_everybody_else_finds() {
    let place = Place::new();
    place.put("from/abc", b"abc");
    place.put("from/sub/nothing", b"");
    place.put("from/large", &bytes(7, (40 << 20) + 5));
    let engine = place.engine();
    let view = over(&engine, json!({ "what": "files", "files": [place.at("from/abc")] }));
    assert_eq!((&view["state"], &view["counts"]), (&json!("done"), &json!({ "sum": 1 })));
    let one = engine.call("check_found", &json!({ "id": view["id"] })).unwrap()[0].clone();
    assert_eq!((&one["sha256"], &one["blake3"]), (&json!(ABC), &json!(ABC_BLAKE3)));

    // The sum from the page can come afterwards. Nothing is read again for it.
    let compare = |sum: &str| engine.call("check_sum", &json!({ "id": view["id"], "sum": sum }));
    assert_eq!(compare(&ABC.to_uppercase()).unwrap()["counts"], json!({ "match": 1 }));
    assert_eq!(compare(ABC_BLAKE3).unwrap()["counts"], json!({ "match": 1 }));
    // The file had another name on the page.
    assert_eq!(compare(&format!("{ABC}  film.mkv")).unwrap()["counts"], json!({ "match": 1 }));
    assert_eq!(compare(NOTHING).unwrap()["counts"], json!({ "wrong": 1 }));
    assert!(compare("900150983cd24fb0d6963f7d28e17f72").unwrap_err().contains("MD5"));
    assert_eq!(compare("").unwrap()["counts"], json!({ "sum": 1 }));

    let view = over(&engine, json!({ "what": "files", "files": [place.at("from")], "sum": NOTHING }));
    let names = [("from\\abc", "sum"), ("from\\large", "sum"), ("from\\sub\\nothing", "match")];
    assert_eq!(found(&engine, &view), pairs(&names));
    assert_eq!((&view["promised"], &view["unmet"]), (&json!(1), &json!(0)));
    assert_eq!(view["done"], view["all"]);
    engine.close();
}

#[test]
fn a_list_of_sums_names_what_is_wrong_and_what_is_missing() {
    let place = Place::new();
    place.put("from/good", b"abc");
    place.put("from/sub/bad", b"abd");
    place.put("from/not in the list", b"");
    place.put("outside", b"abc");
    let list = format!("{ABC} *good\n{ABC}  sub/bad\n{ABC}  gone\n{ABC}  ../outside\n");
    place.put("from/SHA256SUMS", list.as_bytes());
    // As `>` of Windows' own PowerShell writes it, and with nothing but a sum in it.
    let wide: Vec<u8> = [0xfeff].into_iter().chain(ABC.encode_utf16()).flat_map(u16::to_le_bytes).collect();
    place.put("from/good.sha256", &wide);
    let engine = place.engine();
    let view = over(&engine, json!({ "what": "files", "files": [place.at("from/SHA256SUMS")] }));
    let names = [("..\\outside", "unread"), ("gone", "missing"), ("good", "match"), ("sub\\bad", "wrong")];
    assert_eq!(found(&engine, &view), pairs(&names), "{view:#}");
    let view = over(&engine, json!({ "what": "files", "files": [place.at("from/good.sha256")] }));
    assert_eq!(found(&engine, &view), pairs(&[("good", "match")]));
    engine.close();
}

/// Two folders with one of everything.
fn two() -> Place {
    let place = Place::new();
    let large = bytes(3, (33 << 20) + 1);
    let mut spoilt = large.clone();
    *spoilt.last_mut().unwrap() ^= 1;
    for (name, here, there) in [
        ("same", Some(&b"same"[..]), Some(&b"same"[..])),
        ("Sub/large", Some(&large), Some(&large)),
        ("sub/spoilt", Some(&large), Some(&spoilt)),
        ("size", Some(b"12"), Some(b"123")),
        ("here/a", Some(b"a"), None),
        ("there", None, Some(b"b")),
    ] {
        for (side, data) in [("from", here), ("to", there)] {
            let Some(data) = data else { continue };
            let name = if side == "to" { name.to_lowercase() } else { name.into() };
            place.put(&format!("{side}/{name}"), data);
            let file = std::fs::OpenOptions::new().write(true).open(place.at(&format!("{side}/{name}"))).unwrap();
            file.set_modified(UNIX_EPOCH + Duration::from_secs(1_000_000_000)).unwrap();
        }
    }
    for empty in ["from/empty", "to/empty", "from/only", "to/here"] {
        std::fs::create_dir_all(place.at(empty)).unwrap();
    }
    place
}

#[test]
fn two_folders_and_everything_in_which_they_differ() {
    let place = two();
    let engine = place.engine();
    let ask =
        |content| json!({ "what": "folders", "first": place.at("from"), "second": place.at("to"), "content": content });
    let before = (tree(&place.at("from")), tree(&place.at("to")));
    let view = over(&engine, ask(false));
    let mut names =
        vec![("here\\a", "only_first"), ("only\\", "only_first"), ("size", "different"), ("there", "only_second")];
    assert_eq!(found(&engine, &view), pairs(&names), "{view:#}");
    assert_eq!(view["counts"]["same"], 4, "size and time do not show the bad one");
    let view = over(&engine, ask(true));
    names.insert(3, ("sub\\spoilt", "different"));
    let mut names = pairs(&names);
    names.sort();
    let mut seen = found(&engine, &view);
    seen.iter_mut().for_each(|f| f.0 = f.0.replace("Sub", "sub"));
    seen.sort();
    assert_eq!(seen, names, "{view:#}");
    assert_eq!((&view["counts"]["same"], &view["done"]), (&json!(3), &view["all"]));
    assert!(before == (tree(&place.at("from")), tree(&place.at("to"))), "a check never changes anything");

    // A program that lets nobody else read a file.
    let _held = std::fs::OpenOptions::new().read(true).share_mode(0).open(place.at("to/same")).unwrap();
    let view = over(&engine, ask(true));
    assert_eq!(view["counts"]["unread"], 1, "{view:#}");
    assert_eq!(view["state"], "done");

    for (first, second) in [("from", "from"), ("from", "nowhere"), ("from/same", "to")] {
        let question = json!({ "what": "folders", "first": place.at(first), "second": place.at(second) });
        assert!(engine.call("check", &question).is_err(), "{first} {second}");
    }
    engine.close();
}

#[test]
fn everybody_hears_how_far_a_check_is() {
    let place = Place::new();
    place.put("from/large", &bytes(9, 600 << 20));
    let engine = place.engine();
    let heard = engine.listen();
    let view = over(&engine, json!({ "what": "files", "files": [place.at("from/large")] }));
    engine.close();
    let events: Vec<Value> = heard.try_iter().map(|e| serde_json::to_value(e).unwrap()).collect();
    let states: Vec<&str> = events.iter().filter_map(|e| e["check"]["state"].as_str()).collect();
    assert_eq!((states.first(), states.last()), (Some(&"queued"), Some(&"done")));
    if view["active"].as_i64().unwrap() > 600 {
        assert!(states.contains(&"running"), "{states:?}");
    }
}

#[test]
fn a_check_can_be_stopped_and_forgotten() {
    let place = Place::new();
    place.put("from/large", &bytes(9, 300 << 20));
    let engine = place.engine();
    let heard = engine.listen();
    let id =
        engine.call("check", &json!({ "what": "files", "files": [place.at("from/large")] })).unwrap()["id"].clone();
    assert!(!engine.is_idle());
    engine.call("check_stop", &json!({ "id": id })).unwrap();
    let began = Instant::now();
    while !engine.is_idle() {
        assert!(began.elapsed() < Duration::from_secs(5));
        std::thread::sleep(Duration::from_millis(2));
    }
    assert_eq!(engine.call("check_view", &json!({ "id": id })).unwrap()["state"], "stopped");
    engine.call("check_forget", &json!({ "id": id })).unwrap();
    assert_eq!(engine.call("checks", &json!({})).unwrap(), json!([]));
    engine.close();
    let events: Vec<Value> = heard.try_iter().map(|e| serde_json::to_value(e).unwrap()).collect();
    assert!(events.iter().any(|e| e["event"] == "check" && e["check"]["what"] == "files"));
    assert!(events.iter().any(|e| e["event"] == "check_gone" && e["id"] == id));
}
