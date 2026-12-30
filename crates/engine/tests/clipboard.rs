//! The clipboard history, tried with a clipboard of its own. The one of the person at this computer is never read or changed.
#![cfg(windows)]

mod common;

use common::Place;
use engine::Engine;
use serde_json::{Value, json};
use std::io::Write;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

#[test]
fn what_was_copied_is_kept_and_comes_back() {
    let me = std::env::current_exe().unwrap();
    assert_eq!(platform::lab::run_apart(&me, "inside --exact --ignored --nocapture").unwrap(), 0);
}

/// Another program that copies things: every line is done as soon as it comes.
struct Other(Child, ChildStdin);
impl Other {
    fn new() -> Other {
        let mut command = Command::new("powershell");
        command.args(["-NoProfile", "-STA", "-Command", "-"]).stdin(Stdio::piped()).stdout(Stdio::null());
        let mut child = command.spawn().unwrap();
        let input = child.stdin.take().unwrap();
        let mut other = Other(child, input);
        other.says("Add-Type -AssemblyName System.Windows.Forms, System.Drawing; $c = [Windows.Forms.Clipboard]");
        other
    }
    fn says(&mut self, line: &str) {
        // As numbers, because PowerShell reads other letters in another way than they are written.
        let numbers: Vec<String> = line.encode_utf16().map(|c| c.to_string()).collect();
        writeln!(self.1, ". ([ScriptBlock]::Create(-join [char[]]({})))", numbers.join(",")).unwrap();
        self.1.flush().unwrap();
    }
    /// Waits until everything so far has happened, however busy the computer is.
    fn done(&mut self, place: &Place) {
        let mark = place.at("done");
        self.says(&format!("[IO.File]::WriteAllText('{}', '')", mark.display()));
        let began = Instant::now();
        while std::fs::remove_file(&mark).is_err() {
            assert!(began.elapsed() < Duration::from_secs(30), "the other program does nothing");
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
impl Drop for Other {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Copies something as a password manager does.
fn other_mark(other: &mut Other, text: &str) {
    other.says(&format!(
        "$d = New-Object Windows.Forms.DataObject; $d.SetText('{text}'); $d.SetData('Clipboard Viewer Ignore', (New-Object IO.MemoryStream(,[byte[]](0,0,0,0)))); $c::SetDataObject($d, $true)"
    ));
}

fn list(engine: &Arc<Engine>, args: Value) -> Value {
    engine.call("clips", &args).unwrap()
}

/// Waits until the newest entry is what is wanted.
fn until(engine: &Arc<Engine>, what: &str, right: impl Fn(&Value) -> bool) -> Value {
    let began = Instant::now();
    loop {
        let all = list(engine, json!({}));
        if right(&all["clips"][0]) {
            return all;
        }
        assert!(began.elapsed() < Duration::from_secs(20), "{what}: {all:#}");
        std::thread::sleep(Duration::from_millis(20));
    }
}

#[test]
#[ignore = "started by the test above, in a place with a clipboard of its own"]
fn inside() {
    assert!(platform::lab::has_own_clipboard(), "this would be the clipboard of the user");
    let place = Place::new();
    let engine = place.engine();
    let hear = engine.listen();
    let mut other = Other::new();
    let turn = |wish: Value| engine.call("set", &json!({ "clipboard": wish })).unwrap();

    // Nothing is kept before somebody wants it, and nothing is written.
    other.says("$c::SetText('before')");
    other.done(&place);
    std::thread::sleep(Duration::from_millis(300));
    assert!(!place.at("data/clips").exists());
    turn(json!({ "on": true }));

    other.says("$c::SetText('Grüße aus Kuala Lumpur 🐸')");
    let all = until(&engine, "a text", |c| c["text"] == "Grüße aus Kuala Lumpur 🐸");
    assert_eq!((all["all"].as_u64(), all["clips"][0]["program"].as_str()), (Some(1), Some("powershell.exe")));
    other.says("$c::SetText('https://zaimzamzuri.my/')");
    until(&engine, "a link", |c| c["kind"] == "link");
    // The same once more is not a second entry, but comes to the top.
    other.says("$c::SetText('Grüße aus Kuala Lumpur 🐸')");
    let all = until(&engine, "the first one again", |c| c["kind"] == "text");
    assert_eq!(all["all"], 2);

    // A password manager says that nobody should keep it, in three ways.
    for mark in
        ["ExcludeClipboardContentFromMonitorProcessing", "Clipboard Viewer Ignore", "CanIncludeInClipboardHistory"]
    {
        other.says(&format!(
            "$d = New-Object Windows.Forms.DataObject; $d.SetText('hunter2'); $d.SetData('{mark}', (New-Object IO.MemoryStream(,[byte[]](0,0,0,0)))); $c::SetDataObject($d, $true)"
        ));
        other.done(&place);
        std::thread::sleep(Duration::from_millis(300));
    }
    // What looks like a password is kept, but neither shown nor found.
    other.says("$c::SetText('Tr0ub4dor&3xyz')");
    let all = until(&engine, "a password", |c| c["hidden"] == true);
    assert_eq!((&all["all"], &all["clips"][0]["text"]), (&json!(3), &json!("")));
    assert_eq!(list(&engine, json!({ "search": "Tr0ub" }))["found"], 0);
    let secret = json!({ "id": all["clips"][0]["id"] });
    assert_eq!(engine.call("clip_text", &secret).unwrap(), "Tr0ub4dor&3xyz");

    // A picture, and files.
    other.says("$b = New-Object Drawing.Bitmap 800, 400; $g = [Drawing.Graphics]::FromImage($b); $g.Clear('SeaGreen'); $c::SetImage($b)");
    let all = until(&engine, "a picture", |c| c["kind"] == "picture");
    let picture = all["clips"][0].clone();
    assert_eq!((&picture["width"], &picture["height"]), (&json!(800), &json!(400)));
    let small = engine.call("clip_small", &json!({ "id": picture["id"] })).unwrap();
    assert!(small.as_str().unwrap().starts_with("data:image/png;base64,iVBORw0KGgo"));
    place.put("from/a ü.txt", b"a");
    let file = place.at("from/a ü.txt");
    other.says(&format!(
        "$l = New-Object Collections.Specialized.StringCollection; [void]$l.Add('{}'); $c::SetFileDropList($l)",
        file.display()
    ));
    let all = until(&engine, "a file", |c| c["kind"] == "files");
    assert_eq!((&all["clips"][0]["text"], &all["all"]), (&json!(file), &json!(5)));

    // Back into the clipboard, and what the other program finds there.
    let mut back = |id: &Value, plain: bool, expression: &str| {
        engine.call("clip_copy", &json!({ "id": id, "plain": plain })).unwrap();
        let out = place.at("out.txt");
        let _ = std::fs::remove_file(&out);
        other.says(&format!(
            "[IO.File]::WriteAllText('{}.part', $({expression})); Move-Item -Force '{0}.part' '{0}'",
            out.display()
        ));
        let began = Instant::now();
        while !out.exists() {
            assert!(began.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(10));
        }
        std::fs::read_to_string(&out).unwrap()
    };
    let id = |kind: &str| list(&engine, json!({ "kind": kind }))["clips"][0]["id"].clone();
    assert_eq!(back(&secret["id"], false, "$c::GetText()"), "Tr0ub4dor&3xyz");
    let see = "$i = $c::GetImage(); \"$($i.Width) $($i.Height) $($i.GetPixel(9, 9).Name)\"";
    assert_eq!(back(&picture["id"], false, see), "800 400 ff2e8b57");
    assert_eq!(back(&id("files"), false, "$c::GetFileDropList()[0]"), file.to_str().unwrap());
    assert_eq!(back(&id("link"), true, "$c::GetText()"), "https://zaimzamzuri.my/");
    // What Kaeru puts there itself is no new entry.
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(list(&engine, json!({}))["all"], 5);
    assert_eq!(list(&engine, json!({ "search": "kuala GRÜSSE" }))["found"], 0);
    assert_eq!(list(&engine, json!({ "search": "kuala GRÜßE" }))["found"], 1);

    // What goes to other computers by itself: no password, no names of files, and never what came from there.
    let (tell, told) = std::sync::mpsc::channel();
    engine.clips().relay(Some(Box::new(move |data| tell.send(data).unwrap()))).unwrap();
    let mut heard = |line: &str| {
        other.says(line);
        other.done(&place);
        std::thread::sleep(Duration::from_millis(500));
        told.try_iter().map(|d| engine::clips::Clips::about(&d).unwrap().1).collect::<Vec<_>>()
    };
    assert_eq!(heard("$c::SetText('for the laptop')"), ["for the laptop"]);
    assert_eq!(heard("$c::SetText('Tr0ub4dor&3xyz')"), [""; 0]);
    assert_eq!(
        heard(&format!(
            "$l = New-Object Collections.Specialized.StringCollection; [void]$l.Add('{}'); $c::SetFileDropList($l)",
            file.display()
        )),
        [""; 0]
    );
    let packed = |text: &str| [&[1u8][..], &(text.len() as u64).to_le_bytes(), text.as_bytes()].concat();
    engine.clips().arrive(&packed("from the laptop"), "Laptop").unwrap();
    assert_eq!(heard("[void]$c::GetText()"), [""; 0]);
    assert_eq!(heard("$c::SetText('from the laptop')"), [""; 0], "it goes in circles");
    let all = list(&engine, json!({ "search": "laptop" }));
    assert_eq!((&all["clips"][0]["text"], &all["found"]), (&json!("from the laptop"), &json!(2)));
    match engine.clips().going(None).unwrap() {
        engine::clips::Going::Clip(data) => {
            assert_eq!(engine::clips::Clips::about(&data).unwrap().1, "from the laptop")
        }
        engine::clips::Going::Files(_) => panic!("these are no files"),
    }
    other_mark(&mut other, "hunter2");
    other.done(&place);
    assert!(engine.clips().going(None).is_err(), "a password manager has said no");
    for bad in [&b"nonsense"[..], &[], &packed("x")[..5], &[4, 3, 0, 0, 0, 0, 0, 0, 0, 1, 2, 3]] {
        assert!(engine.clips().arrive(bad, "Laptop").is_err());
    }
    engine.clips().relay(None).unwrap();
    // Everything as it was before, for what comes next.
    for word in ["for the laptop", "from the laptop"] {
        let id = list(&engine, json!({ "search": word }))["clips"][0]["id"].clone();
        engine.call("clip_delete", &json!({ "id": id })).unwrap();
    }

    // Paused, and a program of which nothing is wanted.
    turn(json!({ "paused": true }));
    other.says("$c::SetText('while paused')");
    std::thread::sleep(Duration::from_millis(600));
    turn(json!({ "paused": false, "skip": ["PowerShell.exe"] }));
    other.says("$c::SetText('left out')");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(list(&engine, json!({}))["all"], 5);
    turn(json!({ "skip": [] }));
    other.says("$c::SetText('Grüße aus Kuala Lumpur 🐸')");
    until(&engine, "it goes on after that", |c| c["kind"] == "text" && c["hidden"] == false);

    // Nothing of it can be read in the files, and it is all there after a restart.
    engine.call("clip_pin", &json!({ "id": id("link"), "on": true })).unwrap();
    engine.close();
    let events: Vec<String> = hear.try_iter().map(|e| serde_json::to_string(&e).unwrap()).collect();
    assert!(events.iter().any(|e| e.contains("clips")));
    assert!(!events.iter().any(|e| e.contains("Tr0ub") || e.contains("Kuala")), "it was told to everybody");
    drop(engine);
    for file in std::fs::read_dir(place.at("data/clips")).unwrap().flatten() {
        let raw = std::fs::read(file.path()).unwrap();
        for word in ["Tr0ub4dor", "Kuala", "zaimzamzuri", "powershell"] {
            let wide: Vec<u8> = word.encode_utf16().flat_map(u16::to_le_bytes).collect();
            let found =
                raw.windows(word.len()).any(|w| w == word.as_bytes()) || raw.windows(wide.len()).any(|w| w == wide);
            assert!(!found, "{word} in {:?}", file.path());
        }
    }
    let engine = place.engine();
    let all = list(&engine, json!({}));
    assert_eq!(
        (&all["all"], &all["clips"][0]["pinned"], &all["clips"][0]["kind"]),
        (&json!(5), &json!(true), &json!("link"))
    );

    // Too many: the oldest go, what is pinned stays.
    for i in 0..12 {
        other.says(&format!("$c::SetText('number {i}')"));
        until(&engine, "a number", |c| c["pinned"] == true);
        let began = Instant::now();
        while list(&engine, json!({ "search": format!("number {i}") }))["found"] == 0 {
            assert!(began.elapsed() < Duration::from_secs(20), "number {i} never came: {:#}", list(&engine, json!({})));
            std::thread::sleep(Duration::from_millis(10));
        }
    }
    engine.call("set", &json!({ "clipboard": { "count": 10 } })).unwrap();
    let all = list(&engine, json!({}));
    assert_eq!(
        (&all["all"], &all["clips"][0]["kind"], &all["clips"][1]["text"]),
        (&json!(11), &json!("link"), &json!("number 11"))
    );
    engine.call("clips_clear", &json!({ "pinned": false })).unwrap();
    assert_eq!(list(&engine, json!({}))["all"], 1);
    engine.call("set", &json!({ "clipboard": { "on": false } })).unwrap();
    engine.call("clips_clear", &json!({ "pinned": true })).unwrap();
    assert_eq!(list(&engine, json!({}))["all"], 0);
    other.says("$c::SetText('after')");
    std::thread::sleep(Duration::from_millis(600));
    assert_eq!(list(&engine, json!({}))["all"], 0);
    engine.close();
}
