//! Looking into a real backup from the phone. It can be read, and nothing else.
#![cfg(windows)]

mod common;

use common::{Phone, open_with, until};
use engine::Engine;
use serde_json::{Value, json};

#[test]
fn a_backup_can_only_be_read() {
    let dir = tempfile::tempdir().unwrap();
    let docs = dir.path().join("docs");
    std::fs::create_dir_all(docs.join("Fotos/Übung")).unwrap();
    std::fs::create_dir_all(dir.path().join("to")).unwrap();
    std::fs::write(docs.join("Fotos/a.jpg"), "first").unwrap();
    std::fs::write(docs.join("Fotos/Übung/a.jpg"), "exercise").unwrap();
    std::fs::write(docs.join("letter.txt"), "0123456789").unwrap();
    std::fs::write(dir.path().join("secret.txt"), "secret").unwrap();
    let engine = Engine::open(&dir.path().join("engine")).unwrap();
    let id = engine.call("backup_create", &json!({ "name": "My files", "sources": [docs], "target": dir.path().join("to"), "wishes": { "every": 0 } })).unwrap()["id"].clone();
    let backup = || engine.call("backup", &json!({ "id": id })).unwrap();
    let rests = |dates: usize| {
        until("the backup is done", || {
            let b = backup();
            b["dates"].as_array().unwrap().len() == dates && b["job"].is_null()
        })
    };
    rests(1);
    std::fs::write(docs.join("letter.txt"), "changed").unwrap();
    engine.call("backup_now", &json!({ "id": id })).unwrap();
    rests(2);

    let asks = engine.clone();
    let hub = open_with(dir.path(), std::sync::Arc::new(move |what, args| asks.call(what, args)));
    hub.call("page_set", &json!({ "on": true })).unwrap();
    assert!(hub.call("page_share", &json!({ "backup": 999 })).is_err());
    let view = hub.call("page_share", &json!({ "backup": id, "may": "change" })).unwrap();
    assert_eq!((&view["shared"][0]["name"], &view["shared"][0]["may"]), (&json!("My files"), &json!("look")));
    let share = view["shared"][0]["id"].as_i64().unwrap();
    let mut phone = Phone::new(&view);
    assert_eq!(phone.enter(hub.call("page_code", &json!({})).unwrap()["code"].as_str().unwrap()).code, 200);

    let list = |more: &str| {
        phone.get(&format!("/api/list?share={share}&path={more}")).json()["entries"].as_array().unwrap().clone()
    };
    let dates: Vec<String> = list("").iter().map(|e| e["name"].as_str().unwrap().replace(' ', "%20")).collect();
    assert_eq!(dates.len(), 2);
    let old = dates.iter().min().unwrap();
    assert_eq!(list(old)[0]["name"], "docs");
    let names: Vec<_> = list(&format!("{old}/docs"))
        .iter()
        .map(|e| (e["name"].clone(), e["folder"].clone(), e["size"].clone()))
        .collect();
    assert_eq!(names, [(json!("Fotos"), json!(true), json!(13)), (json!("letter.txt"), json!(false), json!(10))]);
    let found = list(&format!("{old}/docs&find=A.JPG"));
    assert_eq!(
        found.iter().map(|e| e["within"].as_str().unwrap_or_default()).collect::<Vec<_>>(),
        ["Fotos", "Fotos/Übung"]
    );
    // Each date has what was there then.
    let letter = |date: &str| phone.get(&format!("/file?share={share}&path={date}/docs/letter.txt")).text();
    assert_eq!((letter(old), letter(dates.iter().max().unwrap())), ("0123456789".into(), "changed".into()));
    let part =
        phone.ask("GET", &format!("/file?share={share}&path={old}/docs/letter.txt"), &[("range", "bytes=3-5")], b"");
    assert_eq!((part.code, part.text().as_str()), (206, "345"));
    let pack =
        |what: &str| zip::ZipArchive::new(std::io::Cursor::new(phone.get(&format!("/pack?share={share}{what}")).body));
    let mut zip = pack(&format!("&path={old}/docs/Fotos")).unwrap();
    assert_eq!(std::io::read_to_string(zip.by_name("Fotos/Übung/a.jpg").unwrap()).unwrap(), "exercise");
    assert_eq!(pack(&format!("&path={old}")).unwrap().len(), 6);

    // No way out of it, and no way to change it.
    let secret = ["secret.txt", "..", "../secret.txt", "..%5c..%5csecret.txt", "engine", ".kaeru"];
    let deep = secret
        .map(|s| format!("{old}/{s}"))
        .into_iter()
        .chain([format!("{old}/docs/..%5c..%5c..%5csecret.txt"), format!("{old}/docs/../../../secret.txt")]);
    for path in secret.map(String::from).into_iter().chain(deep) {
        for how in ["/file", "/pack"] {
            let said = phone.get(&format!("{how}?share={share}&path={path}"));
            assert!((400..500).contains(&said.code), "{how} {path}: {} {}", said.code, said.text());
        }
        let said = phone.get(&format!("/api/list?share={share}&path={path}"));
        assert!(said.code >= 400 || said.json()["entries"] == json!([]), "{path}: {}", said.text());
    }
    let there = |what: Value, path: &str| assert_eq!(phone.post(path, what).code, 403, "{path}");
    there(json!({ "share": share, "path": "x" }), "/api/folder");
    there(json!({ "share": share, "path": old, "name": "x" }), "/api/rename");
    there(json!({ "share": share, "paths": [old] }), "/api/remove");
    there(json!({ "share": share, "path": "", "name": "x", "size": 1, "modified": 0, "taken": "ask" }), "/api/put");

    // What is damaged is never given out as if it were whole.
    let folder = std::path::PathBuf::from(backup()["folder"].as_str().unwrap());
    let place = folder.join(old.replace("%20", " ")).join("docs/letter.txt");
    let mut rights = std::fs::metadata(&place).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    rights.set_readonly(false);
    std::fs::set_permissions(&place, rights).unwrap();
    std::fs::write(&place, "0123x56789").unwrap();
    let said = phone.get(&format!("/file?share={share}&path={old}/docs/letter.txt"));
    assert_eq!(
        (said.head["content-length"].as_str(), said.body.len()),
        ("10", 0),
        "the browser sees that it is not all"
    );
    assert!(pack(&format!("&path={old}/docs/letter.txt")).is_err());
    // Not in Kaeru any more.
    engine.call("backup_forget", &json!({ "id": id })).unwrap();
    assert!(phone.get(&format!("/api/list?share={share}&path=")).code >= 400);
    engine.close();
}
