//! What an agent can ask for. Looking is answered at once. Everything else becomes a `Wish` that the user decides about.

use crate::hub::Inner;
use crate::keep::May;
use crate::scope::Scope;
use crate::{No, locked, no};
use serde::Deserialize;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};

/// So many names come at once.
const PAGE: usize = 500;
/// Nobody reads more lines than that before they say yes.
const LINES: usize = 8;
const SOURCES: usize = 1000;

/// Something that needs the user's yes.
#[derive(Debug, Clone, PartialEq)]
pub struct Wish {
    /// What Kaeru does after the yes.
    pub what: &'static str,
    pub args: Value,
    /// The same in words. This is all that the user goes by, so it says everything.
    pub title: String,
    pub lines: Vec<String>,
    /// What could be lost by it. Empty: nothing.
    pub warn: String,
}

pub enum Said {
    Answer {
        about: String,
        value: Value,
    },
    Wish(Wish),
    /// Nobody has to be asked: it is about something that agents began themselves.
    Own(Wish),
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Nothing {}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Listing {
    path: String,
    #[serde(default)]
    from: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Jobs {
    id: Option<i64>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Copying {
    from: Vec<String>,
    to: String,
    #[serde(default)]
    if_exists: Taken,
    #[serde(default)]
    verify: bool,
}

#[derive(Default, Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Taken {
    #[default]
    Ask,
    Skip,
    Newer,
    Both,
    Replace,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Named {
    name: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Numbered {
    id: i64,
    #[serde(default)]
    offsite: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Changing {
    id: i64,
    action: Action,
}

#[derive(Clone, Copy, PartialEq, Deserialize)]
#[serde(rename_all = "snake_case")]
enum Action {
    Pause,
    Resume,
    Cancel,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Sums {
    files: Vec<String>,
    #[serde(default)]
    expected: String,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Two {
    first: String,
    second: String,
    #[serde(default)]
    every_byte: bool,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct Twins {
    folders: Vec<String>,
    least_mb: Option<f64>,
}

fn read<T: DeserializeOwned>(args: &Value) -> Result<T, No> {
    serde_json::from_value(args.clone()).map_err(|e| no("wrong_arguments", e.to_string()))
}

pub fn list(value: &Value) -> &[Value] {
    value.as_array().map_or(&[], Vec::as_slice)
}

fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn time(ms: &Value) -> Value {
    let Some(ms) = ms.as_i64() else { return Value::Null };
    let t = platform::local(ms);
    format!("{}-{:02}-{:02} {:02}:{:02}", t.year, t.month, t.day, t.hour, t.minute).into()
}

fn leaf(path: &Path) -> String {
    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned())
}

fn answer(about: impl Into<String>, value: Value) -> Result<Said, No> {
    Ok(Said::Answer { about: about.into(), value })
}

/// The first few, and how many more there are.
fn few(all: &[PathBuf]) -> Vec<String> {
    let mut out: Vec<String> = all.iter().take(LINES).map(|p| p.display().to_string()).collect();
    if all.len() > LINES {
        out.push(format!("and {} more", all.len() - LINES));
    }
    out
}

impl Inner {
    fn scope<T>(&self, work: impl FnOnce(&Scope) -> Result<T, No>) -> Result<T, No> {
        let folders = self.store.read(|k| k.folders.clone());
        work(&Scope { folders: &folders, own: &self.setup.data })
    }

    fn sees(&self, path: &Value) -> bool {
        self.scope(|s| Ok(s.sees(Path::new(text(path))))).unwrap_or(false)
    }

    fn call(&self, what: &str, args: Value) -> Result<Value, No> {
        Ok((self.setup.ask)(what, &args)?)
    }

    /// For lists that some systems do not have.
    fn all(&self, what: &str) -> Vec<Value> {
        self.call(what, json!({})).ok().and_then(|v| v.as_array().cloned()).unwrap_or_default()
    }

    pub fn tool(&self, tool: &str, args: &Value) -> Result<Said, No> {
        let copies = self.setup.copies;
        match tool {
            "overview" => read::<Nothing>(args).and_then(|_| self.overview()),
            "list_folder" => self.list_folder(&read(args)?),
            "back_up_now" => self.back_up(&read(args)?),
            "jobs" if copies => self.jobs(&read(args)?),
            "copy" if copies => self.copy("copy", &read(args)?),
            "move" if copies => self.copy("move", &read(args)?),
            "saved_copies" if copies => read::<Nothing>(args).and_then(|_| {
                let one = |s: &Value| json!({ "name": s["name"], "work": s["work"], "from": s["sources"], "to": s["target"], "not_connected": s["away"] });
                answer("", self.saved().iter().map(one).collect::<Vec<_>>().into())
            }),
            "start_saved_copy" if copies => self.start_saved(&read(args)?),
            "change_job" if copies => self.change_job(&read(args)?),
            "check_files" if copies => {
                let Sums { files, expected } = read(args)?;
                let files = self.places(&files)?;
                self.check(format!("Checksums of {}", leaves(&files)), json!({ "what": "files", "files": files, "sum": expected }))
            }
            "compare_folders" if copies => {
                let Two { first, second, every_byte } = read(args)?;
                let two = self.scope(|s| Ok([s.find_folder(&first, May::Look)?, s.find_folder(&second, May::Look)?]))?;
                let about = format!("{} compared with {}", two[0].display(), two[1].display());
                self.check(about, json!({ "what": "folders", "first": two[0], "second": two[1], "content": every_byte }))
            }
            "find_duplicates" if copies => {
                let Twins { folders, least_mb } = read(args)?;
                let places = self.places(&folders)?;
                let least = (least_mb.unwrap_or(1.0).clamp(0.0, 1e9) * 1_048_576.0) as u64;
                self.check(format!("Duplicates in {}", leaves(&places)), json!({ "what": "twins", "places": places, "least": least }))
            }
            "check_result" if copies => self.check_result(&read(args)?),
            _ => Err(no("unknown_tool", format!("There is no tool \"{tool}\" here."))),
        }
    }

    fn places(&self, told: &[String]) -> Result<Vec<PathBuf>, No> {
        if told.is_empty() || told.len() > SOURCES {
            return Err(no("wrong_arguments", format!("Give between one and {SOURCES} paths.")));
        }
        self.scope(|s| told.iter().map(|t| s.find(t, May::Look)).collect())
    }

    fn overview(&self) -> Result<Said, No> {
        let folders = self.store.read(|k| k.folders.clone());
        let folders: Vec<Value> = folders
            .iter()
            .map(|f| {
                let there = platform::long(&f.path).is_dir();
                json!({ "path": f.path, "connected": there, "allowed": if f.may == May::Change { "look, and ask for copies and moves" } else { "look, and copy from there" } })
            })
            .collect();
        let disks = self.all("disks");
        let drives: Vec<Value> = self
            .all("drives")
            .iter()
            .map(|d| {
                let disk = disks.iter().find(|k| list(&d["disks"]).contains(&k["number"]));
                json!({
                    "drive": d["root"], "name": d["label"], "size": d["size"], "free": d["free"], "removable": !d["device"].is_null(),
                    "health": disk.map_or(json!("unknown"), |k| k["health"].clone()), "why": disk.map(|k| k["why"].clone()),
                })
            })
            .collect();
        let jobs = self.all("jobs");
        let over = |j: &&Value| !matches!(text(&j["state"]), "completed" | "problems" | "cancelled" | "failed");
        let sync = self.call("sync_view", json!({})).unwrap_or_default();
        answer(
            "",
            json!({
                "folders": folders,
                "drives": drives,
                "jobs_not_finished": jobs.iter().filter(over).count(),
                "backups": self.backups(),
                "sync": { "on": sync["on"] == true, "folders": list(&sync["shares"]).len(), "devices": list(&sync["devices"]).len() },
                "sizes": "bytes",
            }),
        )
    }

    /// Those whose folders an agent may see. Where a backup far away lies is nobody's business.
    fn backups(&self) -> Vec<Value> {
        let seen =
            |b: &Value| !list(&b["sources"]).is_empty() && list(&b["sources"]).iter().all(|s| self.sees(&s["path"]));
        let one = |b: &Value, offsite: bool| {
            json!({
                "id": b["id"], "offsite": offsite, "name": b["name"], "folders": list(&b["sources"]).iter().map(|s| s["path"].clone()).collect::<Vec<_>>(),
                "last_success": time(&b["done"]), "next": time(&b["next"]), "dates": list(&b["dates"]).len(), "problem": b["problem"],
            })
        };
        let near = self.all("backups").into_iter().filter(&seen).map(|b| one(&b, false)).collect::<Vec<_>>();
        let far = self.all("offsite").into_iter().filter(&seen).map(|b| one(&b, true));
        near.into_iter().chain(far).collect()
    }

    fn list_folder(&self, args: &Listing) -> Result<Said, No> {
        let at = self.scope(|s| s.find_folder(&args.path, May::Look))?;
        let trouble = |e: std::io::Error| no("did_not_work", format!("{}: {e}", at.display()));
        let mut all = Vec::new();
        for entry in std::fs::read_dir(platform::long(&at)).map_err(trouble)? {
            let entry = entry.map_err(trouble)?;
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(meta) = std::fs::symlink_metadata(entry.path()) else { continue };
            // A way to somewhere else, and what Kaeru has not finished yet.
            if platform::is_link(&meta) || name.starts_with(".kaeru") {
                continue;
            }
            all.push((!meta.is_dir(), name, meta));
        }
        all.sort_by_key(|a| (a.0, a.1.to_lowercase()));
        let count = all.len();
        let shown: Vec<Value> = all
            .into_iter()
            .skip(args.from)
            .take(PAGE)
            .map(|(file, name, meta)| {
                let changed = meta.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok());
                let changed = time(&changed.map(|t| t.as_millis() as i64).into());
                if file {
                    json!({ "name": name, "size": meta.len(), "changed": changed })
                } else {
                    json!({ "name": name, "folder": true, "changed": changed })
                }
            })
            .collect();
        let next = (args.from + shown.len() < count).then_some(args.from + shown.len());
        answer(at.display().to_string(), json!({ "path": at, "count": count, "entries": shown, "next_from": next }))
    }

    // Jobs

    fn is_own(&self, job: i64) -> bool {
        self.store.read(|k| k.log.iter().any(|e| e.job == Some(job)))
    }

    fn may_see(&self, job: &Value) -> bool {
        let paths = list(&job["sources"]).iter().chain([&job["target"]]);
        job["id"].as_i64().is_some_and(|id| self.is_own(id)) || paths.into_iter().all(|p| self.sees(p))
    }

    pub fn job(&self, job: &Value) -> Value {
        let tally = &job["tally"];
        json!({
            "id": job["id"], "work": job["work"], "state": job["state"], "reason": job["reason"],
            "from": list(&job["sources"]).iter().take(20).collect::<Vec<_>>(), "to": job["target"],
            "files": tally["all"]["files"], "bytes": tally["all"]["bytes"], "bytes_done": job["settled"],
            "files_failed": tally["failed"]["files"], "files_in_use": tally["busy"]["files"], "names_taken": tally["question"]["files"],
            "bytes_per_second": job["speed"], "seconds_left": job["left"].as_i64().map(|ms| ms / 1000),
            "started_by_an_agent": job["id"].as_i64().is_some_and(|id| self.is_own(id)),
        })
    }

    fn jobs(&self, args: &Jobs) -> Result<Said, No> {
        if let Some(id) = args.id {
            let job = self.one_job(id)?;
            return answer(format!("Job {id}"), self.job(&job));
        }
        let all = self.all("jobs");
        let (seen, others): (Vec<_>, Vec<_>) = all.iter().partition(|j| self.may_see(j));
        let shown = seen.iter().rev().take(50).map(|j| self.job(j)).collect::<Vec<_>>();
        answer("", json!({ "jobs": shown, "others_outside_of_the_allowed_folders": others.len() }))
    }

    fn one_job(&self, id: i64) -> Result<Value, No> {
        let gone = || no("not_there", format!("There is no job {id} that agents may see."));
        self.call("job", json!({ "id": id })).ok().filter(|j| self.may_see(j)).ok_or_else(gone)
    }

    fn copy(&self, work: &'static str, args: &Copying) -> Result<Said, No> {
        let moves = work == "move";
        let from = if moves {
            // What is moved is gone from where it was, so looking is not enough.
            self.places(&args.from)?;
            self.scope(|s| args.from.iter().map(|t| s.find(t, May::Change)).collect::<Result<Vec<_>, _>>())?
        } else {
            self.places(&args.from)?
        };
        let to = self.scope(|s| s.find_folder(&args.to, May::Change))?;
        // The folder that was chosen for agents stays where it is.
        if moves && self.store.read(|k| k.folders.iter().any(|f| from.contains(&f.path))) {
            return Err(no(
                "not_allowed",
                "A folder that was chosen for agents cannot be moved itself, only what is in it.",
            ));
        }
        let taken = match args.if_exists {
            Taken::Ask => "ask",
            Taken::Skip => "skip",
            Taken::Newer => "newer",
            Taken::Both => "both",
            Taken::Replace => "replace",
        };
        let what = if let [one] = &from[..] { format!("\"{}\"", leaf(one)) } else { format!("{} things", from.len()) };
        let mut warn = Vec::new();
        if moves {
            warn.push("They are gone from where they are now, once every copy was read again and compared.");
        }
        match args.if_exists {
            Taken::Replace => warn.push("What has the same name there is replaced."),
            Taken::Newer => warn.push("What has the same name there and is older is replaced."),
            _ => {}
        }
        let mut lines = few(&from);
        lines.push(format!("to {}", to.display()));
        let options = json!({ "if_exists": taken, "verify": args.verify, "limit": 0, "online": false });
        Ok(Said::Wish(Wish {
            what: "create",
            args: json!({ "work": work, "sources": from, "target": to, "options": options }),
            title: format!("{} {what} to \"{}\"", if moves { "Move" } else { "Copy" }, leaf(&to)),
            lines,
            warn: warn.join(" "),
        }))
    }

    fn saved(&self) -> Vec<Value> {
        let seen = |s: &Value| {
            let ways: Vec<String> = list(&s["sources"]).iter().map(|p| text(p).to_string()).collect();
            let rights = if s["work"] == "move" { May::Change } else { May::Look };
            let away = !list(&s["away"]).is_empty();
            self.scope(|scope| {
                for way in &ways {
                    if away && scope.sees(Path::new(way)) {
                        continue;
                    }
                    scope.find(way, rights)?;
                }
                if away && scope.sees(Path::new(text(&s["target"]))) {
                    Ok(())
                } else {
                    scope.find(text(&s["target"]), May::Change).map(drop)
                }
            })
            .is_ok()
        };
        self.all("saved").into_iter().filter(seen).collect()
    }

    fn start_saved(&self, args: &Named) -> Result<Said, No> {
        let all = self.saved();
        let is = |s: &&Value| text(&s["name"]).to_lowercase() == args.name.to_lowercase();
        let one = all
            .iter()
            .find(is)
            .ok_or_else(|| no("not_there", format!("There is no saved copy \"{}\" that agents may see.", args.name)))?;
        if let Some(away) = list(&one["away"]).first() {
            return Err(No { later: true, ..no("not_there", format!("{} has to be connected first.", text(away))) });
        }
        let from: Vec<PathBuf> = list(&one["sources"]).iter().map(|p| text(p).into()).collect();
        let mut lines = few(&from);
        lines.push(format!("to {}", text(&one["target"])));
        let moves = one["work"] == "move";
        Ok(Said::Wish(Wish {
            what: "saved_start",
            args: json!({ "id": one["id"] }),
            title: format!("Start the saved {} \"{}\"", if moves { "move" } else { "copy" }, text(&one["name"])),
            lines,
            warn: if one["options"]["if_exists"] == "replace" {
                "What has the same name there is replaced.".into()
            } else {
                String::new()
            },
        }))
    }

    fn back_up(&self, args: &Numbered) -> Result<Said, No> {
        let seen = self.backups();
        let one = seen.iter().find(|b| b["id"] == args.id && b["offsite"] == args.offsite);
        let one = one.ok_or_else(|| {
            no("not_there", format!("There is no backup {} that agents may see. `overview` lists them.", args.id))
        })?;
        Ok(Said::Wish(Wish {
            what: if args.offsite { "offsite_now" } else { "backup_now" },
            args: json!({ "id": args.id }),
            title: format!("Back up \"{}\" now", text(&one["name"])),
            lines: few(&list(&one["folders"]).iter().map(|p| text(p).into()).collect::<Vec<_>>()),
            warn: String::new(),
        }))
    }

    fn change_job(&self, args: &Changing) -> Result<Said, No> {
        let job = self.one_job(args.id)?;
        let (what, word) = match args.action {
            Action::Pause => ("pause", "Pause"),
            Action::Resume => ("resume", "Go on with"),
            Action::Cancel => ("cancel", "Cancel"),
        };
        let names: Vec<PathBuf> = list(&job["sources"]).iter().map(|p| text(p).into()).collect();
        let mut lines = few(&names);
        lines.push(format!("to {}", text(&job["target"])));
        let wish = Wish {
            what,
            args: json!({ "id": args.id }),
            title: format!("{word} the {} of {}", if job["work"] == "move" { "move" } else { "copy" }, leaves(&names)),
            lines,
            warn: if args.action == Action::Cancel {
                "What was copied of a file that is not whole yet is lost.".into()
            } else {
                String::new()
            },
        };
        Ok(if self.is_own(args.id) { Said::Own(wish) } else { Said::Wish(wish) })
    }

    // Checks. They only read.

    fn check(&self, about: String, question: Value) -> Result<Said, No> {
        let view = self.call("check", question)?;
        if let Some(id) = view["id"].as_i64() {
            locked(&self.checks).push(id);
        }
        answer(
            about,
            json!({ "id": view["id"], "state": view["state"], "next": "Ask check_result with this id until its state is \"done\"." }),
        )
    }

    fn check_result(&self, args: &Numbered) -> Result<Said, No> {
        if !locked(&self.checks).contains(&args.id) {
            return Err(no("not_there", format!("There is no check {} of an agent.", args.id)));
        }
        let id = json!({ "id": args.id });
        let view = self.call("check_view", id.clone())?;
        let mut out = json!({
            "id": view["id"], "state": view["state"], "reason": view["reason"], "counts": view["counts"],
            "files": view["all"]["files"], "bytes": view["all"]["bytes"], "bytes_done": view["done"]["bytes"],
        });
        if view["what"] == "twins" {
            let groups = self.call("check_groups", id)?;
            let name = |g: &Value| json!({ "size": g["size"], "files": list(&g["files"]).iter().map(|f| f["path"].clone()).collect::<Vec<_>>() });
            out["duplicates"] = view["twins"].clone();
            out["largest"] = list(&groups).iter().map(name).collect::<Vec<_>>().into();
        } else {
            let mut found = Vec::new();
            // What is wrong comes first. What is the same is only counted.
            for kind in ["wrong", "missing", "unread", "different", "only_first", "only_second", "match", "sum"] {
                found.extend(list(&self.call("check_found", json!({ "id": args.id, "kind": kind }))?).iter().cloned());
            }
            let one = |f: &Value| {
                let mut out = json!({ "name": f["name"], "result": f["kind"], "size": f["size"] });
                for name in ["sha256", "blake3", "wanted", "text"] {
                    if !f[name].is_null() {
                        out[name] = f[name].clone();
                    }
                }
                out
            };
            out["found"] = found.iter().take(200).map(one).collect::<Vec<_>>().into();
        }
        answer(format!("Check {}", args.id), out)
    }
}

fn leaves(all: &[PathBuf]) -> String {
    match all {
        [] => "nothing".into(),
        [one] => format!("\"{}\"", leaf(one)),
        [one, rest @ ..] => format!("\"{}\" and {} more", leaf(one), rest.len()),
    }
}
