//! `kaeru send`: files, or what was copied, once to another computer.

use crate::show::{size, text, time};
use crate::{Result, Trouble, Words, usage};
use link::Client;
use serde_json::{Map, Value, json};
use std::fmt::Write as _;
use std::io::{IsTerminal, Write as _};
use std::path::PathBuf;

type Events = tokio::sync::mpsc::UnboundedReceiver<Value>;

pub const HELP: &str = r"Sends something once to another of your computers. Connect them first: kaeru sync help shows how.

  kaeru send PATH... --to COMPUTER       files and folders. It waits until they are there
  kaeru send --clipboard --to COMPUTER   what is in the clipboard. Files that were copied go as files
  kaeru send                             what is on its way, and what waits for your answer

  kaeru send take N [FOLDER]             yes to what another computer sends. Without FOLDER it goes to the usual one
  kaeru send stop N                      no to it, or stops it. What is there already stays
  kaeru send copy N                      puts something from the clipboard of another computer into the one here
  kaeru send problems N                  what did not arrive, and why
  kaeru send clear                       takes what is over off the list

  kaeru send allow COMPUTER              what goes without a question, with the options below
  kaeru send set --inbox FOLDER          where things go if you say nothing else

Options of allow, each on or off:
  --files                                what it sends comes in without a question
  --clipboard-in                         what it sends of its clipboard goes into the one here
  --clipboard-out                        what is copied here goes there by itself. Never what looks like a password

  --no-wait                              does not wait until it is there
  --json                                 answers for programs, one JSON value on each line
";

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}
fn number(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}
fn files(n: u64) -> String {
    format!("{n} {}", if n == 1 { "file" } else { "files" })
}

fn state(p: &Value) -> String {
    let (out, name) = (p["out"] == true, text(&p["name"]));
    let missed = match number(&p["missed"]) {
        0 => String::new(),
        n => format!(", {} did not come along", files(n)),
    };
    let why = text(&p["why"]);
    match text(&p["stage"]) {
        "counting" => "looks at the files".into(),
        "asked" if out => format!("waits for {name}{missed}"),
        "asked" => "waits for your answer: kaeru send take or stop".into(),
        "going" if !why.is_empty() => why.into(),
        "going" => {
            let (here, all) = (number(&p["here_bytes"]), number(&p["bytes"]));
            let left = p["left_ms"].as_i64().map_or(String::new(), |ms| format!(", {} left", time(ms.max(1000))));
            format!("{} of {}, {}/s{left}", size(here), size(all), size(number(&p["speed"])))
        }
        "done" => format!("there{missed}"),
        "refused" if out => format!("{name} said no"),
        "refused" => "you said no".into(),
        _ if why.is_empty() => "stopped".into(),
        _ => format!("stopped. {why}"),
    }
}

fn overview(view: &Value) -> String {
    if view["on"] != true {
        return "The connection to your other computers is switched off. kaeru sync on changes that.\n".into();
    }
    let mut out = String::new();
    for c in list(&view["clips"]) {
        let _ = writeln!(
            out,
            "{:>4}  {} sent a {} from its clipboard: kaeru send copy {0}",
            c["id"].to_string(),
            text(&c["name"]),
            text(&c["kind"])
        );
    }
    for p in list(&view["parcels"]) {
        let way = if p["out"] == true { "to" } else { "from" };
        let _ = writeln!(
            out,
            "{:>4}  {} {way} {}, {}, {}: {}",
            p["id"].to_string(),
            text(&p["label"]),
            text(&p["name"]),
            files(number(&p["files"])),
            size(number(&p["bytes"])),
            state(p)
        );
        if p["out"] == false && ["going", "done"].contains(&text(&p["stage"])) {
            let _ = writeln!(out, "      {}", text(&p["to"]));
        }
    }
    if out.is_empty() {
        out += "Nothing is on its way.\n";
    }
    let _ = writeln!(out, "\nWithout another wish things go to {}", text(&view["inbox_now"]));
    out
}

/// Finds a computer by its number or its name.
fn computer(view: &Value, word: &str) -> Result<i64> {
    let all = list(&view["devices"]);
    let named: Vec<&Value> = all.iter().filter(|d| text(&d["name"]).to_lowercase() == word.to_lowercase()).collect();
    let one = match named.as_slice() {
        [one] => Some(*one),
        [] => word.parse::<i64>().ok().and_then(|n| all.iter().find(|d| d["id"] == n)),
        _ => return usage(format!("There is more than one computer called {word}. Use its number.")),
    };
    one.and_then(|d| d["id"].as_i64())
        .ok_or_else(|| Trouble::Other(format!("There is no computer called {word}. kaeru sync shows them.")))
}

pub async fn run(client: &Client, events: &mut Events, words: &Words) -> Result<u8> {
    let json = words.has("--json");
    let view = client.call("sync_view", json!({})).await?;
    let say = |value: &Value, line: &str| {
        if json {
            println!("{value}");
        } else if !line.is_empty() {
            println!("{line}");
        }
    };
    if let Some(to) = words.value("--to") {
        let device = computer(&view, to)?;
        if words.has("--clipboard") {
            if !words.plain.is_empty() {
                return usage("Either files or the clipboard, and not both.");
            }
            let sent = client.call("send_clip", json!({ "device": device })).await?;
            return match sent["files"].as_i64() {
                Some(id) => follow(client, events, id, words).await,
                None => {
                    say(&sent, "Sent.");
                    Ok(0)
                }
            };
        }
        if words.plain.is_empty() {
            return usage("What should be sent?");
        }
        let whole = |p: &String| std::path::absolute(p).map_err(|e| Trouble::Other(format!("{p}: {e}")));
        let paths = words.plain.iter().map(whole).collect::<Result<Vec<PathBuf>>>()?;
        let id = client.call("send_new", json!({ "device": device, "paths": paths })).await?["id"].as_i64();
        return follow(client, events, id.unwrap_or(0), words).await;
    }
    let (what, rest) = words.plain.split_first().map_or(("", &[][..]), |(w, r)| (w.as_str(), r));
    let id = || match rest.first().map(|w| w.parse::<i64>()) {
        Some(Ok(id)) => Ok(id),
        _ => usage("Which number? kaeru send shows them."),
    };
    match what {
        "" => say(&view, overview(&view).trim_end()),
        "take" => {
            let id = id()?;
            let to = rest.get(1).map(std::path::absolute).transpose().map_err(|e| e.to_string())?;
            client.call("send_take", json!({ "id": id, "to": to })).await?;
            return follow(client, events, id, words).await;
        }
        "stop" => say(&client.call("send_stop", json!({ "id": id()? })).await?, "Stopped."),
        "copy" => say(&client.call("send_clip_take", json!({ "id": id()? })).await?, "It is in the clipboard."),
        "clear" => say(&client.call("send_clear", json!({})).await?, ""),
        "problems" => {
            let all = client.call("send_problems", json!({ "id": id()? })).await?;
            let lines: Vec<String> =
                list(&all).iter().map(|p| format!("{}: {}", text(&p["path"]), text(&p["why"]))).collect();
            say(&all, &lines.join("\n"));
        }
        "allow" => {
            let Some(name) = rest.first() else { return usage("Which computer?") };
            let mut args = Map::new();
            args.insert("id".into(), computer(&view, name)?.into());
            for (switch, name) in
                [("--files", "takes"), ("--clipboard-in", "clips_in"), ("--clipboard-out", "clips_out")]
            {
                match words.value(switch) {
                    None => {}
                    Some("on") => drop(args.insert(name.into(), true.into())),
                    Some("off") => drop(args.insert(name.into(), false.into())),
                    Some(_) => return usage(format!("{switch} is on or off.")),
                }
            }
            if args.len() < 2 {
                return usage("What should be allowed? --files, --clipboard-in or --clipboard-out says it.");
            }
            say(&client.call("device_set", args.into()).await?, "");
        }
        "set" => {
            let Some(folder) = words.value("--inbox") else { return usage("Where to? --inbox FOLDER says it.") };
            let folder = std::path::absolute(folder).map_err(|e| e.to_string())?;
            say(&client.call("sync_set", json!({ "inbox": folder })).await?, "");
        }
        other => return usage(format!("To which computer? --to says it. Or kaeru send does not know \"{other}\".")),
    }
    Ok(0)
}

/// Shows how far it is until it is over.
async fn follow(client: &Client, events: &mut Events, id: i64, words: &Words) -> Result<u8> {
    let json = words.has("--json");
    client.call("listen", json!({})).await?;
    let mut view = client.call("sync_view", json!({})).await?;
    let live = std::io::stdout().is_terminal() && !json;
    let mut last = String::new();
    loop {
        let Some(p) = list(&view["parcels"]).iter().find(|p| p["id"] == id) else {
            return Err(Trouble::Other("This is not there any more.".into()));
        };
        let over = ["done", "refused", "stopped"].contains(&text(&p["stage"]));
        let line = state(p);
        let ends = over || words.has("--no-wait");
        if json && ends {
            println!("{p}");
        } else if live {
            print!("\r\x1b[2K{line}");
            let _ = std::io::stdout().flush();
        } else if !json && line != last && (ends || text(&p["stage"]) != "going") {
            println!("{line}");
        }
        last = line;
        if ends {
            if live {
                println!();
            }
            return Ok(u8::from(over && (text(&p["stage"]) != "done" || number(&p["missed"]) > 0)));
        }
        view = loop {
            match events.recv().await {
                Some(mut e) if e["event"] == "sync" => break e["sync"].take(),
                Some(_) => {}
                None => return Err(Trouble::Other("The connection to Kaeru is gone.".into())),
            }
        };
    }
}
