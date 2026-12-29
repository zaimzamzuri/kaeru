//! Who holds something. The programs that hold it are started here, and nothing else is ever closed.
#![cfg(windows)]

mod common;

use common::Place;
use engine::Engine;
use serde_json::{Value, json};
use std::path::Path;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

struct Ends(Child);
impl Drop for Ends {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// A program without a window that stands in this folder and keeps this file open.
fn holder(dir: &Path, out: Stdio) -> Ends {
    let mut command = Command::new(r"C:\Windows\System32\ping.exe");
    Ends(command.args(["-n", "60", "127.0.0.1"]).current_dir(dir).stdout(out).spawn().unwrap())
}

fn who(engine: &Arc<Engine>, path: &Path) -> Value {
    let id = engine.call("who", &json!({ "paths": [path] })).unwrap()["id"].clone();
    let began = Instant::now();
    loop {
        let view = engine.call("who_view", &json!({})).unwrap();
        assert_eq!(view["id"], id);
        if view["state"] != "looking" {
            assert_eq!(view["state"], "done", "{view:#}");
            return view;
        }
        assert!(began.elapsed() < Duration::from_secs(60), "{view:#}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn a_program_that_holds_something_is_found_and_ended_only_when_asked() {
    let place = Place::new();
    for i in 0..600 {
        place.put(&format!("tree/{}/{i}", i % 7), b"x");
    }
    let engine = place.engine();
    let free = who(&engine, &place.at("tree"));
    assert_eq!((&free["holders"], &free["looked"]), (&json!([]), &json!(600)));

    // One stands in a folder far below, and writes a file in another one.
    std::fs::create_dir_all(place.at("tree/3/deep")).unwrap();
    let log = std::fs::File::create(place.at("tree/5/log.txt")).unwrap();
    let mut ping = holder(&place.at("tree/3/deep"), log.into());
    std::thread::sleep(Duration::from_millis(100));
    let began = Instant::now();
    let seen = who(&engine, &place.at("tree"));
    println!("a tree of 600 files in {:?}", began.elapsed());
    let one = &seen["holders"][0];
    assert_eq!((seen["holders"].as_array().unwrap().len(), &one["pid"]), (1, &json!(ping.0.id())), "{seen:#}");
    let files: Vec<&str> = one["files"].as_array().unwrap().iter().map(|f| f.as_str().unwrap()).collect();
    assert!(files.iter().any(|f| f.ends_with(r"tree\3\deep")), "{files:?}");
    assert!(files.iter().any(|f| f.ends_with(r"tree\5\log.txt")) && files.len() == 2, "{files:?}");
    assert_eq!((&one["window"], &one["can_end"], &one["kind"]), (&json!(false), &json!(true), &json!("app")));
    // Only the file, and only the folder.
    assert_eq!(who(&engine, &place.at("tree/5/log.txt"))["holders"][0]["pid"], ping.0.id());
    assert_eq!(who(&engine, &place.at("tree/3/deep"))["holders"][0]["pid"], ping.0.id());
    assert_eq!(who(&engine, &place.at("tree/4"))["holders"], json!([]));

    // Nothing can be ended that was not found, or that is another program by now.
    let args = json!({ "pid": one["pid"], "began": one["began"] });
    assert!(engine.call("who_end", &args).is_err(), "the last search did not find it");
    who(&engine, &place.at("tree"));
    assert!(engine.call("who_end", &json!({ "pid": one["pid"], "began": "17" })).is_err());
    assert!(engine.call("who_close", &args).unwrap_err().contains("no window"));
    assert!(ping.0.try_wait().unwrap().is_none(), "it still runs");
    assert_eq!(engine.call("who_end", &args).unwrap(), json!(true));
    assert!(ping.0.try_wait().unwrap().is_some());
    assert_eq!(who(&engine, &place.at("tree"))["holders"], json!([]));
    assert!(engine.call("who", &json!({ "paths": [place.at("none")] })).unwrap_err().contains("not there"));
    engine.close();
}

/// Only what is refused before Windows is asked. No drive is ever let go in a test.
#[test]
fn a_device_that_is_not_there_is_not_let_go() {
    let place = Place::new();
    let engine = place.engine();
    let drives = engine.call("drives", &json!({})).unwrap();
    assert!(drives.as_array().unwrap().iter().any(|d| d["size"].as_u64() > Some(0) && d["jobs"] == json!([])));
    assert!(engine.call("eject", &json!({ "device": "USB\\KAERU\\NOT_THERE" })).unwrap_err().contains("not there"));
    engine.close();
}
