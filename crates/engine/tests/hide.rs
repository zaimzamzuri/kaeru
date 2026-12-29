//! Folders out of sight: only the mark changes, only folders that are certain are touched, and everything can be taken back.
#![cfg(windows)]

mod common;

use common::{Place, tree};
use engine::Engine;
use platform::Moment;
use serde_json::{Value, json};
use std::os::windows::fs::MetadataExt;
use std::path::Path;
use std::sync::Arc;

fn hidden(path: &Path) -> bool {
    std::fs::symlink_metadata(path).unwrap().file_attributes() & 2 != 0
}

/// How the folders are, in the order of their names.
fn all(engine: &Arc<Engine>) -> Vec<String> {
    let list = engine.call("hidden", &json!({})).unwrap();
    list.as_array().unwrap().iter().map(|v| v["is"].as_str().unwrap().to_string()).collect()
}

fn id(engine: &Arc<Engine>, path: &Path) -> Value {
    let list = engine.call("hidden", &json!({})).unwrap();
    list.as_array().unwrap().iter().find(|v| v["path"] == json!(path)).unwrap_or_else(|| panic!("{list}"))["id"].clone()
}

#[test]
fn a_folder_is_hidden_shown_and_hidden_again() {
    let place = Place::new();
    place.put("from/a ü/file.txt", b"x");
    place.put("from/b/file.txt", b"y");
    let (a, b) = (place.at("from").join("a ü"), place.at("from").join("b"));
    let before = tree(&place.at("from"));
    let engine = place.engine();
    let hear = engine.listen();
    engine.call("hide_add", &json!({ "path": a })).unwrap();
    assert!(hidden(&a) && !hidden(&b));
    assert!(serde_json::to_string(&hear.try_iter().collect::<Vec<_>>()).unwrap().contains("hidden"));
    // Twice is the same as once.
    engine.call("hide_add", &json!({ "path": a })).unwrap();
    assert_eq!(all(&engine), ["hidden"]);
    engine.call("hide_set", &json!({ "id": id(&engine, &a), "hidden": false })).unwrap();
    assert!(!hidden(&a) && all(&engine) == ["shown"]);
    engine.close();
    drop(engine);

    // The next start hides it again, as long as that is wanted.
    let engine = place.engine();
    assert!(hidden(&a));
    engine.call("set", &json!({ "hide": { "start": false } })).unwrap();
    engine.call("hide_set", &json!({ "id": id(&engine, &a), "hidden": false })).unwrap();
    engine.close();
    drop(engine);
    let engine = place.engine();
    assert!(!hidden(&a));

    // The other moments, each only if it is wanted.
    for (moment, wish) in [
        (Moment::Locked, json!({ "lock": true })),
        (Moment::Ends, json!({ "ends": true })),
        (Moment::Idle, json!({ "idle": 5 })),
    ] {
        engine.hidden.moment(moment);
        assert!(!hidden(&a), "{moment:?}");
        engine.call("set", &json!({ "hide": wish })).unwrap();
        engine.hidden.moment(moment);
        assert!(hidden(&a), "{moment:?}");
        engine.call("hide_set", &json!({ "id": id(&engine, &a), "hidden": false })).unwrap();
    }

    // Forgotten means as it was before. What was hidden already stays hidden.
    platform::set_hidden(&b, true).unwrap();
    engine.call("hide_add", &json!({ "path": b })).unwrap();
    engine.call("hide_all", &json!({})).unwrap();
    assert_eq!(all(&engine), ["hidden", "hidden"]);
    assert_eq!(engine.call("hide_clear", &json!({})).unwrap(), json!([]));
    assert!(!hidden(&a) && hidden(&b) && all(&engine).is_empty());
    platform::set_hidden(&b, false).unwrap();
    assert_eq!(tree(&place.at("from")), before, "something else was changed");
    engine.close();
}

#[test]
fn only_a_folder_that_is_certain_is_touched() {
    let place = Place::new();
    for name in ["from/mine/file.txt", "from/gone/file.txt", "from/file.txt"] {
        place.put(name, b"x");
    }
    let (mine, gone) = (place.at("from").join("mine"), place.at("from").join("gone"));
    let engine = place.engine();
    let add = |path: &Path| engine.call("hide_add", &json!({ "path": path }));
    add(&mine).unwrap();
    add(&gone).unwrap();
    // Somebody puts another folder in its place.
    std::fs::rename(&mine, place.at("from/moved")).unwrap();
    std::fs::create_dir(&mine).unwrap();
    std::fs::remove_dir_all(&gone).unwrap();
    assert_eq!(all(&engine), ["gone", "another"]);
    engine.call("hide_all", &json!({})).unwrap();
    assert!(!hidden(&mine));
    let set = |hidden: bool| engine.call("hide_set", &json!({ "id": id(&engine, &mine), "hidden": hidden }));
    assert!(set(true).unwrap_err().contains("Another folder") && !hidden(&mine));
    // The user says that the new one is meant.
    add(&mine).unwrap();
    assert!(hidden(&mine));
    // The old one is known again by itself, wherever it is.
    add(&place.at("from/moved")).unwrap();
    assert_eq!(all(&engine), ["gone", "hidden", "hidden"]);
    engine.call("hide_remove", &json!({ "id": id(&engine, &gone) })).unwrap();
    assert_eq!(all(&engine).len(), 2);

    let no = |path: &str| add(Path::new(path)).unwrap_err();
    assert!(no(r"C:\").contains("whole drive"));
    assert!(no(r"C:\Windows\System32").contains("Windows needs") && no(r"C:\Users").contains("Windows needs"));
    assert!(no(place.at("from/file.txt").to_str().unwrap()).contains("no folder"));
    assert!(no(place.at("from/nowhere").to_str().unwrap()).contains("not there"));
    engine.close();
}
