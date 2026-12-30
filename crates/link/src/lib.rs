//! How the window, the command line and the service talk to each other.
//!
//! Every message is one line of JSON. A question is `{"id": 7, "cmd": "pause", "args": {"id": 3}}`, its answer
//! `{"id": 7, "ok": …}` or `{"id": 7, "error": "…"}`. Who sends `listen` also gets events: `{"event": "job", "job": …}`.

mod door;

use serde_json::{Value, json};
use std::collections::HashMap;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};
use tokio::sync::{Notify, broadcast, mpsc, oneshot};

/// Another number here means that two programs do not understand each other.
pub const PROTOCOL: u32 = 1;
/// A line that is longer than this is not a question.
const LONGEST: u64 = 16 << 20;

pub type Answer = Result<Value, String>;

/// Where Kaeru keeps its notes, and the name of its door. `KAERU_DATA` chooses another place for both.
#[derive(Debug, Clone)]
pub struct Home {
    pub data: PathBuf,
    /// What only this computer can use: whatever is sealed for this user here, and its connections. The same folder as `data`,
    /// except for a portable Kaeru, which has one for each computer that it comes to.
    pub own: PathBuf,
    pub door: String,
}

impl Home {
    pub fn usual() -> io::Result<Home> {
        let user = platform::user()?;
        if let Some(data) = std::env::var_os("KAERU_DATA").filter(|d| !d.is_empty()) {
            return Ok(Home::other(Path::new(&data), &user));
        }
        if let Some(data) = platform::portable() {
            let home = Home::other(&data, &user);
            let pc = sum(&format!("{user} {}", platform::this_computer()));
            return Ok(Home { own: home.data.join(format!("pc-{:08x}", pc as u32)), ..home });
        }
        let data = platform::data_folder()?;
        Ok(Home { own: data.clone(), data, door: format!("kaeru-{user}") })
    }

    /// Notes that lie somewhere else, and the service that keeps them.
    pub fn of(data: &Path) -> io::Result<Home> {
        Ok(Home::other(data, &platform::user()?))
    }

    fn other(data: &Path, user: &str) -> Home {
        let data = std::path::absolute(data).unwrap_or_else(|_| data.into());
        // Two places never share a door.
        let sum = sum(&data.to_string_lossy().to_lowercase());
        Home { own: data.clone(), data, door: format!("kaeru-{user}-{sum:016x}") }
    }

    /// The notes lie beside the program and go where it goes.
    pub fn is_portable(&self) -> bool {
        self.own != self.data
    }
}

/// FNV-1a, because its result stays the same with every version of Rust.
fn sum(text: &str) -> u64 {
    text.bytes().fold(0xcbf2_9ce4_8422_2325, |h, b| (h ^ u64::from(b)).wrapping_mul(0x0100_0000_01b3))
}

// The side that answers

pub struct Server {
    door: door::Door,
    clients: Arc<Clients>,
}

/// How many are connected, and a sign whenever that changes.
#[derive(Default)]
pub struct Clients {
    pub count: AtomicUsize,
    pub changed: Notify,
}

struct Here(Arc<Clients>);

impl Drop for Here {
    fn drop(&mut self) {
        self.0.count.fetch_sub(1, Ordering::SeqCst);
        self.0.changed.notify_waiters();
    }
}

pub type Call = Arc<dyn Fn(&str, &Value) -> Answer + Send + Sync>;

impl Server {
    /// Fails if somebody else has this door already.
    pub fn new(home: &Home) -> io::Result<Server> {
        Ok(Server { door: door::Door::new(home)?, clients: Arc::default() })
    }

    pub fn clients(&self) -> Arc<Clients> {
        self.clients.clone()
    }

    /// Lets everybody in until the program ends. `call` may take its time: it never runs on the thread that listens.
    pub async fn serve(mut self, call: Call, events: broadcast::Sender<Arc<str>>) -> io::Result<()> {
        loop {
            let stream = self.door.next().await?;
            self.clients.count.fetch_add(1, Ordering::SeqCst);
            self.clients.changed.notify_waiters();
            let (here, call, events) = (Here(self.clients.clone()), call.clone(), events.clone());
            tokio::spawn(async move {
                let _here = here;
                let _ = attend(stream, call, events).await;
            });
        }
    }
}

async fn attend(stream: impl door::Stream, call: Call, events: broadcast::Sender<Arc<str>>) -> io::Result<()> {
    let (read, mut write) = tokio::io::split(stream);
    let mut lines = BufReader::new(read);
    let (say, mut said) = mpsc::channel::<Arc<str>>(64);
    let mut heard: Option<broadcast::Receiver<Arc<str>>> = None;
    let (listen, mut listens) = mpsc::channel::<()>(1);
    let writer = tokio::spawn(async move {
        loop {
            let line = tokio::select! {
                biased;
                // First of all, so that nothing is missed after the answer to `listen`.
                Some(()) = listens.recv() => { heard = Some(events.subscribe()); continue }
                line = said.recv() => match line { Some(line) => line, None => return Ok(()) },
                event = async { heard.as_mut().expect("only asked when there is one").recv().await }, if heard.is_some() => match event {
                    Ok(event) => event,
                    // It was too slow for all of them. Let it look at everything afresh.
                    Err(broadcast::error::RecvError::Lagged(_)) => r#"{"event":"afresh"}"#.into(),
                    Err(broadcast::error::RecvError::Closed) => { heard = None; continue }
                },
            };
            write.write_all(line.as_bytes()).await?;
            write.write_all(b"\n").await?;
            write.flush().await?;
        }
        #[allow(unreachable_code)]
        io::Result::Ok(())
    });
    let mut line = Vec::new();
    loop {
        line.clear();
        let got = (&mut lines).take(LONGEST).read_until(b'\n', &mut line).await?;
        if got == 0 || line.last() != Some(&b'\n') {
            break;
        }
        let Ok(question) = serde_json::from_slice::<Value>(&line) else { break };
        let (id, what) = (question["id"].clone(), question["cmd"].as_str().unwrap_or_default().to_owned());
        let answer = if what == "listen" {
            let _ = listen.send(()).await;
            Ok(json!({ "protocol": PROTOCOL }))
        } else {
            let (call, args) = (call.clone(), question.get("args").cloned().unwrap_or_else(|| json!({})));
            let work = move || call(&what, &args);
            tokio::task::spawn_blocking(work).await.unwrap_or_else(|_| Err("Kaeru made a mistake here.".into()))
        };
        let answer = match answer {
            Ok(ok) => json!({ "id": id, "ok": ok }),
            Err(error) => json!({ "id": id, "error": error }),
        };
        if say.send(answer.to_string().into()).await.is_err() {
            break;
        }
    }
    drop(say);
    let _ = writer.await;
    Ok(())
}

// The side that asks

type Waiting = Arc<Mutex<Option<HashMap<u64, oneshot::Sender<Answer>>>>>;

pub struct Client {
    say: mpsc::UnboundedSender<String>,
    waiting: Waiting,
    next: AtomicU64,
}

const OVER: &str = "Kaeru's service has ended.";

impl Client {
    /// Connects to a service that runs. Everything it tells arrives at the second part, which ends when the service does.
    pub async fn connect(home: &Home) -> io::Result<(Client, mpsc::UnboundedReceiver<Value>)> {
        let (read, mut write) = tokio::io::split(door::knock(home).await?);
        let (say, mut said) = mpsc::unbounded_channel::<String>();
        let (tell, events) = mpsc::unbounded_channel();
        let waiting: Waiting = Arc::new(Mutex::new(Some(HashMap::new())));
        tokio::spawn(async move {
            while let Some(line) = said.recv().await {
                if write.write_all(line.as_bytes()).await.is_err() || write.flush().await.is_err() {
                    break;
                }
            }
        });
        let answers = waiting.clone();
        tokio::spawn(async move {
            let mut lines = BufReader::new(read).lines();
            while let Ok(Some(line)) = lines.next_line().await {
                let Ok(mut message) = serde_json::from_str::<Value>(&line) else { break };
                if message.get("event").is_some() {
                    let _ = tell.send(message);
                    continue;
                }
                let asked = message["id"].as_u64().and_then(|id| answers.lock().unwrap().as_mut()?.remove(&id));
                if let Some(asked) = asked {
                    let _ = asked.send(match message.get("error").and_then(Value::as_str) {
                        Some(error) => Err(error.into()),
                        None => Ok(message["ok"].take()),
                    });
                }
            }
            // Whoever still waits hears that nobody will answer.
            answers.lock().unwrap().take();
        });
        Ok((Client { say, waiting, next: AtomicU64::new(1) }, events))
    }

    pub async fn call(&self, what: &str, args: Value) -> Answer {
        let id = self.next.fetch_add(1, Ordering::Relaxed);
        let (tell, hear) = oneshot::channel();
        self.waiting.lock().unwrap().as_mut().ok_or(OVER)?.insert(id, tell);
        self.say.send(format!("{}\n", json!({ "id": id, "cmd": what, "args": args }))).map_err(|_| OVER)?;
        hear.await.map_err(|_| OVER)?
    }

    /// Connects, and starts the service first if it does not run. One of another version is asked to end before.
    /// Where the system starts it, it is only waited for: one of our own would stand in the way of that one.
    pub async fn connect_or_start(
        home: &Home,
        version: &str,
    ) -> Result<(Client, mpsc::UnboundedReceiver<Value>), String> {
        let began = Instant::now();
        let mut started = false;
        let kept = is_kept(&home.data);
        loop {
            match Client::connect(home).await {
                Ok((client, events)) => {
                    let hello = client.call("hello", json!({})).await;
                    if hello.as_ref().is_ok_and(|h| h["version"] == version) {
                        return Ok((client, events));
                    }
                    // It notes where every job is and ends; the new one goes on from there.
                    let _ = client.call("quit", json!({})).await;
                    started = false;
                }
                Err(e) if e.kind() == io::ErrorKind::PermissionDenied => return Err(e.to_string()),
                // After a crash systemd takes ten seconds before it starts it again.
                Err(_) if kept && began.elapsed() > Duration::from_secs(15) => {
                    return Err(
                        "Kaeru's service does not run. This system starts it: sudo systemctl start kaeru".into()
                    );
                }
                Err(_) if kept => {}
                Err(_) if !started => {
                    let here = std::env::current_exe().map_err(|e| e.to_string())?;
                    let program =
                        find_service(&here).ok_or(format!("{} is missing. Put it beside Kaeru again.", service()))?;
                    platform::start_apart(&program, &[]).map_err(|e| format!("{}: {e}", program.display()))?;
                    started = true;
                }
                Err(e) if began.elapsed() > Duration::from_secs(20) => {
                    return Err(format!("Kaeru's service does not answer: {e}"));
                }
                Err(_) => {}
            }
            if began.elapsed() > Duration::from_secs(40) {
                return Err("Kaeru's service does not answer.".into());
            }
            tokio::time::sleep(Duration::from_millis(60)).await;
        }
    }
}

/// Whether systemd or a container looks after the service with these notes.
#[cfg(target_os = "linux")]
fn is_kept(data: &Path) -> bool {
    std::fs::read_to_string("/etc/systemd/system/kaeru.service").is_ok_and(|unit| names(&unit, data))
        || std::fs::read_to_string("/proc/1/comm").is_ok_and(|first| first.trim() == "kaeru-service")
}

#[cfg(not(target_os = "linux"))]
fn is_kept(_: &Path) -> bool {
    false
}

/// The unit that `install.sh` writes names the folder with the notes.
#[cfg(any(target_os = "linux", test))]
fn names(unit: &str, data: &Path) -> bool {
    let line = format!("BindPaths=\"{}\"", data.display());
    unit.lines().any(|l| l.trim() == line)
}

fn service() -> String {
    format!("kaeru-service{}", std::env::consts::EXE_SUFFIX)
}

/// Beside this program, or one folder up: the command line has a folder of its own.
fn find_service(here: &Path) -> Option<PathBuf> {
    here.ancestors().skip(1).take(2).map(|folder| folder.join(service())).find(|p| p.is_file())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_the_unit_with_these_notes_is_ours() {
        let unit = "[Service]\nUser=me\nBindPaths=\"/home/me/.local/share/kaeru\"\nBindPaths=\"-/srv/files\"\n";
        assert!(names(unit, Path::new("/home/me/.local/share/kaeru")));
        for other in ["/home/you/.local/share/kaeru", "/srv/files", "/tmp/notes"] {
            assert!(!names(unit, Path::new(other)), "{other}");
        }
    }
}
