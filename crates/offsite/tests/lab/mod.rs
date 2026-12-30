//! A computer with folders, and a place somewhere else. Everything lies in a folder that is thrown away.
#![allow(dead_code)]

use offsite::{Hub, Setup};
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering::SeqCst};
use std::time::{Duration, Instant, UNIX_EPOCH};

pub const PASSWORD: &str = "a green frog in the rain";

pub fn noise(seed: u64, size: usize) -> Vec<u8> {
    let mut out = vec![0; size];
    blake3::Hasher::new().update(&seed.to_be_bytes()).finalize_xof().fill(&mut out);
    out
}

pub struct Pc {
    pub dir: PathBuf,
    pub place: PathBuf,
    hub: Option<Hub>,
    /// Whether every byte counts now.
    pub metered: Arc<AtomicBool>,
}

/// What a folder holds: the content of every file as text or as its checksum, with its time. Folders have none.
pub type Tree = BTreeMap<String, (String, i64)>;

pub fn tree(root: &Path) -> Tree {
    let (mut out, mut open) = (Tree::new(), vec![root.to_path_buf()]);
    while let Some(folder) = open.pop() {
        for entry in std::fs::read_dir(platform::long(&folder)).unwrap() {
            let at = folder.join(entry.unwrap().file_name());
            let name = platform::composed(&at.strip_prefix(root).unwrap().to_string_lossy()).replace('\\', "/");
            let meta = std::fs::symlink_metadata(platform::long(&at)).unwrap();
            if meta.is_dir() {
                open.push(at);
                out.insert(name, ("folder".into(), 0));
                continue;
            }
            let data = std::fs::read(platform::long(&at)).unwrap();
            let time = meta.modified().unwrap().duration_since(UNIX_EPOCH).unwrap().as_millis() as i64;
            let text = String::from_utf8(data.clone()).ok().filter(|t| t.len() < 60);
            out.insert(name, (text.unwrap_or_else(|| blake3::hash(&data).to_string()), time));
        }
    }
    out
}

impl Pc {
    pub fn new(dir: &Path, name: &str) -> Pc {
        let pc = Pc { dir: dir.join(name), place: dir.join("far away"), hub: None, metered: Arc::default() };
        std::fs::create_dir_all(pc.dir.join("work")).unwrap();
        pc
    }

    pub fn at(&self, name: &str) -> PathBuf {
        self.dir.join("work").join(name)
    }

    pub fn write(&self, name: &str, data: impl AsRef<[u8]>) {
        let at = self.at(name);
        std::fs::create_dir_all(platform::long(at.parent().unwrap())).unwrap();
        std::fs::write(platform::long(&at), data).unwrap();
    }

    pub fn tree(&self) -> Tree {
        tree(&self.at(""))
    }

    pub fn call(&mut self, what: &str, args: Value) -> Result<Value, String> {
        let data = self.dir.join("notes");
        let metered = self.metered.clone();
        let asks = Setup { data, metered: Arc::new(move || metered.load(SeqCst)), battery: Arc::new(|| false) };
        self.hub.get_or_insert_with(|| Hub::open(asks).unwrap()).call(what, &args)
    }

    pub fn ask(&mut self, what: &str, args: Value) -> Value {
        self.call(what, args).unwrap_or_else(|e| panic!("{what}: {e}"))
    }

    pub fn end(&mut self) {
        self.hub = None;
    }

    pub fn place(&self) -> Value {
        json!({ "kind": "folder", "path": self.place })
    }

    /// Makes a backup of the folder and waits for it.
    pub fn backup(&mut self, wishes: Value) -> Value {
        let (sources, place) = ([self.at("")], self.place());
        let new = json!({ "sources": sources, "place": place, "password": PASSWORD, "wishes": wishes });
        let id = self.ask("offsite_new", new)["id"].as_i64().unwrap();
        self.wait(id)
    }

    pub fn wait(&mut self, id: i64) -> Value {
        let began = Instant::now();
        loop {
            let view = self.ask("offsite_view", json!({ "id": id }));
            if view["work"].is_null() {
                return view;
            }
            assert!(began.elapsed() < Duration::from_secs(60), "it does not end: {view:#}");
            std::thread::sleep(Duration::from_millis(5));
        }
    }

    pub fn now(&mut self) -> Value {
        // So that every date has its own second.
        std::thread::sleep(Duration::from_millis(1050));
        self.ask("offsite_now", json!({ "id": 1 }));
        self.wait(1)
    }

    /// The same, and it has to succeed.
    pub fn good(&mut self) -> Value {
        let view = self.now();
        assert_eq!(view["problem"], "", "{view:#}");
        view
    }

    pub fn open(&mut self, password: &str) -> Result<Value, String> {
        let place = self.place();
        self.call("offsite_open", json!({ "place": place, "password": password }))
    }

    /// Brings something back into a folder and returns what came of it.
    pub fn restore(&mut self, date: &Value, paths: &[&str], to: &Path) -> Value {
        let args = json!({ "id": 1, "date": date, "paths": paths, "to": to });
        self.ask("offsite_restore", args);
        self.wait(1)["came"].clone()
    }

    /// Everything of a date in a new folder, compared with what was there.
    pub fn is_back(&mut self, date: &Value, was: &Tree) {
        self.ask("offsite_unlock", json!({ "id": 1, "password": PASSWORD }));
        let to = self.dir.join(format!("back {}", date.as_str().unwrap()));
        let came = self.restore(date, &[], &to);
        assert_eq!(came["done"]["failed"], 0, "{came:#}");
        assert_eq!(&tree(&to.join("work")), was);
        std::fs::remove_dir_all(platform::long(&to)).unwrap();
    }

    /// Files at the place, without what is always there.
    pub fn there(&self) -> Vec<(String, u64)> {
        let (mut out, mut open) = (Vec::new(), vec![self.place.clone()]);
        while let Some(folder) = open.pop() {
            for entry in std::fs::read_dir(folder).unwrap() {
                let entry = entry.unwrap();
                if entry.file_type().unwrap().is_dir() {
                    open.push(entry.path());
                } else if entry.path().parent() != Some(&self.place) {
                    let name = entry.path().strip_prefix(&self.place).unwrap().to_string_lossy().replace('\\', "/");
                    out.push((name, entry.metadata().unwrap().len()));
                }
            }
        }
        out.sort();
        out
    }

    pub fn packs(&self) -> Vec<(String, u64)> {
        self.there().into_iter().filter(|f| f.0.starts_with("packs/")).collect()
    }
}

/// Only by hand, so that nothing begins by itself.
pub fn by_hand() -> Value {
    json!({ "every": 0 })
}

pub fn dates(view: &Value) -> Vec<Value> {
    view["dates"].as_array().unwrap().iter().map(|d| d["date"].clone()).collect()
}
