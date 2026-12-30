//! Backups somewhere else, as a person uses them.

mod lab;
use lab::*;
use serde_json::{Value, json};
use std::path::Path;

/// Some of everything.
fn fill(pc: &Pc) {
    pc.write("letter.txt", "Dear frog");
    pc.write("empty.txt", "");
    pc.write("photos/2026/pond.raw", noise(1, 9 << 20));
    pc.write("photos/2026/a part of it.raw", &noise(1, 9 << 20)[..5 << 20]);
    pc.write("photos/zeros.bin", vec![0; 3 << 20]);
    pc.write("Müll/漢字 🐸.txt", "names");
    pc.write(&format!("{}/deep.txt", ["a rather long name of a folder"; 9].join("/")), "deep");
    std::fs::create_dir_all(pc.at("nothing in it")).unwrap();
}

/// The one that matters most: the computer is gone, and only the place and the password are left.
#[test]
fn everything_is_lost_and_comes_back() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    fill(&pc);
    let was = pc.tree();
    let view = pc.backup(by_hand());
    assert_eq!((view["problem"].as_str(), dates(&view).len()), (Some(""), 1), "{view:#}");
    let date = &view["dates"][0];
    assert_eq!((&date["files"], &date["missed"], &date["new_files"]), (&json!(7), &json!(0), &json!(7)));
    // What is there twice went once, and zeros are small.
    let sent: u64 = pc.packs().iter().map(|p| p.1).sum();
    assert!(sent < (12 << 20), "{sent} bytes");

    // Nobody can read anything of it there.
    for (name, _) in pc.there() {
        let data = std::fs::read(pc.place.join(&name)).unwrap();
        for secret in ["Dear frog", "letter.txt", "photos", "deep.txt", PASSWORD] {
            assert!(!data.windows(secret.len()).any(|w| w == secret.as_bytes()), "{name} tells {secret}");
        }
    }
    let about = std::fs::read_to_string(pc.place.join("kaeru.json")).unwrap();
    assert!(!about.contains("work") && !about.contains("PC"), "{about}");

    // The originals and all notes are gone.
    pc.end();
    std::fs::remove_dir_all(platform::long(&pc.dir)).unwrap();
    let mut new = Pc::new(dir.path(), "New PC");
    assert!(new.open("a green frog in the Rain").unwrap_err().contains("not the password"));
    let view = new.open(PASSWORD).unwrap();
    assert_eq!((view["name"].as_str(), dates(&view).len()), (Some("work"), 1), "{view:#}");
    assert!(view["next"].is_null() && view["open"].as_i64() > Some(800));
    let date = &view["dates"][0]["date"];

    let browse = |new: &mut Pc, path: &str, search: &str| {
        let list = new.ask("offsite_browse", json!({ "id": 1, "date": date, "path": path, "search": search }));
        let names = list["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap().to_string());
        (names.collect::<Vec<_>>(), list)
    };
    assert_eq!(browse(&mut new, "", "").0, ["work"]);
    let (names, list) = browse(&mut new, "work", "");
    assert_eq!(names, ["a rather long name of a folder", "Müll", "nothing in it", "photos", "empty.txt", "letter.txt"]);
    assert_eq!((&list["entries"][3]["files"], &list["entries"][3]["size"]), (&json!(3), &json!(17 << 20)));
    assert_eq!(browse(&mut new, "", "POND").0, ["pond.raw"]);

    // One file, one folder, and then everything.
    let to = new.dir.join("back");
    let came = new.restore(date, &[r"work\letter.txt", r"work\photos\2026"], &to);
    assert_eq!((&came["done"]["files"], &came["done"]["failed"]), (&json!(3), &json!(0)), "{came:#}");
    let some = tree(&to);
    assert_eq!(some.keys().collect::<Vec<_>>(), ["2026", "2026/a part of it.raw", "2026/pond.raw", "letter.txt"]);
    assert_eq!(some["2026/pond.raw"], was["photos/2026/pond.raw"]);
    new.is_back(date, &was);

    // A second time nothing is fetched again.
    let came = new.restore(date, &[r"work\letter.txt"], &to);
    assert_eq!((&came["done"]["files"], &came["done"]["there"]), (&json!(0), &json!(1)), "{came:#}");
}

#[test]
fn only_what_is_new_goes() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    pc.write("large.bin", noise(1, 20 << 20));
    pc.write("old/moved.bin", noise(2, 5 << 20));
    pc.write("gone.txt", "gone");
    for n in 0..300 {
        pc.write(&format!("many/{n}.txt"), format!("file {n}"));
    }
    let first = pc.backup(by_hand());
    let was = pc.tree();
    assert_eq!(first["problem"], "", "{first:#}");
    assert!(first["last"]["sent"].as_u64() > Some(24 << 20));

    // Nothing is new: no date.
    let view = pc.good();
    assert_eq!(dates(&view), dates(&first));
    assert!(view["last"]["sent"] == 0 && view["done"].as_i64() > first["done"].as_i64());

    // Some bytes in the middle, a folder with another name, one file less.
    let mut large = noise(1, 20 << 20);
    large.splice(9_000_000..9_000_000, *b"a frog jumps in");
    pc.write("large.bin", &large);
    std::fs::rename(pc.at("old"), pc.at("new")).unwrap();
    std::fs::remove_file(pc.at("gone.txt")).unwrap();
    let now = pc.tree();
    let view = pc.good();
    let newest = &view["dates"][0];
    assert_eq!(dates(&view).len(), 2);
    assert_eq!((&newest["new_files"], &newest["gone"], &newest["files"]), (&json!(2), &json!(2), &json!(302)));
    let sent = view["last"]["sent"].as_u64().unwrap();
    assert!(sent < (9 << 20), "{sent} bytes for one place in a large file");

    // Both dates are whole.
    let all = dates(&view);
    pc.is_back(&all[1], &was);
    pc.is_back(&all[0], &now);

    // Every pack is what its name says, for somebody without a password as well.
    pc.ask("offsite_check", json!({ "id": 1 }));
    let came = pc.wait(1)["came"].clone();
    assert_eq!(came["done"]["lost"], 0, "{came:#}");
}

#[test]
fn old_dates_go_and_new_ones_stay_whole() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    let keep = json!({ "every": 0, "keep": { "latest": 2, "hours": 0, "days": 0, "weeks": 0, "months": 0 } });
    pc.write("stays.bin", noise(1, 3 << 20));
    pc.write("changes.bin", noise(2, 3 << 20));
    pc.backup(keep);
    pc.write("changes.bin", noise(3, 3 << 20));
    let first = dates(&pc.good()).remove(0);
    pc.ask("offsite_pin", json!({ "id": 1, "date": first, "on": true }));
    for n in 4..7 {
        pc.write("changes.bin", noise(n, 3 << 20));
        pc.good();
    }
    let view = pc.ask("offsite_view", json!({ "id": 1 }));
    let all = dates(&view);
    assert_eq!((all.len(), &all[2]), (3, &first), "two and the pinned one: {view:#}");
    let files = pc.there().iter().filter(|f| f.0.starts_with("dates/")).count();
    assert_eq!(files, 3);
    let before: u64 = pc.packs().iter().map(|p| p.1).sum();
    // The first pack has 6 MB, and stays for the half of it that is still needed. Then 3 MB for each of three dates.
    assert!((14 << 20..17 << 20).contains(&before), "{before} bytes");

    // Not pinned any more, it goes when somebody says so, with what only it needed.
    pc.ask("offsite_remove", json!({ "id": 1, "dates": [first] }));
    let after: u64 = pc.packs().iter().map(|p| p.1).sum();
    assert!(before - after > (5 << 19), "{before} and then {after}");
    let was = pc.tree();
    pc.is_back(&all[0], &was);

    // Without the newest one the next run makes a date again, although nothing has changed.
    pc.ask("offsite_remove", json!({ "id": 1, "dates": [all[0]] }));
    let view = pc.good();
    assert_eq!(dates(&view).len(), 2);
    pc.is_back(&dates(&view)[0], &was);
    assert!(pc.call("offsite_remove", json!({ "id": 1, "dates": ["2020-01-01_00-00-00"] })).is_err());
}

#[test]
fn a_place_that_is_away_is_not_an_empty_one() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    pc.write("a.txt", "one");
    let first = pc.backup(by_hand());
    let away = dir.path().join("unplugged");
    std::fs::rename(&pc.place, &away).unwrap();
    pc.write("a.txt", "two");
    let view = pc.now();
    assert!(view["problem"].as_str().unwrap().contains("not there right now"), "{view:#}");
    assert_eq!((dates(&view), &view["vain"], &view["done"]), (dates(&first), &json!(1), &first["done"]));

    // Something else is at its place, or an empty folder.
    std::fs::create_dir(&pc.place).unwrap();
    let view = pc.now();
    assert!(view["problem"].as_str().unwrap().contains("not at"), "{view:#}");
    let mut other = Pc::new(dir.path(), "Other");
    other.write("b.txt", "other");
    other.backup(by_hand());
    let before = pc.there();
    let view = pc.now();
    assert!(view["problem"].as_str().unwrap().contains("Another backup"), "{view:#}");
    assert_eq!((pc.there(), dates(&view)), (before, dates(&first)));

    std::fs::rename(&pc.place, dir.path().join("theirs")).unwrap();
    std::fs::rename(&away, &pc.place).unwrap();
    let view = pc.good();
    assert_eq!((dates(&view).len(), &view["vain"]), (2, &json!(0)));
    let was = pc.tree();
    pc.is_back(&dates(&view)[0], &was);
}

#[test]
fn a_folder_that_is_away_was_not_deleted() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    pc.write("a.txt", "one");
    let second = pc.dir.join("second");
    std::fs::create_dir(&second).unwrap();
    std::fs::write(second.join("b.txt"), "two").unwrap();
    let place = pc.place();
    let new = json!({ "sources": [pc.at(""), second], "place": place, "password": PASSWORD, "wishes": by_hand() });
    pc.ask("offsite_new", new);
    let first = pc.wait(1);
    std::fs::rename(&second, pc.dir.join("unplugged")).unwrap();
    pc.write("a.txt", "new");
    let view = pc.good();
    let newest = &view["dates"][0];
    assert_eq!((&newest["files"], &newest["older"], &newest["gone"]), (&json!(2), &json!(1), &json!(0)), "{view:#}");
    assert!(view["last"]["missed"][0][1].as_str().unwrap().contains("not there"), "{view:#}");

    // The date says from when that one is, and it comes back like all others.
    pc.ask("offsite_unlock", json!({ "id": 1, "password": PASSWORD }));
    let list = pc.ask("offsite_browse", json!({ "id": 1, "date": newest["date"], "path": "second" }));
    assert_eq!(list["entries"][0]["old"], first["dates"][0]["date"], "{list:#}");
    let to = pc.dir.join("back");
    pc.restore(&newest["date"], &[], &to);
    assert_eq!(std::fs::read_to_string(to.join("second/b.txt")).unwrap(), "two");

    // It is there again, and nothing in it has changed. The next date knows that.
    std::fs::rename(pc.dir.join("unplugged"), &second).unwrap();
    let view = pc.good();
    assert_eq!((dates(&view).len(), &view["dates"][0]["older"]), (3, &json!(0)), "{view:#}");

    // Everything is away: then there is no new date, and it is tried again.
    std::fs::rename(&second, pc.dir.join("unplugged")).unwrap();
    std::fs::rename(pc.at(""), pc.dir.join("unplugged too")).unwrap();
    let view = pc.now();
    assert!(view["problem"].as_str().unwrap().contains("not there right now"), "{view:#}");
    assert_eq!(dates(&view).len(), 3);
}

#[test]
fn what_cannot_be_read_keeps_its_old_version() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    pc.write("open.txt", "old");
    pc.write("fine.txt", "fine");
    pc.backup(by_hand());
    pc.write("open.txt", "new and longer");
    pc.write("never.txt", "never");
    // Some program holds them.
    #[cfg(windows)]
    let held = {
        use std::os::windows::fs::OpenOptionsExt;
        ["open.txt", "never.txt"].map(|n| std::fs::OpenOptions::new().read(true).share_mode(0).open(pc.at(n)).unwrap())
    };
    #[cfg(unix)]
    let rights = |mode: u32| {
        use std::os::unix::fs::PermissionsExt;
        for name in ["open.txt", "never.txt"] {
            std::fs::set_permissions(pc.at(name), PermissionsExt::from_mode(mode)).unwrap();
        }
    };
    #[cfg(unix)]
    rights(0);
    let view = {
        std::thread::sleep(std::time::Duration::from_millis(1050));
        pc.ask("offsite_now", json!({ "id": 1 }));
        pc.wait(1)
    };
    #[cfg(windows)]
    drop(held);
    #[cfg(unix)]
    for name in ["open.txt", "never.txt"] {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(pc.at(name), PermissionsExt::from_mode(0o644)).unwrap();
    }
    assert_eq!(view["last"]["missed"].as_array().unwrap().len(), 2, "{view:#}");
    // Nothing that could be read is new, so there is no other date.
    assert_eq!(dates(&view).len(), 1);
    pc.write("fine.txt", "finer");
    let view = pc.good();
    assert_eq!((&view["dates"][0]["older"], &view["dates"][0]["files"]), (&json!(0), &json!(3)));
    let was = pc.tree();
    pc.is_back(&dates(&view)[0], &was);
}

#[test]
fn something_is_missing_at_the_place() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    pc.write("a.bin", noise(1, 6 << 20));
    pc.write("b.txt", "b");
    let first = pc.backup(by_hand());
    let was = pc.tree();
    let mut packs = pc.packs();
    packs.sort_by_key(|p| p.1);
    // The large one is damaged by one bit, and the size is the same.
    let large = pc.place.join(&packs.last().unwrap().0);
    let mut data = std::fs::read(&large).unwrap();
    data[1_000_000] ^= 1;
    std::fs::write(&large, data).unwrap();

    // Whoever wants to bring it back gets what is good, and hears of the rest.
    pc.ask("offsite_unlock", json!({ "id": 1, "password": PASSWORD }));
    let to = pc.dir.join("back");
    let came = pc.restore(&first["dates"][0]["date"], &[r"work\a.bin"], &to);
    assert_eq!((&came["done"]["failed"], &came["done"]["files"]), (&json!(1), &json!(0)), "{came:#}");
    assert!(came["done"]["named"][0][1].as_str().unwrap().contains("damaged"), "{came:#}");
    assert_eq!(tree(&to), Tree::new(), "nothing half is left");

    pc.ask("offsite_check", json!({ "id": 1 }));
    let view = pc.wait(1);
    assert_eq!(view["came"]["done"]["lost"], 1, "{view:#}");
    assert_eq!(view["dates"][0]["broken"], true);
    // What is still here goes again, and the new date is whole.
    let view = pc.good();
    assert_eq!((&view["dates"][0]["broken"], &view["dates"][1]["broken"]), (&json!(false), &json!(true)));
    pc.is_back(&dates(&view)[0], &was);

    // The key is gone there. This computer has it as well.
    std::fs::remove_file(pc.place.join("key.age")).unwrap();
    pc.good();
    assert!(pc.place.join("key.age").is_file());
}

#[test]
fn a_date_that_somebody_else_has_made_is_not_taken() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    pc.write("a.txt", "one");
    let view = pc.backup(by_hand());
    let date = dates(&view)[0].as_str().unwrap().to_string();
    // The owner of the place knows the public key, so they can seal whatever they like.
    let about: Value = serde_json::from_slice(&std::fs::read(pc.place.join("kaeru.json")).unwrap()).unwrap();
    let head = json!({
        "format": 1, "backup": about["backup"], "date": date, "made": 5, "computer": "PC", "name": "work", "sources": [],
        "files": 1, "bytes": 1, "new_files": 0, "new_bytes": 0, "gone": 0, "missed": 0, "older": 0, "size": 0,
        "sum": blake3::hash(b"").to_string(), "parts": []
    });
    let lock = offsite::seal::Lock::read(about["public"].as_str().unwrap()).unwrap();
    let file = pc.place.join(format!("dates/{date}.age"));
    let real = std::fs::read(&file).unwrap();
    for text in [head.to_string().into_bytes(), offsite::seal::Marker([0; 32]).mark(head.to_string().as_bytes())] {
        std::fs::write(&file, lock.seal(&text).unwrap()).unwrap();
        pc.ask("offsite_unlock", json!({ "id": 1, "password": PASSWORD }));
        let answer = pc.call("offsite_browse", json!({ "id": 1, "date": date }));
        assert!(answer.as_ref().is_err_and(|e| e.contains("not written by this backup")), "{answer:?}");
    }
    // One real date in the place of another one.
    pc.write("a.txt", "two");
    std::fs::write(&file, &real).unwrap();
    let second = dates(&pc.good())[0].as_str().unwrap().to_string();
    std::fs::write(pc.place.join(format!("dates/{second}.age")), &real).unwrap();
    let answer = pc.call("offsite_browse", json!({ "id": 1, "date": second }));
    assert!(answer.as_ref().is_err_and(|e| e.contains(&date)), "{answer:?}");
}

#[test]
fn another_computer_goes_on_with_it() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    fill(&pc);
    let first =
        pc.backup(json!({ "every": 0, "keep": { "latest": 1, "hours": 0, "days": 0, "weeks": 0, "months": 0 } }));
    let was = pc.tree();

    // The files are brought to the new computer, and it goes on from there.
    let mut new = Pc::new(dir.path(), "New");
    new.open(PASSWORD).unwrap();
    assert!(new.call("offsite_now", json!({ "id": 1 })).unwrap_err().contains("only opened"));
    let to = new.dir.clone();
    new.restore(&dates(&first)[0], &[], &to);
    assert_eq!(new.tree(), was);
    let sources = [new.at("")];
    new.ask("offsite_go_on", json!({ "id": 1, "sources": sources }));
    let view = new.wait(1);
    assert_eq!(
        (view["sources"][0]["name"].as_str(), &view["came"]["problem"]),
        (Some("work"), &Value::Null),
        "{view:#}"
    );
    new.ask("offsite_set", json!({ "id": 1, "wishes": { "every": 0, "keep": { "latest": 1, "hours": 0, "days": 0, "weeks": 0, "months": 0 } } }));
    let view = new.good();
    assert!(view["last"]["sent"] == 0 && dates(&view).len() == 1, "nothing goes twice: {view:#}");

    // It writes a date, and the first computer does not know it. So that one removes nothing.
    new.write("new.txt", "new");
    let view = new.good();
    assert_eq!(dates(&view).len(), 1, "{view:#}");
    pc.write("mine.txt", "mine");
    let view = pc.good();
    assert!(view["last"]["note"].as_str().unwrap().contains("Another computer"), "{view:#}");
    let files = pc.there().iter().filter(|f| f.0.starts_with("dates/")).count();
    assert_eq!(files, 2);
    let mine = pc.tree();
    pc.is_back(&dates(&view)[0], &mine);
    assert!(
        pc.call("offsite_remove", json!({ "id": 1, "dates": dates(&view) })).unwrap_err().contains("Another computer")
    );
    let theirs = new.tree();
    let view = new.ask("offsite_view", json!({ "id": 1 }));
    new.is_back(&dates(&view)[0], &theirs);
}

#[test]
fn back_to_where_it_was() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    for name in ["same.txt", "changed.txt", "gone/lost.txt"] {
        pc.write(name, "as it was");
    }
    let date = dates(&pc.backup(by_hand())).remove(0);
    let was = pc.tree();
    pc.write("changed.txt", "newer");
    pc.write("not in it.txt", "new");
    std::fs::remove_dir_all(pc.at("gone")).unwrap();
    let args = |how: &str| json!({ "id": 1, "date": date, "original": true, "if_there": how });
    assert!(pc.call("offsite_restore", args("both")).unwrap_err().contains("locked"));
    pc.ask("offsite_unlock", json!({ "id": 1, "password": PASSWORD }));

    // First only what it would do.
    let mut look = args("both");
    look["look"] = true.into();
    pc.ask("offsite_restore", look);
    let came = pc.wait(1)["came"].clone();
    let plan = &came["done"];
    assert_eq!(
        (&came["what"], &plan["files"], &plan["there"], &plan["other"]),
        (&json!("plan"), &json!(3), &json!(1), &json!(1))
    );
    assert!(plan["fetch"].as_u64() > Some(0) && !pc.at("gone").exists());

    let mut restore = |how: &str| {
        pc.ask("offsite_restore", args(how));
        (pc.wait(1)["came"]["done"].clone(), pc.tree())
    };
    let (done, now) = restore("skip");
    assert_eq!((&done["files"], &done["skipped"], &done["there"]), (&json!(1), &json!(1), &json!(1)), "{done:#}");
    assert_eq!((&now["changed.txt"].0[..], &now["gone/lost.txt"]), ("newer", &was["gone/lost.txt"]));
    let (_, now) = restore("both");
    let beside = format!("changed ({}).txt", date.as_str().unwrap());
    assert_eq!((&now["changed.txt"].0[..], &now[&beside]), ("newer", &was["changed.txt"]));
    let (_, now) = restore("replace");
    assert_eq!((&now["changed.txt"], &now["not in it.txt"].0[..]), (&was["changed.txt"], "new"));
    // Not into the backup itself, and not without saying where.
    let into = pc.place.join("x");
    assert!(pc.call("offsite_restore", json!({ "id": 1, "date": date, "to": into })).is_err());
    assert!(pc.call("offsite_restore", json!({ "id": 1, "date": date })).is_err());
}

#[test]
fn passwords_and_the_recovery_key() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    pc.write("a.txt", "one");
    let was = pc.tree();
    let place = pc.place();
    let short = json!({ "sources": [pc.at("")], "place": place, "password": "short" });
    assert!(pc.call("offsite_new", short).unwrap_err().contains("8 letters") && !pc.place.exists());
    let date = dates(&pc.backup(by_hand())).remove(0);
    assert!(pc.call("offsite_browse", json!({ "id": 1, "date": date })).unwrap_err().contains("locked"));
    let new = "another frog, and a blue one";
    assert!(pc.call("offsite_password", json!({ "id": 1, "old": "a wrong frog", "new": new })).is_err());
    let kept = pc.dir.clone();
    assert!(pc.call("offsite_key", json!({ "id": 1, "password": "a wrong frog", "to": kept })).is_err());
    let answer = pc.ask("offsite_key", json!({ "id": 1, "password": PASSWORD, "to": kept }));
    pc.ask("offsite_password", json!({ "id": 1, "old": PASSWORD, "new": new }));
    pc.ask("offsite_lock", json!({ "id": 1 }));
    assert!(pc.call("offsite_unlock", json!({ "id": 1, "password": PASSWORD })).is_err());
    pc.ask("offsite_unlock", json!({ "id": 1, "password": new }));

    // The page for the safe opens it without any password, even when the sealed key is gone.
    let page = std::fs::read_to_string(answer["file"].as_str().unwrap()).unwrap();
    let key = page.lines().find(|l| l.starts_with("AGE-SECRET-KEY-")).unwrap();
    std::fs::remove_file(pc.place.join("key.age")).unwrap();
    let mut other = Pc::new(dir.path(), "Other");
    let view = other.open(key).unwrap();
    let to = other.dir.join("back");
    other.restore(&dates(&view)[0], &[], &to);
    assert_eq!(tree(&to.join("work")), was);

    // Nothing of it is in the notes of the computer that only writes.
    pc.end();
    for entry in std::fs::read_dir(pc.dir.join("notes")).unwrap() {
        let data = std::fs::read(entry.unwrap().path()).unwrap();
        for secret in [PASSWORD, new, &key[..40]] {
            assert!(!data.windows(secret.len()).any(|w| w == secret.as_bytes()));
        }
    }
}

#[test]
fn what_makes_no_sense_is_refused() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    pc.write("a.txt", "one");
    let new = |sources: Vec<&Path>, place: &Path| json!({ "sources": sources, "place": { "kind": "folder", "path": place }, "password": PASSWORD, "wishes": by_hand() });
    let (work, far) = (pc.at(""), pc.place.clone());
    for (sources, place, why) in [
        (vec![], far.as_path(), "what to back up"),
        (vec![work.as_path()], &work.join("in it"), "inside of"),
        (vec![work.as_path()], work.parent().unwrap(), "in the backup itself"),
        (vec![&work.join("no such folder")], &far, "not there"),
        (vec![work.as_path(), &work.join("a.txt")], &far, "already"),
        (vec![work.as_path()], &dir.path().join("no/such/way"), "not there right now"),
        (vec![work.as_path()], Path::new("somewhere"), "whole path"),
    ] {
        let answer = pc.call("offsite_new", new(sources, place));
        assert!(answer.as_ref().is_err_and(|e| e.contains(why)), "{why}: {answer:?}");
    }
    assert_eq!(pc.ask("offsite", json!({})), json!([]));
    let place = pc.place();
    assert!(pc.call("offsite_open", json!({ "place": place, "password": PASSWORD })).is_err());
    let tried = pc.ask("offsite_try", json!({ "place": place }));
    assert_eq!((&tried["found"], &tried["known"]), (&json!(false), &Value::Null));
    assert!(pc.there().is_empty() && std::fs::read_dir(&pc.place).unwrap().count() == 0);

    pc.backup(by_hand());
    assert_eq!(pc.ask("offsite_try", json!({ "place": place }))["known"], 1);
    assert!(pc.call("offsite_new", new(vec![&work], &far)).unwrap_err().contains("already"));
    assert!(pc.open(PASSWORD).unwrap_err().contains("in the list already"));
    assert!(pc.call("offsite_set", json!({ "id": 1, "place": { "kind": "folder", "path": dir.path() } })).is_err());
    assert!(pc.call("offsite_dance", json!({})).is_err());

    // It moved, and is the same.
    let moved = dir.path().join("moved");
    std::fs::rename(&pc.place, &moved).unwrap();
    pc.place = moved;
    let place = pc.place();
    pc.ask("offsite_set", json!({ "id": 1, "place": place, "name": "Other name" }));
    pc.write("a.txt", "two");
    let view = pc.good();
    assert_eq!((view["name"].as_str(), dates(&view).len()), (Some("Other name"), 2));
    // Forgotten here, it stays there.
    pc.ask("offsite_forget", json!({ "id": 1 }));
    assert!(pc.ask("offsite", json!({})) == json!([]) && pc.there().len() > 3);
}

#[test]
fn how_much_and_how_long() {
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "PC");
    pc.write("a.bin", noise(1, 5 << 20));
    pc.write("b.tmp", "left out");
    let (sources, place) = ([pc.at("")], pc.place());
    pc.ask("offsite_estimate", json!({ "sources": sources, "place": place, "wishes": { "limit": 8 } }));
    let view = loop {
        let view = pc.ask("offsite_estimate_view", json!({}));
        if view["ready"] == true {
            break view;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    };
    assert_eq!(
        (&view["files"], &view["bytes"], &view["problem"]),
        (&json!(1), &json!(5 << 20), &Value::Null),
        "{view:#}"
    );
    // Eight megabits are a megabyte in a second.
    assert_eq!((&view["speed"], view["time"].as_i64()), (&json!(1_000_000), Some(5242)), "{view:#}");
    assert_eq!(pc.there(), []);
}

/// A server is not whole without them.
#[cfg(unix)]
#[test]
fn links_and_who_may_read_it_come_back() {
    use std::os::unix::fs::{PermissionsExt, symlink};
    let dir = tempfile::tempdir().unwrap();
    let mut pc = Pc::new(dir.path(), "Server");
    let may = |at: &Path, mode: u32| std::fs::set_permissions(at, PermissionsExt::from_mode(mode)).unwrap();
    let mode = |at: &Path| std::fs::symlink_metadata(at).unwrap().permissions().mode() & 0o7777;
    pc.write("run.sh", "#!/bin/sh");
    pc.write("closed/key.pem", "secret");
    pc.write("other/a.txt", "a");
    may(&pc.at("run.sh"), 0o755);
    may(&pc.at("closed/key.pem"), 0o400);
    may(&pc.at("closed"), 0o500);
    symlink("other", pc.at("folder link")).unwrap();
    symlink("/nowhere/at all", pc.at("leads nowhere")).unwrap();
    let first = pc.backup(by_hand());
    assert_eq!((&first["problem"], &first["dates"][0]["files"]), (&json!(""), &json!(5)), "{first:#}");
    std::fs::remove_file(pc.at("folder link")).unwrap();
    symlink("closed", pc.at("folder link")).unwrap();
    let second = pc.good();
    assert_eq!(second["dates"][0]["new_files"], 1);
    assert_eq!(dates(&pc.good()).len(), 2, "nothing is new");

    pc.ask("offsite_unlock", json!({ "id": 1, "password": PASSWORD }));
    let to = dir.path().join("back");
    for (date, leads) in [(&dates(&second)[1], "other"), (&dates(&second)[0], "closed")] {
        let to = to.join(leads);
        let came = pc.restore(date, &[], &to);
        assert_eq!((&came["done"]["files"], &came["done"]["failed"]), (&json!(5), &json!(0)), "{came:#}");
        let at = |name: &str| to.join("work").join(name);
        assert_eq!(std::fs::read_link(at("folder link")).unwrap(), Path::new(leads));
        assert_eq!(std::fs::read_link(at("leads nowhere")).unwrap(), Path::new("/nowhere/at all"));
        assert_eq!([mode(&at("run.sh")), mode(&at("closed")), mode(&at("closed/key.pem"))], [0o755, 0o500, 0o400]);
        // Once more: everything is there already.
        assert_eq!(pc.restore(date, &[], &to)["done"]["there"], 5);
        may(&at("closed"), 0o700);
    }
    may(&pc.at("closed"), 0o700);
}
