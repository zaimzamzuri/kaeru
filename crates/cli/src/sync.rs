//! `kaeru sync`: other computers, and folders that stay the same on all of them.

use crate::show::{self, size, text, time};
use crate::{Result, Trouble, Words, usage};
use link::Client;
use serde_json::{Map, Value, json};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::time::Duration;

type Events = tokio::sync::mpsc::UnboundedReceiver<Value>;

/// A path below a folder, as people write it on this system.
fn here(path: &str) -> String {
    if cfg!(windows) { path.into() } else { path.replace('\\', "/") }
}

#[cfg(not(windows))]
pub const ALONE_HELP: &str = r"Kaeru keeps folders the same on several computers, straight from one to the other.

  kaeru sync                     how it is right now
  kaeru sync help                everything about it: connecting computers, sharing folders, wishes
  kaeru offsite                  sealed backups far away: another disk, a server or S3 storage. kaeru offsite help
  kaeru vault                    folders that are really locked with a password. kaeru vault help shows how
  kaeru agents                   what AI agents may see and ask for. kaeru agents help shows how
  kaeru send                     files or the clipboard, once to another computer. kaeru send help shows how
  kaeru phone                    your folders on your phone, in its browser. kaeru phone help shows how
  kaeru quit                     end the service in the background. It goes on the next time

  --json                         answers for programs, one JSON value on each line

So that it is always there, also after a restart: kaeru-service stay, started by systemd or in a container.
Copying, dated backups on a drive and the window are only there on Windows so far.
";

pub const HELP: &str = r"Your computers talk straight to each other, sealed. There is no account and no server in between.

  kaeru sync                                     how it is right now
  kaeru sync on | off                            nothing listens to the network before you switch it on
  kaeru sync code                                shows a code for another computer, and waits until it was used
  kaeru sync pair CODE [ADDRESS]                 on the other computer. ADDRESS only if it is not found by itself
  kaeru sync forget COMPUTER                     it is not let in any more

  kaeru sync share FOLDER COMPUTER...            offers a folder to other computers
  kaeru sync take N FOLDER                       takes the offer with this number into FOLDER
  kaeru sync refuse N                            says no to it
  kaeru sync start NAME                          begins, after you have seen how much it is and how long it takes
  kaeru sync wait NAME                           follows it until everything is the same
  kaeru sync look NAME                           looks at every file of the folder now
  kaeru sync pause | resume NAME
  kaeru sync problems NAME                       what does not work, and why
  kaeru sync stop NAME                           the folder is not kept the same any more. Its files stay everywhere
  kaeru sync set [NAME]                          other wishes, see below

NAME is the name of a folder, or its number. COMPUTER is the name of a computer, or its number.

Options of share, take and set NAME:
  --way both|send|take     gives and takes, only gives, or only takes
  --keep DAYS              how long what was replaced or removed is kept in .kaeru\old (usually 30). 0: for ever
  --leave-out WHAT         a name such as node_modules or *.tmp, or a path. More than once for more of them
  --name NAME              what the folder is called
  --with COMPUTER          only of set: with whom it is shared. More than once for more of them
  --anyway                 also inside OneDrive

Options of set without a name:
  --name NAME              what this computer is called on the others
  --port PORT              where it listens (usually 22837)
  --up MB, --down MB       megabytes a second, 0 for no limit
  --every MINUTES          how often every file is looked at, in case something was not heard (usually 60)
  --hidden, --found        whether this computer answers when others in the network ask who is there

Of all: --json
";

fn number(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

fn files(n: &Value) -> String {
    let n = number(n);
    format!("{n} {}", if n == 1 { "file" } else { "files" })
}

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

/// Finds something by its number or its name.
fn find<'a>(all: &'a [Value], word: &str, names: &str, what: &str) -> Result<&'a Value> {
    let by_number = word.parse::<i64>().ok().and_then(|n| all.iter().find(|v| v["id"] == n));
    let mut by_name = all.iter().filter(|v| text(&v[names]).to_lowercase() == word.to_lowercase());
    match (by_name.next(), by_name.next(), by_number) {
        (Some(_), Some(_), _) => usage(format!("There is more than one {what} called {word}. Use its number.")),
        (Some(one), None, _) | (None, None, Some(one)) => Ok(one),
        _ => Err(Trouble::Other(format!("There is no {what} called {word}. kaeru sync shows them."))),
    }
}

fn state(s: &Value) -> String {
    let why = text(&s["why"]);
    let or = |usual: &str| if why.is_empty() { usual.to_string() } else { why.to_string() };
    match text(&s["state"]) {
        "off" => "switched off".into(),
        "paused" => "paused".into(),
        "missing" => or("The folder is not there."),
        "looking" => {
            let of = number(&s["reading"]["of"]);
            if of == 0 {
                "looks at the files".into()
            } else {
                format!("reads the files for the first time: {} of {}", size(number(&s["reading"]["bytes"])), size(of))
            }
        }
        "waiting" => or("waits for the others"),
        "comparing" => "compares the lists".into(),
        "ready" => "ready. Nothing has been copied yet".into(),
        "busy" => "at work".into(),
        "same" => "the same everywhere".into(),
        "trouble" => format!("{} not in step", files(&s["problems"])),
        other => other.into(),
    }
}

fn amounts(s: &Value) -> Vec<String> {
    let mut out = Vec::new();
    for (what, word) in [("get", "to fetch"), ("send", "to send")] {
        if number(&s[what]["files"]) > 0 {
            out.push(format!("{} in {} {word}", size(number(&s[what]["bytes"])), files(&s[what]["files"])));
        }
    }
    if let Some(ms) = s["left_ms"].as_i64().filter(|_| !out.is_empty()) {
        out.push(format!("about {}", time(ms.max(1000))));
    }
    out
}

/// What will happen when it starts.
fn forecast(s: &Value) -> String {
    let mut out = String::new();
    let all = amounts(s);
    if all.is_empty() && number(&s["small"]) == 0 {
        out += "      Nothing has to be copied.\n";
    }
    for line in all {
        out += &format!("      {line}\n");
    }
    if number(&s["conflicts"]) > 0 {
        out += &format!(
            "      {} differ. The newer one stays, the other one is kept beside it.\n",
            files(&s["conflicts"])
        );
    }
    if number(&s["old"]) > 0 {
        out += &format!(
            "      {} here are replaced or removed. They are kept in {}.\n",
            files(&s["old"]),
            here(r".kaeru\old")
        );
    }
    out
}

fn share_lines(s: &Value) -> String {
    let with: Vec<&str> = list(&s["partners"]).iter().map(|p| text(&p["name"])).collect();
    let mut out = format!("{:>4}  {}  {}  with {}\n", s["id"], text(&s["label"]), text(&s["path"]), with.join(", "));
    out += &format!("      {}", state(s));
    match text(&s["state"]) {
        "ready" => {
            out += &format!("\n{}      kaeru sync start {} begins.", forecast(s), s["id"]);
        }
        "busy" => {
            let all = amounts(s);
            if !all.is_empty() {
                out += &format!(": {}", all.join(", "));
            }
        }
        _ => {}
    }
    if !text(&s["deaf"]).is_empty() {
        out += &format!("\n      Changes here are seen every 10 minutes: {}", text(&s["deaf"]));
    }
    if number(&s["problems"]) > 0 {
        out += &format!("\n      kaeru sync problems {} shows what does not work.", s["id"]);
    }
    out
}

fn overview(v: &Value) -> String {
    let mut out = String::new();
    if v["on"] != true {
        return "Switched off: this computer listens to nobody. kaeru sync on changes that.\n".into();
    }
    let at: Vec<&str> = list(&v["addresses"]).iter().map(text).collect();
    let at = if at.is_empty() { String::new() } else { format!(", at {}", at.join(", ")) };
    out += &format!("This computer is {}{at}.\n", text(&v["name"]));
    if !text(&v["why"]).is_empty() {
        out += &format!("{}\n", text(&v["why"]));
    }
    let devices = list(&v["devices"]);
    out += if devices.is_empty() {
        "\nNo other computers yet: kaeru sync code shows a code for one.\n"
    } else {
        "\nComputers\n"
    };
    for d in devices {
        let how = match (&d["paused"], &d["connected"]) {
            (Value::Bool(true), _) => "paused",
            (_, Value::Bool(true)) => "connected",
            _ => "not there",
        };
        out += &format!("{:>4}  {}  {how}\n", d["id"], text(&d["name"]));
    }
    let shares = list(&v["shares"]);
    if !shares.is_empty() {
        out += "\nFolders\n";
    }
    for s in shares {
        out += &format!("{}\n", share_lines(s));
    }
    let offers = list(&v["offers"]);
    if !offers.is_empty() {
        out += "\nOffers\n";
    }
    for (n, o) in offers.iter().enumerate() {
        let much = if number(&o["files"]) > 0 {
            format!(", {} in {}", size(number(&o["bytes"])), files(&o["files"]))
        } else {
            String::new()
        };
        out += &format!(
            "{:>4}  {} from {}{much}. kaeru sync take {} FOLDER\n",
            n + 1,
            text(&o["label"]),
            text(&o["name"]),
            n + 1
        );
    }
    out
}

/// What somebody wishes for a folder, and nothing of what was not said.
fn wishes(words: &Words) -> Result<Map<String, Value>> {
    let mut out = Map::new();
    if let Some(way) = words.value("--way") {
        if !["both", "send", "take"].contains(&way) {
            return usage("--way needs both, send or take.");
        }
        out.insert("way".into(), way.into());
    }
    if let Some(days) = words.number("--keep")? {
        out.insert("days".into(), days.into());
    }
    if let Some(name) = words.value("--name") {
        out.insert("label".into(), name.into());
    }
    let leave = words.values("--leave-out");
    if !leave.is_empty() {
        let mut all = engine::leave::usual();
        all.extend(leave.into_iter().filter(|w| !w.is_empty()).map(String::from));
        out.insert("leave_out".into(), json!(all));
    }
    if words.has("--anyway") {
        out.insert("anyway".into(), true.into());
    }
    Ok(out)
}

fn whole(path: &str) -> Result<PathBuf> {
    std::path::absolute(path).map_err(|e| Trouble::Other(format!("{path}: {e}")))
}

pub async fn run(client: &Client, events: &mut Events, words: &Words) -> Result<u8> {
    let json = words.has("--json");
    let (what, rest) = words.plain.split_first().map_or(("", &[][..]), |(w, r)| (w.as_str(), r));
    let view = client.call("sync_view", json!({})).await?;
    let say = |value: &Value, line: String| {
        if json {
            println!("{value}");
        } else if !line.is_empty() {
            println!("{}", line.trim_end());
        }
    };
    let device = |word: &String| find(list(&view["devices"]), word, "name", "computer").map(|d| d["id"].clone());
    let share = || match rest.first() {
        Some(word) => find(list(&view["shares"]), word, "label", "folder"),
        None => usage("Which folder?"),
    };
    let offer = || {
        let n = rest.first().and_then(|w| w.parse::<usize>().ok()).unwrap_or(0);
        list(&view["offers"]).get(n.wrapping_sub(1)).ok_or(Trouble::Other("There is no offer with this number.".into()))
    };
    match what {
        "" => say(&view, overview(&view)),
        "on" | "off" => {
            let on = what == "on";
            let view = client.call("sync_set", json!({ "on": on })).await?;
            let line =
                if on { "Switched on. kaeru sync code shows a code for another computer." } else { "Switched off." };
            say(&view, line.into());
        }
        "code" => return code(client, events, &view, json).await,
        "pair" => {
            let Some(code) = rest.first() else { return usage("Which code?") };
            // It can be typed with gaps, and then it is more than one word.
            let letters = |w: &str| w.chars().filter(char::is_ascii_alphanumeric).count();
            let (mut typed, mut at) = (code.clone(), None);
            for word in &rest[1..] {
                if letters(&typed) < 12 { typed += word } else { at = Some(word.clone()) }
            }
            let done = client.call("pair_with", json!({ "code": typed, "at": at })).await?;
            say(&done, format!("Connected with {}. Share a folder: kaeru sync share FOLDER {0}", text(&done["name"])));
        }
        "forget" => {
            let Some(word) = rest.first() else { return usage("Which computer?") };
            let view = client.call("device_forget", json!({ "id": device(word)? })).await?;
            say(&view, String::new());
        }
        "share" => {
            let Some((folder, with)) = rest.split_first().filter(|(_, w)| !w.is_empty()) else {
                return usage("kaeru sync share needs a folder and at least one computer.");
            };
            let mut args = wishes(words)?;
            args.insert("path".into(), json!(whole(folder)?));
            args.insert("devices".into(), with.iter().map(device).collect::<Result<Vec<_>>>()?.into());
            let done = client.call("share_new", args.into()).await?;
            say(&done, "Offered. It begins when it was taken and started on the other computer.".into());
        }
        "take" => {
            let offer = offer()?;
            let mut args = wishes(words)?;
            args.insert("device".into(), offer["device"].clone());
            args.insert("folder".into(), offer["folder"].clone());
            match rest.get(1) {
                Some(folder) => drop(args.insert("path".into(), json!(whole(folder)?))),
                None if offer["known"] == true => {}
                None => return usage("Into which folder?"),
            }
            let done = client.call("share_take", args.into()).await?;
            say(
                &done,
                format!(
                    "Taken. kaeru sync shows in a moment how much it is, and kaeru sync start {} begins.",
                    done["id"]
                ),
            );
        }
        "refuse" => {
            let offer = offer()?;
            let args = json!({ "device": offer["device"], "folder": offer["folder"] });
            let view = client.call("share_refuse", args).await?;
            say(&view, String::new());
        }
        "start" | "look" | "stop" => {
            let how = match what {
                "start" => "share_start",
                "look" => "share_look",
                _ => "share_forget",
            };
            let view = client.call(how, json!({ "id": share()?["id"] })).await?;
            say(&view, String::new());
        }
        "pause" | "resume" => {
            let view = client.call("share_set", json!({ "id": share()?["id"], "paused": what == "pause" })).await?;
            say(&view, String::new());
        }
        "problems" => {
            let all = client.call("share_problems", json!({ "id": share()?["id"] })).await?;
            let lines: Vec<_> =
                list(&all).iter().map(|p| format!("  {}  {}", here(text(&p["path"])), text(&p["why"]))).collect();
            say(&all, if lines.is_empty() { "Everything works.".into() } else { lines.join("\n") });
        }
        "set" if rest.is_empty() => {
            let mut args = Map::new();
            for (switch, name) in [("--port", "port"), ("--up", "up"), ("--down", "down"), ("--every", "minutes")] {
                if let Some(n) = words.number(switch)? {
                    args.insert(name.into(), n.into());
                }
            }
            if let Some(name) = words.value("--name") {
                args.insert("name".into(), name.into());
            }
            for (switch, find) in [("--hidden", false), ("--found", true)] {
                if words.has(switch) {
                    args.insert("find".into(), find.into());
                }
            }
            if args.is_empty() {
                return usage("What should be different? kaeru sync help shows the options.");
            }
            say(&client.call("sync_set", args.into()).await?, String::new());
        }
        "set" => {
            let mut args = wishes(words)?;
            let with = words.values("--with");
            if !with.is_empty() {
                let all = with.iter().map(|w| device(&w.to_string())).collect::<Result<Vec<_>>>()?;
                args.insert("devices".into(), all.into());
            }
            if args.is_empty() {
                return usage("What should be different? kaeru sync help shows the options.");
            }
            args.insert("id".into(), share()?["id"].clone());
            say(&client.call("share_set", args.into()).await?, String::new());
        }
        "wait" => return wait(client, share()?["id"].clone(), json).await,
        other => return usage(format!("kaeru sync does not know \"{other}\".")),
    }
    Ok(0)
}

/// Shows a code and stays until somebody has used it.
async fn code(client: &Client, events: &mut Events, before: &Value, json: bool) -> Result<u8> {
    client.call("listen", json!({})).await?;
    let code = client.call("pair_show", json!({})).await?;
    if json {
        println!("{code}");
    } else {
        let at: Vec<&str> = list(&code["addresses"]).iter().map(text).collect();
        println!("{}\n\nOn the other computer: kaeru sync on, and then kaeru sync pair {0}", text(&code["code"]));
        // In a container only the user knows it.
        let at = at.first().unwrap_or(&"ADDRESS-OF-THIS-COMPUTER");
        println!("If it is not found: kaeru sync pair {} {at}", text(&code["code"]));
        println!("The code works once, for {} minutes.", number(&code["seconds"]) / 60);
    }
    let known: Vec<&Value> = list(&before["devices"]).iter().map(|d| &d["mark"]).collect();
    while let Some(event) = events.recv().await {
        if event["event"] != "sync" {
            continue;
        }
        let new = list(&event["sync"]["devices"]).iter().find(|d| !known.contains(&&d["mark"]));
        if let Some(new) = new {
            if json {
                println!("{new}");
            } else {
                println!("Connected with {}.", text(&new["name"]));
            }
            return Ok(0);
        }
        if text(&event["sync"]["code"]) != text(&code["code"]) {
            return Err(Trouble::Other("The code is not good any more.".into()));
        }
    }
    Err(Trouble::Other("The connection to Kaeru is gone.".into()))
}

/// Follows a folder until everything is the same.
async fn wait(client: &Client, id: Value, json: bool) -> Result<u8> {
    let live = !json && std::io::stdout().is_terminal();
    let mut settled = 0;
    loop {
        let view = client.call("sync_view", json!({})).await?;
        let Some(s) = list(&view["shares"]).iter().find(|s| s["id"] == id) else {
            return Err(Trouble::Other("This folder is not shared any more.".into()));
        };
        let line = std::iter::once(state(s)).chain(amounts(s)).collect::<Vec<_>>().join(", ");
        if live {
            let width = show::width().saturating_sub(1);
            print!("\r{:<width$.width$}", line);
            let _ = std::io::stdout().flush();
        }
        let over = match text(&s["state"]) {
            "same" => Some(0),
            // It may only be waiting for a program that has the file open.
            "trouble" => {
                settled += 1;
                (settled > 20).then_some(3)
            }
            "off" | "paused" | "ready" => Some(1),
            _ => {
                settled = 0;
                None
            }
        };
        if let Some(code) = over {
            if json {
                println!("{s}");
            } else {
                println!("{}{line}", if live { "\r" } else { "" });
            }
            return Ok(code);
        }
        tokio::time::sleep(Duration::from_millis(300)).await;
    }
}
