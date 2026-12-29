//! Kaeru on the command line. It asks the service, exactly as the window does.

mod backup;
mod bench;
mod check;
mod show;
mod sync;
mod who;

use link::{Client, Home};
use serde_json::{Value, json};
use show::{job_line, progress, summary};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;
use std::process::ExitCode;

const HELP: &str = r"Kaeru copies large files so that a copy goes on after a crash, a restart or an unplugged drive.

  kaeru copy SOURCE... FOLDER    copy files and folders into a folder
  kaeru move SOURCE... FOLDER    the same, and remove each original once its copy is safe
  kaeru paste [FOLDER]           copy or move what was copied or cut in Explorer to here

  kaeru list                     all jobs
  kaeru show JOB                 one job, its files with problems and its log
  kaeru watch JOB                follow a job until it is over
  kaeru pause | resume | cancel | retry | again | first | forget JOB
  kaeru limit JOB MB             at most this many megabytes a second, 0 for no limit
  kaeru answer JOB skip | replace | newer | both
                                 what to do with names that are there already
  kaeru backup                   all backups. kaeru backup help shows how to make them and how to restore
  kaeru sync                     folders that stay the same on your computers. kaeru sync help shows how

  kaeru hash FILE... [--sum SUM] [--blake3]
                                 the SHA-256 of files and folders, or whether they have this SHA-256 or BLAKE3.
                                 A list such as SHA256SUMS: whether every file in it is what it should be
  kaeru compare FOLDER FOLDER [--content]
                                 what is only in one of them, and what is different
  kaeru duplicates FOLDER... [--from MB]
                                 files that are there more than once, from 1 MB on or from the size you say.
                                 It only names them
  kaeru who FILE | FOLDER | DRIVE...
                                 which programs use it, and so keep it from being moved, deleted or removed
  kaeru drives                   all drives, and which of them can be removed
  kaeru eject DRIVE [--pause]    lets a drive go, so that it can be pulled out. --pause: also when Kaeru copies there
  kaeru bench FROM TO [--size GB]
                                 how fast this computer copies, with files of its own
  kaeru quit                     end the service. Jobs go on the next time

Options of copy, move and paste:
  --if-exists ask | skip | replace | newer | both     (usually: ask)
  --verify      read every copy again and compare it before the job is done
  --limit MB    megabytes a second
  --online      also files that have to be downloaded first (OneDrive and others)
  --detach      do not wait for the end

  --json        answers for programs, one JSON value on each line

It ends with 0 when everything is there, the same or free, 3 when some files could not be copied, are not what they
should be or are in use, 4 when it waits for an answer, 1 when something else went wrong, 2 when it did not understand.
";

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

const WITH_VALUE: [&str; 15] = [
    "--every",
    "--from",
    "--if-exists",
    "--leave-out",
    "--limit",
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
];
const ALONE: [&str; 11] = [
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
            if command == "backup" && words.plain.first().is_some_and(|w| w == "help") {
                print!("{}", backup::HELP);
                return Ok(0);
            }
            if command == "sync" && words.plain.first().is_some_and(|w| w == "help") {
                print!("{}", sync::HELP);
                return Ok(0);
            }
            if command == "bench" {
                return bench::run(&words.plain, words.value("--size"), words.has("--json"));
            }
            let paths = || words.plain.iter().map(PathBuf::from).collect::<Vec<_>>();
            if command == "hash" {
                if words.plain.is_empty() {
                    return usage("Which files?");
                }
                let sum = words.value("--sum").unwrap_or_default();
                return Ok(check::hash(paths(), sum, words.has("--blake3"), words.has("--json"))?);
            }
            if command == "compare" {
                let [first, second] = paths().try_into().or_else(|_| usage("kaeru compare needs two folders."))?;
                return Ok(check::compare(first, second, words.has("--content"), words.has("--json"))?);
            }
            if command == "duplicates" {
                if words.plain.is_empty() {
                    return usage("Which folders?");
                }
                let least = match words.value("--from").map(str::parse::<f64>) {
                    None => 1.0,
                    Some(Ok(least)) if (0.0..1e9).contains(&least) => least,
                    Some(_) => return usage("--from needs a number of MB."),
                };
                return Ok(check::duplicates(paths(), (least * 1_048_576.0) as u64, words.has("--json"))?);
            }
            if command == "who" {
                if words.plain.is_empty() {
                    return usage("Which file, folder or drive?");
                }
                return Ok(who::who(paths(), words.has("--json"))?);
            }
            let runtime =
                tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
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
    let json = words.has("--json");
    let say = |value: &Value| {
        if json {
            println!("{value}")
        }
    };
    const KNOWN: [&str; 20] = [
        "copy", "move", "paste", "list", "show", "watch", "pause", "resume", "cancel", "retry", "again", "first",
        "forget", "limit", "answer", "quit", "drives", "eject", "backup", "sync",
    ];
    if !KNOWN.contains(&command) {
        return usage(format!("Kaeru does not know \"{command}\"."));
    }
    let new = match command {
        "copy" | "move" => Some(new_job(command, words)?),
        "paste" => Some(pasted(words)?),
        _ => None,
    };
    let home = Home::usual().map_err(|e| e.to_string())?;
    if command == "quit" {
        // Not started only to be ended.
        if let Ok((client, _)) = Client::connect(&home).await {
            client.call("quit", json!({})).await?;
        }
        return Ok(0);
    }
    let (client, mut events) = Client::connect_or_start(&home, engine::VERSION).await?;
    if let Some(new) = new {
        client.call("listen", json!({})).await?;
        let job = client.call("create", new).await?;
        say(&job);
        if words.has("--detach") {
            if !json {
                println!("Job {} is on its way. kaeru watch {0} follows it.", job["id"]);
            }
            return Ok(0);
        }
        return follow(&client, &mut events, job, json).await;
    }
    match command {
        "backup" => return backup::run(&client, &mut events, words).await,
        "sync" => return sync::run(&client, &mut events, words).await,
        "list" => {
            let jobs = client.call("jobs", json!({})).await?;
            say(&jobs);
            if !json {
                let jobs = jobs.as_array().cloned().unwrap_or_default();
                if jobs.is_empty() {
                    println!("No jobs yet.");
                }
                jobs.iter().for_each(|j| println!("{}", job_line(j)));
            }
        }
        "show" => {
            let id = json!({ "id": words.job()? });
            let (job, log) = (client.call("job", id.clone()).await?, client.call("events", id.clone()).await?);
            let mut files = Vec::new();
            for state in ["question", "failed", "busy", "skipped"] {
                let found = client.call("items", json!({ "id": id["id"], "state": state })).await?;
                files.extend(found.as_array().cloned().unwrap_or_default().into_iter().map(|f| (state, f)));
            }
            if json {
                say(
                    &json!({ "job": job, "events": log, "files": files.iter().map(|(s, f)| json!({ "state": s, "file": f })).collect::<Vec<_>>() }),
                );
            } else {
                print!("{}", summary(&job));
                for (state, file) in &files {
                    println!("  {state:<9} {}  {}", show::text(&file["name"]), show::text(&file["text"]));
                }
                for event in log.as_array().into_iter().flatten() {
                    println!("  {}", show::text(&event["text"]));
                }
            }
        }
        "drives" => {
            let all = client.call("drives", json!({})).await?;
            say(&all);
            if !json {
                who::drives(&all);
            }
        }
        "eject" => {
            let Some(drive) = words.plain.first() else { return usage("Which drive?") };
            let device = who::device_of(&client.call("drives", json!({})).await?, drive)?;
            let answer = client.call("eject", json!({ "device": device, "pause": words.has("--pause") })).await?;
            say(&answer);
            let (text, code) = who::ejected(&answer, drive.trim_end_matches(['\\', '/']));
            if !json {
                println!("{text}");
            }
            return Ok(code);
        }
        "watch" => {
            let id = words.job()?;
            client.call("listen", json!({})).await?;
            let job = client.call("job", json!({ "id": id })).await?;
            say(&job);
            return follow(&client, &mut events, job, json).await;
        }
        "limit" => {
            let Some(Ok(limit)) = words.plain.get(1).map(|l| l.parse::<u32>()) else {
                return usage("How many megabytes a second?");
            };
            client.call("limit", json!({ "id": words.job()?, "limit": limit })).await?;
        }
        "answer" => {
            let Some(how) = words.plain.get(1) else { return usage("skip, replace, newer or both?") };
            client.call("answer", json!({ "id": words.job()?, "how": how })).await?;
        }
        "retry" => say(&client.call("retry", json!({ "id": words.job()?, "online": words.has("--online") })).await?),
        other => say(&client.call(other, json!({ "id": words.job()? })).await?),
    }
    Ok(0)
}

fn new_job(work: &str, words: &Words) -> Result<Value> {
    let Some((target, sources)) = words.plain.split_last().filter(|(_, s)| !s.is_empty()) else {
        return usage(format!("kaeru {work} needs at least one source and a folder."));
    };
    let whole = |p: &String| std::path::absolute(p).map_err(|e| format!("{p}: {e}"));
    let sources = sources.iter().map(whole).collect::<std::result::Result<Vec<PathBuf>, String>>()?;
    job(work, sources, whole(target)?, words)
}

fn pasted(words: &Words) -> Result<Value> {
    let target = words.plain.first().cloned().unwrap_or(".".into());
    let (sources, cut) = platform::clipboard_files().map_err(|e| e.to_string())?;
    if sources.is_empty() {
        return Err(Trouble::Other("There are no files to paste. Copy or cut some in Explorer first.".into()));
    }
    job(
        if cut { "move" } else { "copy" },
        sources,
        std::path::absolute(&target).map_err(|e| format!("{target}: {e}"))?,
        words,
    )
}

/// What to do with names that are there already.
fn taken(words: &Words) -> Result<&str> {
    let if_exists = words.value("--if-exists").unwrap_or("ask");
    if !["ask", "skip", "replace", "newer", "both"].contains(&if_exists) {
        return usage("--if-exists is ask, skip, replace, newer or both.");
    }
    Ok(if_exists)
}

fn job(work: &str, sources: Vec<PathBuf>, target: PathBuf, words: &Words) -> Result<Value> {
    let options = json!({
        "if_exists": taken(words)?, "verify": words.has("--verify"), "online": words.has("--online"),
        "limit": words.number("--limit")?.unwrap_or(0),
    });
    Ok(json!({ "work": work, "sources": sources, "target": target, "options": options }))
}

/// Shows how far a job is until it is over. Whoever closes the window or presses Ctrl+C only stops looking.
async fn follow(
    client: &Client,
    events: &mut tokio::sync::mpsc::UnboundedReceiver<Value>,
    mut job: Value,
    json: bool,
) -> Result<u8> {
    let (id, live) = (job["id"].clone(), std::io::stdout().is_terminal() && !json);
    if live {
        println!("Job {id}. It goes on when you close this. kaeru pause {id} stops it.");
    }
    let mut said = String::new();
    loop {
        let code = match job["state"].as_str().unwrap_or_default() {
            "completed" => Some(0),
            "problems" => Some(3),
            "waiting_answer" => Some(4),
            "failed" => Some(1),
            "cancelled" | "paused" => Some(0),
            _ => None,
        };
        if live && code.is_none() {
            print!("\r{}", progress(&job, show::width()));
            let _ = std::io::stdout().flush();
        }
        // Why it waits. Said once, also where nobody sees the moving line.
        let reason = job["reason"].as_str().unwrap_or_default();
        if !json && code.is_none() && !reason.is_empty() && reason != said {
            println!("{}{reason}", if live { "\n" } else { "" });
            said = reason.to_string();
        }
        if let Some(code) = code {
            if live {
                print!("\r{}\r", " ".repeat(show::width()));
            }
            // What came of a backup is said by whoever asked for it.
            if !json && !(job["work"] == "backup" && code == 0) {
                print!("{}", summary(&job));
                if code == 4 {
                    println!("  kaeru answer {id} skip | replace | newer | both");
                } else if code == 3 {
                    println!("  kaeru show {id} names them, kaeru retry {id} tries them again.");
                }
            }
            return Ok(code);
        }
        job = loop {
            let mut event =
                events.recv().await.ok_or("Kaeru's service has ended. The job goes on the next time.".to_string())?;
            match event["event"].as_str() {
                Some("job") if event["job"]["id"] == id => break event["job"].take(),
                Some("gone") if event["id"] == id => return Ok(0),
                Some("afresh") => break client.call("job", json!({ "id": id })).await?,
                _ => {}
            }
        };
        if json {
            println!("{job}");
        }
    }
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
        assert!(matches!(new_job("copy", &read(&["only one"]).unwrap()), Err(Trouble::Usage(_))));
        assert!(matches!(new_job("copy", &read(&["a", "b", "--if-exists", "maybe"]).unwrap()), Err(Trouble::Usage(_))));
        let job = new_job("move", &read(&["a", "b", "--limit", "5"]).unwrap()).ok().unwrap();
        assert_eq!(
            (&job["work"], &job["options"]["limit"], job["sources"].as_array().unwrap().len()),
            (&json!("move"), &json!(5), 1)
        );
        assert!(job["target"].as_str().unwrap().contains(r":\"));
        assert_eq!(show::size(3 << 29), "1.5 GB");
    }
}
