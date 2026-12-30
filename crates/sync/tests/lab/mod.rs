//! Several computers in one: each has notes of its own, and they only listen on 127.0.0.1.
#![allow(dead_code)]

use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use sync::clipboard::{About, Clipboard, Given, pack_text, text_of};
use sync::{Hub, Setup};

pub struct Pc {
    pub name: String,
    pub dir: PathBuf,
    hub: Option<Hub>,
    /// It comes back at the same door.
    port: u16,
    pub board: Arc<Board>,
}

/// A clipboard of its own, which only knows texts.
#[derive(Default)]
pub struct Board {
    pub text: Mutex<String>,
    pub files: Mutex<Vec<PathBuf>>,
    /// How often something was put into it from outside.
    pub took: Mutex<Vec<String>>,
    tell: Mutex<Option<sync::clipboard::Tell>>,
}

impl Board {
    /// Somebody copies something here.
    pub fn copy(&self, text: &str) {
        *self.text.lock().unwrap() = text.into();
        if let Some(tell) = &*self.tell.lock().unwrap() {
            tell(pack_text(text));
        }
    }
    pub fn listens(&self) -> bool {
        self.tell.lock().unwrap().is_some()
    }
    pub fn text(&self) -> String {
        self.text.lock().unwrap().clone()
    }
}

impl Clipboard for Board {
    fn give(&self, _: Option<i64>) -> Result<Given, String> {
        let files = self.files.lock().unwrap().clone();
        Ok(if files.is_empty() { Given::Clip(pack_text(&self.text())) } else { Given::Files(files) })
    }
    fn take(&self, data: &[u8], from: &str) -> Result<(), String> {
        *self.text.lock().unwrap() = text_of(data).ok_or("no text")?;
        self.took.lock().unwrap().push(from.into());
        Ok(())
    }
    fn about(&self, data: &[u8]) -> Result<About, String> {
        Ok(About { kind: "text".into(), text: text_of(data).ok_or("no text")?, secret: false })
    }
    fn can_listen(&self) -> bool {
        true
    }
    fn listen(&self, tell: Option<sync::clipboard::Tell>) -> Result<(), String> {
        *self.tell.lock().unwrap() = tell;
        Ok(())
    }
}

impl Pc {
    pub fn new(at: &Path, name: &str) -> Pc {
        let dir = at.join(name);
        std::fs::create_dir_all(dir.join("files")).unwrap();
        let mut pc = Pc { name: name.into(), dir, hub: None, port: 0, board: Arc::default() };
        pc.begin();
        pc.call("sync_set", json!({ "on": true, "quiet": 1 }));
        pc
    }

    pub fn begin(&mut self) {
        let listen = Some(([127, 0, 0, 1], self.port).into());
        let setup = Setup {
            data: self.dir.join("notes"),
            listen,
            computer: self.name.clone(),
            // A server has none.
            clipboard: (self.name != "Server").then(|| self.board.clone() as Arc<dyn Clipboard>),
        };
        self.hub = Some(Hub::open(setup).unwrap());
    }
    pub fn end(&mut self) {
        let at = self.view()["addresses"][0].as_str().unwrap().to_string();
        self.port = at.rsplit(':').next().unwrap().parse().unwrap();
        self.hub = None;
    }

    pub fn files(&self) -> PathBuf {
        self.dir.join("files")
    }
    pub fn at(&self, path: &str) -> PathBuf {
        sync::names::at(&self.files(), &path.replace('/', "\\"))
    }
    pub fn write(&self, path: &str, data: impl AsRef<[u8]>) {
        let at = self.at(path);
        std::fs::create_dir_all(at.parent().unwrap()).unwrap();
        std::fs::write(at, data).unwrap();
    }
    pub fn read(&self, path: &str) -> String {
        String::from_utf8_lossy(&std::fs::read(self.at(path)).unwrap_or_default()).into_owned()
    }

    pub fn try_call(&self, what: &str, args: Value) -> Result<Value, String> {
        self.hub.as_ref().unwrap().call(what, &args)
    }
    pub fn call(&self, what: &str, args: Value) -> Value {
        self.try_call(what, args.clone()).unwrap_or_else(|e| panic!("{}: {what} {args}: {e}", self.name))
    }
    pub fn view(&self) -> Value {
        self.call("sync_view", json!({}))
    }
    /// Its only shared folder.
    pub fn share(&self) -> Value {
        self.view()["shares"][0].clone()
    }

    pub fn wait(&self, what: &str, good: impl Fn(&Value) -> bool) -> Value {
        let began = Instant::now();
        loop {
            let view = self.view();
            if good(&view) {
                return view;
            }
            if began.elapsed() > Duration::from_secs(40) {
                let why = view["shares"].as_array().map(|s| {
                    s.iter()
                        .map(|s| self.call("share_problems", json!({ "id": s["id"] })).to_string())
                        .collect::<Vec<_>>()
                });
                panic!("{}: {what} did not happen: {view:#}\n{why:?}", self.name);
            }
            std::thread::sleep(Duration::from_millis(60));
        }
    }
    pub fn wait_state(&self, state: &str) -> Value {
        self.wait(state, |v| v["shares"][0]["state"] == state)["shares"][0].clone()
    }

    /// Gets to know another one: returns the number under which it is known here.
    pub fn pair(&self, other: &Pc) -> i64 {
        let code = other.call("pair_show", json!({}));
        let at = code["addresses"][0].as_str().unwrap();
        let id = self.call("pair_with", json!({ "code": code["code"], "at": at }))["id"].as_i64().unwrap();
        self.wait("connected", |v| {
            v["devices"].as_array().unwrap().iter().any(|d| d["id"] == id && d["connected"] == true)
        });
        id
    }
    pub fn device(&self, other: &Pc) -> i64 {
        let view = self.view();
        let all = view["devices"].as_array().unwrap();
        all.iter().find(|d| d["name"] == *other.name).unwrap()["id"].as_i64().unwrap()
    }

    /// Shares its folder with others, and all of them take it.
    pub fn give(&self, to: &[&Pc], more: Value) {
        let devices: Vec<i64> = to.iter().map(|p| self.device(p)).collect();
        let mut args = json!({ "path": self.files(), "label": "Work", "devices": devices });
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.call("share_new", args);
        for pc in to {
            pc.take(self, json!({}));
        }
    }
    pub fn take(&self, from: &Pc, more: Value) {
        let device = self.device(from);
        let has = |v: &Value| v["offers"].as_array().unwrap().iter().any(|o| o["device"] == device);
        let view = self.wait("an offer", has);
        let offers = view["offers"].as_array().unwrap();
        let offer = offers.iter().find(|o| o["device"] == device).unwrap();
        let mut args = json!({ "device": device, "folder": offer["folder"], "path": self.files() });
        args.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        self.call("share_take", args);
    }
    pub fn start(&self) {
        let id = self.wait_state("ready")["id"].clone();
        self.call("share_start", json!({ "id": id }));
    }

    /// Everything in its folder, without what belongs to Kaeru.
    pub fn tree(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        tree(&self.files(), "", &mut out);
        out
    }
    /// Old versions that were put aside.
    pub fn old(&self) -> Vec<String> {
        self.old_files().into_iter().filter(|(_, v)| v != "/").map(|(k, _)| k).collect()
    }
    pub fn old_files(&self) -> Vec<(String, String)> {
        let mut out = Vec::new();
        let root = self.files().join(".kaeru").join("old");
        for date in std::fs::read_dir(root).into_iter().flatten().flatten() {
            let mut one = BTreeMap::new();
            tree(&date.path(), "", &mut one);
            out.extend(one);
        }
        out
    }
    pub fn port(&self) -> u16 {
        self.port
    }
}

/// The names as everybody writes them, whatever this drive says.
fn tree(at: &Path, below: &str, out: &mut BTreeMap<String, String>) {
    for entry in std::fs::read_dir(at).into_iter().flatten().flatten() {
        let name = platform::composed(&entry.file_name().to_string_lossy()).into_owned();
        if name == ".kaeru" {
            continue;
        }
        let path = if below.is_empty() { name } else { format!("{below}\\{name}") };
        if entry.path().is_dir() {
            out.insert(path.clone(), "/".into());
            tree(&entry.path(), &path, out);
        } else {
            let data = std::fs::read(entry.path()).unwrap_or_default();
            let text = if data.len() < 100 { String::from_utf8_lossy(&data).into_owned() } else { sum(&data) };
            out.insert(path, text);
        }
    }
}

fn sum(data: &[u8]) -> String {
    format!("{} bytes {}", data.len(), blake3::hash(data).to_hex())
}

/// All of them have the same, and nobody has anything left to do.
pub fn all_same(pcs: &[&Pc]) -> BTreeMap<String, String> {
    let (began, mut told) = (Instant::now(), false);
    loop {
        let trees: Vec<_> = pcs.iter().map(|p| p.tree()).collect();
        let quiet = pcs.iter().all(|p| p.share()["state"] == "same");
        if quiet && trees.windows(2).all(|t| t[0] == t[1]) {
            return trees.into_iter().next().unwrap();
        }
        if began.elapsed() > Duration::from_secs(45) {
            for (pc, tree) in pcs.iter().zip(&trees) {
                let share = pc.share();
                let why = pc.call("share_problems", json!({ "id": share["id"] }));
                eprintln!("{}: {tree:#?}\n{share:#}\n{why:#}", pc.name);
            }
            panic!("they are not the same");
        }
        // Something that takes this long deserves a look, even if it ends well.
        if !told && began.elapsed() > Duration::from_secs(12) {
            told = true;
            for pc in pcs {
                let s = pc.share();
                let line = pc.view()["devices"]
                    .as_array()
                    .unwrap()
                    .iter()
                    .map(|d| d["connected"].to_string())
                    .collect::<Vec<_>>();
                let why = pc.call("share_problems", json!({ "id": s["id"] }));
                eprintln!(
                    "slow: {} {} {} get {} send {} small {} {line:?} {why}",
                    pc.name, s["state"], s["why"], s["get"], s["send"], s["small"]
                );
            }
        }
        std::thread::sleep(Duration::from_millis(80));
    }
}

/// Bytes that look like nothing, the same for the same number.
pub fn noise(seed: u64, size: usize) -> Vec<u8> {
    let mut out = vec![0; size];
    let mut of = blake3::Hasher::new();
    of.update(&seed.to_be_bytes());
    of.finalize_xof().fill(&mut out);
    out
}

/// A thread may hold the notes for a moment longer than its computer. What is not gone after that would stay for ever.
impl Drop for Pc {
    fn drop(&mut self) {
        self.hub = None;
        let began = Instant::now();
        while std::fs::remove_dir_all(&self.dir).is_err()
            && self.dir.exists()
            && began.elapsed() < Duration::from_secs(3)
        {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
