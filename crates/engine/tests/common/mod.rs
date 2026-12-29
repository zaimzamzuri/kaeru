//! A place to try things: made-up files in a folder of its own, and an engine that runs as a program that can be killed.
#![allow(dead_code)]

use engine::Engine;
use engine::model::*;
use serde_json::{Value, json};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::time::{Duration, Instant};

pub struct Place {
    pub dir: tempfile::TempDir,
}

/// An engine in a program of its own. It never outlives its test.
pub struct Program(pub Child);

impl Program {
    /// Whether it came to its end in good order.
    pub fn ends(&mut self) -> bool {
        let began = Instant::now();
        while began.elapsed() < Duration::from_secs(60) {
            if let Some(end) = self.0.try_wait().unwrap() {
                return end.success();
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        panic!("it never came to an end");
    }
}

impl Drop for Program {
    fn drop(&mut self) {
        let _ = self.0.kill();
        let _ = self.0.wait();
    }
}

/// Bytes that no compression and no checksum of zeros can fake.
pub fn bytes(seed: u64, size: usize) -> Vec<u8> {
    let mut x = seed.wrapping_mul(0x9E37_79B9_7F4A_7C15) | 1;
    let mut out = Vec::with_capacity(size + 8);
    while out.len() < size {
        x ^= x << 13;
        x ^= x >> 7;
        x ^= x << 17;
        out.extend_from_slice(&x.to_le_bytes());
    }
    out.truncate(size);
    out
}

/// All files below a folder and their content. Unfinished copies are among them.
pub fn tree(root: &Path) -> BTreeMap<String, Vec<u8>> {
    let mut out = BTreeMap::new();
    let mut folders = vec![root.to_path_buf()];
    while let Some(folder) = folders.pop() {
        for entry in std::fs::read_dir(platform::long(&folder)).into_iter().flatten().flatten() {
            let path = folder.join(entry.file_name());
            if entry.file_type().unwrap().is_dir() {
                folders.push(path);
            } else {
                let name = path.strip_prefix(root).unwrap().to_string_lossy().into_owned();
                out.insert(name, std::fs::read(platform::long(&path)).unwrap());
            }
        }
    }
    out
}

impl Place {
    pub fn new() -> Place {
        let dir = tempfile::tempdir().unwrap();
        for name in ["from", "to", "data"] {
            std::fs::create_dir(dir.path().join(name)).unwrap();
        }
        Place { dir }
    }
    pub fn at(&self, name: &str) -> PathBuf {
        self.dir.path().join(name)
    }
    pub fn put(&self, name: &str, data: &[u8]) {
        let path = platform::long(&self.at(name));
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, data).unwrap();
    }
    pub fn engine(&self) -> Arc<Engine> {
        Engine::open(&self.at("data")).unwrap()
    }
    pub fn job(&self, work: Work, name: &str, options: Value) -> Value {
        json!({ "work": work, "sources": [self.at("from").join(name)], "target": self.at("to"), "options": options })
    }

    /// Starts an engine as another program. It ends when no job can go on.
    pub fn program(&self, job: Option<&Value>, extra: &[(&str, &str)]) -> Program {
        let mut command = Command::new(std::env::current_exe().unwrap());
        command.args(["--exact", "program", "--nocapture"]).env("KAERU_TEST_DATA", self.at("data"));
        command.env("KAERU_TEST_JOB", job.map(Value::to_string).unwrap_or_default());
        Program(command.envs(extra.iter().copied()).stdout(Stdio::null()).spawn().unwrap())
    }
    pub fn finish(&self, job: Option<&Value>, extra: &[(&str, &str)]) -> bool {
        self.program(job, extra).ends()
    }
    pub fn first(&self) -> Value {
        let engine = self.engine();
        let job = engine.call("jobs", &json!({})).unwrap()[0].clone();
        engine.close();
        job
    }
}

/// What `program` runs. Does nothing in a usual test run.
pub fn program() {
    let Ok(data) = std::env::var("KAERU_TEST_DATA") else { return };
    let engine = Engine::open(Path::new(&data)).unwrap();
    let job = std::env::var("KAERU_TEST_JOB").unwrap_or_default();
    if !job.is_empty() {
        let job: Value = serde_json::from_str(&job).unwrap();
        // Anything else than a new copy is named.
        engine.call(job["call"].as_str().unwrap_or("create"), job.get("args").unwrap_or(&job)).unwrap();
    }
    while !engine.is_idle() {
        std::thread::sleep(Duration::from_millis(5));
    }
    engine.close();
}

pub fn wait(engine: &Engine, id: i64, mut what: impl FnMut(&Value) -> bool) -> Value {
    let began = Instant::now();
    loop {
        let job = engine.call("job", &json!({ "id": id })).unwrap();
        if what(&job) {
            return job;
        }
        assert!(began.elapsed() < Duration::from_secs(60), "it never came: {job:#}");
        std::thread::sleep(Duration::from_millis(5));
    }
}

pub fn until(engine: &Engine, id: i64, state: State) -> Value {
    wait(engine, id, |job| {
        let now = job["state"].as_str().unwrap();
        assert!(now == state.text() || !State::parse(now).unwrap().is_over(), "it became {now}: {job:#}");
        now == state.text()
    })
}
