//! `kaeru vault`: folders that are really locked.

use crate::offsite::{clock, new_password, secret, whole};
use crate::show::{self, size, text, time};
use crate::{Result, Trouble, Words, usage};
use link::Client;
use serde_json::{Value, json};
use std::io::{IsTerminal, Write};

type Events = tokio::sync::mpsc::UnboundedReceiver<Value>;

pub const HELP: &str = r"A vault is a folder that is really locked: what is in it, every name and every folder is sealed with your password. It
has the format of Cryptomator, so its free apps for phones and computers open it as well.

  kaeru vault                                  all of them, with their numbers
  kaeru vault new FOLDER [--name NAME]         makes one, and asks for a new password. Without the password nobody can
                                               open it again, not even you
  kaeru vault open FOLDER                      one that is there already
  kaeru vault unlock N                         opens it. Asks for the password, or takes the recovery key
  kaeru vault lock [N]                         locks it, or all of them
  kaeru vault files N [PATH]                   what is in it
  kaeru vault find N NAME                      where something is
  kaeru vault add N FILE... [--in PATH]        puts files and folders in. The originals stay where they are
  kaeru vault take N [PATH...] --to FOLDER     brings everything out, or these files and folders
  kaeru vault print N PATH                     writes what is in a file to the console, or into the next program
  kaeru vault lend N PATH                      makes a copy that other programs can open, and says where it is. What is
                                               saved there goes into the vault by itself
  kaeru vault done N PATH                      takes that copy away again. Locking does it too
  kaeru vault folder N PATH                    makes a folder
  kaeru vault rename N PATH NEW                another name, or another folder
  kaeru vault remove N PATH... --yes           removes something for good
  kaeru vault set N                            other wishes, see below
  kaeru vault key N --to FOLDER                writes the recovery key into a file, for paper or a safe
  kaeru vault password N                       another password. Takes the recovery key as well
  kaeru vault stop N                           stops what it does right now
  kaeru vault forget N                         Kaeru forgets it. The vault stays where it is

N is the number from the list, or the name.

Options of set: --name NAME, --idle MINUTES without use until it locks (usually 15, 0 for never),
  --screen on|off whether it locks when the screen is locked (usually on, only on Windows)
Options of add and take: --if-exists both | skip | replace. Of add: --bin puts the originals into the Recycle Bin when all of
  it is safe. Of add, take and remove: --detach. Of all: --json
For scripts: KAERU_PASSWORD and KAERU_NEW_PASSWORD are taken instead of asking.
";

fn number(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn files(n: u64) -> String {
    format!("{n} {}", if n == 1 { "file" } else { "files" })
}

fn how_it_is(v: &Value) -> String {
    let mut parts = vec![match text(&v["state"]) {
        "open" => match v["left_open"].as_i64() {
            Some(left) if v["work"].is_null() => format!("open, locks in {} without use", time(left * 1000)),
            _ => "open".to_string(),
        },
        "closing" => "is about to be locked".into(),
        _ if v["here"] != true => "is not here right now".into(),
        _ => "locked".into(),
    }];
    if !v["work"].is_null() {
        parts.push(says(text(&v["work"]["what"])).into());
    }
    for copy in list(&v["copies"]) {
        let by: Vec<&str> = list(&copy["held"]).iter().filter_map(Value::as_str).collect();
        parts.push(match (text(&copy["problem"]), &by[..]) {
            ("", []) if copy["held"].is_null() => format!("{} is lent", text(&copy["path"])),
            ("", []) => format!("a program has {} open", text(&copy["path"])),
            ("", by) => format!("{} has {} open", by.join(", "), text(&copy["path"])),
            (why, _) => format!("{}: {why}", text(&copy["path"])),
        });
    }
    match list(&v["waiting"]).len() {
        0 => {}
        1 => parts.push("a changed copy of a file goes in when you open it".into()),
        n => parts.push(format!("changed copies of {n} files go in when you open it")),
    }
    parts.join(", ")
}

fn line(n: usize, v: &Value) -> String {
    format!("{n:>4}  {}\n      {}\n      {}", text(&v["name"]), text(&v["path"]), how_it_is(v))
}

fn says(what: &str) -> &'static str {
    match what {
        "add" => "puts files in",
        "take" => "brings files out",
        _ => "removes files",
    }
}

fn progress(work: &Value) -> String {
    let (all, done) = (number(&work["all"]), number(&work["done"]));
    let mut parts = vec![match (done * 100).checked_div(all) {
        Some(percent) => format!("{percent:>3} %   {} of {}", size(done), size(all)),
        None => files(number(&work["files"])),
    }];
    if number(&work["speed"]) > 0 {
        parts.push(format!("{}/s", size(number(&work["speed"]))));
    }
    if let Some(left) = work["left"].as_i64() {
        parts.push(format!("{} left", time(left)));
    }
    format!("{}   {}", parts.join("   "), text(&work["name"]))
}

/// Waits until Kaeru does nothing with this vault any more, and says what came of it.
async fn follow(client: &Client, events: &mut Events, begin: Value) -> Result<Value> {
    let live = std::io::stderr().is_terminal();
    let mut now = begin;
    while !now["work"].is_null() {
        if live {
            let line: String = progress(&now["work"]).chars().take(show::width()).collect();
            eprint!("\r{line:<0$}", show::width());
            let _ = std::io::stderr().flush();
        }
        now = loop {
            let mut event = events.recv().await.ok_or("Kaeru's service has ended.".to_string())?;
            let mine = event["event"] == "vault" && event["vault"]["id"] == now["id"];
            if mine && !event["vault"]["work"].is_null() {
                break event["vault"].take();
            }
            // This can still be the message of something before. Only the answer to a question says how it is now.
            if mine || event["event"] == "afresh" {
                break client.call("vault_view", json!({ "id": now["id"] })).await?;
            }
        };
    }
    if live {
        eprint!("\r{}\r", " ".repeat(show::width()));
    }
    Ok(now)
}

fn summary(came: &Value) -> String {
    let (what, came) = (text(&came["what"]), &came["came"]);
    let done = files(number(&came["files"]));
    let mut out = match what {
        "add" => format!("{done} put in, {}.", size(number(&came["bytes"]))),
        "take" => format!("{done} brought out, {}.", size(number(&came["bytes"]))),
        _ => format!("{} removed.", number(&came["files"])),
    };
    if number(&came["skipped"]) > 0 {
        out += &format!(" {} skipped, because the name is taken.", number(&came["skipped"]));
    }
    if number(&came["binned"]) > 0 {
        out += " The originals are in the Recycle Bin. Whoever looks there can read them until you empty it.";
    }
    for one in list(&came["named"]) {
        out += &format!("\n  {}: {}", text(&one[0]), text(&one[1]));
    }
    let more = number(&came["failed"]).saturating_sub(list(&came["named"]).len() as u64);
    if more > 0 { out + &format!("\n  and {more} more") } else { out }
}

fn end(view: &Value) -> Result<u8> {
    let came = &view["came"];
    if !text(&came["problem"]).is_empty() {
        return Err(Trouble::Other(text(&came["problem"]).into()));
    }
    if came["came"]["stopped"] == true {
        return Err(Trouble::Other("It was stopped.".into()));
    }
    Ok(u8::from(number(&came["came"]["failed"]) > 0))
}

/// The paths in a vault have `/` between the names. Whoever writes `\` means the same.
fn inner(path: &str) -> String {
    let path = if cfg!(windows) { path.replace('\\', "/") } else { path.to_string() };
    path.split('/').filter(|n| !n.is_empty()).collect::<Vec<_>>().join("/")
}

fn how(words: &Words) -> Result<Option<&str>> {
    match words.value("--if-exists") {
        Some(how) if !["both", "skip", "replace"].contains(&how) => usage("--if-exists is both, skip or replace."),
        how => Ok(how),
    }
}

pub async fn run(client: &Client, events: &mut Events, words: &Words) -> Result<u8> {
    let json = words.has("--json");
    let (what, rest) = words.plain.split_first().map_or(("", &[][..]), |(w, r)| (w.as_str(), r));
    let call = async |what: &str, args: Value| client.call(what, args).await.map_err(Trouble::from);
    let say = |view: &Value, line: &str| {
        if json {
            println!("{view}");
        } else if !line.is_empty() {
            println!("{line}");
        }
    };
    client.call("listen", json!({})).await?;
    let all = call("vault", json!({})).await?;
    let all = list(&all);
    let one = |word: Option<&String>| {
        let Some(word) = word else { return usage("Which vault? kaeru vault shows them.") };
        let by_number = word.parse::<usize>().ok().and_then(|n| all.get(n.checked_sub(1)?));
        let by_name = || all.iter().find(|v| text(&v["name"]).eq_ignore_ascii_case(word) || text(&v["id"]) == word);
        by_number.or_else(by_name).ok_or_else(|| Trouble::Other(format!("There is no vault \"{word}\".")))
    };
    let mine = || one(rest.first());
    let id = || Ok::<_, Trouble>(text(&mine()?["id"]).to_string());
    let path = |n: usize, what: &str| match rest.get(n) {
        Some(path) => Ok(inner(path)),
        None => usage(what.to_string()),
    };
    // Work that takes a while.
    let detach = words.has("--detach");
    match what {
        "" | "list" => {
            if json {
                println!("{}", Value::from(all.to_vec()));
            } else if all.is_empty() {
                println!("There is no vault yet. kaeru vault help shows how to make one.");
            } else {
                all.iter().enumerate().for_each(|(n, v)| println!("{}", line(n + 1, v)));
            }
        }
        "new" => {
            let Some(at) = rest.first() else { return usage("Where? kaeru vault new FOLDER") };
            let args = json!({ "path": whole(at)?, "name": words.value("--name"), "password": new_password("vault")? });
            let view = call("vault_new", args).await?;
            let n = all.len() + 1;
            say(
                &view,
                &format!("{}\nWrite the recovery key down too: kaeru vault key {n} --to FOLDER", line(n, &view)),
            );
        }
        "open" => {
            let Some(at) = rest.first() else { return usage("Where is it? kaeru vault open FOLDER") };
            let view = call("vault_open", json!({ "path": whole(at)?, "name": words.value("--name") })).await?;
            let n = all.iter().position(|v| v["id"] == view["id"]).unwrap_or(all.len()) + 1;
            say(&view, &line(n, &view));
        }
        "unlock" => {
            let v = mine()?;
            let password = secret("KAERU_PASSWORD", &format!("Password of {}:", text(&v["name"])))?;
            let view = call("vault_unlock", json!({ "id": v["id"], "password": password })).await?;
            say(&view, &format!("{} is {}.", text(&view["name"]), how_it_is(&view)));
        }
        "lock" => {
            let these = if rest.is_empty() { all.iter().collect() } else { vec![mine()?] };
            let mut waits = false;
            for v in these.into_iter().filter(|v| v["state"] != "locked" || !rest.is_empty()) {
                let view = call("vault_lock", json!({ "id": v["id"] })).await?;
                waits |= view["state"] != "locked";
                say(
                    &view,
                    &format!(
                        "{} {}.",
                        text(&view["name"]),
                        match text(&view["state"]) {
                            "locked" => "is locked".into(),
                            _ => format!("waits: {}", how_it_is(&view)),
                        }
                    ),
                );
            }
            return Ok(u8::from(waits));
        }
        "files" | "find" => {
            let args = if what == "find" {
                json!({ "id": id()?, "search": path(1, "Which name?")? })
            } else {
                json!({ "id": id()?, "path": rest.get(1).map(|p| inner(p)), "most": 20_000 })
            };
            let found = call("vault_browse", args).await?;
            if json {
                println!("{found}");
                return Ok(0);
            }
            for n in list(&found["nodes"]) {
                let name = text(&n[if what == "find" { "path" } else { "name" }]);
                match text(&n["kind"]) {
                    "folder" => println!("{:>10}  {:16}  {name}/", "", ""),
                    "link" => println!("{:>10}  {:16}  {name} (a link)", "", ""),
                    _ => println!("{:>10}  {:16}  {name}", size(number(&n["size"])), clock(&n["modified"])),
                }
            }
            if found["cut"] == true {
                println!("There is more. A longer name finds less.");
            }
            match number(&found["strange"]) {
                0 => {}
                n => eprintln!(
                    "{} here cannot be read: another key sealed it, or a sync has made a second version.",
                    files(n)
                ),
            }
        }
        "add" | "take" => {
            let if_taken = how(words)?;
            let (command, args) = if what == "add" {
                if rest.len() < 2 {
                    return usage("Which files? kaeru vault add N FILE...");
                }
                let sources = rest[1..].iter().map(|s| whole(s)).collect::<Result<Vec<_>>>()?;
                let to = words.value("--in").map(inner).unwrap_or_default();
                (
                    "vault_add",
                    json!({ "id": id()?, "sources": sources, "to": to, "if_taken": if_taken, "bin": words.has("--bin") }),
                )
            } else {
                let Some(to) = words.value("--to") else { return usage("Into which folder? --to FOLDER") };
                let paths: Vec<String> = rest.iter().skip(1).map(|p| inner(p)).collect();
                ("vault_take", json!({ "id": id()?, "paths": paths, "to": whole(to)?, "if_taken": if_taken }))
            };
            let view = call(command, args).await?;
            if let [first, more @ ..] = list(&view["taken"]) {
                let more = if more.is_empty() { String::new() } else { format!(" and {} more", more.len()) };
                return usage(format!(
                    "{}{more} is there already. Say --if-exists both, skip or replace.",
                    text(first)
                ));
            }
            if detach {
                say(&view, "It has begun.");
                return Ok(0);
            }
            let view = follow(client, events, view).await?;
            say(&view, &summary(&view["came"]));
            return end(&view);
        }
        "remove" => {
            if rest.len() < 2 {
                return usage("What should go?");
            }
            if !words.has("--yes") {
                return usage("What is removed from a vault is gone for good. Say --yes if you want that.");
            }
            let paths: Vec<String> = rest[1..].iter().map(|p| inner(p)).collect();
            let view = call("vault_remove", json!({ "id": id()?, "paths": paths, "sure": true })).await?;
            let view = if detach { view } else { follow(client, events, view).await? };
            say(&view, &if detach { "It has begun.".into() } else { summary(&view["came"]) });
            return if detach { Ok(0) } else { end(&view) };
        }
        "print" => {
            let (id, path, mut at) = (id()?, path(1, "Which file?")?, 0);
            loop {
                let part = call("vault_read", json!({ "id": id, "path": path, "at": at })).await?;
                let data = data_encoding::BASE64.decode(text(&part["data"]).as_bytes()).map_err(|e| e.to_string())?;
                std::io::stdout().write_all(&data).map_err(|e| e.to_string())?;
                at += data.len() as u64;
                if data.is_empty() || at >= number(&part["size"]) {
                    break;
                }
            }
            let _ = std::io::stdout().flush();
        }
        "lend" => {
            let lent = call("vault_lend", json!({ "id": id()?, "path": path(1, "Which file?")? })).await?;
            say(&lent, text(&lent["file"]));
        }
        "done" => {
            let (v, path) = (mine()?, path(1, "Which file?")?);
            let Some(copy) = list(&v["copies"]).iter().find(|c| text(&c["path"]) == path) else {
                return Err(Trouble::Other(format!("{path} is not lent.")));
            };
            let view = call("vault_done", json!({ "id": v["id"], "copy": copy["id"] })).await?;
            say(&view, "");
        }
        "folder" => {
            say(&call("vault_folder", json!({ "id": id()?, "path": path(1, "Which name?")? })).await?, "");
        }
        "rename" => {
            let args = json!({ "id": id()?, "from": path(1, "What?")?, "to": path(2, "Which new name?")? });
            say(&call("vault_rename", args).await?, "");
        }
        "set" => {
            let screen = match words.value("--screen") {
                None => None,
                Some(on @ ("on" | "off")) => Some(on == "on"),
                Some(_) => return usage("--screen is on or off."),
            };
            let args =
                json!({ "id": id()?, "name": words.value("--name"), "lock": screen, "idle": words.number("--idle")? });
            let view = call("vault_set", args).await?;
            say(&view, &how_it_is(&view));
        }
        "key" => {
            let v = mine()?;
            let Some(to) = words.value("--to") else { return usage("Into which folder? --to FOLDER") };
            let password = secret("KAERU_PASSWORD", &format!("Password of {}:", text(&v["name"])))?;
            let answer = call("vault_key", json!({ "id": v["id"], "password": password, "to": whole(to)? })).await?;
            say(
                &answer,
                &format!(
                    "{}\nWhoever has this file can open the vault. Print it, or put it where nobody finds it.",
                    text(&answer["file"])
                ),
            );
        }
        "password" => {
            let id = id()?;
            let old = secret("KAERU_PASSWORD", "The password of now, or the recovery key:")?;
            let args = json!({ "id": id, "old": old, "new": new_password("vault")? });
            say(&call("vault_password", args).await?, "From now on the new password opens it.");
        }
        "stop" => say(&call("vault_stop", json!({ "id": id()? })).await?, ""),
        "forget" => {
            say(
                &call("vault_forget", json!({ "id": id()? })).await?,
                "Kaeru has forgotten it. The vault is where it was.",
            );
        }
        other => return usage(format!("kaeru vault does not know \"{other}\". kaeru vault help shows everything.")),
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn paths_and_words() {
        assert_eq!(inner("/Letters//2026/"), "Letters/2026");
        assert_eq!(inner(r"a\b"), if cfg!(windows) { "a/b" } else { r"a\b" });
        let v = json!({ "state": "closing", "copies": [{ "path": "a.docx", "held": ["Word"], "problem": "" }] });
        assert_eq!(how_it_is(&v), "is about to be locked, Word has a.docx open");
        let came = json!({ "what": "add", "came": { "files": 1, "bytes": 5, "skipped": 2, "failed": 1, "named": [["x", "Gone."]] } });
        assert_eq!(summary(&came), "1 file put in, 5 B. 2 skipped, because the name is taken.\n  x: Gone.");
    }
}
