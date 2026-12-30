//! Hears what agents ask, answers what is only looking, and keeps everything else until the user has decided.

use crate::keep::{Entry, Folder, How, May, Store};
use crate::tools::{Said, Wish};
use crate::{No, locked, no};
use portal::places::Root;
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Receiver, Sender, channel};
use std::sync::{Arc, Mutex, Weak};
use std::time::Duration;

/// After that a request that nobody answered is over.
const PATIENCE: Duration = Duration::from_secs(10 * 60);
/// So many requests can wait at once.
const MOST: usize = 5;
/// Whoever was refused so often within `PATIENCE` is not heard for a while.
const REFUSED: usize = 3;
/// For so long the same key stands for the same question.
const KEY: i64 = 24 * 60 * 60 * 1000;

/// How Kaeru itself is asked.
pub type Ask = Arc<dyn Fn(&str, &Value) -> Result<Value, String> + Send + Sync>;

pub struct Setup {
    pub data: PathBuf,
    pub ask: Ask,
    /// Whether this Kaeru can copy files. Those for macOS and Linux cannot yet.
    pub copies: bool,
    /// The program that agents start.
    pub program: PathBuf,
}

#[derive(Debug, Clone, PartialEq)]
enum Fate {
    Open,
    /// The user said yes, and it is being begun.
    Going,
    Allowed(Value),
    Failed(String),
    Refused,
    Lapsed,
}

#[derive(Clone)]
struct Request {
    id: i64,
    at: i64,
    agent: String,
    tool: String,
    args: Value,
    key: Option<String>,
    wish: Wish,
    fate: Fate,
}

pub(crate) struct Inner {
    pub setup: Setup,
    pub store: Store,
    requests: Mutex<Vec<Request>>,
    /// Checks that agents have started.
    pub checks: Mutex<Vec<i64>>,
    listeners: Mutex<Vec<Sender<Value>>>,
    me: Weak<Inner>,
}

pub struct Hub {
    inner: Arc<Inner>,
}

/// The commands that belong here.
pub fn knows(what: &str) -> bool {
    what == "agents" || what.starts_with("agents_")
}

fn given<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T, String> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("\"{name}\" is not right: {e}"))
}

/// What an agent calls itself, so that it fits in a line and hides nothing.
fn named(told: &str) -> String {
    let clean: String = told.chars().filter(|c| c.is_alphanumeric() || " .-_/+()".contains(*c)).take(40).collect();
    let clean = clean.trim();
    if clean.is_empty() { "An agent".into() } else { clean.into() }
}

fn refused(no: No) -> Value {
    json!({ "ok": false, "code": no.code, "why": no.why, "later": no.later })
}

impl Hub {
    pub fn open(setup: Setup) -> Result<Hub, String> {
        let store = Store::open(&setup.data)?;
        let inner = Arc::new_cyclic(|me| Inner {
            setup,
            store,
            requests: Mutex::default(),
            checks: Mutex::default(),
            listeners: Mutex::default(),
            me: me.clone(),
        });
        Ok(Hub { inner })
    }

    pub fn listen(&self) -> Receiver<Value> {
        let (tell, hear) = channel();
        locked(&self.inner.listeners).push(tell);
        hear
    }

    /// Somebody waits for an answer, so Kaeru has to stay.
    pub fn is_on(&self) -> bool {
        locked(&self.inner.requests).iter().any(|r| r.fate == Fate::Open)
    }

    pub fn call(&self, what: &str, args: &Value) -> Result<Value, String> {
        let i = &self.inner;
        let id = || given::<i64>(args, "id");
        match what {
            "agents" => return Ok(i.view()),
            // From here on what comes from an agent.
            "agents_call" => {
                let (agent, tool, key): (String, String, Option<String>) =
                    (given(args, "agent")?, given(args, "tool")?, given(args, "key")?);
                return Ok(i.asked(&named(&agent), &tool, args.get("args").unwrap_or(&json!({})), key));
            }
            "agents_request" => return Ok(i.how_it_stands(id()?)),
            "agents_withdraw" => i.settle(id()?, &Fate::Open, Fate::Lapsed)?,
            // And from here on what only the user does.
            "agents_answer" => i.decide(id()?, given(args, "yes")?)?,
            "agents_set" => {
                let on = given(args, "on")?;
                i.store.change(|k| {
                    k.on = on;
                    Ok(())
                })?;
                if !on {
                    i.let_all_go();
                }
            }
            "agents_share" => i.share(&given::<PathBuf>(args, "path")?, given(args, "may")?)?,
            "agents_unshare" => {
                let id = id()?;
                i.store.change(|k| {
                    k.folders.retain(|f| f.id != id);
                    Ok(())
                })?;
            }
            "agents_forget" => i.store.change(|k| {
                k.log.clear();
                Ok(())
            })?,
            _ => return Err(format!("\"{what}\" is not known.")),
        }
        i.changed();
        Ok(i.view())
    }
}

impl Inner {
    fn changed(&self) {
        let event = json!({ "event": "agents", "agents": self.view() });
        locked(&self.listeners).retain(|l| l.send(event.clone()).is_ok());
    }

    fn view(&self) -> Value {
        let requests: Vec<Value> = locked(&self.requests)
            .iter()
            .filter(|r| r.fate == Fate::Open)
            .map(|r| {
                json!({
                    "id": r.id, "at": r.at, "until": r.at + PATIENCE.as_millis() as i64, "agent": r.agent,
                    "title": r.wish.title, "lines": r.wish.lines, "warn": r.wish.warn,
                })
            })
            .collect();
        self.store.read(|k| {
            let folders: Vec<Value> = k
                .folders
                .iter()
                .map(|f| json!({ "id": f.id, "path": f.path, "may": f.may, "there": platform::long(&f.path).is_dir() }))
                .collect();
            let log: Vec<Value> = k
                .log
                .iter()
                .rev()
                .take(100)
                .map(|e| json!({ "at": e.at, "agent": e.agent, "tool": e.tool, "about": e.about, "how": e.how, "times": e.times, "job": e.job }))
                .collect();
            json!({ "on": k.on, "folders": folders, "requests": requests, "log": log, "program": self.setup.program })
        })
    }

    /// Never a whole system, and never where Kaeru keeps its own keys.
    fn share(&self, path: &Path, may: Option<May>) -> Result<(), String> {
        if !path.is_absolute() || Root::new(path).is_err() {
            return Err(format!("{} is not a folder that is there.", path.display()));
        }
        let real = platform::true_path(path).map_err(|e| e.to_string())?;
        if platform::holds_the_system(&real) {
            return Err(
                "This holds the whole system or everything of a user. Choose the folder that agents really need."
                    .into(),
            );
        }
        let own = platform::true_path(&self.setup.data).unwrap_or_else(|_| self.setup.data.clone());
        if own == real || platform::is_within(&own, &real) || platform::is_within(&real, &own) {
            return Err("Kaeru keeps its own keys in there.".into());
        }
        self.store.change(|k| {
            let may = may.unwrap_or(May::Look);
            match k.folders.iter_mut().find(|f| platform::true_path(&f.path).is_ok_and(|p| p == real)) {
                Some(there) => there.may = may,
                None => {
                    let id = k.next;
                    k.next += 1;
                    k.folders.push(Folder { id, path: path.into(), may });
                }
            }
            Ok(())
        })
    }

    // What comes from an agent

    fn asked(&self, agent: &str, tool: &str, args: &Value, key: Option<String>) -> Value {
        self.hear(agent, tool, args, key).unwrap_or_else(|no| {
            // Whoever tries to look somewhere else is seen doing it.
            if matches!(no.code, "not_allowed" | "only_look") {
                let place: String = no.place.chars().filter(|c| !c.is_control()).take(300).collect();
                self.note(self.entry(agent, tool, &place, How::Denied));
            }
            refused(no)
        })
    }

    fn hear(&self, agent: &str, tool: &str, args: &Value, key: Option<String>) -> Result<Value, No> {
        if !self.store.read(|k| k.on) {
            return Err(no(
                "switched_off",
                "The user has not switched this on. In Kaeru it is under Settings, AI agents.",
            ));
        }
        let key = key.filter(|k| !k.is_empty()).map(|k| k.chars().take(100).collect::<String>());
        if let Some(key) = &key
            && let Some(before) = self.before(agent, tool, key)
        {
            return Ok(before);
        }
        match self.tool(tool, args)? {
            Said::Answer { about, value } => {
                self.note(self.entry(agent, tool, &about, How::Looked));
                Ok(json!({ "ok": true, "value": value }))
            }
            Said::Own(wish) => {
                let done = (self.setup.ask)(wish.what, &wish.args);
                let how = if done.is_ok() { How::Allowed } else { How::Failed };
                self.note(self.entry(agent, tool, &wish.title, how));
                done?;
                Ok(json!({ "ok": true, "value": { "done": wish.title } }))
            }
            Said::Wish(wish) => self.wait_for_a_yes(agent, tool, args, key, wish),
        }
    }

    fn entry(&self, agent: &str, tool: &str, about: &str, how: How) -> Entry {
        Entry {
            at: platform::now(),
            agent: agent.into(),
            tool: tool.into(),
            about: about.into(),
            how,
            times: 1,
            job: None,
            key: None,
            came: None,
        }
    }

    fn note(&self, entry: Entry) {
        if let Err(e) = self.store.change(|k| {
            k.note(entry);
            Ok(())
        }) {
            eprintln!("{e}");
        }
        self.changed();
    }

    /// The same question once more, because its answer was lost on the way. It is not done twice.
    fn before(&self, agent: &str, tool: &str, key: &str) -> Option<Value> {
        let open = locked(&self.requests)
            .iter()
            .rev()
            .find(|r| (r.agent.as_str(), r.tool.as_str(), r.key.as_deref()) == (agent, tool, Some(key)))
            .map(|r| r.id);
        if let Some(id) = open {
            return Some(self.how_it_stands(id));
        }
        let since = platform::now() - KEY;
        self.store.read(|k| {
            let same = |e: &&Entry| {
                e.how == How::Allowed
                    && e.at > since
                    && (e.agent.as_str(), e.tool.as_str(), e.key.as_deref()) == (agent, tool, Some(key))
            };
            k.log.iter().rev().find(same).map(|e| json!({ "ok": true, "value": e.came, "again": true }))
        })
    }

    fn wait_for_a_yes(
        &self,
        agent: &str,
        tool: &str,
        args: &Value,
        key: Option<String>,
        wish: Wish,
    ) -> Result<Value, No> {
        let since = platform::now() - PATIENCE.as_millis() as i64;
        let refused = self.store.read(|k| k.log.iter().filter(|e| e.how == How::Refused && e.at > since).count());
        if refused >= REFUSED {
            let why = "The user said no several times. Nothing more can be asked for a while. Talk to the user first.";
            return Err(No { later: true, ..no("refused_too_often", why) });
        }
        let id = self
            .store
            .change(|k| {
                k.next += 1;
                Ok(k.next - 1)
            })
            .map_err(No::from)?;
        {
            let mut requests = locked(&self.requests);
            if requests.iter().filter(|r| r.fate == Fate::Open).count() >= MOST {
                let why = format!("{MOST} requests wait for the user already.");
                return Err(No { later: true, ..no("too_many_requests", why) });
            }
            let done = requests.len().saturating_sub(50);
            let mut over = 0;
            requests.retain(|r| {
                r.fate == Fate::Open || {
                    over += 1;
                    over > done
                }
            });
            requests.push(Request {
                id,
                at: platform::now(),
                agent: agent.into(),
                tool: tool.into(),
                args: args.clone(),
                key,
                wish,
                fate: Fate::Open,
            });
        }
        let me = self.me.clone();
        let _ = std::thread::Builder::new().name("agents".into()).spawn(move || {
            std::thread::sleep(PATIENCE);
            if let Some(me) = me.upgrade().filter(|me| me.settle(id, &Fate::Open, Fate::Lapsed).is_ok()) {
                me.changed();
            }
        });
        self.changed();
        Ok(self.how_it_stands(id))
    }

    fn how_it_stands(&self, id: i64) -> Value {
        let found = locked(&self.requests).iter().find(|r| r.id == id).cloned();
        let Some(request) = found else {
            return refused(no("not_there", format!("There is no request {id} any more. Ask again.")));
        };
        match request.fate {
            Fate::Open | Fate::Going => json!({ "ok": true, "waits": id, "title": request.wish.title }),
            Fate::Allowed(value) => json!({ "ok": true, "value": value }),
            Fate::Failed(why) => refused(No::from(why)),
            Fate::Refused => refused(no(
                "refused",
                format!(
                    "The user said no to this: {}. Do not ask for it again without talking to them.",
                    request.wish.title
                ),
            )),
            Fate::Lapsed => {
                refused(No { later: true, ..no("not_answered", "Nobody answered in Kaeru's window in time.") })
            }
        }
    }

    // What the user decides

    /// Ends a request that still stands like this. Of a yes and a no at the same moment the first one counts.
    fn settle(&self, id: i64, was: &Fate, fate: Fate) -> Result<(), String> {
        let request = {
            let mut requests = locked(&self.requests);
            let request = requests.iter_mut().find(|r| r.id == id && r.fate == *was);
            let request = request.ok_or("This request is over already.")?;
            request.fate = fate.clone();
            request.clone()
        };
        let (how, came) = match fate {
            Fate::Allowed(came) => (How::Allowed, Some(came)),
            Fate::Failed(_) => (How::Failed, None),
            Fate::Refused => (How::Refused, None),
            _ => (How::Lapsed, None),
        };
        let mut entry = self.entry(&request.agent, &request.tool, &request.wish.title, how);
        entry.job = came.as_ref().and_then(|c| c["job"]["id"].as_i64());
        (entry.key, entry.came) = (request.key, came);
        self.store.change(|k| {
            k.note(entry);
            Ok(())
        })
    }

    fn decide(&self, id: i64, yes: bool) -> Result<(), String> {
        if !yes {
            return self.settle(id, &Fate::Open, Fate::Refused);
        }
        let found = locked(&self.requests).iter().find(|r| r.id == id && r.fate == Fate::Open).cloned();
        let request = found.ok_or("This request is over already.")?;
        // Between the question and the yes a folder can have become another one. Only what was shown is done.
        let same = matches!(self.tool(&request.tool, &request.args), Ok(Said::Wish(now)) if now == request.wish);
        if !same {
            self.settle(
                id,
                &Fate::Open,
                Fate::Failed("Something has changed since this was asked. Ask again.".into()),
            )?;
            return Err("Something has changed since this was asked, so nothing was done.".into());
        }
        // Taken before it is done, so that two clicks do not do it twice.
        let taken = {
            let mut requests = locked(&self.requests);
            let request = requests.iter_mut().find(|r| r.id == id && r.fate == Fate::Open);
            request.map(|r| r.fate = Fate::Going).is_some()
        };
        if !taken {
            return Err("This request is over already.".into());
        }
        let done = (self.setup.ask)(request.wish.what, &request.wish.args);
        match done {
            Ok(came) => {
                let is_job = matches!(request.wish.what, "create" | "saved_start");
                let mut value =
                    if is_job { json!({ "job": self.job(&came) }) } else { json!({ "done": request.wish.title }) };
                if is_job {
                    // It is only known by the entry that is written now.
                    value["job"]["started_by_an_agent"] = true.into();
                }
                self.settle(id, &Fate::Going, Fate::Allowed(value))
            }
            Err(why) => {
                self.settle(id, &Fate::Going, Fate::Failed(why.clone()))?;
                Err(why)
            }
        }
    }

    fn let_all_go(&self) {
        let open: Vec<i64> = locked(&self.requests).iter().filter(|r| r.fate == Fate::Open).map(|r| r.id).collect();
        for id in open {
            let _ = self.settle(id, &Fate::Open, Fate::Lapsed);
        }
    }
}
