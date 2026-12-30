//! `kaeru agents`: what programs with an AI in them may see, and a yes or a no to what they ask for.

use crate::show::text;
use crate::{Result, Words, usage};
use link::Client;
use serde_json::{Value, json};
use std::io::IsTerminal;

pub const HELP: &str = r#"AI agents can ask Kaeru for something. They see only the folders that you choose, and never what is in a file. Whatever
changes something waits for your yes. Nothing goes over the network: the agent starts "kaeru mcp" on this computer.

  kaeru agents                           how it is right now, what waits for you, and what they did
  kaeru agents on | off                  nobody is answered before you switch it on
  kaeru agents share FOLDER              a folder that they may look at and copy from
  kaeru agents share FOLDER --may change they may also ask for copies that go there, and for moves from there
  kaeru agents unshare N                 they do not see it any more. The files stay
  kaeru agents allow N | refuse N        the answer to a request. Allowing needs you at a keyboard
  kaeru agents forget                    clears the list of what they did

  In the settings of the agent, among its MCP servers:   "kaeru": { "command": "PATH OF KAERU", "args": ["mcp"] }

  --json                                 answers for programs, one JSON value on each line
"#;

fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn overview(view: &Value) -> String {
    let mut out = String::new();
    if view["on"] != true {
        out += "Switched off: no agent gets an answer. kaeru agents on changes that.\n";
    } else {
        out += &format!("Switched on. An agent starts: \"{}\" mcp\n", text(&view["program"]));
    }
    for r in list(&view["requests"]) {
        out += &format!("\n{:>4}  {} asks: {}\n", r["id"].to_string(), text(&r["agent"]), text(&r["title"]));
        for line in list(&r["lines"]) {
            out += &format!("        {}\n", text(line));
        }
        if r["warn"] != "" {
            out += &format!("        {}\n", text(&r["warn"]));
        }
        out += &format!("        kaeru agents allow {0}, or kaeru agents refuse {0}\n", r["id"]);
    }
    out += if list(&view["folders"]).is_empty() {
        "\nNo folder is chosen yet: kaeru agents share FOLDER\n"
    } else {
        "\nFolders\n"
    };
    for f in list(&view["folders"]) {
        let may =
            if f["may"] == "change" { "look, and ask to put something there" } else { "look, and copy from there" };
        let away = if f["there"] == false { ", not there right now" } else { "" };
        out += &format!("{:>4}  {}: {may}{away}\n", f["id"].to_string(), text(&f["path"]));
    }
    if !list(&view["log"]).is_empty() {
        out += "\nWhat they did\n";
    }
    for e in list(&view["log"]).iter().take(20) {
        let t = platform::local(e["at"].as_i64().unwrap_or(0));
        let how = match text(&e["how"]) {
            "looked" => "looked",
            "denied" => "turned away",
            "allowed" => "you said yes",
            "refused" => "you said no",
            "failed" => "did not work",
            _ => "nobody answered",
        };
        let about = if e["about"] == "" { text(&e["tool"]) } else { text(&e["about"]) };
        let about = if e["how"] == "denied" { format!("wanted {about}") } else { about.to_string() };
        let times = e["times"].as_u64().filter(|n| *n > 1).map_or(String::new(), |n| format!(", {n} times"));
        out += &format!(
            "  {}-{:02}-{:02} {:02}:{:02}  {}: {about} ({how}{times})\n",
            t.year,
            t.month,
            t.day,
            t.hour,
            t.minute,
            text(&e["agent"])
        );
    }
    out
}

pub async fn run(client: &Client, words: &Words) -> Result<u8> {
    let first = words.plain.first().map_or("", String::as_str);
    let id = || match words.plain.get(1).map(|w| w.parse::<i64>()) {
        Some(Ok(id)) => Ok(id),
        _ => usage("Which one? kaeru agents shows the numbers."),
    };
    let view = match first {
        "" => client.call("agents", json!({})).await?,
        "on" | "off" => client.call("agents_set", json!({ "on": first == "on" })).await?,
        "share" => {
            let Some(folder) = words.plain.get(1) else { return usage("Which folder?") };
            let path = std::path::absolute(folder).map_err(|e| e.to_string())?;
            client.call("agents_share", json!({ "path": path, "may": words.value("--may") })).await?
        }
        "unshare" => client.call("agents_unshare", json!({ "id": id()? })).await?,
        "allow" => {
            let id = id()?;
            // An agent that can start programs could say yes to itself. It has no keyboard.
            if !std::io::stdin().is_terminal() || !std::io::stdout().is_terminal() {
                return usage("Only somebody at a keyboard can allow this, here or in Kaeru's window.");
            }
            client.call("agents_answer", json!({ "id": id, "yes": true })).await?
        }
        "refuse" => client.call("agents_answer", json!({ "id": id()?, "yes": false })).await?,
        "forget" => client.call("agents_forget", json!({})).await?,
        other => return usage(format!("kaeru agents does not know \"{other}\". kaeru agents help shows everything.")),
    };
    if words.has("--json") {
        println!("{view}");
    } else {
        print!("{}", overview(&view));
    }
    Ok(0)
}
