//! What the window and the command line ask for, from the first vault to a crash with an open file.

use serde_json::{Value, json};
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use vault::{Hub, Setup};

const WORD: &str = "a flat green frog";

struct Room {
    dir: tempfile::TempDir,
    hub: Option<Hub>,
}

impl Room {
    fn new() -> Room {
        let mut room = Room { dir: tempfile::tempdir().unwrap(), hub: None };
        room.start();
        room
    }
    fn start(&mut self) {
        self.hub = None;
        self.hub = Some(Hub::open(Setup { data: self.at("data"), moments: false }).unwrap());
    }
    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn put(&self, name: &str, data: &str) -> PathBuf {
        let at = self.at(name);
        fs::create_dir_all(at.parent().unwrap()).unwrap();
        fs::write(&at, data).unwrap();
        at
    }
    fn ask(&self, what: &str, args: Value) -> Result<Value, String> {
        self.hub.as_ref().unwrap().call(what, &args)
    }
    fn get(&self, what: &str, args: Value) -> Value {
        self.ask(what, args).unwrap()
    }
    fn vault(&self) -> String {
        let view = self.get("vault_new", json!({ "path": self.at("Private"), "password": WORD }));
        assert_eq!((view["name"].as_str(), view["state"].as_str()), (Some("Private"), Some("open")));
        view["id"].as_str().unwrap().into()
    }
    fn wait(&self, id: &str, is: impl Fn(&Value) -> bool) -> Value {
        let began = Instant::now();
        loop {
            let view = self.get("vault_view", json!({ "id": id }));
            if is(&view) {
                return view;
            }
            assert!(began.elapsed() < Duration::from_secs(20), "{view:#}");
            std::thread::sleep(Duration::from_millis(30));
        }
    }
    fn done(&self, id: &str) -> Value {
        self.wait(id, |v| v["work"].is_null() && !v["came"].is_null())["came"].clone()
    }
    fn names(&self, id: &str, path: &str) -> Vec<String> {
        let list = self.get("vault_browse", json!({ "id": id, "path": path }));
        list["nodes"].as_array().unwrap().iter().map(|n| n["name"].as_str().unwrap().into()).collect()
    }
    fn read(&self, id: &str, path: &str) -> String {
        let part = self.get("vault_read", json!({ "id": id, "path": path }));
        String::from_utf8(data_encoding::BASE64.decode(part["data"].as_str().unwrap().as_bytes()).unwrap()).unwrap()
    }
}

/// Times on some disks have coarse steps, so a change gets one of its own.
fn save(at: &Path, data: &str) {
    fs::write(at, data).unwrap();
    let file = fs::File::options().write(true).open(at).unwrap();
    file.set_modified(std::time::SystemTime::now() + Duration::from_secs(5)).unwrap();
}

#[test]
fn from_the_first_vault_to_the_last() {
    let mut room = Room::new();
    let short = room.ask("vault_new", json!({ "path": room.at("x"), "password": "short" }));
    assert!(short.unwrap_err().contains("8 letters") && !room.at("x").exists());
    let id = room.vault();
    let (a, b) = (room.put("Trip/a.txt", "one"), room.put("Trip/days/b.txt", "two"));
    room.get("vault_add", json!({ "id": id, "sources": [room.at("Trip")], "to": "" }));
    assert_eq!(room.done(&id)["came"]["files"], 2);
    let taken = room.get("vault_add", json!({ "id": id, "sources": [room.at("Trip")], "to": "" }));
    assert_eq!(taken, json!({ "taken": ["Trip"] }), "it asks first");
    room.get("vault_folder", json!({ "id": id, "path": "Letters" }));
    room.get("vault_rename", json!({ "id": id, "from": "Trip/days/b.txt", "to": "Letters/c.txt" }));
    assert_eq!(room.names(&id, ""), ["Letters", "Trip"]);
    assert_eq!(
        (room.names(&id, "Letters"), room.names(&id, "Trip")),
        (vec!["c.txt".into()], vec!["days".into(), "a.txt".into()])
    );
    assert_eq!(room.read(&id, "Letters/c.txt"), "two");
    let found = room.get("vault_browse", json!({ "id": id, "search": "C.T" }));
    assert_eq!((found["all"].as_u64(), found["nodes"][0]["path"].as_str()), (Some(1), Some("Letters/c.txt")));
    for (what, args) in [
        ("vault_folder", json!({ "id": id, "path": "a:b" })),
        ("vault_folder", json!({ "id": id, "path": "Letters" })),
        ("vault_rename", json!({ "id": id, "from": "Trip", "to": "Letters" })),
        ("vault_remove", json!({ "id": id, "paths": ["Trip"] })),
        ("vault_add", json!({ "id": id, "sources": [room.at("Private")] })),
        ("vault_add", json!({ "id": id, "sources": [room.dir.path()] })),
        ("vault_take", json!({ "id": id, "paths": [], "to": room.at("Private/out") })),
        ("vault_new", json!({ "path": room.at("Private"), "password": WORD })),
        ("vault_new", json!({ "path": room.at("Trip"), "password": WORD })),
        ("vault_open", json!({ "path": room.at("Trip") })),
    ] {
        assert!(room.ask(what, args.clone()).is_err(), "{what} {args}");
    }
    room.get("vault_take", json!({ "id": id, "paths": ["Letters"], "to": room.at("out") }));
    assert_eq!(room.done(&id)["came"]["files"], 1);
    assert_eq!(fs::read_to_string(room.at("out/Letters/c.txt")).unwrap(), "two");
    room.get("vault_remove", json!({ "id": id, "paths": ["Trip"], "sure": true }));
    assert_eq!(room.done(&id)["came"]["files"], 3);
    assert_eq!(room.names(&id, ""), ["Letters"]);
    assert!(a.exists() && b.exists(), "the originals stay");

    // Locked: nothing can be asked. After a restart it is locked again.
    assert_eq!(room.get("vault_lock", json!({ "id": id }))["state"], "locked");
    assert_eq!(room.ask("vault_browse", json!({ "id": id })).unwrap_err(), "This vault is locked.");
    assert!(
        room.ask("vault_unlock", json!({ "id": id, "password": "something else" }))
            .unwrap_err()
            .contains("not the password")
    );
    assert_eq!(room.get("vault_unlock", json!({ "id": id, "password": WORD }))["state"], "open");
    room.start();
    assert_eq!(room.get("vault", json!({}))[0]["state"], "locked");
    assert!(!room.hub.as_ref().unwrap().is_on());

    // The recovery key opens it, and gives it a new password.
    let file = room.get("vault_key", json!({ "id": id, "password": WORD, "to": room.dir.path() }))["file"].clone();
    let text = fs::read_to_string(file.as_str().unwrap()).unwrap();
    assert!(room.ask("vault_key", json!({ "id": id, "password": WORD, "to": room.at("Private") })).is_err());
    room.get("vault_password", json!({ "id": id, "old": text, "new": "a new frog 2" }));
    assert!(room.ask("vault_unlock", json!({ "id": id, "password": WORD })).is_err());
    room.get("vault_unlock", json!({ "id": id, "password": "a new frog 2" }));
    assert_eq!(room.read(&id, "Letters/c.txt"), "two");

    // Forgotten and found again, by its folder or by the file in it.
    room.get("vault_forget", json!({ "id": id }));
    assert_eq!(room.get("vault", json!({})), json!([]));
    let again = room.get("vault_open", json!({ "path": room.at("Private/vault.cryptomator"), "name": "Mine" }));
    assert_eq!((again["name"].as_str(), again["state"].as_str()), (Some("Mine"), Some("locked")));
    let same = room.get("vault_open", json!({ "path": room.at("Private") }));
    assert_eq!(same["id"], again["id"]);
}

#[test]
fn another_program_works_on_a_file() {
    let room = Room::new();
    let id = room.vault();
    room.get("vault_add", json!({ "id": id, "sources": [room.put("letter.txt", "Dear frog")] }));
    room.done(&id);
    let lent = room.get("vault_lend", json!({ "id": id, "path": "letter.txt" }));
    let copy = PathBuf::from(lent["file"].as_str().unwrap());
    assert_eq!(fs::read_to_string(&copy).unwrap(), "Dear frog");
    assert_eq!(room.get("vault_lend", json!({ "id": id, "path": "letter.txt" })), lent, "the same copy");
    assert!(room.ask("vault_remove", json!({ "id": id, "paths": ["letter.txt"], "sure": true })).is_err());

    // What is saved goes in by itself, also under another name.
    let turn = room.wait(&id, |_| true)["turn"].as_u64().unwrap();
    save(&copy, "Dear green frog");
    room.wait(&id, |v| v["turn"].as_u64().unwrap() > turn);
    assert_eq!(room.read(&id, "letter.txt"), "Dear green frog");
    room.get("vault_rename", json!({ "id": id, "from": "letter.txt", "to": "note.txt" }));
    save(&copy, "Dear flat frog, now under another name");
    fs::write(copy.with_file_name("answer.txt"), "Croak").unwrap();
    fs::write(copy.with_file_name("~$letter.txt"), "scrap").unwrap();
    let view = room.get("vault_lock", json!({ "id": id }));
    assert_eq!(
        (view["state"].as_str(), copy.exists(), room.at("data/.kaeru-lent").exists()),
        (Some("locked"), false, false)
    );
    room.get("vault_unlock", json!({ "id": id, "password": WORD }));
    assert_eq!(room.names(&id, ""), ["answer.txt", "note.txt"]);
    assert_eq!(room.read(&id, "note.txt"), "Dear flat frog, now under another name");
    assert_eq!(room.read(&id, "answer.txt"), "Croak");
}

/// Two have changed the same file: both versions stay.
#[test]
fn both_versions_stay() {
    let room = Room::new();
    let id = room.vault();
    let letter = room.put("letter.txt", "first");
    room.get("vault_add", json!({ "id": id, "sources": [letter] }));
    room.done(&id);
    let lent = room.get("vault_lend", json!({ "id": id, "path": "letter.txt" }));
    save(&letter, "from outside");
    room.get("vault_add", json!({ "id": id, "sources": [letter], "if_taken": "replace" }));
    room.done(&id);
    save(Path::new(lent["file"].as_str().unwrap()), "from the program");
    room.get("vault_done", json!({ "id": id, "copy": lent["copy"] }));
    assert_eq!(room.names(&id, ""), ["letter (2).txt", "letter.txt"]);
    assert_eq!(room.read(&id, "letter.txt"), "from outside");
    assert_eq!(room.read(&id, "letter (2).txt"), "from the program");
}

/// Kaeru was ended by force while files were open. The copy that nobody has changed goes, the other one waits for its vault.
#[test]
fn after_a_crash() {
    let mut room = Room::new();
    let id = room.vault();
    let all = [room.put("a.txt", "a"), room.put("b.txt", "b")];
    room.get("vault_add", json!({ "id": id, "sources": all }));
    room.done(&id);
    let file = |v: Value| PathBuf::from(v["file"].as_str().unwrap());
    let a = file(room.get("vault_lend", json!({ "id": id, "path": "a.txt" })));
    let b = file(room.get("vault_lend", json!({ "id": id, "path": "b.txt" })));
    // As it lies on the disk while both are open.
    let (lent, kept) = (room.at("data/.kaeru-lent"), room.at("kept"));
    fs::rename(&lent, &kept).unwrap();
    room.hub = None;
    let _ = fs::remove_dir_all(&lent);
    fs::rename(&kept, &lent).unwrap();
    fs::create_dir(lent.join("half")).unwrap();
    save(&b, "b, but better");
    room.start();
    assert_eq!((a.exists(), b.exists(), lent.join("half").exists()), (false, true, false));
    assert_eq!(room.wait(&id, |_| true)["waiting"], json!(["b.txt"]));
    assert!(room.ask("vault_forget", json!({ "id": id })).is_err());
    let view = room.get("vault_unlock", json!({ "id": id, "password": WORD }));
    assert_eq!((view["waiting"].clone(), b.exists(), lent.exists()), (json!([]), false, false));
    assert_eq!(room.read(&id, "b.txt"), "b, but better");
}

/// A program that keeps a file open is waited for, and nobody can look into the vault meanwhile.
#[test]
#[cfg(windows)]
fn a_program_that_holds_a_file_is_waited_for() {
    use std::os::windows::fs::OpenOptionsExt;
    let room = Room::new();
    let id = room.vault();
    room.get("vault_add", json!({ "id": id, "sources": [room.put("letter.txt", "Dear frog")] }));
    room.done(&id);
    let lent = room.get("vault_lend", json!({ "id": id, "path": "letter.txt" }));
    let copy = PathBuf::from(lent["file"].as_str().unwrap());
    // As Word does it: others may read, and nobody may write, rename or remove.
    let mut held = fs::OpenOptions::new().read(true).write(true).share_mode(1).open(&copy).unwrap();
    let view = room.get("vault_lock", json!({ "id": id }));
    assert_eq!((view["state"].as_str(), view["copies"][0]["path"].as_str()), (Some("closing"), Some("letter.txt")));
    assert!(view["copies"][0]["held"].is_array());
    assert!(room.ask("vault_browse", json!({ "id": id })).unwrap_err().contains("about to be locked"));
    std::io::Write::write_all(&mut held, b"DEAR FROG, saved at the last moment").unwrap();
    drop(held);
    room.wait(&id, |v| v["state"] == "locked");
    assert!(!copy.exists());
    room.get("vault_unlock", json!({ "id": id, "password": WORD }));
    assert_eq!(room.read(&id, "letter.txt"), "DEAR FROG, saved at the last moment");
}
