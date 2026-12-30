//! `kaeru phone`: the page for phones in the home network.

use crate::show::text;
use crate::{Result, Trouble, Words, usage};
use link::Client;
use serde_json::{Map, Value, json};
use std::fmt::Write as _;
use std::io::IsTerminal;

type Events = tokio::sync::mpsc::UnboundedReceiver<Value>;

pub const HELP: &str = r"A phone opens a page of this computer in its browser, only in your own network and sealed. No app, no account.

  kaeru phone                            how it is right now
  kaeru phone on | off                   nothing listens to the network before you switch it on
  kaeru phone code                       shows a picture for the camera of a phone, and waits until it is in

  kaeru phone share FOLDER               a folder that your devices see. Usually they can only look and fetch
  kaeru phone share --backup N           a backup, only to look at and to fetch from. kaeru backup shows the numbers
  kaeru phone allow N                    other rights for what is shared, with --may or --name
  kaeru phone unshare N                  they do not see it any more. The files stay

  kaeru phone device N                   other rights for a device, with --may or --name
  kaeru phone forget N                   a device that is not let in any more
  kaeru phone set                        other wishes, with --port or --keep

  --may look | add | change              look and fetch, also bring files, or also rename, move, replace and remove
  --name NAME                            what it is called
  --keep DAYS                            forget devices that were not here for so long (usually 30). 0: never
  --port PORT                            where the page is (usually 22838)
  --json                                 answers for programs, one JSON value on each line
";

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn rights(may: &Value) -> &'static str {
    match text(may) {
        "change" => "can change everything",
        "add" => "can also bring files",
        _ => "can look and fetch",
    }
}

fn overview(view: &Value) -> String {
    if view["on"] != true {
        return "Switched off: nobody can reach this computer. kaeru phone on changes that.\n".into();
    }
    let mut out = String::new();
    match text(&view["why"]) {
        "" => {
            let all: Vec<&str> = list(&view["addresses"]).iter().map(text).collect();
            let at = if all.is_empty() { "in no network right now".into() } else { format!("at {}", all.join(" or ")) };
            let _ = writeln!(out, "This computer is {at}");
        }
        why => {
            let _ = writeln!(out, "{why}");
        }
    }
    if view["wall"]["open"] == false {
        out += "The firewall of Windows keeps phones out. Allow kaeru-service there";
        out +=
            if view["wall"]["public"] == true { ", also for public networks.\n" } else { " for private networks.\n" };
    }
    out += if list(&view["guests"]).is_empty() {
        "\nNo devices yet: kaeru phone code lets one in.\n"
    } else {
        "\nDevices\n"
    };
    for g in list(&view["guests"]) {
        let seen = if g["here"] == true {
            "here now".into()
        } else {
            format!("last here {}", day(g["seen"].as_i64().unwrap_or(0)))
        };
        let _ =
            writeln!(out, "{:>4}  {}, {seen}, {} at most", g["id"].to_string(), text(&g["name"]), rights(&g["may"]));
    }
    out += if list(&view["shared"]).is_empty() {
        "\nNothing is shared yet: kaeru phone share FOLDER\n"
    } else {
        "\nShared\n"
    };
    for s in list(&view["shared"]) {
        let what = match &s["path"] {
            Value::String(path) if s["there"] == false => format!("{path} is not there right now"),
            Value::String(path) => format!("{path}, everybody {}", rights(&s["may"])),
            _ => "backup, only to look and fetch".into(),
        };
        let _ = writeln!(out, "{:>4}  {}: {what}", s["id"].to_string(), text(&s["name"]));
    }
    out
}

fn day(ms: i64) -> String {
    let t = platform::local(ms);
    format!("{}-{:02}-{:02} {:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute)
}

/// Two rows of dots in one line of letters, dark on light whatever the colours of the window are.
fn picture(rows: &[Value], colours: bool) -> String {
    let size = rows.len() as i64;
    let dot = |x: i64, y: i64| {
        let row = usize::try_from(y).ok().and_then(|y| rows.get(y)).map(text).unwrap_or_default();
        usize::try_from(x).ok().and_then(|x| row.as_bytes().get(x)) == Some(&b'1')
    };
    let mut out = String::new();
    for y in (-2..size + 2).step_by(2) {
        out += if colours { "\x1b[30;107m" } else { "" };
        for x in -2..size + 2 {
            // Without colours light is what is drawn, because most of these windows are dark.
            let (up, down) = (dot(x, y) == colours, dot(x, y + 1) == colours);
            out.push(match (up, down) {
                (true, true) => '█',
                (true, false) => '▀',
                (false, true) => '▄',
                (false, false) => ' ',
            });
        }
        out += if colours { "\x1b[0m\n" } else { "\n" };
    }
    out
}

pub async fn run(client: &Client, events: &mut Events, words: &Words) -> Result<u8> {
    let json = words.has("--json");
    let (what, rest) = words.plain.split_first().map_or(("", &[][..]), |(w, r)| (w.as_str(), r));
    let say = |view: &Value, line: &str| {
        if json {
            println!("{view}");
        } else if !line.is_empty() {
            println!("{line}");
        }
    };
    let number = || match rest.first().map(|w| w.parse::<i64>()) {
        Some(Ok(id)) => Ok(id),
        _ => usage("Which number? kaeru phone shows them."),
    };
    let mut args = Map::new();
    for (switch, name) in [("--may", "may"), ("--name", "name")] {
        if let Some(value) = words.value(switch) {
            args.insert(name.into(), value.into());
        }
    }
    if words.value("--may").is_some_and(|m| !["look", "add", "change"].contains(&m)) {
        return usage("--may is look, add or change.");
    }
    match what {
        "" => {
            let view = client.call("page_view", json!({})).await?;
            say(&view, overview(&view).trim_end());
        }
        "on" | "off" => {
            let view = client.call("page_set", json!({ "on": what == "on" })).await?;
            say(&view, &overview(&view));
        }
        "code" => return code(client, events, args, json).await,
        "share" => {
            match (rest, words.number("--backup")?) {
                ([], Some(id)) => args.insert("backup".into(), id.into()),
                ([folder], None) => {
                    let path = std::path::absolute(folder).map_err(|e| Trouble::Other(format!("{folder}: {e}")))?;
                    args.insert("path".into(), json!(path))
                }
                _ => return usage("Which folder? Or a backup, with --backup N."),
            };
            let view = client.call("page_share", args.into()).await?;
            let on = if view["on"] == true { "" } else { " The page is still switched off: kaeru phone on." };
            let new = list(&view["shared"]).last().map(|s| text(&s["name"])).unwrap_or_default();
            say(&view, &format!("{new} is shared with your devices.{on}"));
        }
        "allow" | "device" => {
            args.insert("id".into(), number()?.into());
            if args.len() < 2 {
                return usage("What should be different? --may or --name says it.");
            }
            let command = if what == "allow" { "page_share_set" } else { "page_guest_set" };
            say(&client.call(command, args.into()).await?, "");
        }
        "unshare" => say(&client.call("page_unshare", json!({ "id": number()? })).await?, ""),
        "forget" => {
            say(&client.call("page_guest_forget", json!({ "id": number()? })).await?, "It is not let in any more.")
        }
        "set" => {
            let (port, days) = (words.number("--port")?, words.number("--keep")?);
            if port.is_none() && days.is_none() {
                return usage("What should be different? --port or --keep says it.");
            }
            say(&client.call("page_set", json!({ "port": port, "days": days })).await?, "");
        }
        other => return usage(format!("kaeru phone does not know \"{other}\". kaeru phone help shows everything.")),
    }
    Ok(0)
}

/// Shows a code and stays until somebody has used it.
async fn code(client: &Client, events: &mut Events, args: Map<String, Value>, json: bool) -> Result<u8> {
    client.call("listen", json!({})).await?;
    let before = client.call("page_code", args.into()).await?;
    if list(&before["addresses"]).is_empty() {
        return Err(
            "This computer is in no network, or in a container that does not know its address: KAERU_ADDRESS tells it."
                .to_string()
                .into(),
        );
    }
    if json {
        println!("{before}");
    } else {
        println!("{}", picture(list(&before["picture"]), std::io::stdout().is_terminal()));
        let at = list(&before["addresses"]).first().map(text).unwrap_or_default();
        println!("Point the camera of the phone at it, or open {at} there and type {}", text(&before["code"]));
        println!("The browser warns once, because this computer made its certificate itself. Its SHA-256:");
        println!("{}", text(&before["fingerprint"]));
        println!("The code works once, for {} minutes.", before["code_seconds"].as_u64().unwrap_or(0).div_ceil(60));
    }
    let known: Vec<&Value> = list(&before["guests"]).iter().map(|g| &g["id"]).collect();
    while let Some(event) = events.recv().await {
        if event["event"] != "page" {
            continue;
        }
        let view = &event["page"];
        if let Some(new) = list(&view["guests"]).iter().find(|g| !known.contains(&&g["id"])) {
            if json {
                println!("{new}");
            } else {
                println!("{} is in.", text(&new["name"]));
            }
            return Ok(0);
        }
        if view["code"] != before["code"] {
            return Err(Trouble::Other("The code is not good any more.".into()));
        }
    }
    Err(Trouble::Other("The connection to Kaeru is gone.".into()))
}

#[test]
fn a_picture_of_dots() {
    let rows = [json!("10"), json!("01")];
    assert_eq!(picture(&rows, false), "██████\n██▄▀██\n██████\n");
    assert_eq!(picture(&rows, true).lines().nth(1), Some("\x1b[30;107m  ▀▄  \x1b[0m"));
}
