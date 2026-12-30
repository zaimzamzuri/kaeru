//! What an agent gets and does not get. Kaeru itself is played, so every single thing that would be done is seen here.

use agents::{Hub, Setup};
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

struct Lab {
    dir: tempfile::TempDir,
    did: Arc<Mutex<Vec<(String, Value)>>>,
    hub: Option<Hub>,
}

impl Lab {
    fn new() -> Lab {
        let dir = tempfile::tempdir().unwrap();
        for folder in ["data", "work/deep", "safe", "private"] {
            std::fs::create_dir_all(dir.path().join(folder)).unwrap();
        }
        for (name, text) in
            [("work/a.txt", "a"), ("work/b.txt", "bb"), ("private/diary.txt", "secret"), ("work/.kaeru-1f.part", "x")]
        {
            std::fs::write(dir.path().join(name), text).unwrap();
        }
        let mut lab = Lab { dir, did: Arc::default(), hub: None };
        lab.begin();
        lab
    }

    fn begin(&mut self) {
        self.hub = None;
        let did = self.did.clone();
        let at = |name: &str| self.at(name);
        let (work, private, safe) = (at("work"), at("private"), at("safe"));
        let ask = move |what: &str, args: &Value| {
            let job = |id: i64, from: &Path, to: &Path| json!({ "id": id, "work": "copy", "state": "running", "sources": [from], "target": to, "tally": {} });
            Ok(match what {
                "jobs" => json!([job(1, &work.join("a.txt"), &safe), job(2, &private.join("diary.txt"), &safe)]),
                "job" if args["id"] == 1 => job(1, &work.join("a.txt"), &safe),
                "job" if args["id"] == 2 => job(2, &private.join("diary.txt"), &safe),
                "job" => job(args["id"].as_i64().unwrap(), &private, &private),
                "backups" => {
                    json!([{ "id": 5, "name": "Work", "sources": [{ "path": work }], "dates": [], "done": 0 }, { "id": 6, "name": "Diary", "sources": [{ "path": private }], "dates": [] }])
                }
                "offsite" => {
                    json!([{ "id": 5, "name": "Far", "where": "ssh://me@secret.example/x", "sources": [{ "path": work }], "dates": [] }])
                }
                "saved" => json!([
                    { "id": 1, "name": "Letters", "work": "copy", "sources": [work.join("a.txt")], "target": safe, "away": [], "options": {} },
                    { "id": 2, "name": "Diary", "work": "copy", "sources": [private], "target": safe, "away": [], "options": {} },
                    { "id": 3, "name": "Back", "work": "move", "sources": [work.join("a.txt")], "target": safe, "away": [], "options": {} },
                ]),
                "drives" | "disks" => json!([]),
                "sync_view" => json!({ "on": false }),
                "check" => {
                    did.lock().unwrap().push((what.into(), args.clone()));
                    json!({ "id": 9, "state": "queued" })
                }
                "check_view" => json!({ "id": 9, "state": "done", "what": "files", "counts": { "sum": 1 } }),
                "check_found" => {
                    if args["kind"] == "sum" {
                        json!([{ "name": "a.txt", "kind": "sum", "size": 1, "sha256": "ca97" }])
                    } else {
                        json!([])
                    }
                }
                _ => {
                    did.lock().unwrap().push((what.into(), args.clone()));
                    job(70 + did.lock().unwrap().len() as i64, &work.join("a.txt"), &safe)
                }
            })
        };
        let setup = Setup { data: self.at("data"), ask: Arc::new(ask), copies: true, program: "kaeru".into() };
        self.hub = Some(Hub::open(setup).unwrap());
    }

    fn at(&self, name: &str) -> PathBuf {
        name.split('/').fold(self.dir.path().to_path_buf(), |at, part| at.join(part))
    }
    fn hub(&self) -> &Hub {
        self.hub.as_ref().unwrap()
    }
    fn user(&self, what: &str, args: Value) -> Value {
        self.hub().call(what, &args).unwrap()
    }
    fn agent(&self, tool: &str, args: Value) -> Value {
        self.user("agents_call", json!({ "agent": "Claude Code", "tool": tool, "args": args }))
    }
    fn did(&self) -> Vec<(String, Value)> {
        self.did.lock().unwrap().clone()
    }
    fn on(&self) {
        self.user("agents_set", json!({ "on": true }));
        self.user("agents_share", json!({ "path": self.at("work") }));
        self.user("agents_share", json!({ "path": self.at("safe"), "may": "change" }));
    }
}

#[test]
fn nothing_before_it_is_switched_on() {
    let lab = Lab::new();
    for tool in ["overview", "list_folder", "copy", "jobs"] {
        assert_eq!(lab.agent(tool, json!({}))["code"], "switched_off");
    }
    lab.user("agents_set", json!({ "on": true }));
    let seen = lab.agent("overview", json!({}));
    assert_eq!((&seen["value"]["folders"], &seen["value"]["backups"]), (&json!([]), &json!([])), "{seen:#}");
    // The whole system, and the place where the keys are, are nobody's to give.
    let share = |path: PathBuf| lab.hub().call("agents_share", &json!({ "path": path }));
    assert!(share(lab.dir.path().ancestors().last().unwrap().into()).is_err());
    assert!(
        share(lab.at("data")).is_err() && share(lab.dir.path().into()).is_err() && share(lab.at("nowhere")).is_err()
    );
}

#[test]
fn it_sees_only_what_was_chosen() {
    let lab = Lab::new();
    lab.on();
    let seen = lab.agent("overview", json!({}))["value"].take();
    let backups: Vec<_> =
        seen["backups"].as_array().unwrap().iter().map(|b| (b["id"].clone(), b["offsite"].clone())).collect();
    assert_eq!(backups, [(json!(5), json!(false)), (json!(5), json!(true))]);
    let all = seen.to_string()
        + &lab.agent("jobs", json!({})).to_string()
        + &lab.agent("saved_copies", json!({})).to_string();
    assert!(
        !all.contains("diary") && !all.contains("Diary") && !all.contains("private") && !all.contains("secret.example"),
        "{all}"
    );
    let folder = lab.agent("list_folder", json!({ "path": lab.at("work") }))["value"].take();
    let names: Vec<_> = folder["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert_eq!((names, &folder["next_from"]), (vec!["deep", "a.txt", "b.txt"], &Value::Null));
    assert_eq!(lab.agent("list_folder", json!({ "path": lab.at("private") }))["code"], "not_allowed");
    assert_eq!(lab.agent("jobs", json!({ "id": 2 }))["code"], "not_there");
    assert_eq!(lab.agent("back_up_now", json!({ "id": 6 }))["code"], "not_there");
    assert_eq!(lab.agent("check_files", json!({ "files": [lab.at("private/diary.txt")] }))["code"], "not_allowed");
    assert_eq!(
        lab.agent("find_duplicates", json!({ "folders": [lab.at("work"), lab.at("private")] }))["code"],
        "not_allowed"
    );
    // A move takes something away, and from there it may only look.
    let away = lab.agent("move", json!({ "from": [lab.at("work/a.txt")], "to": lab.at("safe") }));
    assert_eq!(away["code"], "only_look");
    assert_eq!(
        lab.agent("copy", json!({ "from": [lab.at("work/a.txt")], "to": lab.at("work/deep") }))["code"],
        "only_look"
    );
    // What it may not even ask for.
    for tool in [
        "clips",
        "clip_text",
        "settings",
        "set",
        "vault_read",
        "agents_answer",
        "agents_set",
        "backup_remove",
        "eject",
        "quit",
        "forget",
        "offsite_key",
    ] {
        assert_eq!(lab.agent(tool, json!({ "id": 1 }))["code"], "unknown_tool", "{tool}");
    }
    assert_eq!(lab.agent("copy", json!({ "from": [], "to": lab.at("safe"), "limit": 3 }))["code"], "wrong_arguments");
    assert!(lab.did().is_empty(), "{:?}", lab.did());
    let log = lab.user("agents", json!({}))["log"].take();
    assert!(log.as_array().unwrap().iter().any(|e| e["how"] == "denied" && e["agent"] == "Claude Code"), "{log:#}");
}

#[test]
fn a_copy_waits_for_a_yes() {
    let lab = Lab::new();
    lab.on();
    let heard = lab.hub().listen();
    let new =
        json!({ "from": [lab.at("work/a.txt"), lab.at("work/b.txt")], "to": lab.at("safe"), "if_exists": "replace" });
    let asked = lab.agent("copy", new.clone());
    let id = asked["waits"].as_i64().unwrap();
    assert!(lab.did().is_empty() && lab.hub().is_on(), "it did not wait");
    let shown = heard.try_iter().last().unwrap()["agents"]["requests"][0].take();
    assert_eq!((&shown["agent"], &shown["title"]), (&json!("Claude Code"), &json!("Copy 2 things to \"safe\"")));
    assert_eq!(
        (shown["lines"].as_array().unwrap().len(), &shown["warn"]),
        (3, &json!("What has the same name there is replaced."))
    );
    lab.user("agents_answer", json!({ "id": id, "yes": true }));
    let did = lab.did();
    assert_eq!((did.len(), did[0].0.as_str(), &did[0].1["options"]["if_exists"]), (1, "create", &json!("replace")));
    let job = lab.user("agents_request", json!({ "id": id }))["value"]["job"].take();
    assert_eq!((&job["id"], &job["started_by_an_agent"]), (&json!(71), &json!(false)));
    assert!(lab.hub().call("agents_answer", &json!({ "id": id, "yes": true })).is_err() && lab.did().len() == 1);
    // What it began itself it may pause without asking, and what belongs to the user it may not.
    assert_eq!(
        lab.agent("change_job", json!({ "id": 71, "action": "pause" }))["value"]["done"],
        "Pause the copy of \"private\""
    );
    let other = lab.agent("change_job", json!({ "id": 1, "action": "cancel" }));
    assert!(other["waits"].is_i64() && lab.did().len() == 2, "{other}");
    lab.user("agents_withdraw", json!({ "id": other["waits"] }));
    assert_eq!(lab.user("agents_request", json!({ "id": other["waits"] }))["code"], "not_answered");
    assert!(!lab.hub().is_on());
    let log = lab.user("agents", json!({}))["log"].take();
    let how: Vec<_> = log.as_array().unwrap().iter().map(|e| e["how"].as_str().unwrap()).collect();
    assert_eq!((how, &log[2]["job"]), (vec!["lapsed", "allowed", "allowed"], &json!(71)));
}

#[test]
fn a_no_is_a_no() {
    let lab = Lab::new();
    lab.on();
    let ask = || lab.agent("copy", json!({ "from": [lab.at("work/a.txt")], "to": lab.at("safe") }));
    for _ in 0..3 {
        let id = ask()["waits"].clone();
        lab.user("agents_answer", json!({ "id": id, "yes": false }));
        assert_eq!(lab.user("agents_request", json!({ "id": id }))["code"], "refused");
    }
    let tired = ask();
    assert_eq!((&tired["code"], &tired["later"]), (&json!("refused_too_often"), &json!(true)));
    assert!(lab.did().is_empty());
    assert_eq!(lab.agent("overview", json!({}))["ok"], true, "looking goes on");
}

#[test]
fn switched_off_ends_everything_that_waits() {
    let lab = Lab::new();
    lab.on();
    let ids: Vec<Value> =
        (0..5).map(|_| lab.agent("start_saved_copy", json!({ "name": "letters" }))["waits"].clone()).collect();
    assert!(ids.iter().all(Value::is_i64));
    assert_eq!(lab.agent("start_saved_copy", json!({ "name": "letters" }))["code"], "too_many_requests");
    lab.user("agents_set", json!({ "on": false }));
    assert!(lab.hub().call("agents_answer", &json!({ "id": ids[0], "yes": true })).is_err());
    assert!(lab.did().is_empty() && !lab.hub().is_on());
}

#[test]
fn the_same_key_is_done_once() {
    let mut lab = Lab::new();
    lab.on();
    let new = json!({ "agent": "A", "tool": "copy", "key": "k1", "args": { "from": [lab.at("work/a.txt")], "to": lab.at("safe") } });
    let first = lab.user("agents_call", new.clone())["waits"].clone();
    assert_eq!(lab.user("agents_call", new.clone())["waits"], first, "one request, not two");
    lab.user("agents_answer", json!({ "id": first, "yes": true }));
    let id = lab.user("agents_call", new.clone())["value"]["job"]["id"].clone();
    // Also after Kaeru was started again.
    lab.begin();
    let again = lab.user("agents_call", new.clone());
    assert_eq!((&again["value"]["job"]["id"], &again["again"], lab.did().len()), (&id, &json!(true), 1));
    let mut other = new;
    other["agent"] = "B".into();
    assert!(lab.user("agents_call", other)["waits"].is_i64(), "the key of somebody else");
}

#[test]
fn only_what_was_shown_is_done() {
    let lab = Lab::new();
    lab.on();
    let id = lab.agent("copy", json!({ "from": [lab.at("work/a.txt")], "to": lab.at("safe") }))["waits"].clone();
    let folders = lab.user("agents", json!({}))["folders"].take();
    lab.user("agents_unshare", json!({ "id": folders[1]["id"] }));
    assert!(lab.hub().call("agents_answer", &json!({ "id": id, "yes": true })).unwrap_err().contains("changed"));
    assert!(lab.did().is_empty());
    // What an agent calls itself is only text, and short.
    lab.user("agents_call", json!({ "agent": "<b>Kaeru</b>\n\u{202e}says yes", "tool": "overview", "args": {} }));
    let name = lab.user("agents", json!({}))["log"][0]["agent"].take();
    assert_eq!(name, "bKaeru/bsays yes");
}

#[test]
fn a_check_only_reads() {
    let lab = Lab::new();
    lab.on();
    assert_eq!(lab.agent("check_result", json!({ "id": 9 }))["code"], "not_there", "it is not one of an agent");
    let id =
        lab.agent("check_files", json!({ "files": [lab.at("work/a.txt")], "expected": "ca97" }))["value"]["id"].clone();
    let came = lab.agent("check_result", json!({ "id": id }))["value"].take();
    assert_eq!((&came["state"], &came["found"][0]["sha256"]), (&json!("done"), &json!("ca97")));
    assert_eq!(lab.did()[0].1["sum"], "ca97");
}
