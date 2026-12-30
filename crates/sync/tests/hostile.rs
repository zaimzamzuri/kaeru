//! A computer that was let in, and then means no good: it speaks the same language, but says what Kaeru never would.

mod lab;

use lab::Pc;
use serde_json::{Value, json};
use std::time::{Duration, Instant};
use sync::greet;
use sync::key::Identity;
use sync::line::{Receiver, Sender};
use sync::words::{Listed, Say, Stage, Want, Word};

const ID: &str = "0123456789abcdef0123456789abcdef";

struct Foe {
    say: Sender,
    hear: Receiver,
}

impl Foe {
    fn new(pc: &Pc) -> Foe {
        let code = pc.call("pair_show", json!({}));
        let at = greet::places(code["addresses"][0].as_str().unwrap()).unwrap()[0];
        let me = Identity::new().unwrap();
        let (key, _) = greet::pair(&at, &me, code["code"].as_str().unwrap(), "Foe").unwrap();
        let (mut say, hear) = greet::call(&at, &me, &key).unwrap();
        hear.lost_after(std::time::Duration::from_secs(15)).unwrap();
        say.send(&Word::Hello { name: "Foe".into(), version: "0".into(), run: 7, port: 1, clips: false }, &[]).unwrap();
        let mut foe = Foe { say, hear };
        foe.until(|w| matches!(w, Word::Folders { .. }).then_some(()));
        foe
    }
    fn say(&mut self, id: &str, say: Say) {
        self.say.send(&Word::Parcel { id: id.into(), say }, &[]).unwrap();
    }
    fn until<T>(&mut self, good: impl Fn(&Word) -> Option<T>) -> T {
        loop {
            if let Some(out) = good(&self.hear.hear().unwrap().0) {
                return out;
            }
        }
    }
    fn stage(&mut self) -> Stage {
        self.until(|w| match w {
            Word::Parcel { say: Say::At { stage, .. }, .. } => Some(*stage),
            _ => None,
        })
    }
    /// What it gets when it asks for something.
    fn ask(&mut self, want: Want) -> Result<Vec<u8>, String> {
        self.say.send(&Word::Ask { id: 5, want }, &[]).unwrap();
        loop {
            match self.hear.hear().unwrap() {
                (Word::Here { id: 5 }, data) => return Ok(data),
                (Word::Sorry { id: 5, why }, _) => return Err(why),
                _ => {}
            }
        }
    }
}

fn file(n: i64, path: &str) -> Listed {
    Listed { n, path: path.into(), size: 4, modified: 132_000_000_000_000_000, ..Listed::default() }
}

/// Offers something, and gives this list when it is asked for it.
fn offer(pc: &Pc, list: &[Listed]) -> Value {
    let mut foe = Foe::new(pc);
    foe.say(ID, Say::Offer { label: "Gift".into(), files: 1, bytes: 4 });
    assert_eq!(foe.stage(), Stage::Asked);
    let id = pc.view()["parcels"][0]["id"].clone();
    pc.call("send_take", json!({ "id": id, "to": pc.files() }));
    let mut asked = 0;
    let end = loop {
        let Ok((word, _)) = foe.hear.hear() else { break Value::Null };
        match word {
            Word::Ask { id, want: Want::List { after, .. } } => {
                asked += 1;
                let some: &[Listed] = if after == 0 { list } else { &[] };
                foe.say.send(&Word::Here { id }, &serde_json::to_vec(some).unwrap()).unwrap();
            }
            Word::Ask { id, want: Want::Piece { size, .. } } => {
                foe.say.send(&Word::Here { id }, &vec![b'x'; size as usize]).unwrap();
            }
            Word::Parcel { say: Say::At { stage, .. }, .. } if stage.is_over() => {
                break pc.view()["parcels"][0].clone();
            }
            // It is refused as a whole, and tried again later.
            _ if !pc.view()["parcels"][0]["why"].as_str().unwrap_or("").is_empty() => {
                break pc.view()["parcels"][0].clone();
            }
            _ => {}
        }
    };
    assert!(asked > 0);
    pc.call("device_forget", json!({ "id": pc.view()["devices"][0]["id"] }));
    end
}

#[test]
fn nothing_leads_out_of_the_folder() {
    let dir = tempfile::tempdir().unwrap();
    let pc = Pc::new(dir.path(), "Desk");
    std::fs::create_dir(pc.at("there")).unwrap();
    let before = std::fs::read_dir(dir.path()).unwrap().count();
    let bad = [
        r"..\evil.txt",
        r"a\..\..\evil.txt",
        r"C:\evil.txt",
        r"\\server\share\evil.txt",
        r"\evil.txt",
        "/evil.txt",
        "a/../../evil.txt",
        r"a\.kaeru\evil.txt",
        ".kaeru",
        "con",
        "nul.txt",
        "a.txt:stream",
        "",
        ".",
        "..",
        "a.",
        "a\0b",
    ];
    let mut list: Vec<Listed> = bad.iter().zip(1..).map(|(p, n)| file(n, p)).collect();
    list.push(file(100, r"there\good.txt"));
    let end = offer(&pc, &list);
    assert_eq!(
        (&end["stage"], &end["missed"], &end["here_files"]),
        (&json!("done"), &json!(bad.len()), &json!(1)),
        "{end}"
    );
    // A folder that is there already is not used either: what comes gets one of its own.
    assert_eq!(pc.tree().keys().cloned().collect::<Vec<_>>(), ["there", "there (2)", r"there (2)\good.txt"]);
    assert_eq!(std::fs::read_dir(dir.path()).unwrap().count(), before);
    assert!(
        std::fs::read_dir(&pc.dir)
            .unwrap()
            .all(|e| ["files", "notes"].contains(&&*e.unwrap().file_name().to_string_lossy()))
    );
}

#[test]
fn numbers_that_cannot_be_right() {
    let dir = tempfile::tempdir().unwrap();
    let pc = Pc::new(dir.path(), "Desk");
    for list in [
        vec![file(5, "a"), file(5, "b")],
        vec![file(-1, "a")],
        vec![Listed { size: u64::MAX, ..file(1, "a") }],
        vec![Listed { modified: u64::MAX, ..file(1, "a") }],
        // More than any drive holds.
        vec![Listed { size: 1 << 42, ..file(1, "a") }, Listed { size: 1 << 42, ..file(2, "b") }],
    ] {
        let end = offer(&pc, &list);
        assert!(!end["why"].as_str().unwrap().is_empty() && end["here_files"] == 0, "{list:?}: {end}");
        // Whoever still worked on it cleans up when it ends.
        let until = Instant::now() + Duration::from_secs(5);
        while !pc.tree().is_empty() {
            assert!(Instant::now() < until, "{:?}", pc.tree());
            std::thread::sleep(Duration::from_millis(5));
        }
    }
}

#[test]
fn nobody_can_ask_for_more_than_was_sent() {
    let dir = tempfile::tempdir().unwrap();
    let (pc, other) = (Pc::new(dir.path(), "Desk"), Pc::new(dir.path(), "Laptop"));
    let laptop = pc.pair(&other);
    pc.write("a.txt", "secret");
    pc.call("send_new", json!({ "device": laptop, "paths": [pc.at("a.txt")] }));
    other.wait("asked", |v| v["parcels"][0]["stage"] == "asked");
    // Its name between the two computers, which nobody else ever hears.
    let db = rusqlite::Connection::open(pc.dir.join("notes").join("sync.db")).unwrap();
    let id: String = db.query_row("SELECT id FROM parcel", [], |r| r.get(0)).unwrap();
    let mut foe = Foe::new(&pc);
    let part = |parcel: &str, n, at, size| Want::Piece { parcel: parcel.into(), n, at, size };
    assert!(foe.ask(Want::List { parcel: id.clone(), after: 0 }).is_err(), "it was sent to somebody else");
    assert!(foe.ask(part(&id, 1, 0, 6)).is_err());
    // Something that was really sent to it: only that, and only as much as there is.
    let to = pc.view()["devices"][1]["id"].clone();
    pc.call("send_new", json!({ "device": to, "paths": [pc.at("a.txt")] }));
    let id = foe.until(|w| match w {
        Word::Parcel { id, say: Say::Offer { .. } } => Some(id.clone()),
        _ => None,
    });
    assert_eq!(foe.ask(part(&id, 1, 0, 6)).unwrap(), b"secret");
    for (n, at, size) in [(2, 0, 1), (1, 0, 7), (1, u64::MAX, 1), (1, 6, 1), (0, 0, 0), (-1, 0, 1), (1, 0, u32::MAX)] {
        assert!(foe.ask(part(&id, n, at, size)).is_err(), "{n} {at} {size}");
    }
    foe.say(&id, Say::At { stage: Stage::Done, files: 1, bytes: 6, missed: 0 });
    pc.wait("it is over", |v| v["parcels"][0]["stage"] == "done");
    assert!(foe.ask(part(&id, 1, 0, 6)).is_err(), "after the end there is nothing more");
    // Odd words change nothing, and too many offers are turned down.
    foe.say("../../x", Say::Offer { label: "x".into(), files: 1, bytes: 1 });
    foe.say(&id, Say::At { stage: Stage::Going, files: u64::MAX, bytes: u64::MAX, missed: u64::MAX });
    let mut turned_down = 0;
    for n in 0..130 {
        foe.say(&format!("{n:032x}"), Say::Offer { label: "x\n\u{202e}y".into(), files: 1, bytes: 1 });
        turned_down += u32::from(foe.stage() == Stage::Refused);
    }
    assert_eq!(turned_down, 30);
    assert_eq!(pc.view()["parcels"][0]["label"], "x y");
}
