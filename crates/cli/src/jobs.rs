//! Copying, checking, drives and everything else that only Windows has so far.

use crate::show::{self, job_line, progress, summary};
use crate::{Result, Trouble, Words, backup, bench, check, usage, who};
use link::Client;
use serde_json::{Value, json};
use std::io::{IsTerminal, Write};
use std::path::PathBuf;

pub const HELP: &str = r"Kaeru copies large files so that a copy goes on after a crash, a restart or an unplugged drive.

  kaeru copy SOURCE... FOLDER    copy files and folders into a folder
  kaeru move SOURCE... FOLDER    the same, and remove each original once its copy is safe
  kaeru paste [FOLDER]           copy or move what was copied or cut in Explorer to here

  kaeru list                     all jobs
  kaeru show JOB                 one job, its files with problems and its log
  kaeru watch JOB                follow a job until it is over
  kaeru pause | resume | cancel | retry | again | first | forget JOB
  kaeru limit JOB MB             at most this many megabytes a second, 0 for no limit
  kaeru answer JOB skip | replace | newer | both

  kaeru saved                    copies that have a name. --save NAME on a copy or a move gives it one
  kaeru saved start NAME         starts it again, whatever letters its drives have today
  kaeru saved remove NAME        forgets it. The files stay
                                 what to do with names that are there already
  kaeru backup                   all backups. kaeru backup help shows how to make them and how to restore
  kaeru offsite                  sealed backups far away: another disk, a server or S3 storage. kaeru offsite help
  kaeru vault                    folders that are really locked with a password. kaeru vault help shows how
  kaeru agents                   what AI agents may see and ask for. kaeru agents help shows how
  kaeru sync                     folders that stay the same on your computers. kaeru sync help shows how
  kaeru send                     files or the clipboard, once to another computer. kaeru send help shows how
  kaeru phone                    your folders on your phone, in its browser. kaeru phone help shows how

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
  kaeru drives                   all drives, which of them can be removed, and how healthy their disks are
  kaeru rule DRIVE [--limit MB] [--alone] [--verify] | --none
                                 what holds for everything that goes to a drive or comes from it: how fast, one thing
                                 at a time, read everything again. Without a switch it shows the rule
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
  --save NAME   also keep this copy under a name

  --json        answers for programs, one JSON value on each line

It ends with 0 when everything is there, the same or free, 3 when some files could not be copied, are not what they
should be or are in use, 4 when it waits for an answer, 1 when something else went wrong, 2 when it did not understand.
";

pub const KNOWN: [&str; 20] = [
    "saved", "rule", "copy", "move", "paste", "list", "show", "watch", "pause", "resume", "cancel", "retry", "again",
    "first", "forget", "limit", "answer", "drives", "eject", "backup",
];

type Events = tokio::sync::mpsc::UnboundedReceiver<Value>;

/// What needs no service. None: it is something else.
pub fn alone(command: &str, words: &Words) -> Option<Result<u8>> {
    if command == "backup" && words.plain.first().is_some_and(|w| w == "help") {
        print!("{}", backup::HELP);
        return Some(Ok(0));
    }
    ["bench", "hash", "compare", "duplicates", "who"].contains(&command).then(|| look(command, words))
}

fn look(command: &str, words: &Words) -> Result<u8> {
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
    bench::run(&words.plain, words.value("--size"), words.has("--json"))
}

/// The job that these words describe, if they describe one.
pub fn wanted(command: &str, words: &Words) -> Result<Option<Value>> {
    Ok(match command {
        "copy" | "move" => Some(new_job(command, words)?),
        "paste" => Some(pasted(words)?),
        _ => None,
    })
}

pub async fn run(client: &Client, events: &mut Events, command: &str, new: Option<Value>, words: &Words) -> Result<u8> {
    let json = words.has("--json");
    let say = |value: &Value| {
        if json {
            println!("{value}")
        }
    };
    if let Some(new) = new {
        client.call("listen", json!({})).await?;
        if let Some(name) = words.value("--save") {
            let mut saved = new.clone();
            saved["name"] = name.into();
            client.call("saved_set", saved).await?;
        }
        let job = client.call("create", new).await?;
        say(&job);
        if words.has("--detach") {
            if !json {
                println!("Job {} is on its way. kaeru watch {0} follows it.", job["id"]);
            }
            return Ok(0);
        }
        return follow(client, events, job, json).await;
    }
    match command {
        "backup" => return backup::run(client, events, words).await,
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
            let disks = client.call("disks", json!({})).await?;
            say(&json!({ "drives": all, "disks": disks }));
            if !json {
                who::drives(&all);
                who::disks(&disks, &all);
            }
        }
        "rule" => {
            let Some(drive) = words.plain.first() else { return usage("For which drive?") };
            let all = client.call("drives", json!({})).await?;
            let id = who::drive_of(&all, drive)?["id"].as_str().unwrap_or_default().to_string();
            let changes = ["--limit", "--alone", "--verify", "--none"].iter().any(|s| words.has(s));
            let settings = if changes {
                let none = words.has("--none");
                let rule = json!({
                    "limit": if none { 0 } else { words.number("--limit")?.unwrap_or(0) },
                    "alone": !none && words.has("--alone"), "verify": !none && words.has("--verify"),
                });
                client.call("set", json!({ "drives": { id.as_str(): rule } })).await?
            } else {
                client.call("settings", json!({})).await?
            };
            let rule = &settings["drives"][&id];
            say(rule);
            if !json {
                println!("{}: {}", drive.trim_end_matches(['\\', '/', ':']), who::rule(rule));
            }
        }
        "saved" => {
            let all = client.call("saved", json!({})).await?;
            let all = all.as_array().cloned().unwrap_or_default();
            let Some(what) = words.plain.first() else {
                all.iter().for_each(&say);
                if !json {
                    if all.is_empty() {
                        println!("None yet. kaeru copy SOURCE... FOLDER --save NAME keeps one.");
                    }
                    all.iter().for_each(|s| println!("{}", who::saved(s)));
                }
                return Ok(0);
            };
            let Some(name) = words.plain.get(1) else { return usage("Which one? kaeru saved shows them.") };
            let is = |s: &&Value| s["name"].as_str().is_some_and(|n| n.to_lowercase() == name.to_lowercase());
            let one = all.iter().find(is).or_else(|| all.iter().find(|s| s["id"].as_u64() == name.parse().ok()));
            let id = one.ok_or_else(|| format!("Nothing is saved as \"{name}\"."))?["id"].clone();
            match what.as_str() {
                "start" => {
                    client.call("listen", json!({})).await?;
                    let job = client.call("saved_start", json!({ "id": id })).await?;
                    say(&job);
                    if !words.has("--detach") {
                        return follow(client, events, job, json).await;
                    }
                    if !json {
                        println!("Job {} is on its way. kaeru watch {0} follows it.", job["id"]);
                    }
                }
                "remove" => drop(client.call("saved_remove", json!({ "id": id })).await?),
                _ => return usage("kaeru saved, kaeru saved start NAME or kaeru saved remove NAME."),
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
            return follow(client, events, job, json).await;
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
pub fn taken(words: &Words) -> Result<&str> {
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
pub async fn follow(client: &Client, events: &mut Events, mut job: Value, json: bool) -> Result<u8> {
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

#[test]
fn words_of_a_job() {
    let read = |words: &[&str]| Words::read(words.iter().map(|w| w.to_string()));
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
