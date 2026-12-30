//! What was copied on one computer, in the clipboard of another. No real clipboard has anything to do with this.

mod lab;

use lab::Pc;
use serde_json::{Value, json};

fn waiting(v: &Value) -> usize {
    v["clips"].as_array().unwrap().len()
}

#[test]
fn from_one_clipboard_to_another() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (Pc::new(dir.path(), "Desk"), Pc::new(dir.path(), "Laptop"));
    let to = a.pair(&b);
    let from = b.device(&a);
    a.board.copy("Grüße 🐸");
    // By hand: it waits there for a click, and only then it is in the clipboard.
    a.call("send_clip", json!({ "device": to }));
    let view = b.wait("it came", |v| waiting(v) == 1);
    let clip = &view["clips"][0];
    assert_eq!((&clip["kind"], &clip["name"]), (&json!("text"), &json!("Desk")));
    assert!(!view.to_string().contains("Grüße"), "the text is told to everybody");
    assert_eq!(b.call("send_clip_look", json!({ "id": clip["id"] }))["text"], "Grüße 🐸");
    assert_eq!(b.board.text(), "");
    b.call("send_clip_take", json!({ "id": clip["id"] }));
    assert_eq!((b.board.text(), waiting(&b.view())), ("Grüße 🐸".into(), 0));
    assert!(b.try_call("send_clip_take", json!({ "id": clip["id"] })).is_err());
    // Not too many of them, and all can be thrown away.
    for n in 0..13 {
        a.board.copy(&format!("number {n}"));
        a.call("send_clip", json!({ "device": to }));
    }
    let last = |v: &Value| b.call("send_clip_look", json!({ "id": v["clips"][0]["id"] }))["text"] == "number 12";
    let view = b.wait("the last one", |v| waiting(v) > 0 && last(v));
    assert_eq!(waiting(&view), 10);
    b.call("send_clip_drop", json!({ "id": null }));
    assert_eq!((waiting(&b.view()), b.board.text()), (0, "Grüße 🐸".into()));
    // Files that were copied go as files.
    a.write("a.txt", "one");
    *a.board.files.lock().unwrap() = vec![a.at("a.txt")];
    a.call("send_clip", json!({ "device": to }));
    b.wait("the file", |v| v["parcels"][0]["label"] == "a.txt" && v["parcels"][0]["stage"] == "asked");
    // Whoever is not there gets nothing.
    b.call("device_set", json!({ "id": from, "paused": true }));
    a.wait("alone", |v| v["devices"][0]["connected"] == false);
    a.board.files.lock().unwrap().clear();
    assert!(a.try_call("send_clip", json!({ "device": to })).unwrap_err().contains("not connected"));
}

#[test]
fn by_itself_only_where_it_is_wanted() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b, c) = (Pc::new(dir.path(), "A"), Pc::new(dir.path(), "B"), Pc::new(dir.path(), "C"));
    let (to_b, _) = (a.pair(&b), a.pair(&c));
    a.board.copy("nobody asked");
    assert!(!a.board.listens(), "it listens although nobody wants it");
    a.call("device_set", json!({ "id": to_b, "clips_out": true }));
    a.wait("it listens", |_| a.board.listens());
    // It arrives, but nothing changes there without a click. Of several only the newest waits.
    a.board.copy("one");
    b.wait("one", |v| waiting(v) == 1);
    a.board.copy("two");
    let look = |v: &Value| b.call("send_clip_look", json!({ "id": v["clips"][0]["id"] }))["text"].clone();
    let view = b.wait("two", |v| waiting(v) > 0 && look(v) == "two");
    assert_eq!((waiting(&view), b.board.text(), waiting(&c.view())), (1, String::new(), 0));
    // In both directions and without a click: it still goes only once.
    let from = b.device(&a);
    b.call("device_set", json!({ "id": from, "clips_in": true, "clips_out": true }));
    a.call("device_set", json!({ "id": to_b, "clips_in": true }));
    b.wait("it listens", |_| b.board.listens());
    a.board.copy("three");
    b.wait("three", |_| b.board.text() == "three");
    b.board.copy("four");
    a.wait("four", |_| a.board.text() == "four");
    std::thread::sleep(std::time::Duration::from_millis(500));
    assert_eq!((a.board.took.lock().unwrap().len(), b.board.took.lock().unwrap().len()), (1, 1), "it goes in circles");
    // Switched off, nothing listens any more.
    a.call("sync_set", json!({ "on": false }));
    a.wait("nobody listens", |_| !a.board.listens());
    b.call("device_forget", json!({ "id": from }));
    b.wait("nobody listens", |_| !b.board.listens());
}

#[test]
fn to_a_computer_without_a_clipboard() {
    let dir = tempfile::tempdir().unwrap();
    let (a, b) = (Pc::new(dir.path(), "Desk"), Pc::new(dir.path(), "Server"));
    let to = a.pair(&b);
    a.board.copy("Grüße");
    assert!(a.try_call("send_clip", json!({ "device": to })).unwrap_err().contains("Server has no clipboard"));
    // Files that were copied still arrive.
    a.write("a.txt", "one");
    *a.board.files.lock().unwrap() = vec![a.at("a.txt")];
    a.call("send_clip", json!({ "device": to }));
    b.wait("the file", |v| v["parcels"][0]["label"] == "a.txt");
    assert!(b.try_call("send_clip", json!({ "device": b.device(&a) })).is_err());
}
