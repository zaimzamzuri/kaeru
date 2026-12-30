//! Kaeru on the command line. It asks the service, exactly as the window does.

mod agents;
#[cfg(windows)]
mod backup;
#[cfg(windows)]
mod bench;
#[cfg(windows)]
mod check;
#[cfg(windows)]
mod jobs;
mod mcp;
mod offsite;
mod phone;
mod send;
#[cfg_attr(not(windows), allow(dead_code))]
mod show;
mod sync;
mod vault;
#[cfg(windows)]
mod who;

#[cfg(windows)]
use jobs::HELP;
#[cfg(not(windows))]
use sync::ALONE_HELP as HELP;

use link::{Client, Home};
use serde_json::json;
use std::process::ExitCode;

enum Trouble {
    /// The user wrote something that makes no sense.
    Usage(String),
    Other(String),
}

impl From<String> for Trouble {
    fn from(text: String) -> Self {
        Trouble::Other(text)
    }
}

type Result<T> = std::result::Result<T, Trouble>;

fn usage<T>(text: impl Into<String>) -> Result<T> {
    Err(Trouble::Usage(text.into()))
}

/// The words after the command: names, and switches with or without a value.
#[derive(Debug, Default, PartialEq)]
struct Words {
    plain: Vec<String>,
    switches: Vec<(String, String)>,
}

const WITH_VALUE: [&str; 37] = [
    "--save",
    "--backup",
    "--every",
    "--from",
    "--if-exists",
    "--leave-out",
    "--limit",
    "--may",
    "--name",
    "--size",
    "--sum",
    "--to",
    "--way",
    "--keep",
    "--with",
    "--port",
    "--up",
    "--down",
    "--files",
    "--clipboard-in",
    "--clipboard-out",
    "--inbox",
    "--at",
    "--endpoint",
    "--region",
    "--key",
    "--identity",
    "--mbit",
    "--latest",
    "--days",
    "--weeks",
    "--months",
    "--metered",
    "--battery",
    "--idle",
    "--in",
    "--screen",
];
const ALONE: [&str; 17] = [
    "--alone",
    "--none",
    "--verify",
    "--online",
    "--detach",
    "--json",
    "--blake3",
    "--content",
    "--pause",
    "--original",
    "--anyway",
    "--hidden",
    "--found",
    "--clipboard",
    "--no-wait",
    "--bin",
    "--yes",
];

impl Words {
    fn read(mut args: impl Iterator<Item = String>) -> std::result::Result<Words, String> {
        let mut out = Words::default();
        while let Some(word) = args.next() {
            let (name, value) = word.split_once('=').map_or((word.as_str(), None), |(n, v)| (n, Some(v.to_string())));
            if word == "--" {
                out.plain.extend(args.by_ref());
            } else if WITH_VALUE.contains(&name) {
                let value = value.or_else(|| args.next()).ok_or(format!("{name} needs a value."))?;
                out.switches.push((name.into(), value));
            } else if ALONE.contains(&word.as_str()) {
                out.switches.push((word, String::new()));
            } else if word.starts_with("--") {
                return Err(format!("Kaeru does not know {word}."));
            } else {
                out.plain.push(word);
            }
        }
        Ok(out)
    }
    fn has(&self, name: &str) -> bool {
        self.value(name).is_some()
    }
    fn value(&self, name: &str) -> Option<&str> {
        self.switches.iter().rev().find(|s| s.0 == name).map(|s| s.1.as_str())
    }
    /// Of a switch that can be there more than once.
    fn values(&self, name: &str) -> Vec<&str> {
        self.switches.iter().filter(|s| s.0 == name).map(|s| s.1.as_str()).collect()
    }
    fn number(&self, name: &str) -> Result<Option<u32>> {
        let read = |v: &str| v.parse().map_err(|_| Trouble::Usage(format!("{name} needs a whole number.")));
        self.value(name).map(read).transpose()
    }
    #[cfg(windows)]
    fn job(&self) -> Result<i64> {
        match self.plain.first().map(|w| w.parse()) {
            Some(Ok(id)) => Ok(id),
            _ => usage("Which job? `kaeru list` shows their numbers."),
        }
    }
}

fn main() -> ExitCode {
    let mut args = std::env::args().skip(1);
    let command = args.next().unwrap_or_default();
    let done = match command.as_str() {
        "" | "help" | "--help" | "-h" | "/?" => {
            print!("{HELP}");
            Ok(0)
        }
        "version" | "--version" | "-V" => {
            println!("kaeru {}", engine::VERSION);
            Ok(0)
        }
        _ => Words::read(args).map_err(Trouble::Usage).and_then(|words| {
            let help = words.plain.first().is_some_and(|w| w == "help");
            let about = match command.as_str() {
                "sync" => sync::HELP,
                "phone" => phone::HELP,
                "send" => send::HELP,
                "offsite" => offsite::HELP,
                "vault" => vault::HELP,
                "agents" | "mcp" => agents::HELP,
                _ => "",
            };
            if help && !about.is_empty() {
                print!("{about}");
                return Ok(0);
            }
            #[cfg(windows)]
            if let Some(done) = jobs::alone(&command, &words) {
                return done;
            }
            let runtime =
                tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
            if command == "mcp" {
                // Started and ended by an agent. A line on its output that is no message would confuse it.
                runtime.block_on(mcp::run())?;
                runtime.shutdown_background();
                return Ok(0);
            }
            runtime.block_on(run(&command, &words))
        }),
    };
    match done {
        Ok(code) => ExitCode::from(code),
        Err(Trouble::Usage(text)) => {
            eprintln!("{text}\nkaeru help shows everything it can do.");
            ExitCode::from(2)
        }
        Err(Trouble::Other(text)) => {
            eprintln!("{text}");
            ExitCode::from(1)
        }
    }
}

async fn run(command: &str, words: &Words) -> Result<u8> {
    #[cfg(windows)]
    let known = ["quit", "sync", "phone", "send", "offsite", "vault", "agents"].contains(&command)
        || jobs::KNOWN.contains(&command);
    #[cfg(not(windows))]
    let known = ["quit", "sync", "phone", "send", "offsite", "vault", "agents"].contains(&command);
    if !known {
        return usage(format!("Kaeru does not know \"{command}\"."));
    }
    #[cfg(windows)]
    let new = jobs::wanted(command, words)?;
    let home = Home::usual().map_err(|e| e.to_string())?;
    if command == "quit" {
        // Not started only to be ended.
        if let Ok((client, _)) = Client::connect(&home).await {
            client.call("quit", json!({})).await?;
        }
        return Ok(0);
    }
    let (client, mut events) = Client::connect_or_start(&home, engine::VERSION).await?;
    if command == "phone" {
        return phone::run(&client, &mut events, words).await;
    }
    if command == "offsite" {
        return offsite::run(&client, &mut events, words).await;
    }
    if command == "agents" {
        return agents::run(&client, words).await;
    }
    if command == "vault" {
        return vault::run(&client, &mut events, words).await;
    }
    if command == "send" {
        return send::run(&client, &mut events, words).await;
    }
    #[cfg(windows)]
    if command != "sync" {
        return jobs::run(&client, &mut events, command, new, words).await;
    }
    sync::run(&client, &mut events, words).await
}

#[cfg(test)]
mod tests {
    use super::*;

    fn read(words: &[&str]) -> std::result::Result<Words, String> {
        Words::read(words.iter().map(|w| w.to_string()))
    }

    #[test]
    fn words() {
        let w = read(&["a", "--limit", "20", "b c", "--if-exists=skip", "--verify", "--", "--odd"]).unwrap();
        assert_eq!(w.plain, ["a", "b c", "--odd"]);
        assert_eq!(
            (w.value("--limit"), w.value("--if-exists"), w.has("--verify"), w.has("--json")),
            (Some("20"), Some("skip"), true, false)
        );
        assert!(read(&["--limit"]).is_err() && read(&["--nonsense"]).is_err());
    }
}
