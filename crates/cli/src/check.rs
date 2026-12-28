//! `kaeru hash` and `kaeru compare`. They only read, so they need no service and end with their window.

use crate::show::{size, time, width};
use engine::check::{Check, Found, Kind, Question, View};
use engine::twins::Total;
use serde_json::json;
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::time::Duration;

/// Enough of everything: nobody has this many files.
const ALL: usize = usize::MAX;

fn line(view: &View, width: usize) -> String {
    let mut parts = Vec::new();
    if let Some(percent) = (view.done.bytes * 100).checked_div(view.all.bytes) {
        parts.push(format!("{percent:>3} %"));
        parts.push(format!("{} of {}", size(view.done.bytes), size(view.all.bytes)));
    }
    if view.speed > 0 {
        parts.push(format!("{}/s", size(view.speed)));
    }
    if let Some(left) = view.remaining {
        parts.push(format!("{} left", time(left)));
    }
    parts.push(view.now.clone().unwrap_or_default());
    format!("{:<width$}", parts.join("   ").chars().take(width).collect::<String>())
}

/// Runs it here, and shows on the way how far it is. What is meant for a file or a program stays free of that.
fn run(question: Question) -> Result<(Check, View), String> {
    let check = Check::new(1, question)?;
    std::thread::scope(|threads| {
        let work = threads.spawn(|| check.run());
        let live = std::io::stderr().is_terminal();
        let mut rounds = 0;
        while !work.is_finished() {
            std::thread::sleep(Duration::from_millis(10));
            rounds += 1;
            if rounds % 25 == 0 {
                check.look();
                if live {
                    eprint!("\r{}", line(&check.view(), width()));
                    let _ = std::io::stderr().flush();
                }
            }
        }
        if live && rounds >= 25 {
            eprint!("\r{}\r", " ".repeat(width()));
        }
    });
    let view = check.view();
    if view.reason.is_empty() { Ok((check, view)) } else { Err(view.reason) }
}

fn print_json(found: &[Found], view: &View) {
    for one in found {
        println!("{}", serde_json::to_value(one).unwrap_or_default());
    }
    println!("{}", json!({ "summary": view }));
}

fn why(found: &Found) -> String {
    found.text.clone().unwrap_or_default()
}

pub fn hash(files: Vec<PathBuf>, sum: &str, blake3: bool, json: bool) -> Result<u8, String> {
    let (check, view) = run(Question::Files { files, sum: sum.into() })?;
    let found = check.found(None, 0, ALL);
    if json {
        print_json(&found, &view);
    }
    let count = |kind| view.counts.get(&kind).copied().unwrap_or(0);
    // One sum for many files: none of them has it.
    let none = view.promised > 0 && view.unmet > 0 && count(Kind::Match) == 0;
    let bad = count(Kind::Wrong) + count(Kind::Missing) + count(Kind::Unread) > 0 || none;
    if !json {
        for one in &found {
            // As sha256sum writes it, so that the output is a list that can be checked later.
            let name = one.name.replace('\\', "/");
            match one.kind {
                Kind::Match => println!("matches          {name}"),
                Kind::Wrong => {
                    println!("DOES NOT MATCH   {name}");
                    println!("  should be      {}", one.wanted.clone().unwrap_or_default());
                    println!("  SHA-256 is     {}", one.sha256.clone().unwrap_or_default());
                    println!("  BLAKE3 is      {}", one.blake3.clone().unwrap_or_default());
                }
                Kind::Sum => {
                    let sum = if blake3 { &one.blake3 } else { &one.sha256 };
                    println!("{}  {name}", sum.clone().unwrap_or_default());
                }
                _ => eprintln!("{name}: {}", why(one)),
            }
        }
        if none && count(Kind::Wrong) == 0 {
            eprintln!("None of these files has this sum.");
        }
    }
    Ok(if bad { 3 } else { 0 })
}

/// Files that are there more than once. It only names them.
pub fn duplicates(places: Vec<PathBuf>, least: u64, json: bool) -> Result<u8, String> {
    let (check, view) = run(Question::Twins { places, least })?;
    let unread = check.found(None, 0, ALL);
    let groups = check.groups(0, ALL);
    if json {
        for group in &groups {
            println!("{}", serde_json::to_value(group).unwrap_or_default());
        }
        println!("{}", json!({ "summary": view }));
    } else {
        for group in &groups {
            println!("{}, {} times", size(group.size), group.files.len());
            for file in &group.files {
                println!("  {}", file.path.display());
                for name in &file.names {
                    println!("  {}  (the same file under another name)", name.display());
                }
            }
        }
        for one in &unread {
            eprintln!("{}: {}", one.name, why(one));
        }
        let Total { extra, bytes, .. } = view.twins.unwrap_or_default();
        match extra {
            0 => println!("No file is there twice."),
            1 => println!("1 file is there although another one has the same content. It takes {}.", size(bytes)),
            n => println!("{n} files are there although others have the same content. They take {}.", size(bytes)),
        }
    }
    Ok(if unread.is_empty() { 0 } else { 3 })
}

pub fn compare(first: PathBuf, second: PathBuf, content: bool, json: bool) -> Result<u8, String> {
    let (check, view) = run(Question::Folders { first, second, content })?;
    let found = check.found(None, 0, ALL);
    if json {
        print_json(&found, &view);
    } else {
        for one in &found {
            match one.kind {
                Kind::OnlyFirst => println!("only in the first    {}", one.name),
                Kind::OnlySecond => println!("only in the second   {}", one.name),
                Kind::Different => println!("different            {}  ({})", one.name, why(one)),
                _ => println!("not compared         {}  ({})", one.name, why(one)),
            }
        }
        let same = view.counts.get(&Kind::Same).copied().unwrap_or(0);
        let how = if content { "every byte was read" } else { "by size and time, --content reads every byte" };
        println!("{same} the same, {} not ({how}).", found.len());
    }
    Ok(if found.is_empty() { 0 } else { 3 })
}
