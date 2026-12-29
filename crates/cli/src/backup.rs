//! `kaeru backup`: backups, their dates, and what comes out of them again.

use crate::jobs::{follow, taken};
use crate::show::{self, size, text, time};
use crate::{Result, Trouble, Words, usage};
use link::Client;
use serde_json::{Map, Value, json};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;

type Events = tokio::sync::mpsc::UnboundedReceiver<Value>;

pub const HELP: &str = r"Backups are ordinary files in a folder for each date. Any computer can read them, also without Kaeru.

  kaeru backup                                   all backups
  kaeru backup estimate FOLDER... TO             how much there is and how long it will take, before it begins
  kaeru backup new FOLDER... TO [--name NAME]    makes a backup of these folders in the folder TO
  kaeru backup now N                             makes a new date now
  kaeru backup dates N                           its dates
  kaeru backup files N DATE [FOLDER]             what was in it then
  kaeru backup find N DATE NAME                  where a file was then
  kaeru backup restore N DATE [PATH...] --to FOLDER | --original
                                                 brings back everything, or these files and folders
  kaeru backup check N DATE                      reads every file of a date and compares it with its checksum
  kaeru backup set N                             other wishes, see below
  kaeru backup pin | unpin N DATE                a pinned date stays until you remove it
  kaeru backup remove N DATE...                  removes these dates
  kaeru backup open FOLDER                       a backup that is there already, also of another computer
  kaeru backup forget N                          Kaeru forgets it. Its files stay

N is the number in the list. DATE is as in the list, in quotation marks, or the word latest.

Options of new and set:
  --every MINUTES     how often it comes by itself (usually 60). 0: only by hand
  --leave-out WHAT    a name such as node_modules or *.tmp, or a path. More than once for more of them
  --limit MB          megabytes a second, 0 for no limit
  --online            also files that have to be downloaded first (OneDrive and others)

Options of restore: --if-exists, as with copy. Of new, now and restore: --detach. Of all: --json
";

fn number(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn files(n: u64) -> String {
    format!("{n} {}", if n == 1 { "file" } else { "files" })
}

fn whole(path: &str) -> Result<PathBuf> {
    std::path::absolute(path).map_err(|e| Trouble::Other(format!("{path}: {e}")))
}

/// What somebody wishes, and nothing of what was not said.
fn wishes(words: &Words) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    for (switch, name) in [("--every", "every"), ("--limit", "limit")] {
        if let Some(n) = words.number(switch)? {
            out.insert(name.into(), n.into());
        }
    }
    let leave = words.values("--leave-out");
    if !leave.is_empty() {
        // What is left out usually stays that way.
        let mut all = engine::leave::usual();
        all.extend(leave.into_iter().filter(|w| !w.is_empty()).map(String::from));
        out.insert("leave_out".into(), json!(all));
    }
    if words.has("--online") {
        out.insert("online".into(), true.into());
    }
    Ok(out)
}

fn date_line(d: &Value) -> String {
    let mut line =
        format!("  {:<21} {:>14} {:>9}", text(&d["date"]), files(number(&d["files"])), size(number(&d["bytes"])));
    line += &format!("   {} new, {}", number(&d["new_files"]), size(number(&d["new_bytes"])));
    if number(&d["gone"]) > 0 {
        line += &format!(", {} deleted", number(&d["gone"]));
    }
    if number(&d["missed"]) > 0 {
        line += &format!(", {} could not be read", number(&d["missed"]));
    }
    line + if d["pinned"] == true { "   pinned" } else { "" }
}

fn dates(backup: &Value) -> &[Value] {
    backup["dates"].as_array().map_or(&[], Vec::as_slice)
}

fn how_it_is(b: &Value) -> String {
    let mut parts = vec![match dates(b) {
        [] => "no backup yet".to_string(),
        [one] => format!("1 date, {}", text(&one["date"])),
        more => format!("{} dates, the last one {}", more.len(), text(&more[0]["date"])),
    }];
    let state = text(&b["job"]["state"]);
    if !state.is_empty() {
        parts.push(show::state(&b["job"]).into());
    } else if b["here"] != true {
        parts.push(format!("{} is not connected", text(&b["drive"])));
    } else if !text(&b["problem"]).is_empty() {
        parts.push(text(&b["problem"]).into());
    }
    if let Some(next) = b["next"].as_i64().filter(|_| state.is_empty()) {
        let t = platform::local(next);
        parts.push(format!("the next one at {:02}:{:02}", t.hour, t.minute));
    }
    parts.join(", ")
}

fn backup_lines(b: &Value) -> String {
    format!("{:>4}  {}  →  {}\n      {}", b["id"], text(&b["name"]), text(&b["folder"]), how_it_is(b))
}

fn estimate_lines(e: &Value) -> String {
    let (all, new) = (number(&e["bytes"]), number(&e["new_bytes"]));
    let mut out = format!("{} in {}", size(all), files(number(&e["files"])));
    if new != all {
        out += &format!(", {} of it to copy", size(new));
    }
    if let Some(free) = e["free"].as_u64() {
        out += &format!(". {} has {} free", text(&e["drive"]), size(free));
    }
    out += ".\n";
    if e["fits"] != true {
        out += "It does not fit.\n";
    }
    if let (Some(speed), Some(ms)) = (e["speed"].as_u64(), e["time"].as_i64()) {
        out += &format!("Measured: {}/s, written and read again. It takes about {}.\n", size(speed), time(ms));
    }
    if number(&e["online"]) > 0 {
        out +=
            &format!("{} are only in the cloud and stay out. --online downloads them.\n", files(number(&e["online"])));
    }
    if number(&e["unread"]) > 0 {
        out += &format!("{} cannot be read.\n", files(number(&e["unread"])));
    }
    if e["same_disk"] == true {
        out += "It is the same disk. When that breaks, the backup is gone too.\n";
    }
    out
}

/// Hears events until one of them says what `look` waits for. `begin`: how it is now.
async fn until(
    client: &Client,
    events: &mut Events,
    begin: Value,
    (kind, view): (&str, &str),
    over: &[&str],
    line: impl Fn(&Value) -> String,
) -> Result<Value> {
    let live = std::io::stderr().is_terminal();
    let mut now = begin;
    let id = now["id"].clone();
    while !over.contains(&text(&now["state"])) {
        if live {
            let line: String = line(&now).chars().take(show::width()).collect();
            eprint!("\r{line:<0$}", show::width());
            let _ = std::io::stderr().flush();
        }
        now = loop {
            let mut event = events.recv().await.ok_or("Kaeru's service has ended.".to_string())?;
            if event["event"] == kind && event[kind]["id"] == id {
                break event[kind].take();
            }
            if event["event"] == "afresh" {
                break client.call(view, json!({ "id": id })).await?;
            }
        };
    }
    if live {
        eprint!("\r{}\r", " ".repeat(show::width()));
    }
    Ok(now)
}

pub async fn run(client: &Client, events: &mut Events, words: &Words) -> Result<u8> {
    let json = words.has("--json");
    let say = |value: &Value| {
        if json {
            println!("{value}")
        }
    };
    let (what, rest) = words.plain.split_first().map_or(("", &[][..]), |(w, r)| (w.as_str(), r));
    let id = || match rest.first().map(|w| w.parse::<i64>()) {
        Some(Ok(id)) => Ok(id),
        _ => usage("Which backup? `kaeru backup` shows their numbers."),
    };
    let call = async |what: &str, args: Value| client.call(what, args).await.map_err(Trouble::from);
    // What was on the drive the last time can be another now, when several computers use it.
    let date = async |id: i64, word: Option<&String>| -> Result<String> {
        match word.map(String::as_str) {
            None => usage("Which date? `kaeru backup dates` shows them, and latest is the last one."),
            Some("latest") => {
                let b = call("backup_look", json!({ "id": id })).await?;
                match dates(&b) {
                    [] => Err(Trouble::Other("There is no backup yet.".into())),
                    all => Ok(text(&all[0]["date"]).into()),
                }
            }
            Some(date) => Ok(date.into()),
        }
    };
    client.call("listen", json!({})).await?;
    match what {
        "" | "list" => {
            let all = call("backups", json!({})).await?;
            say(&all);
            if !json {
                match all.as_array().map_or(&[][..], Vec::as_slice) {
                    [] => println!("No backups yet. kaeru backup help shows how to make one."),
                    all => all.iter().for_each(|b| println!("{}", backup_lines(b))),
                }
            }
        }
        "estimate" => {
            let args = match rest {
                [one] if one.parse::<i64>().is_ok() => json!({ "id": id()? }),
                [sources @ .., target] if !sources.is_empty() => {
                    let sources = sources.iter().map(|s| whole(s)).collect::<Result<Vec<_>>>()?;
                    let mut leave_out = engine::leave::usual();
                    leave_out.extend(words.values("--leave-out").into_iter().map(String::from));
                    json!({ "sources": sources, "target": whole(target)?, "leave_out": leave_out, "online": words.has("--online") })
                }
                _ => return usage("kaeru backup estimate needs folders and where the backup goes."),
            };
            let line = |e: &Value| {
                let what = if e["state"] == "measuring" { "measures the drive" } else { "counts" };
                format!("{}, {}   {what}", files(number(&e["files"])), size(number(&e["bytes"])))
            };
            let begin = call("estimate", args).await?;
            let over = ["done", "stopped", "failed"];
            let e = until(client, events, begin, ("estimate", "estimate_view"), &over, line).await?;
            say(&e);
            if e["state"] != "done" {
                return Err(Trouble::Other(match text(&e["reason"]) {
                    "" => "Another question came in between.".into(),
                    why => why.into(),
                }));
            }
            if !json {
                print!("{}", estimate_lines(&e));
            }
            return Ok(if e["fits"] == true { 0 } else { 3 });
        }
        "new" | "now" => {
            let b = if what == "now" {
                call("backup_now", json!({ "id": id()? })).await?
            } else {
                let Some((target, sources)) = rest.split_last().filter(|(_, s)| !s.is_empty()) else {
                    return usage("kaeru backup new needs folders and where the backup goes.");
                };
                let sources = sources.iter().map(|s| whole(s)).collect::<Result<Vec<_>>>()?;
                let name = words.value("--name").unwrap_or_default();
                let new =
                    json!({ "name": name, "sources": sources, "target": whole(target)?, "wishes": wishes(words)? });
                call("backup_create", new).await?
            };
            if !json && what == "new" {
                println!("Backup {} goes to {}.", b["id"], text(&b["folder"]));
            }
            if words.has("--detach") {
                say(&b);
                return Ok(0);
            }
            let code = if b["job"].is_null() { 0 } else { follow(client, events, b["job"].clone(), json).await? };
            let before = dates(&b).first().map(|d| d["date"].clone());
            let b = call("backup", json!({ "id": b["id"] })).await?;
            say(&b);
            if !json {
                match dates(&b) {
                    [] => println!("There is no backup yet."),
                    // Nothing was new, so there is no new date.
                    [last, ..] if before.as_ref() == Some(&last["date"]) => {
                        println!("Nothing has changed since {}.", text(&last["date"]))
                    }
                    [last, ..] => println!("{}", date_line(last).trim_start()),
                }
            }
            return Ok(code);
        }
        "dates" => {
            let b = call("backup_look", json!({ "id": id()? })).await?;
            say(&b["dates"]);
            if !json {
                println!("{}", backup_lines(&b));
                dates(&b).iter().for_each(|d| println!("{}", date_line(d)));
            }
        }
        "files" | "find" => {
            let id = id()?;
            let date = date(id, rest.get(1)).await?;
            let word = rest.get(2).cloned().unwrap_or_default();
            let (path, search) = if what == "find" { ("", word.as_str()) } else { (word.as_str(), "") };
            if what == "find" && search.is_empty() {
                return usage("Which name?");
            }
            let path = path.replace('/', "\\");
            let mut from = 0;
            loop {
                let asked = json!({ "id": id, "date": date, "path": path.trim_end_matches('\\'), "search": search, "from": from });
                let seen = call("backup_browse", asked).await?;
                let entries = seen["entries"].as_array().map_or(&[][..], Vec::as_slice);
                for e in entries {
                    say(e);
                    if !json {
                        let folder = if e["folder"] == true { "\\" } else { "" };
                        let mut more = Vec::new();
                        if e["missing"] == true {
                            more.push(format!("not in this backup: {}", text(&e["text"])));
                        } else if !e["old"].is_null() {
                            more.push(format!("as it was on {}", text(&e["old"])));
                        }
                        println!("{:>9}  {}{folder}  {}", size(number(&e["size"])), text(&e["path"]), more.join(", "));
                    }
                }
                from += entries.len();
                if entries.is_empty() || from as u64 >= number(&seen["all"]) {
                    break;
                }
            }
            if from == 0 && !json {
                println!("Nothing.");
            }
        }
        "restore" => {
            let id = id()?;
            let date = date(id, rest.get(1)).await?;
            let mut args = json!({ "id": id, "date": date, "if_exists": taken(words)? });
            match (words.value("--to"), words.has("--original")) {
                (Some(to), false) => args["target"] = json!(whole(to)?),
                (None, true) => {}
                _ => return usage("Where to? --to FOLDER, or --original for where the files were."),
            }
            args["paths"] = json!(rest.iter().skip(2).map(|p| p.replace('/', "\\")).collect::<Vec<_>>());
            let jobs = call("backup_restore", args).await?;
            let jobs = jobs.as_array().cloned().unwrap_or_default();
            let mut worst = 0;
            for job in jobs {
                if words.has("--detach") {
                    say(&job);
                    if !json {
                        println!("Job {} is on its way. kaeru watch {0} follows it.", job["id"]);
                    }
                    continue;
                }
                // It can be over already, while another one was looked at.
                let now = call("job", json!({ "id": job["id"] })).await?;
                say(&now);
                worst = worst.max(follow(client, events, now, json).await?);
            }
            return Ok(worst);
        }
        "check" => {
            let id = id()?;
            let date = date(id, rest.get(1)).await?;
            let begin = call("backup_check", json!({ "id": id, "date": date })).await?;
            let line = |c: &Value| {
                let (done, all) = (number(&c["done"]["bytes"]), number(&c["all"]["bytes"]));
                let left = c["remaining"].as_i64().map(|ms| format!("   {} left", time(ms))).unwrap_or_default();
                format!("{} of {}   {}/s{left}", size(done), size(all), size(number(&c["speed"])))
            };
            let over = ["done", "stopped", "failed"];
            let c = until(client, events, begin, ("check", "check_view"), &over, line).await?;
            let mut bad = Vec::new();
            for kind in ["wrong", "missing", "unread"] {
                let found = call("check_found", json!({ "id": c["id"], "kind": kind })).await?;
                bad.extend(found.as_array().cloned().unwrap_or_default());
            }
            call("check_forget", json!({ "id": c["id"] })).await?;
            say(&json!({ "check": c, "found": bad }));
            if c["state"] != "done" {
                return Err(Trouble::Other(match text(&c["reason"]) {
                    "" => "It was stopped.".into(),
                    why => why.into(),
                }));
            }
            let wrong: u64 = ["wrong", "missing", "unread"].iter().map(|k| number(&c["counts"][k])).sum();
            if !json {
                for f in &bad {
                    let what = match text(&f["kind"]) {
                        "wrong" => "is not as it was written",
                        "missing" => "is missing",
                        _ => text(&f["text"]),
                    };
                    println!("{}: {what}", text(&f["name"]));
                }
                let all = number(&c["all"]["files"]);
                println!("{date}: {} of {} are as they were written.", all.saturating_sub(wrong), files(all));
                if wrong > 0 {
                    println!("The next backup copies what is damaged again.");
                }
            }
            return Ok(if wrong > 0 { 3 } else { 0 });
        }
        "set" => {
            let id = id()?;
            let mut args = json!({ "id": id, "wishes": wishes(words)? });
            if let Some(name) = words.value("--name") {
                args["name"] = name.into();
            }
            let b = call("backup_set", args).await?;
            say(&b);
            if !json {
                println!("{}", backup_lines(&b));
            }
        }
        "pin" | "unpin" => {
            let id = id()?;
            let date = date(id, rest.get(1)).await?;
            say(&call("backup_pin", json!({ "id": id, "date": date, "on": what == "pin" })).await?);
        }
        "remove" => {
            let id = id()?;
            if rest.len() < 2 {
                return usage("Which dates?");
            }
            let mut b = call("backup", json!({ "id": id })).await?;
            call("backup_remove", json!({ "id": id, "dates": rest[1..] })).await?;
            b["tidying"] = true.into();
            while b["tidying"] == true {
                let mut event = events.recv().await.ok_or("Kaeru's service has ended.".to_string())?;
                if event["event"] == "afresh" || (event["event"] == "backup" && event["backup"]["id"] == id) {
                    b = match event["backup"].take() {
                        Value::Null => call("backup", json!({ "id": id })).await?,
                        told => told,
                    };
                }
            }
            say(&b);
            if !text(&b["problem"]).is_empty() {
                return Err(Trouble::Other(text(&b["problem"]).into()));
            }
        }
        "open" => {
            let Some(folder) = rest.first() else { return usage("Which folder?") };
            let b = call("backup_open", json!({ "folder": whole(folder)? })).await?;
            say(&b);
            if !json {
                println!("{}", backup_lines(&b));
                if b["sources"].as_array().is_none_or(Vec::is_empty) {
                    println!("      It is of another computer. You can restore from it.");
                }
            }
        }
        "forget" => say(&call("backup_forget", json!({ "id": id()? })).await?),
        other => {
            return usage(format!("Kaeru does not know \"backup {other}\". kaeru backup help shows what there is."));
        }
    }
    Ok(0)
}
