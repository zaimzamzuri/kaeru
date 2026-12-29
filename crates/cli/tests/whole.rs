//! The three parts together, as real programs: the command line asks, the service works, and it survives being killed.

use serde_json::Value;
use std::path::{Path, PathBuf};
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct Place {
    dir: tempfile::TempDir,
}

/// The service is no part of this crate, but it is built into the folder beside it.
fn service() -> PathBuf {
    let mut at = Path::new(env!("CARGO_BIN_EXE_kaeru-cli"));
    while let Some(up) = at.parent() {
        let there = up.join("kaeru-service.exe");
        if there.is_file() {
            return there;
        }
        at = up;
    }
    panic!("build it first: cargo build -p service")
}

impl Place {
    fn new() -> Place {
        let dir = tempfile::tempdir().unwrap();
        for name in ["app/bin", "from", "to"] {
            std::fs::create_dir_all(dir.path().join(name)).unwrap();
        }
        // As it is put together for the user.
        std::fs::copy(service(), dir.path().join("app/kaeru-service.exe")).unwrap();
        std::fs::copy(env!("CARGO_BIN_EXE_kaeru-cli"), dir.path().join("app/bin/kaeru.exe")).unwrap();
        Place { dir }
    }
    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn command(&self, words: &[&str]) -> Command {
        let mut command = Command::new(self.at("app/bin/kaeru.exe"));
        command.args(words).current_dir(self.dir.path()).env("KAERU_DATA", self.at("data"));
        command
    }
    fn kaeru(&self, words: &[&str]) -> Output {
        self.command(words).output().unwrap()
    }
    fn lines(&self, words: &[&str]) -> Vec<Value> {
        let out = self.kaeru(words);
        let text = String::from_utf8_lossy(&out.stdout);
        text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|_| panic!("{words:?}: {text}"))).collect()
    }
    fn number_of_the_service(&self) -> Option<u32> {
        // By its path: there can be a real one beside this one.
        let ask = format!(
            "Get-Process kaeru-service -EA 0 | Where-Object Path -eq '{}' | ForEach-Object Id",
            self.at("app/kaeru-service.exe").display()
        );
        let ask = ask.replace('/', "\\");
        let out = Command::new("powershell").args(["-NoProfile", "-Command", &ask]).output().unwrap();
        String::from_utf8_lossy(&out.stdout).trim().parse().ok()
    }
}

impl Drop for Place {
    fn drop(&mut self) {
        let _ = self.kaeru(&["quit"]);
        let began = Instant::now();
        while std::fs::remove_file(self.at("app/kaeru-service.exe")).is_err()
            && began.elapsed() < Duration::from_secs(10)
        {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

fn bytes(size: usize) -> Vec<u8> {
    let mut x = 88_172_645_463_325_252u64;
    (0..size / 8)
        .flat_map(|_| {
            x ^= x << 13;
            x ^= x >> 7;
            x ^= x << 17;
            x.to_le_bytes()
        })
        .collect()
}

#[test]
fn a_copy_goes_on_after_the_service_was_killed() {
    let place = Place::new();
    let data = bytes(200 << 20);
    std::fs::write(place.at("from/large.bin"), &data).unwrap();
    let new = place.lines(&["copy", "from/large.bin", "to", "--limit", "25", "--detach", "--json"]);
    assert_eq!(new[0]["options"]["limit"], 25);
    // It takes eight seconds, and a point is noted at least every three.
    std::thread::sleep(Duration::from_millis(4_200));
    let service = place.number_of_the_service().expect("it runs");
    assert!(Command::new("taskkill").args(["/F", "/PID", &service.to_string()]).output().unwrap().status.success());
    assert!(!place.at("to/large.bin").exists());
    // The next command starts it again, and it goes on without being told to.
    place.kaeru(&["limit", "1", "0"]);
    let seen = place.lines(&["watch", "1", "--json"]);
    let last = seen.last().unwrap();
    assert_eq!(last["state"], "completed", "{last:#}");
    assert!(last["kept"].as_u64().unwrap() >= 32 << 20, "it began at the beginning: {last:#}");
    assert!(last["active"].as_i64().unwrap() >= 3_000, "it forgot how long it worked before: {last:#}");
    assert!(std::fs::read(place.at("to/large.bin")).unwrap() == data);
    let shown = place.kaeru(&["show", "1"]);
    let shown = String::from_utf8_lossy(&shown.stdout);
    assert!(shown.contains("did not have to be copied again") && shown.contains("ended suddenly"), "{shown}");
}

#[test]
fn who_uses_a_file() {
    let place = Place::new();
    std::fs::write(place.at("from/a.txt"), "a").unwrap();
    let who = || {
        let out = place.kaeru(&["who", "from", "--json"]);
        (out.status.code(), serde_json::from_slice::<Value>(&out.stdout).unwrap())
    };
    let (code, view) = who();
    assert_eq!((code, &view["holders"]), (Some(0), &serde_json::json!([])));
    let held = std::fs::File::open(place.at("from/a.txt")).unwrap();
    let (code, view) = who();
    assert_eq!((code, &view["holders"][0]["pid"]), (Some(3), &std::process::id().into()), "{view:#}");
    let said = String::from_utf8(place.kaeru(&["who", "from"]).stdout).unwrap();
    assert!(said.contains(r"from\a.txt") && said.contains("It has no window"), "{said}");
    drop(held);
    // Only what is refused before Windows is asked.
    assert_eq!(place.kaeru(&["eject"]).status.code(), Some(2));
    assert_eq!(place.kaeru(&["eject", "C:"]).status.code(), Some(1));
    assert!(place.kaeru(&["drives"]).status.success());
    place.kaeru(&["quit"]);
}

#[test]
fn sums_and_two_folders() {
    let place = Place::new();
    const ABC: &str = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";
    std::fs::write(place.at("from/abc"), "abc").unwrap();
    std::fs::write(place.at("from/other"), "other").unwrap();
    let said = |words: &[&str], code: i32| {
        let out = place.kaeru(words);
        let (text, wrong) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert_eq!(out.status.code(), Some(code), "{words:?}: {text}{wrong}");
        text.replace("\r\n", "\n") + &wrong
    };
    assert_eq!(said(&["hash", "from\\abc"], 0), format!("{ABC}  abc\n"));
    assert!(said(&["hash", "from\\abc", "--sum", ABC], 0).starts_with("matches"));
    assert!(said(&["hash", "from\\other", "--sum", ABC], 3).starts_with("DOES NOT MATCH"));
    // What it writes is a list that it can check.
    let list = said(&["hash", "from"], 0);
    std::fs::write(place.at("SHA256SUMS"), &list).unwrap();
    assert_eq!(said(&["hash", "SHA256SUMS"], 0).matches("matches").count(), 2);
    std::fs::write(place.at("from/other"), "changed").unwrap();
    assert!(said(&["hash", "SHA256SUMS"], 3).contains("DOES NOT MATCH   from/other"));
    assert!(said(&["compare", "from", "to"], 3).contains("only in the first    abc"));
    assert_eq!(said(&["copy", "from\\abc", "from\\other", "to"], 0).matches("2 files").count(), 1);
    assert!(said(&["compare", "from", "to"], 0).starts_with("2 the same, 0 not"));
    let last = place.lines(&["compare", "from", "to", "--content", "--json"]).pop().unwrap();
    assert_eq!((&last["summary"]["counts"]["same"], &last["summary"]["state"]), (&2.into(), &"done".into()));
    // Files that are there twice. The copies of before are, and what differs is not.
    std::fs::write(place.at("to/alone"), "alone").unwrap();
    let twice = said(&["duplicates", "from", "to", "--from", "0"], 0);
    assert_eq!((twice.matches(", 2 times").count(), twice.contains("alone")), (2, false), "{twice}");
    assert!(twice.contains("2 files are there although others"), "{twice}");
    assert!(said(&["duplicates", "from", "to"], 0).starts_with("No file is there twice"));
    let last = place.lines(&["duplicates", "from", "to", "--from", "0", "--json"]).pop().unwrap();
    assert_eq!(last["summary"]["twins"]["extra"], 2);
    said(&["duplicates"], 2);
    said(&["hash"], 2);
    said(&["compare", "from"], 2);
    said(&["hash", "none"], 1);
}

#[test]
fn what_it_says_and_how_it_ends() {
    let place = Place::new();
    std::fs::write(place.at("from/a.txt"), "one").unwrap();
    // The end of a program that is asked in a script comes at once, although the service stays.
    let began = Instant::now();
    let out = place.kaeru(&["copy", "from\\a.txt", "to"]);
    assert_eq!(out.status.code(), Some(0), "{}", String::from_utf8_lossy(&out.stderr));
    assert!(
        String::from_utf8_lossy(&out.stdout).contains("1 file (3 B) copied"),
        "{}",
        String::from_utf8_lossy(&out.stdout)
    );
    assert!(began.elapsed() < Duration::from_secs(10), "it held on to the service");
    std::fs::write(place.at("from/a.txt"), "another").unwrap();
    let out = place.kaeru(&["copy", "from/a.txt", "to"]);
    assert_eq!(out.status.code(), Some(4));
    assert!(String::from_utf8_lossy(&out.stdout).contains("kaeru answer 2"));
    assert_eq!(place.kaeru(&["answer", "2", "both"]).status.code(), Some(0));
    assert_eq!(place.lines(&["watch", "2", "--json"]).last().unwrap()["state"], "completed");
    assert_eq!(std::fs::read_to_string(place.at("to/a (2).txt")).unwrap(), "another");
    assert_eq!(place.lines(&["list", "--json"])[0].as_array().unwrap().len(), 2);
    for (words, code) in [
        (&["fly"][..], 2),
        (&["copy", "x"], 2),
        (&["pause"], 2),
        (&["pause", "99"], 1),
        (&["copy", "none", "to"], 1),
        (&["help"], 0),
    ] {
        assert_eq!(place.kaeru(words).status.code(), Some(code), "{words:?}");
    }
}

#[test]
fn a_backup_and_back_again() {
    let place = Place::new();
    let said = |words: &[&str], code: i32| {
        let out = place.kaeru(words);
        let (text, wrong) = (String::from_utf8_lossy(&out.stdout), String::from_utf8_lossy(&out.stderr));
        assert_eq!(out.status.code(), Some(code), "{words:?}: {text}{wrong}");
        text.replace("\r\n", "\n") + &wrong
    };
    std::fs::create_dir(place.at("from/deep")).unwrap();
    std::fs::write(place.at("from/a.txt"), "one").unwrap();
    std::fs::write(place.at("from/deep/b.bin"), bytes(3 << 20)).unwrap();
    std::fs::write(place.at("from/deep/c.log"), "left out").unwrap();
    // Before it begins: how much, and how long.
    let first = said(&["backup", "estimate", "from", "to", "--leave-out", "*.log"], 0);
    assert!(first.starts_with("3.0 MB in 2 files.") && first.contains("It takes about"), "{first}");
    let made = said(&["backup", "new", "from", "to", "--name", "Mine", "--every", "0", "--leave-out", "*.log"], 0);
    assert!(made.contains(r"to\Mine.") && made.contains("2 files") && made.contains("2 new, 3.0 MB"), "{made}");
    assert!(said(&["backup", "now", "1"], 0).contains("Nothing has changed since 20"));
    std::fs::write(place.at("from/a.txt"), "two!").unwrap();
    assert!(said(&["backup", "now", "1"], 0).contains("1 new, 4 B"));
    let b = place.lines(&["backup", "--json"])[0][0].take();
    let old = b["dates"][1]["date"].as_str().unwrap().to_string();
    // It is as ordinary as a folder can be.
    assert_eq!(std::fs::read_to_string(place.at("to/Mine").join(&old).join("from/a.txt")).unwrap(), "one");
    assert!(said(&["backup", "dates", "1"], 0).contains("2 dates"));
    assert!(said(&["backup", "files", "1", &old, "from/deep"], 0).contains(r"from\deep\b.bin"));
    assert!(said(&["backup", "find", "1", "latest", "A.T"], 0).contains(r"4 B  from\a.txt"));
    said(&["backup", "restore", "1", &old], 2);
    assert!(said(&["backup", "restore", "1", &old, "from/a.txt", "--to", "back"], 0).contains("1 file (3 B) restored"));
    assert_eq!(std::fs::read_to_string(place.at("back/a.txt")).unwrap(), "one");
    // Where it was. The one that is there now is asked about, or replaced when somebody says so.
    let asks = said(&["backup", "restore", "1", &old, "from/a.txt", "--original"], 4);
    assert!(said(&["backup", "remove", "1", &old], 1).contains("restored"), "it was removed under a restore");
    let job = asks.split("kaeru answer ").nth(1).and_then(|t| t.split(' ').next()).expect("it asks");
    said(&["cancel", job], 0);
    said(&["backup", "restore", "1", &old, "from/a.txt", "--original", "--if-exists", "replace"], 0);
    assert_eq!(std::fs::read_to_string(place.at("from/a.txt")).unwrap(), "one");
    assert!(said(&["backup", "check", "1", "latest"], 0).contains("2 of 2 files are as they were written"));
    // A drive that forgets.
    let stored = place.at("to/Mine").join(&old).join("from/a.txt");
    let mut free = std::fs::metadata(&stored).unwrap().permissions();
    #[allow(clippy::permissions_set_readonly_false)]
    free.set_readonly(false);
    std::fs::set_permissions(&stored, free).unwrap();
    std::fs::write(&stored, "oне").unwrap();
    let bad = said(&["backup", "check", "1", &old], 3);
    assert!(bad.contains(r"a.txt: is not as it was written") && bad.contains("1 of 2 files"), "{bad}");
    said(&["backup", "pin", "1", &old], 0);
    assert!(said(&["backup", "dates", "1"], 0).contains("pinned"));
    said(&["backup", "remove", "1", &old], 0);
    assert!(!place.at("to/Mine").join(&old).exists());
    assert!(said(&["backup", "set", "1", "--every", "30", "--name", "Ours"], 0).contains("the next one at"));
    said(&["backup", "forget", "1"], 0);
    assert!(said(&["backup"], 0).starts_with("No backups yet"));
    assert!(said(&["backup", "open", "to/Mine"], 0).contains("1 date"));
    said(&["backup", "now", "9"], 1);
    said(&["backup", "fly"], 2);
    assert!(said(&["backup", "help"], 0).contains("kaeru backup restore"));
}
