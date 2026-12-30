//! The three parts together, as real programs: the command line asks, the service works, and it survives being killed.

use serde_json::Value;
use std::env::consts::EXE_SUFFIX;
use std::path::PathBuf;
use std::process::{Command, Output};
use std::time::{Duration, Instant};

struct Place {
    dir: tempfile::TempDir,
}

/// The command line. `KAERU_APP` is a folder with finished programs, for when another computer has built them.
fn kaeru() -> PathBuf {
    match std::env::var_os("KAERU_APP") {
        Some(app) => PathBuf::from(app).join(format!("bin/kaeru{EXE_SUFFIX}")),
        None => env!("CARGO_BIN_EXE_kaeru-cli").into(),
    }
}

/// The service is no part of this crate, but it is built into the folder beside it.
fn service() -> PathBuf {
    let kaeru = kaeru();
    let mut at = kaeru.as_path();
    while let Some(up) = at.parent() {
        let there = up.join(format!("kaeru-service{EXE_SUFFIX}"));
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
        std::fs::copy(service(), dir.path().join(format!("app/kaeru-service{EXE_SUFFIX}"))).unwrap();
        std::fs::copy(kaeru(), dir.path().join(format!("app/bin/kaeru{EXE_SUFFIX}"))).unwrap();
        Place { dir }
    }
    fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    fn command(&self, words: &[&str]) -> Command {
        let mut command = Command::new(self.at(&format!("app/bin/kaeru{EXE_SUFFIX}")));
        command.args(words).current_dir(self.dir.path()).env("KAERU_DATA", self.at("data"));
        command
    }
    fn kaeru(&self, words: &[&str]) -> Output {
        self.command(words).output().unwrap()
    }
    #[cfg(windows)]
    fn lines(&self, words: &[&str]) -> Vec<Value> {
        let out = self.kaeru(words);
        let text = String::from_utf8_lossy(&out.stdout);
        text.lines().map(|l| serde_json::from_str(l).unwrap_or_else(|_| panic!("{words:?}: {text}"))).collect()
    }
    #[cfg(windows)]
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
        while std::fs::remove_file(self.at(&format!("app/kaeru-service{EXE_SUFFIX}"))).is_err()
            && began.elapsed() < Duration::from_secs(10)
        {
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[cfg(windows)]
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

#[cfg(windows)]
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

#[cfg(windows)]
#[test]
fn a_copy_with_a_name_and_a_rule_for_a_drive() {
    let place = Place::new();
    std::fs::write(place.at("from/a.txt"), "one").unwrap();
    let text = |words: &[&str]| {
        let out = place.kaeru(words);
        let all = [out.stdout, out.stderr].concat();
        (out.status.code().unwrap(), String::from_utf8_lossy(&all).trim().to_string())
    };
    assert_eq!(place.kaeru(&["copy", "from/a.txt", "to", "--save", "Letters"]).status.code(), Some(0));
    assert!(text(&["saved"]).1.contains("Letters: copy"), "{:?}", text(&["saved"]));
    std::fs::write(place.at("from/a.txt"), "another").unwrap();
    // Four: something waits for an answer.
    assert_eq!(place.kaeru(&["saved", "start", "letters"]).status.code(), Some(4));
    assert_eq!(
        std::fs::read_to_string(place.at("to/a.txt")).unwrap(),
        "one",
        "it is there already, and nobody said what to do"
    );
    assert_eq!(text(&["saved", "start", "Films"]), (1, "Nothing is saved as \"Films\".".into()));
    let saved = place.lines(&["saved", "--json"]);
    assert_eq!((saved.len(), &saved[0]["away"]), (1, &serde_json::json!([])));
    assert_eq!(text(&["saved", "remove", &saved[0]["id"].to_string()]).0, 0);
    assert!(text(&["saved"]).1.starts_with("None yet"));
    // The rule is only noted in the folder of this test.
    let drive = place.dir.path().display().to_string()[..2].to_string();
    assert_eq!(text(&["rule", &drive]), (0, format!("{drive} no rule")));
    let said = text(&["rule", &drive, "--limit", "40", "--verify"]);
    assert_eq!(said, (0, format!("{drive} at most 40 MB a second, everything is read again")));
    assert!(text(&["rule", &drive, "--none"]).1.ends_with("no rule"));
    assert_eq!(text(&["rule"]).0, 2);
    // How the disks are: every one of them says something, and nothing is asked of them that needs an administrator.
    let all = place.lines(&["drives", "--json"]);
    let disks = all[0]["disks"].as_array().unwrap();
    assert!(!disks.is_empty() && disks.iter().all(|d| d["health"].is_string()), "{disks:?}");
    place.kaeru(&["quit"]);
}

#[cfg(windows)]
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

#[cfg(windows)]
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

#[cfg(windows)]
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

#[cfg(windows)]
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

/// Two services, each with notes of its own, that only listen on 127.0.0.1.
#[test]
fn two_computers_by_command() {
    let (a, b) = (Place::new(), Place::new());
    let kaeru = |place: &Place, words: &[&str]| -> (String, i32) {
        let out = place.command(words).env("KAERU_LISTEN", "127.0.0.1:0").output().unwrap();
        let text = String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr);
        (text.into_owned(), out.status.code().unwrap_or(-1))
    };
    let view = |place: &Place| -> Value { serde_json::from_str(&kaeru(place, &["sync", "--json"]).0).unwrap() };
    let until = |place: &Place, what: &str, good: &dyn Fn(&Value) -> bool| {
        let began = Instant::now();
        while !good(&view(place)) {
            assert!(began.elapsed() < Duration::from_secs(20), "{what}: {:#}", view(place));
            std::thread::sleep(Duration::from_millis(100));
        }
    };
    assert!(kaeru(&a, &["sync"]).0.contains("Switched off"));
    assert!(kaeru(&a, &["sync", "code"]).0.contains("Switch on"));
    for (place, name) in [(&a, "Desk"), (&b, "Laptop")] {
        assert_eq!(kaeru(place, &["sync", "on"]).1, 0);
        assert_eq!(kaeru(place, &["sync", "set", "--name", name]).1, 0);
    }
    until(&a, "it listens", &|v| v["listening"] == true);
    let at = view(&a)["addresses"][0].as_str().unwrap().to_string();
    let mut shows = a.command(&["sync", "code", "--json"]).stdout(std::process::Stdio::piped()).spawn().unwrap();
    until(&a, "a code", &|v| v["code"] != "");
    let code = view(&a)["code"].as_str().unwrap().to_string();
    let parts: Vec<&str> = code.split('-').collect();
    let (said, how) = kaeru(&b, &["sync", "pair", parts[0], parts[1], parts[2], &at]);
    assert!(said.contains("Connected with Desk") && how == 0, "{said}");
    assert!(shows.wait().unwrap().success());
    until(&a, "the line", &|v| v["devices"][0]["connected"] == true);

    std::fs::write(a.at("from/one.txt"), "one").unwrap();
    std::fs::write(b.at("to/two.txt"), "two").unwrap();
    let (said, how) =
        kaeru(&a, &["sync", "share", "from", "laptop", "--name", "Work", "--keep", "7", "--leave-out", "x*"]);
    assert_eq!((said.contains("Offered"), how), (true, 0), "{said}");
    until(&b, "an offer", &|v| v["offers"][0]["label"] == "Work");
    // Sent once, beside all of that. First where it goes: never into the real folder for downloads.
    for place in [&a, &b] {
        assert_eq!(kaeru(place, &["send", "set", "--inbox", "in"]).1, 1, "it is not there");
        std::fs::create_dir(place.at("in")).unwrap();
        assert_eq!(kaeru(place, &["send", "set", "--inbox", "in"]).1, 0);
        assert_eq!(view(place)["inbox_now"], place.at("in").to_string_lossy().as_ref());
    }
    let (said, how) = kaeru(&a, &["send", "from/one.txt", "--to", "laptop", "--no-wait"]);
    assert_eq!(how, 0, "{said}");
    until(&b, "something is sent", &|v| v["parcels"][0]["stage"] == "asked");
    let said = kaeru(&b, &["send"]).0;
    assert!(said.contains("one.txt from Desk, 1 file, 3 B: waits for your answer"), "{said}");
    let id = view(&b)["parcels"][0]["id"].to_string();
    let (said, how) = kaeru(&b, &["send", "take", &id]);
    assert_eq!((said.contains("there"), how), (true, 0), "{said}");
    assert_eq!(std::fs::read_to_string(b.at("in/one.txt")).unwrap(), "one");
    assert_eq!(kaeru(&a, &["send", "allow", "Laptop", "--files", "perhaps"]).1, 2);
    assert_eq!(kaeru(&a, &["send", "allow", "Laptop", "--files", "on"]).1, 0);
    let (said, how) = kaeru(&b, &["send", "to", "--to", "Desk"]);
    assert_eq!((said.contains("there"), how), (true, 0), "{said}");
    assert_eq!(std::fs::read_to_string(a.at("in/to/two.txt")).unwrap(), "two");
    assert_eq!(kaeru(&b, &["send", "nothing.txt", "--to", "Desk"]).1, 1);
    assert_eq!(kaeru(&b, &["send", "to"]).1, 2, "to whom?");
    assert_eq!(kaeru(&b, &["send", "clear"]).1, 0);
    assert!(kaeru(&b, &["send"]).0.contains("Nothing is on its way"));
    assert!(kaeru(&b, &["sync", "take", "2", "to"]).0.contains("no offer"));
    let (said, how) = kaeru(&b, &["sync", "take", "1", "to"]);
    assert_eq!((said.contains("Taken"), how), (true, 0), "{said}");
    until(&b, "the forecast", &|v| v["shares"][0]["state"] == "ready" && v["shares"][0]["left_ms"].is_i64());
    let said = kaeru(&b, &["sync"]).0;
    for words in ["3 B in 1 file to fetch", "3 B in 1 file to send", "about 1 s", "kaeru sync start 1 begins"] {
        assert!(said.contains(words), "{words}: {said}");
    }
    assert_eq!(kaeru(&b, &["sync", "start", "work"]).1, 0);
    assert_eq!(kaeru(&b, &["sync", "wait", "Work"]), ("the same everywhere\n".to_string(), 0));
    until(&a, "the same", &|v| v["shares"][0]["state"] == "same");
    assert_eq!(std::fs::read_to_string(a.at("from/two.txt")).unwrap(), "two");
    assert_eq!(std::fs::read_to_string(b.at("to/one.txt")).unwrap(), "one");
    assert_eq!(view(&a)["shares"][0]["days"], 7);
    // The service stays although nobody is connected to it, because files can change at any time.
    std::fs::write(a.at("from/three.txt"), "three").unwrap();
    let began = Instant::now();
    while std::fs::read_to_string(b.at("to/three.txt")).unwrap_or_default() != "three" {
        assert!(began.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(100));
    }
    assert!(kaeru(&a, &["sync", "problems", "1"]).0.contains("Everything works"));
    assert_eq!(kaeru(&a, &["sync", "set", "Work", "--way", "sideways"]).1, 2);
    assert_eq!(kaeru(&a, &["sync", "stop", "Work"]).1, 0);
    assert!(a.at("from/two.txt").exists() && !a.at("from/.kaeru/folder.json").exists());
    assert_eq!(kaeru(&b, &["sync", "forget", "desk"]).1, 0);
    for place in [&a, &b] {
        kaeru(place, &["quit"]);
    }
}

/// What is not there yet says so, and does nothing.
#[cfg(not(windows))]
#[test]
fn only_folders_in_step() {
    let place = Place::new();
    let said = |words: &[&str]| {
        let out = place.kaeru(words);
        (String::from_utf8_lossy(&out.stdout) + String::from_utf8_lossy(&out.stderr)).into_owned()
    };
    assert!(said(&["help"]).contains("only there on Windows") && said(&["sync", "help"]).contains("kaeru sync pair"));
    let out = place.kaeru(&["copy", "from", "to"]);
    assert_eq!(out.status.code(), Some(2));
    assert!(said(&["backup"]).contains("does not know"), "{}", said(&["backup"]));
}

/// From a new vault to a letter that another program changes, on every system.
#[test]
fn a_vault_with_real_programs() {
    let place = Place::new();
    let kaeru = |words: &[&str]| {
        let mut command = place.command(words);
        command.env("KAERU_PASSWORD", "a flat green frog").env("KAERU_NEW_PASSWORD", "a flat green frog");
        let out = command.output().unwrap();
        assert!(out.status.success(), "{words:?}: {}", String::from_utf8_lossy(&out.stderr));
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    };
    std::fs::create_dir(place.at("from/Letters")).unwrap();
    std::fs::write(place.at("from/Letters/frog.txt"), "Dear frog").unwrap();
    assert!(kaeru(&["vault", "new", "Private"]).contains("locks in"));
    assert!(kaeru(&["vault", "add", "1", "from/Letters"]).starts_with("1 file put in, 9 B."));
    assert_eq!(kaeru(&["vault", "print", "private", "Letters/frog.txt"]), "Dear frog");
    let copy = PathBuf::from(kaeru(&["vault", "lend", "1", "Letters/frog.txt"]));
    std::fs::write(&copy, "Dear green frog").unwrap();
    kaeru(&["vault", "done", "1", "Letters/frog.txt"]);
    assert!(!copy.exists());
    assert!(kaeru(&["vault", "lock"]).ends_with("is locked."));
    assert!(!place.kaeru(&["vault", "files", "1"]).status.success(), "nobody looks into a locked vault");
    // The service has nothing to do now. A new one knows the vault, and has it locked.
    kaeru(&["quit"]);
    assert!(kaeru(&["vault"]).ends_with("locked"));
    kaeru(&["vault", "unlock", "1"]);
    assert!(kaeru(&["vault", "take", "1", "Letters", "--to", "to"]).starts_with("1 file brought out"));
    assert_eq!(std::fs::read_to_string(place.at("to/Letters/frog.txt")).unwrap(), "Dear green frog");
    let again = place.command(&["vault", "take", "1", "--to", "to"]).output().unwrap();
    assert!(String::from_utf8_lossy(&again.stderr).contains("--if-exists"), "it asks what to do with a taken name");
}

/// A program with an AI in it, as Kaeru sees it: it starts `kaeru mcp` and writes lines.
struct Agent {
    child: std::process::Child,
    hears: std::sync::mpsc::Receiver<Value>,
}

impl Agent {
    fn new(place: &Place) -> Agent {
        use std::io::BufRead;
        use std::process::Stdio;
        let mut command = place.command(&["mcp"]);
        let mut child = command.stdin(Stdio::piped()).stdout(Stdio::piped()).spawn().unwrap();
        let out = std::io::BufReader::new(child.stdout.take().unwrap());
        let (tell, hears) = std::sync::mpsc::channel();
        std::thread::spawn(move || {
            for line in out.lines().map_while(Result::ok) {
                let message = serde_json::from_str(&line).unwrap_or_else(|_| panic!("this is no message: {line}"));
                let _ = tell.send(message);
            }
        });
        Agent { child, hears }
    }
    fn say(&mut self, line: &str) {
        use std::io::Write;
        writeln!(self.child.stdin.as_mut().unwrap(), "{line}").unwrap();
    }
    fn hear(&self) -> Value {
        self.hears.recv_timeout(Duration::from_secs(20)).expect("an answer")
    }
    /// In the protocol of today, in which every question says everything.
    fn ask(&mut self, id: i64, method: &str, mut params: Value) {
        params["_meta"] = serde_json::json!({
            "io.modelcontextprotocol/protocolVersion": "2026-07-28",
            "io.modelcontextprotocol/clientInfo": { "name": "Test agent", "version": "1" },
            "io.modelcontextprotocol/clientCapabilities": {},
        });
        self.say(&serde_json::json!({ "jsonrpc": "2.0", "id": id, "method": method, "params": params }).to_string());
    }
    fn tool(&mut self, id: i64, name: &str, args: Value) -> Value {
        self.ask(id, "tools/call", serde_json::json!({ "name": name, "arguments": args }));
        let came = self.hear();
        assert_eq!(came["id"], id, "{came:#}");
        came["result"]["structuredContent"].clone()
    }
}

impl Place {
    #[cfg(windows)]
    /// What the window would say. The command line says yes only for somebody at a keyboard.
    fn user(&self, what: &str, args: Value) -> Value {
        let home = link::Home::of(&self.at("data")).unwrap();
        let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().unwrap();
        runtime.block_on(async {
            let (client, _events) = link::Client::connect(&home).await.unwrap();
            client.call(what, args).await.unwrap()
        })
    }
    #[cfg(windows)]
    fn waits(&self, many: usize) -> Value {
        let began = Instant::now();
        loop {
            let view = self.user("agents", serde_json::json!({}));
            if view["requests"].as_array().unwrap().len() == many {
                return view;
            }
            assert!(began.elapsed() < Duration::from_secs(10), "{view:#}");
            std::thread::sleep(Duration::from_millis(50));
        }
    }
}

#[test]
fn an_agent_looks() {
    use serde_json::json;
    let place = Place::new();
    std::fs::write(place.at("from/a.txt"), "frog").unwrap();
    let mut agent = Agent::new(&place);
    agent.ask(1, "server/discover", json!({}));
    let found = agent.hear();
    assert_eq!(
        (&found["result"]["supportedVersions"][0], &found["result"]["resultType"]),
        (&json!("2026-07-28"), &json!("complete"))
    );
    agent.ask(2, "tools/list", json!({}));
    let tools = agent.hear();
    let names: Vec<_> =
        tools["result"]["tools"].as_array().unwrap().iter().map(|t| t["name"].as_str().unwrap()).collect();
    assert_eq!((names[0], names.contains(&"copy")), ("overview", cfg!(windows)));
    assert_eq!(agent.tool(3, "overview", json!({}))["error"], "switched_off");
    for words in [&["agents", "on"][..], &["agents", "share", "from"]] {
        assert!(place.kaeru(words).status.success());
    }
    assert!(agent.tool(4, "overview", json!({}))["folders"][0]["path"].as_str().unwrap().ends_with("from"));
    let folder = place.at("from");
    assert_eq!(agent.tool(5, "list_folder", json!({ "path": folder }))["entries"][0]["size"], 4);
    assert_eq!(agent.tool(6, "list_folder", json!({ "path": place.at("to") }))["error"], "not_allowed");
    // What is no message, no method and no tool.
    agent.say("frog");
    assert_eq!(agent.hear()["error"]["code"], -32700);
    agent.say(r#"{"jsonrpc":"2.0","id":7,"method":"tools/list"}"#);
    assert_eq!(agent.hear()["error"]["code"], -32602);
    agent.ask(8, "resources/list", json!({}));
    assert_eq!(agent.hear()["error"]["code"], -32601);
    agent.ask(9, "tools/call", json!({ "name": "clip_text", "arguments": { "id": 1 } }));
    assert_eq!(agent.hear()["error"]["code"], -32602);
    // The older protocol begins with a greeting.
    agent.say(r#"{"jsonrpc":"2.0","id":"a","method":"initialize","params":{"protocolVersion":"2025-06-18","capabilities":{},"clientInfo":{"name":"Old","version":"1"}}}"#);
    let hello = agent.hear();
    assert_eq!((&hello["id"], &hello["result"]["protocolVersion"]), (&json!("a"), &json!("2025-06-18")));
    agent.say(r#"{"jsonrpc":"2.0","method":"notifications/initialized"}"#);
    agent.say(r#"{"jsonrpc":"2.0","id":"b","method":"tools/call","params":{"name":"overview"}}"#);
    let old = agent.hear();
    assert_eq!(
        (&old["id"], &old["result"]["isError"], old["result"].get("resultType")),
        (&json!("b"), &json!(false), None)
    );
    let said = place.kaeru(&["agents"]);
    let said = String::from_utf8_lossy(&said.stdout);
    assert!(said.contains("Test agent: list_folder") || said.contains("Test agent: "), "{said}");
    assert!(said.contains("turned away") && said.contains("Old: overview"), "{said}");
    // It ends with its agent.
    drop(agent.child.stdin.take());
    let began = Instant::now();
    while agent.child.try_wait().unwrap().is_none() {
        assert!(began.elapsed() < Duration::from_secs(5), "it stays without anybody");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[cfg(windows)]
#[test]
fn an_agent_asks_for_a_copy() {
    use serde_json::json;
    let place = Place::new();
    std::fs::write(place.at("from/a.txt"), "frog").unwrap();
    for words in [&["agents", "on"][..], &["agents", "share", "from"], &["agents", "share", "to", "--may", "change"]] {
        assert!(place.kaeru(words).status.success());
    }
    let mut agent = Agent::new(&place);
    let new = json!({ "name": "copy", "arguments": { "from": [place.at("from/a.txt")], "to": place.at("to"), "key": "one" } });
    agent.ask(1, "tools/call", new.clone());
    let request = place.waits(1)["requests"][0].take();
    assert_eq!((&request["agent"], &request["title"]), (&json!("Test agent"), &json!("Copy \"a.txt\" to \"to\"")));
    // It has no keyboard, so it cannot say yes to itself.
    let id = request["id"].to_string();
    assert_eq!(place.kaeru(&["agents", "allow", &id]).status.code(), Some(2));
    assert!(!place.at("to/a.txt").exists());
    place.user("agents_answer", json!({ "id": request["id"], "yes": true }));
    let came = agent.hear()["result"]["structuredContent"].take();
    let job = came["job"]["id"].as_i64().unwrap_or_else(|| panic!("{came:#}"));
    let began = Instant::now();
    while agent.tool(2, "jobs", json!({ "id": job }))["state"] != "completed" {
        assert!(began.elapsed() < Duration::from_secs(10));
    }
    assert_eq!(std::fs::read_to_string(place.at("to/a.txt")).unwrap(), "frog");
    // The same question with the same key is answered, and nothing is done again.
    agent.ask(3, "tools/call", new);
    assert_eq!(agent.hear()["result"]["structuredContent"]["job"]["id"], job);
    // Whoever takes a question back takes the request back. So does whoever goes away.
    let other = json!({ "name": "copy", "arguments": { "from": [place.at("from/a.txt")], "to": place.at("to") } });
    agent.ask(4, "tools/call", other.clone());
    place.waits(1);
    agent.say(r#"{"jsonrpc":"2.0","method":"notifications/cancelled","params":{"requestId":4}}"#);
    place.waits(0);
    agent.ask(5, "tools/call", other);
    place.waits(1);
    drop(agent.child.stdin.take());
    place.waits(0);
}
