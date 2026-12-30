//! `kaeru offsite`: backups somewhere else, sealed before they leave the computer.

use crate::show::{self, size, text, time};
use crate::{Result, Trouble, Words, usage};
use link::Client;
use serde_json::{Map, Value, json};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;

type Events = tokio::sync::mpsc::UnboundedReceiver<Value>;

pub const HELP: &str = r"A backup far away, for the day on which the computer and everything beside it is gone. It is sealed before it leaves the
computer, and nothing goes twice.

  kaeru offsite                                      all of them
  kaeru offsite estimate FOLDER... --at PLACE        how much there is, how fast it goes, and how many days it takes
  kaeru offsite new FOLDER... --at PLACE [--name NAME]
                                                     makes one, and asks for a new password. Without the password
                                                     nobody can open it again, not even you
  kaeru offsite now N                                makes a new date now
  kaeru offsite stop N                               stops what it does. It goes on from there the next time
  kaeru offsite dates N                              its dates
  kaeru offsite files N DATE [FOLDER]                what was in it then. Asks for the password
  kaeru offsite find N DATE NAME                     where a file was then
  kaeru offsite restore N DATE [PATH...] --to FOLDER | --original
                                                     brings back everything, or these files and folders
  kaeru offsite check N                              reads everything that is there and compares it. That is as much
                                                     to download as is there
  kaeru offsite open --at PLACE                      one that is there already, on a new computer. The place and the
                                                     password are enough
  kaeru offsite continue N [FOLDER...]               this computer goes on with an opened one
  kaeru offsite set N                                other wishes, see below
  kaeru offsite pin | unpin N DATE                   a pinned date stays until you remove it
  kaeru offsite remove N DATE...                     removes these dates
  kaeru offsite key N --to FOLDER                    writes the recovery key into a file, for paper or a safe
  kaeru offsite password N                           another password
  kaeru offsite forget N                             Kaeru forgets it. Everything stays at the place

PLACE is one of these. Take a folder that is only for this backup.
  D:\far or \\nas\backup\pc                a folder
  ssh://me@server/~/backup                 a server that ssh reaches without a question. ~ is your folder there
  s3://bucket/folder --endpoint HOST       S3 storage of any provider. --region if it needs one, --key for the number
                                           of the key. It asks for the key itself

Options of new and set:
  --every MINUTES     how often it comes by itself (usually 1440, once a day). 0: only by hand
  --leave-out WHAT    a name such as node_modules or *.tmp, or a path. More than once for more of them
  --mbit N            megabits a second at most, 0 for no limit
  --metered on|off    whether it also comes by itself on a metered connection (usually off, only known on Windows)
  --battery on|off    whether it also comes by itself without the plug (usually on)
  --online            also files that have to be downloaded first (OneDrive and others)
  --latest N, --days N, --weeks N, --months N
                      so many of the last dates stay, and of so many days, weeks and months one each

Options of restore: --if-exists both | skip | replace. Of new, now and restore: --detach. Of all: --json
For scripts: KAERU_PASSWORD, KAERU_NEW_PASSWORD and KAERU_S3_SECRET are taken instead of asking.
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

pub fn whole(path: &str) -> Result<PathBuf> {
    std::path::absolute(path).map_err(|e| Trouble::Other(format!("{path}: {e}")))
}

pub fn clock(ms: &Value) -> String {
    let t = platform::local(ms.as_i64().unwrap_or(0));
    format!("{}-{:02}-{:02} {:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute)
}

/// Asks for something that nobody beside the user should see.
pub fn secret(from: &str, question: &str) -> Result<String> {
    if let Ok(given) = std::env::var(from) {
        return Ok(given);
    }
    // A script can also write it into this program, one line for each question.
    let typed = std::io::stdin().is_terminal();
    let unseen = if typed { Some(platform::unseen().map_err(|e| e.to_string())?) } else { None };
    if typed {
        eprint!("{question} ");
        let _ = std::io::stderr().flush();
    }
    let mut line = String::new();
    let read = std::io::stdin().read_line(&mut line);
    drop(unseen);
    if typed {
        eprintln!();
    }
    match read {
        Ok(n) if n > 0 => Ok(line.trim_end_matches(['\r', '\n']).into()),
        _ => Err(Trouble::Other(format!("{question} Nobody has answered. {from} says it for a script."))),
    }
}

pub fn new_password(what: &str) -> Result<String> {
    if let Ok(given) = std::env::var("KAERU_NEW_PASSWORD") {
        return Ok(given);
    }
    eprintln!("Choose a password. Without it nobody can open this {what} again, not even you, and not even Kaeru.");
    let one = secret("KAERU_NEW_PASSWORD", "New password:")?;
    if one != secret("KAERU_NEW_PASSWORD", "The same again:")? {
        return Err(Trouble::Other("These are two different ones.".into()));
    }
    Ok(one)
}

/// The place, and the secret that belongs to it.
fn place(words: &Words) -> Result<(Value, String)> {
    let Some(at) = words.value("--at") else { return usage("Where? --at says it. kaeru offsite help shows how.") };
    if let Some(rest) = at.strip_prefix("s3://") {
        let (bucket, folder) = rest.split_once('/').unwrap_or((rest, ""));
        let Some(endpoint) = words.value("--endpoint") else {
            return usage("S3 storage needs --endpoint, such as s3.eu-central-1.amazonaws.com. The provider tells it.");
        };
        let given = std::env::var("KAERU_S3_KEY").ok();
        let Some(key) = words.value("--key").map(String::from).or(given) else {
            return usage("S3 storage needs --key, the number of your key. The provider calls it the access key ID.");
        };
        let region = words.value("--region").unwrap_or_default();
        let place = json!({ "kind": "s3", "endpoint": endpoint, "region": region, "bucket": bucket, "folder": folder, "key": key });
        return Ok((place, secret("KAERU_S3_SECRET", "Secret access key:")?));
    }
    if let Some(rest) = at.strip_prefix("ssh://") {
        let Some((host, folder)) = rest.split_once('/') else {
            return usage("Which folder there? ssh://me@server/~/backup");
        };
        let (user, host) = host.rsplit_once('@').unwrap_or(("", host));
        let (host, port) = match host.rsplit_once(':') {
            Some((host, port)) => match port.parse::<u16>() {
                Ok(port) => (host, port),
                Err(_) => return usage("The port is not right."),
            },
            None => (host, 0),
        };
        let folder = folder.strip_prefix("~/").map_or_else(|| format!("/{folder}"), String::from);
        let identity = words.value("--identity").unwrap_or_default();
        let place =
            json!({ "kind": "ssh", "host": host, "user": user, "port": port, "folder": folder, "identity": identity });
        return Ok((place, String::new()));
    }
    if at.contains("://") {
        return usage("The place is a folder, ssh://… or s3://….");
    }
    Ok((json!({ "kind": "folder", "path": whole(at)? }), String::new()))
}

/// The wishes as they are, with what was said now.
fn wishes(words: &Words, now: &Value) -> Result<Option<Value>> {
    let mut out = now.as_object().cloned().unwrap_or_else(Map::new);
    let mut changed = false;
    for (switch, name) in [("--every", "every"), ("--mbit", "limit")] {
        if let Some(n) = words.number(switch)? {
            out.insert(name.into(), n.into());
            changed = true;
        }
    }
    let leave = words.values("--leave-out");
    if !leave.is_empty() {
        let mut all = engine::leave::usual();
        all.extend(leave.into_iter().filter(|w| !w.is_empty()).map(String::from));
        out.insert("leave_out".into(), json!(all));
        changed = true;
    }
    if words.has("--online") {
        out.insert("online".into(), true.into());
        changed = true;
    }
    for name in ["metered", "battery"] {
        match words.value(&format!("--{name}")) {
            None => continue,
            Some(on @ ("on" | "off")) => drop(out.insert(name.into(), (on == "on").into())),
            Some(_) => return usage(format!("--{name} is on or off.")),
        }
        changed = true;
    }
    let mut keep = Map::new();
    for (switch, name) in [("--latest", "latest"), ("--days", "days"), ("--weeks", "weeks"), ("--months", "months")] {
        if let Some(n) = words.number(switch)? {
            keep.insert(name.into(), n.into());
        }
    }
    if !keep.is_empty() {
        // What was not said stays as it is.
        let usual = json!({ "latest": 3, "hours": 0, "days": 30, "weeks": 52, "months": null });
        let mut all = out.get("keep").unwrap_or(&usual).as_object().cloned().unwrap_or_default();
        all.extend(keep);
        out.insert("keep".into(), all.into());
        changed = true;
    }
    Ok(changed.then(|| out.into()))
}

fn date_line(d: &Value) -> String {
    let mut line =
        format!("  {:<21} {:>14} {:>9}", text(&d["date"]), files(number(&d["files"])), size(number(&d["bytes"])));
    line += &format!("   {} new, {}", number(&d["new_files"]), size(number(&d["new_bytes"])));
    if number(&d["gone"]) > 0 {
        line += &format!(", {} deleted", number(&d["gone"]));
    }
    if number(&d["older"]) > 0 {
        line += &format!(", {} in an older version", number(&d["older"]));
    }
    if number(&d["missed"]) > 0 {
        line += &format!(", {} could not be read", number(&d["missed"]));
    }
    line += if d["broken"] == true { "   something of it is missing there" } else { "" };
    line + if d["pinned"] == true { "   pinned" } else { "" }
}

fn says(what: &str) -> &'static str {
    match what {
        "looking" => "looks what is new",
        "sending" => "sends",
        "listing" => "writes the list",
        "tidying" => "removes old dates",
        "fetching" => "fetches",
        _ => "checks",
    }
}

fn how_it_is(b: &Value) -> String {
    let dates = list(&b["dates"]);
    let mut parts = vec![match dates {
        [] => "nothing is safe there yet".to_string(),
        [one] => format!("1 date, {}", text(&one["date"])),
        more => format!("{} dates, the last one {}", more.len(), text(&more[0]["date"])),
    }];
    if number(&b["stored"]) > 0 {
        parts.push(format!("{} there", size(number(&b["stored"]))));
    }
    if !b["work"].is_null() {
        parts.push(says(text(&b["work"]["phase"])).into());
        return parts.join(", ");
    }
    if !text(&b["problem"]).is_empty() {
        parts.push(text(&b["problem"]).trim_end_matches('.').into());
    } else if let Some(done) = b["done"].as_i64().filter(|_| !list(&b["sources"]).is_empty()) {
        parts.push(format!("everything was there on {}", clock(&done.into())));
    }
    if list(&b["sources"]).is_empty() {
        parts.push("only opened".into());
    } else if b["waits"] == "metered" {
        parts.push("waits for a connection that is not metered".into());
    } else if b["waits"] == "battery" {
        parts.push("waits for the plug".into());
    } else if b["next"].is_i64() {
        parts.push(format!("the next one {}", clock(&b["next"])));
    } else {
        parts.push("only by hand".into());
    }
    parts.join(", ")
}

fn lines(b: &Value) -> String {
    let note = text(&b["last"]["note"]);
    let note = if note.is_empty() { String::new() } else { format!("\n      {note}") };
    format!("{:>4}  {}  →  {}\n      {}{note}", b["id"], text(&b["name"]), text(&b["where"]), how_it_is(b))
}

fn progress(work: &Value) -> String {
    let (all, done) = (number(&work["all"]), number(&work["done"]));
    let phase = text(&work["phase"]);
    let mut parts = Vec::new();
    if phase == "looking" {
        parts.push(format!("{}, {}   {}", files(number(&work["files"])), says(phase), size(all)));
    } else if ["sending", "fetching", "checking"].contains(&phase) && all > 0 && work["what"] != "learn" {
        parts.push(format!("{:>3} %   {} of {}", done * 100 / all, size(done), size(all)));
        if number(&work["speed"]) > 0 {
            parts.push(format!("{}/s", size(number(&work["speed"]))));
        }
        if let Some(left) = work["left"].as_i64() {
            parts.push(format!("{} left", time(left)));
        }
        if phase == "sending" {
            parts.push(format!("{} sent", size(number(&work["sent"]))));
        }
    } else {
        parts.push(says(phase).into());
    }
    let line = parts.join("   ");
    let room = show::width().saturating_sub(line.chars().count() + 3);
    let name = text(&work["name"]);
    let long = name.chars().count();
    let name = if long <= room {
        name.into()
    } else if room > 8 {
        format!("…{}", name.chars().skip(long + 1 - room).collect::<String>())
    } else {
        String::new()
    };
    format!("{line}   {name}")
}

/// Waits until Kaeru does nothing with this backup any more.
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
            let mine = event["event"] == "offsite" && event["backup"]["id"] == now["id"];
            if mine && !event["backup"]["work"].is_null() {
                break event["backup"].take();
            }
            // This can still be the message of something before. Only the answer to a question says how it is now.
            if mine || event["event"] == "afresh" {
                break client.call("offsite_view", json!({ "id": now["id"] })).await?;
            }
        };
    }
    if live {
        eprint!("\r{}\r", " ".repeat(show::width()));
    }
    Ok(now)
}

/// How a restore, a look or a check ended.
fn came(view: &Value) -> Result<&Value> {
    let came = &view["came"];
    if came["stopped"] == true {
        return Err(Trouble::Other("It was stopped.".into()));
    }
    match text(&came["problem"]) {
        "" => Ok(&came["done"]),
        why => Err(Trouble::Other(why.into())),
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
    let id = || match rest.first().map(|w| w.parse::<i64>()) {
        Some(Ok(id)) => Ok(id),
        _ => usage("Which backup? kaeru offsite shows their numbers."),
    };
    let date = async |id: i64| -> Result<String> {
        match rest.get(1).map(String::as_str) {
            None => usage("Which date? kaeru offsite dates shows them, and latest is the last one."),
            Some("latest") => {
                let view = call("offsite_view", json!({ "id": id })).await?;
                let last = list(&view["dates"]).first().map(|d| text(&d["date"]).to_string());
                last.ok_or_else(|| Trouble::Other("There is no date yet.".into()))
            }
            Some(date) => Ok(date.into()),
        }
    };
    // It stays open for some minutes, so not every question needs the password again.
    let unlock = async |id: i64| -> Result<()> {
        let view = call("offsite_view", json!({ "id": id })).await?;
        if view["open"].is_null() || std::env::var_os("KAERU_PASSWORD").is_some() {
            let question = format!("Password of {}, or its recovery key:", text(&view["name"]));
            call("offsite_unlock", json!({ "id": id, "password": secret("KAERU_PASSWORD", &question)? })).await?;
        }
        Ok(())
    };
    let sources = |from: &[String]| from.iter().map(|s| whole(s)).collect::<Result<Vec<_>>>();
    client.call("listen", json!({})).await?;
    match what {
        "" | "list" => {
            let all = call("offsite", json!({})).await?;
            say(&all, "");
            if !json {
                match list(&all) {
                    [] => println!("No backups somewhere else yet. kaeru offsite help shows how to make one."),
                    all => all.iter().for_each(|b| println!("{}", lines(b))),
                }
            }
        }
        "estimate" => {
            if rest.is_empty() {
                return usage("Which folders?");
            }
            let (place, secret) = place(words)?;
            let wishes = wishes(words, &Value::Null)?;
            let args = json!({ "sources": sources(rest)?, "place": place, "secret": secret, "wishes": wishes });
            let mut now = call("offsite_estimate", args).await?;
            let live = std::io::stderr().is_terminal();
            while now["ready"] != true {
                if live {
                    let line = format!(
                        "{}, {}   measures the way there",
                        files(number(&now["files"])),
                        size(number(&now["bytes"]))
                    );
                    eprint!("\r{line:<0$}", show::width());
                    let _ = std::io::stderr().flush();
                }
                tokio::time::sleep(std::time::Duration::from_millis(250)).await;
                now = call("offsite_estimate_view", json!({})).await?;
            }
            if live {
                eprint!("\r{}\r", " ".repeat(show::width()));
            }
            say(&now, "");
            if !text(&now["problem"]).is_empty() {
                return Err(Trouble::Other(text(&now["problem"]).into()));
            }
            if !json {
                println!("{} in {}.", size(number(&now["bytes"])), files(number(&now["files"])));
                let (speed, left) = (number(&now["speed"]), now["time"].as_i64().unwrap_or(0).max(1000));
                println!(
                    "Measured: {}/s. The first time takes about {}. Later only what is new goes.",
                    size(speed),
                    time(left)
                );
                if number(&now["online"]) > 0 {
                    println!(
                        "{} are only in the cloud and stay out. --online downloads them.",
                        files(number(&now["online"]))
                    );
                }
            }
        }
        "new" | "now" => {
            let view = if what == "now" {
                call("offsite_now", json!({ "id": id()? })).await?
            } else {
                if rest.is_empty() {
                    return usage("Which folders?");
                }
                let (sources, (place, secret)) = (sources(rest)?, place(words)?);
                call("offsite_try", json!({ "place": place, "secret": secret })).await?;
                let mut new =
                    json!({ "sources": sources, "place": place, "secret": secret, "name": words.value("--name") });
                new["wishes"] = json!(wishes(words, &Value::Null)?);
                new["password"] = new_password("backup")?.into();
                call("offsite_new", new).await?
            };
            if !json && what == "new" {
                println!("Backup {} goes to {}.", view["id"], text(&view["where"]));
            }
            if words.has("--detach") {
                say(&view, "");
                return Ok(0);
            }
            let before = list(&view["dates"]).first().map(|d| d["date"].clone());
            let view = follow(client, events, view).await?;
            say(&view, "");
            if !text(&view["problem"]).is_empty() {
                return Err(Trouble::Other(text(&view["problem"]).into()));
            }
            if !json {
                match list(&view["dates"]) {
                    [] => println!("Nothing is safe there yet. It goes on from here the next time."),
                    [last, ..] if before.as_ref() == Some(&last["date"]) => {
                        println!("Nothing has changed since {}.", text(&last["date"]))
                    }
                    [last, ..] => {
                        println!("{}, {} sent", date_line(last).trim_start(), size(number(&view["last"]["sent"])))
                    }
                }
                for missed in list(&view["last"]["missed"]).iter().take(20) {
                    println!("  {}: {}", text(&missed[0]), text(&missed[1]));
                }
                for (name, what) in [("online", "files that are only in the cloud"), ("links", "links")] {
                    if number(&view["last"][name]) > 0 {
                        println!("{} {what} were left out.", number(&view["last"][name]));
                    }
                }
                if !text(&view["last"]["note"]).is_empty() {
                    println!("{}", text(&view["last"]["note"]));
                }
                if what == "new" {
                    println!(
                        "For the day on which the password is forgotten: kaeru offsite key {} --to FOLDER",
                        view["id"]
                    );
                }
            }
            return Ok(if list(&view["last"]["missed"]).is_empty() { 0 } else { 3 });
        }
        "stop" => say(&call("offsite_stop", json!({ "id": id()? })).await?, ""),
        "dates" => {
            let view = call("offsite_view", json!({ "id": id()? })).await?;
            say(&view["dates"], "");
            if !json {
                println!("{}", lines(&view));
                list(&view["dates"]).iter().for_each(|d| println!("{}", date_line(d)));
            }
        }
        "files" | "find" => {
            let id = id()?;
            let date = date(id).await?;
            let word = rest.get(2).cloned().unwrap_or_default();
            let (path, search) = if what == "find" { ("", word.as_str()) } else { (word.as_str(), "") };
            if what == "find" && search.is_empty() {
                return usage("Which name?");
            }
            unlock(id).await?;
            let path = path.replace('/', "\\");
            let mut from = 0;
            loop {
                let asked = json!({ "id": id, "date": date, "path": path.trim_end_matches('\\'), "search": search, "from": from });
                let seen = call("offsite_browse", asked).await?;
                for e in list(&seen["entries"]) {
                    let old =
                        if e["old"].is_null() { String::new() } else { format!("  as it was on {}", text(&e["old"])) };
                    let mut path = text(&e["path"]).replace('\\', std::path::MAIN_SEPARATOR_STR);
                    if e["folder"] == true {
                        path.push(std::path::MAIN_SEPARATOR);
                    }
                    if !e["link"].is_null() {
                        path += &format!(" → {}", text(&e["link"]));
                    }
                    say(e, &format!("{:>9}  {path}{old}", size(number(&e["size"]))));
                }
                from += list(&seen["entries"]).len();
                if list(&seen["entries"]).is_empty() || from as u64 >= number(&seen["all"]) {
                    break;
                }
            }
            if from == 0 && !json {
                println!("Nothing.");
            }
        }
        "restore" => {
            let id = id()?;
            let date = date(id).await?;
            let paths: Vec<String> =
                rest.iter().skip(2).map(|p| p.replace('/', "\\").trim_end_matches('\\').into()).collect();
            let how = words.value("--if-exists");
            if how.is_some_and(|h| !["both", "skip", "replace"].contains(&h)) {
                return usage("--if-exists is both, skip or replace.");
            }
            let mut args = json!({ "id": id, "date": date, "paths": paths, "if_there": how });
            match (words.value("--to"), words.has("--original")) {
                (Some(to), false) => args["to"] = json!(whole(to)?),
                (None, true) => args["original"] = true.into(),
                _ => return usage("Where to? --to FOLDER, or --original for where the files were."),
            }
            unlock(id).await?;
            if words.has("--original") && how.is_none() {
                // Nothing is written where the user works before they know what it would change.
                let mut look = args.clone();
                look["look"] = true.into();
                let begin = call("offsite_restore", look).await?;
                let view = follow(client, events, begin).await?;
                let plan = came(&view)?;
                if number(&plan["other"]) > 0 {
                    let (other, all) = (number(&plan["other"]), number(&plan["files"]));
                    return usage(format!(
                        "{} of {} are there in another version. --if-exists says what to do: both puts the old\nones beside them, skip leaves them as they are, replace brings the old ones back in their place.",
                        other,
                        files(all)
                    ));
                }
            }
            let begin = call("offsite_restore", args).await?;
            if words.has("--detach") {
                say(&begin, "It is on its way.");
                return Ok(0);
            }
            let view = follow(client, events, begin).await?;
            let done = came(&view)?;
            say(done, &format!("Back: {}, {}.", files(number(&done["files"])), size(number(&done["bytes"]))));
            if !json {
                for (name, what) in [("there", "there already"), ("skipped", "left as they are"), ("failed", "failed")]
                {
                    if number(&done[name]) > 0 {
                        println!("{}{}, {}.", what[..1].to_uppercase(), &what[1..], files(number(&done[name])));
                    }
                }
                for one in list(&done["named"]) {
                    println!("  {}: {}", text(&one[0]), text(&one[1]));
                }
            }
            return Ok(if number(&done["failed"]) > 0 { 3 } else { 0 });
        }
        "check" => {
            let begin = call("offsite_check", json!({ "id": id()? })).await?;
            let view = follow(client, events, begin).await?;
            let done = came(&view)?;
            let lost = number(&done["lost"]);
            let good = format!("Everything that is there is as it was written: {}.", size(number(&done["bytes"])));
            let bad = format!(
                "{lost} packs are missing or damaged. What is still here of them goes again with the next run."
            );
            say(done, if lost == 0 { &good } else { &bad });
            return Ok(if lost > 0 { 3 } else { 0 });
        }
        "open" => {
            let (place, key) = place(words)?;
            let question = "Password of the backup, or its recovery key:";
            let password = secret("KAERU_PASSWORD", question)?;
            let view = call("offsite_open", json!({ "place": place, "secret": key, "password": password })).await?;
            say(&view, &lines(&view));
            if !json {
                println!("kaeru offsite restore {} latest --to FOLDER brings everything back.", view["id"]);
                println!("kaeru offsite continue {} lets this computer go on with it.", view["id"]);
            }
        }
        "continue" => {
            let id = id()?;
            unlock(id).await?;
            let mut args = json!({ "id": id });
            if rest.len() > 1 {
                args["sources"] = json!(sources(&rest[1..])?);
            }
            let begin = call("offsite_go_on", args).await?;
            let view = follow(client, events, begin).await?;
            came(&view)?;
            say(&view, &lines(&view));
        }
        "set" => {
            let id = id()?;
            let now = call("offsite_view", json!({ "id": id })).await?;
            let mut args = json!({ "id": id, "name": words.value("--name"), "wishes": wishes(words, &now["wishes"])? });
            if words.has("--at") {
                let (place, secret) = place(words)?;
                (args["place"], args["secret"]) = (place, secret.into());
            }
            let view = call("offsite_set", args).await?;
            say(&view, &lines(&view));
        }
        "pin" | "unpin" => {
            let id = id()?;
            let date = date(id).await?;
            say(&call("offsite_pin", json!({ "id": id, "date": date, "on": what == "pin" })).await?, "");
        }
        "remove" => {
            if rest.len() < 2 {
                return usage("Which dates?");
            }
            let view = call("offsite_remove", json!({ "id": id()?, "dates": rest[1..] })).await?;
            say(&view, &lines(&view));
        }
        "key" => {
            let id = id()?;
            let Some(to) = words.value("--to") else { return usage("Into which folder? --to FOLDER") };
            let view = call("offsite_view", json!({ "id": id })).await?;
            let password = secret("KAERU_PASSWORD", &format!("Password of {}:", text(&view["name"])))?;
            let answer = call("offsite_key", json!({ "id": id, "password": password, "to": whole(to)? })).await?;
            say(
                &answer,
                &format!(
                    "{}\nWhoever has this file can read the whole backup. Print it, or put it where nobody finds it, and not on this\ncomputer.",
                    text(&answer["file"])
                ),
            );
        }
        "password" => {
            let id = id()?;
            let old = secret("KAERU_PASSWORD", "The password of now, or the recovery key:")?;
            let view =
                call("offsite_password", json!({ "id": id, "old": old, "new": new_password("backup")? })).await?;
            say(&view, "From now on the new password opens it.");
        }
        "forget" => {
            let view = call("offsite_forget", json!({ "id": id()? })).await?;
            say(&view, "Kaeru has forgotten it. Everything is still at the place.");
        }
        other => {
            return usage(format!("kaeru offsite does not know \"{other}\". kaeru offsite help shows everything."));
        }
    }
    Ok(0)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &[&str]) -> Words {
        Words::read(words.iter().map(|w| w.to_string())).unwrap()
    }

    #[test]
    fn places() {
        let at = |at: &str| place(&read(&["--at", at])).ok().map(|p| p.0);
        let ssh = |user: &str, host: &str, port: u16, folder: &str| {
            Some(json!({ "kind": "ssh", "host": host, "user": user, "port": port, "folder": folder, "identity": "" }))
        };
        assert_eq!(at("ssh://me@server/~/backup/pc"), ssh("me", "server", 0, "backup/pc"));
        assert_eq!(at("ssh://server:2222/srv/pc"), ssh("", "server", 2222, "/srv/pc"));
        assert_eq!((at("ssh://server"), at("ssh://server:x/a"), at("ftp://x/y")), (None, None, None));
        let folder = at("far").unwrap();
        assert!(folder["kind"] == "folder" && std::path::Path::new(text(&folder["path"])).is_absolute());
        assert!(place(&read(&["--at", "s3://bucket/folder"])).is_err() && place(&read(&[])).is_err());
    }

    #[test]
    fn what_was_not_said_stays() {
        assert_eq!(wishes(&read(&["--name", "x"]), &Value::Null).ok().unwrap(), None);
        let now = json!({ "every": 60, "keep": { "latest": 1, "hours": 0, "days": 9, "weeks": 2, "months": null } });
        let new = wishes(&read(&["--mbit", "20", "--weeks", "4"]), &now).ok().unwrap().unwrap();
        assert_eq!(
            (&new["every"], &new["limit"], &new["keep"]["days"], &new["keep"]["weeks"]),
            (&json!(60), &json!(20), &json!(9), &json!(4))
        );
    }
}
