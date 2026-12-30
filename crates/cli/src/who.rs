//! `kaeru who`: which programs hold a file, a folder or a drive. It only looks, and closes nothing.

use crate::show::{size, width};
use engine::holders::{Holder, Search, State, View};
use platform::ProgramKind;
use serde_json::Value;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::time::Duration;

fn what_helps(holder: &Holder) -> &'static str {
    match holder.kind {
        ProgramKind::Explorer => "Close the windows of Explorer that show this folder.",
        ProgramKind::Mine => "This is Kaeru itself. kaeru list shows what it is copying.",
        ProgramKind::Service => "A service of Windows or of another program. It lets go by itself most of the time.",
        ProgramKind::System => "A part of Windows, or a program of an administrator.",
        ProgramKind::App if holder.window => "Close it.",
        ProgramKind::App => "It has no window. End it where it was started, or in the Task Manager.",
    }
}

pub fn who(paths: Vec<PathBuf>, json: bool) -> Result<u8, String> {
    let search = Search::new(1, paths)?;
    std::thread::scope(|threads| {
        let work = threads.spawn(|| search.run());
        let live = std::io::stderr().is_terminal();
        let mut rounds = 0;
        while !work.is_finished() {
            std::thread::sleep(Duration::from_millis(10));
            rounds += 1;
            if live && rounds % 25 == 0 {
                let View { looked, now, holders, .. } = search.view();
                let now = now.map(|p| p.display().to_string()).unwrap_or_default();
                let line = format!("{} found, {looked} files looked at   {now}", holders.len());
                let _ = write!(std::io::stderr(), "\r{:<1$}", line.chars().take(width()).collect::<String>(), width());
            }
        }
        if live && rounds >= 25 {
            let _ = write!(std::io::stderr(), "\r{}\r", " ".repeat(width()));
        }
    });
    let view = search.view();
    if view.state == State::Failed {
        return Err(view.reason);
    }
    if json {
        println!("{}", serde_json::to_value(&view).unwrap_or_default());
    } else if view.holders.is_empty() {
        println!("No program was found that uses it.");
    } else {
        for holder in &view.holders {
            println!("{} ({})", holder.name, holder.pid);
            if let Some(path) = &holder.path {
                println!("  {}", path.display());
            }
            for file in holder.files.iter().take(5) {
                println!("  uses {}", file.display());
            }
            if holder.count > 5 {
                println!("  and {} more", holder.count - 5);
            }
            println!("  {}", what_helps(holder));
        }
    }
    Ok(if view.holders.is_empty() { 0 } else { 3 })
}

pub fn drives(all: &Value) {
    for drive in all.as_array().into_iter().flatten() {
        let text = |name: &str| drive[name].as_str().unwrap_or_default().to_string();
        let number = |name: &str| size(drive[name].as_u64().unwrap_or(0));
        let device = drive["device"]["name"].as_str();
        println!(
            "{:<4} {:<20} {:>8} free of {:>8}  {:<6} {}",
            text("root"),
            text("label"),
            number("free"),
            number("size"),
            text("format"),
            device.map_or(String::new(), |d| format!("can be removed: {d}"))
        );
    }
}

/// How the disks below them are, one line for each.
pub fn disks(disks: &Value, drives: &Value) {
    println!();
    for disk in disks.as_array().into_iter().flatten() {
        let on_it = |d: &&Value| d["disks"].as_array().is_some_and(|n| n.contains(&disk["number"]));
        let letters: Vec<&str> = drives.as_array().into_iter().flatten().filter(on_it).filter_map(letter).collect();
        println!("{:<30} {:<6} {}", disk["name"].as_str().unwrap_or_default(), letters.join(" "), health(disk));
    }
}

fn letter(drive: &Value) -> Option<&str> {
    drive["root"].as_str().map(|r| r.trim_end_matches('\\'))
}

fn health(disk: &Value) -> String {
    let mut parts = vec![
        match disk["health"].as_str().unwrap_or_default() {
            "healthy" => "healthy",
            "warning" => "look after it",
            "failing" => "FAILING: copy everything off it now",
            _ => "does not say how it is",
        }
        .to_string(),
    ];
    if let Some(t) = disk["celsius"].as_i64() {
        parts.push(format!("{t} °C"));
    }
    if let Some(used) = disk["used"].as_u64() {
        parts.push(format!("{used}% of its life used"));
    }
    parts.extend(disk["why"].as_array().into_iter().flatten().filter_map(|w| w.as_str().map(String::from)));
    if let (Some(n), Some(what)) = (disk["errors"]["count"].as_u64(), disk["errors"]["what"].as_str()) {
        parts.push(format!("noted by Windows in the last 30 days: {n}, the last time {what}"));
    }
    parts.join(", ")
}

pub fn rule(rule: &Value) -> String {
    let mut parts = Vec::new();
    if let Some(limit) = rule["limit"].as_u64().filter(|l| *l > 0) {
        parts.push(format!("at most {limit} MB a second"));
    }
    for (name, text) in [("alone", "one thing at a time"), ("verify", "everything is read again")] {
        if rule[name] == true {
            parts.push(text.into());
        }
    }
    if parts.is_empty() { "no rule".into() } else { parts.join(", ") }
}

pub fn saved(one: &Value) -> String {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    let list = |v: &Value| v.as_array().into_iter().flatten().map(text).collect::<Vec<_>>().join(", ");
    let away = list(&one["away"]);
    let away = if away.is_empty() { away } else { format!("  (connect {away} first)") };
    format!(
        "{:>3}  {}: {} {} to {}{away}",
        one["id"],
        text(&one["name"]),
        text(&one["work"]),
        list(&one["sources"]),
        text(&one["target"])
    )
}

/// A drive that is written as `E:` or `E:\`.
pub fn drive_of<'a>(all: &'a Value, drive: &str) -> Result<&'a Value, String> {
    let wanted = drive.trim_end_matches(['\\', '/']).to_lowercase();
    let is = |d: &&Value| letter(d).is_some_and(|r| r.to_lowercase() == wanted);
    all.as_array().into_iter().flatten().find(is).ok_or(format!("There is no drive {drive}."))
}

/// Its device, if it is one that can be removed.
pub fn device_of(all: &Value, drive: &str) -> Result<Value, String> {
    match &drive_of(all, drive)?["device"]["id"] {
        Value::Null => Err(format!("{drive} cannot be removed while the computer runs.")),
        id => Ok(id.clone()),
    }
}

/// What came out of it, in words, and the number with which the program ends.
pub fn ejected(answer: &Value, drive: &str) -> (String, u8) {
    let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
    match answer["state"].as_str().unwrap_or_default() {
        "gone" => (format!("{drive} can be pulled out now."), 0),
        "busy" => {
            let jobs: Vec<String> = answer["jobs"].as_array().into_iter().flatten().map(text).collect();
            (format!("Kaeru itself is copying there: {}. With --pause it stops for this.", jobs.join(", ")), 3)
        }
        "kept" => {
            let by = answer["by"]["name"].as_str().map_or(String::new(), |n| {
                format!(" {} still uses it.", if n == "System" { "A part of Windows itself" } else { n })
            });
            (format!("Leave {drive} in. {}{by} kaeru who {drive}\\ looks for it.", text(&answer["why"])), 3)
        }
        _ => (format!("Leave {drive} in. Windows has not let it go yet."), 3),
    }
}

#[test]
fn what_is_said_about_a_drive() {
    use serde_json::json;
    let all = json!([
        { "root": "C:\\", "device": null },
        { "root": "H:\\", "device": { "id": "USB\\A", "name": "Stick" } },
    ]);
    assert_eq!(device_of(&all, "h:").unwrap(), "USB\\A");
    assert!(device_of(&all, "C:\\").unwrap_err().contains("cannot be removed"));
    assert!(device_of(&all, "Q:").unwrap_err().contains("no drive"));
    assert_eq!(ejected(&json!({ "state": "gone" }), "H:"), ("H: can be pulled out now.".into(), 0));
    let kept =
        json!({ "state": "kept", "why": "Something on it is still open.", "by": { "pid": 4, "name": "System" } });
    assert_eq!(
        ejected(&kept, "H:"),
        ("Leave H: in. Something on it is still open. A part of Windows itself still uses it. kaeru who H:\\ looks for it.".into(), 3)
    );
    assert_eq!(ejected(&json!({ "state": "busy", "jobs": ["a", "b"] }), "H:").1, 3);
}
