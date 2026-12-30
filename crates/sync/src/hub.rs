//! Keeps everything together: the computers, the folders, and the threads that work for them.

mod clip;
mod send;

use crate::clipboard::Clipboard;
use crate::find::{self, Found, Sign};
use crate::greet::{self, Keeper};
use crate::index::{Device, Index, Share, new_number};
use crate::key::{Identity, Key, new_code};
use crate::line::{Receiver, Sender};
use crate::names;
use crate::pull::{Puller, tidy_up};
use crate::scan::{self, End, Ground, Outcome};
use crate::talk::{Conn, Limit};
use crate::tally::{Amount, Tally, tally};
use crate::words::{Folder, Want, Way, Word};
use crate::{PORT, Trouble, is_near, locked, tidy};
pub use clip::ClipView;
pub use send::ParcelView;

use engine::leave::{Leave, usual};
use engine::place::Place;
use engine::speed::Speed;
use platform::{FolderWatch, long, now};
use serde::de::DeserializeOwned;
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::net::{IpAddr, Ipv4Addr, SocketAddr, TcpListener, TcpStream, UdpSocket};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU64, AtomicUsize, Ordering};
use std::sync::mpsc::{self, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

type Result<T> = std::result::Result<T, String>;

/// After so long without a word a line is dead. Whoever has nothing to say gives a sign of life more often.
const LOST: Duration = Duration::from_secs(45);
const SIGN: Duration = Duration::from_secs(12);
/// How long a code is good for, and how often it may be wrong.
const CODE: Duration = Duration::from_secs(300);
const TRIES: u32 = 5;
/// So many may ask for a greeting at the same time.
const GREETINGS: usize = 16;
/// Whoever has asked this much and still asks on means no good.
const MOST_ASKED: usize = 8192;
/// Nobody shares more folders with one computer.
const MOST_FOLDERS: usize = 1000;
/// A drive on a cable is not listened to, because then Windows would not let go of it. It is looked at this often.
const CABLE: Duration = Duration::from_secs(600);
/// So often it is asked from address to address who is there, while a computer is missing.
const GO_AROUND: Duration = Duration::from_secs(600);
/// What a small file costs next to its bytes. It is corrected while files are coming.
const EACH: f64 = 0.0017;
const EACH_SPINNING: f64 = 0.012;
const SPINNING: f64 = 110e6;

pub struct Setup {
    pub data: PathBuf,
    /// Only for tests: it listens here and nowhere else, and looks for nobody.
    pub listen: Option<SocketAddr>,
    /// The name of this computer.
    pub computer: String,
    pub clipboard: Option<Arc<dyn Clipboard>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wishes {
    /// Nothing of all this happens before the user has switched it on.
    pub on: bool,
    pub name: String,
    pub port: u16,
    /// Answers in the network when another Kaeru asks who is there, and asks itself.
    pub find: bool,
    /// Megabytes in a second that are sent, and fetched. 0: as fast as it goes.
    pub up: u32,
    pub down: u32,
    /// After so many minutes everything is looked at once more, in case something was not heard.
    pub minutes: u32,
    /// So many seconds a file has to be quiet before it is looked at.
    pub quiet: u32,
    /// Where files go that another computer sends. Empty: the folder for downloads.
    pub inbox: String,
}

impl Default for Wishes {
    fn default() -> Self {
        Wishes {
            on: false,
            name: String::new(),
            port: PORT,
            find: true,
            up: 0,
            down: 0,
            minutes: 60,
            quiet: 3,
            inbox: String::new(),
        }
    }
}

struct Code {
    text: String,
    until: Instant,
    wrong: u32,
}

#[derive(Default)]
struct Net {
    port: Option<u16>,
    why: String,
    stop: Option<Arc<AtomicBool>>,
}

/// What was heard of a folder and not looked at yet.
#[derive(Default)]
struct Dirty {
    all: bool,
    paths: HashMap<String, Instant>,
}

/// How long something takes: what goes over the line, and what each file costs on top. While it runs, this is compared with the
/// time that it really takes, and what is left is corrected by the same amount.
struct Pace {
    each: f64,
    /// Seconds that it took lately, and that it should have taken.
    took: f64,
    meant: f64,
    /// So many seconds count for what was thought before. They count less and less.
    trust: f64,
    seen: (Instant, u64, u64),
}

/// A folder that is being kept the same.
struct Work {
    share: Share,
    stop: AtomicBool,
    started: AtomicBool,
    partners: Mutex<HashSet<i64>>,
    ground: Mutex<Option<Arc<Ground>>>,
    puller: Mutex<Option<Arc<Puller>>>,
    dirty: Mutex<Dirty>,
    bell: Condvar,
    /// Why the folder cannot be used right now.
    why: Mutex<String>,
    /// Why the system does not tell what changes in it.
    deaf: Mutex<String>,
    missed: Mutex<BTreeMap<String, String>>,
    tally: Mutex<Option<Tally>>,
    recount: AtomicBool,
    /// It is being counted right now.
    counting: AtomicBool,
    /// Whoever writes down what others have holds this until it is noted that it has to be counted again.
    learning: Mutex<()>,
    counted: Mutex<(Instant, Duration)>,
    got: Arc<AtomicU64>,
    sent: AtomicU64,
    speed: Mutex<(Speed, Speed)>,
    /// Of what comes, and of what goes.
    pace: Mutex<(Pace, Pace)>,
    sent_files: AtomicU64,
}

impl Work {
    fn puller(&self) -> Option<Arc<Puller>> {
        locked(&self.puller).clone()
    }
    fn end(&self) {
        self.stop.store(true, Ordering::SeqCst);
        if let Some(ground) = &*locked(&self.ground) {
            ground.stop.store(true, Ordering::SeqCst);
        }
        if let Some(puller) = self.puller() {
            puller.wake();
        }
        self.bell.notify_all();
    }
}

struct Inner {
    setup: Setup,
    index: Arc<Index>,
    me: Identity,
    run: u64,
    wishes: Mutex<Wishes>,
    net: Mutex<Net>,
    conns: Mutex<HashMap<i64, Arc<Conn>>>,
    /// Who is being called right now, and when the others are called again.
    calls: Mutex<HashMap<i64, (bool, Instant, u32)>>,
    found: Mutex<Vec<Found>>,
    looked_around: Mutex<Option<Instant>>,
    /// The same from address to address.
    went_around: Mutex<Option<Instant>>,
    greetings: AtomicUsize,
    code: Mutex<Option<Code>>,
    works: Mutex<HashMap<i64, (Arc<Work>, Option<JoinHandle<()>>)>>,
    /// What the others do with a folder, as they said the last time.
    ways: Mutex<HashMap<(i64, i64), Way>>,
    up: Arc<Limit>,
    down: Arc<Limit>,
    stop: AtomicBool,
    /// Something new for the lists of the others.
    news: (Mutex<u64>, Condvar),
    /// Something new for whoever looks on.
    changed: AtomicBool,
    kick: (Mutex<bool>, Condvar),
    post: send::Post,
    clipping: clip::Clipping,
    listeners: Mutex<Vec<mpsc::Sender<Value>>>,
}

pub struct Hub {
    inner: Arc<Inner>,
    threads: Mutex<Vec<JoinHandle<()>>>,
}

#[derive(Debug, Serialize)]
pub struct DeviceView {
    pub id: i64,
    pub name: String,
    pub mark: String,
    pub connected: bool,
    pub paused: bool,
    pub at: String,
    pub fixed: String,
    pub seen: Option<i64>,
    pub speed: u64,
    pub takes: bool,
    pub clips_out: bool,
    pub clips_in: bool,
}

#[derive(Debug, Serialize)]
pub struct PartnerView {
    pub id: i64,
    pub name: String,
    pub connected: bool,
    /// It said yes to this folder.
    pub taken: bool,
    pub started: bool,
    pub paused: bool,
    pub looked: bool,
    pub way: Way,
    pub needs: Amount,
}

#[derive(Debug, Serialize)]
pub struct ShareView {
    pub id: i64,
    pub folder: String,
    pub label: String,
    pub path: String,
    pub way: Way,
    pub leave_out: Vec<String>,
    pub days: u32,
    pub paused: bool,
    pub started: bool,
    pub looked: bool,
    /// off, paused, missing, looking, waiting, comparing, ready, busy, same, trouble
    pub state: &'static str,
    pub why: String,
    /// Changes are only seen from time to time, because of this.
    pub deaf: String,
    pub here: Amount,
    pub get: Amount,
    pub send: Amount,
    pub small: u64,
    pub gone: u64,
    pub old: u64,
    pub conflicts: u64,
    pub now: String,
    pub down: u64,
    pub up: u64,
    /// Bytes that came and went over the network since the program began.
    pub fetched: u64,
    pub given: u64,
    pub left_ms: Option<i64>,
    pub reading: Reading,
    pub problems: usize,
    pub partners: Vec<PartnerView>,
    pub same: Option<i64>,
    /// Where the old versions are, if there are any.
    pub kept: String,
}

#[derive(Debug, Default, Serialize)]
pub struct Reading {
    pub files: u64,
    pub bytes: u64,
    pub of: u64,
}

#[derive(Debug, Serialize)]
pub struct OfferView {
    pub device: i64,
    pub name: String,
    pub folder: String,
    pub label: String,
    pub files: u64,
    pub bytes: u64,
    /// The folder is shared here already, with others.
    pub known: bool,
}

#[derive(Debug, Serialize)]
pub struct View {
    #[serde(flatten)]
    pub wishes: Wishes,
    pub listening: bool,
    pub why: String,
    pub addresses: Vec<String>,
    pub mark: String,
    pub code: String,
    pub code_seconds: u64,
    pub devices: Vec<DeviceView>,
    pub shares: Vec<ShareView>,
    pub offers: Vec<OfferView>,
    /// What is sent once, the newest first.
    pub parcels: Vec<ParcelView>,
    /// What was copied on other computers and waits for a click here, the newest first.
    pub clips: Vec<ClipView>,
    /// There is a clipboard here, and it can say by itself that something was copied.
    pub clipboard: bool,
    pub hears_copies: bool,
    /// Where it goes if nothing else is said.
    pub inbox_now: String,
}

fn given<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("\"{name}\" is not right: {e}"))
}
fn value(v: impl Serialize) -> Result<Value> {
    serde_json::to_value(v).map_err(|e| e.to_string())
}

/// The commands that belong here.
pub fn knows(what: &str) -> bool {
    ["sync_", "pair_", "device_", "share_", "send_"].iter().any(|b| what.starts_with(b))
}

impl Hub {
    pub fn open(setup: Setup) -> Result<Hub> {
        std::fs::create_dir_all(&setup.data).map_err(|e| format!("{}: {e}", setup.data.display()))?;
        let index = Arc::new(Index::open(&setup.data.join("sync.db"))?);
        let me = match index.note("key")? {
            Some(sealed) => platform::unseal(&sealed).ok().and_then(|b| Identity::read(&b)).ok_or(
                "The key of this computer cannot be read: it belongs to another Windows user. Remove sync.db to begin anew.",
            )?,
            None => {
                let me = Identity::new().map_err(|e| e.to_string())?;
                index.set_note("key", &platform::seal(&me.bytes()).map_err(|e| e.to_string())?)?;
                me
            }
        };
        let mut wishes: Wishes =
            index.note("wishes")?.and_then(|w| serde_json::from_slice(&w).ok()).unwrap_or_default();
        if wishes.name.is_empty() {
            wishes.name = tidy(&setup.computer);
        }
        let inner = Arc::new(Inner {
            setup,
            index,
            me,
            run: new_number(),
            wishes: Mutex::new(wishes),
            net: Mutex::default(),
            conns: Mutex::default(),
            calls: Mutex::default(),
            found: Mutex::default(),
            looked_around: Mutex::default(),
            went_around: Mutex::default(),
            greetings: AtomicUsize::new(0),
            code: Mutex::default(),
            works: Mutex::default(),
            ways: Mutex::default(),
            up: Arc::default(),
            down: Arc::default(),
            stop: AtomicBool::new(false),
            news: Default::default(),
            changed: AtomicBool::new(true),
            kick: Default::default(),
            post: Default::default(),
            clipping: Default::default(),
            listeners: Mutex::default(),
        });
        inner.set_limits();
        inner.begin_post()?;
        let (a, b) = (inner.clone(), inner.clone());
        let threads = vec![spawn("sync", move || a.keep()), spawn("count", move || b.count())];
        Ok(Hub { inner, threads: Mutex::new(threads) })
    }

    /// Everything that happens, for windows. Each one is a whole picture.
    pub fn listen(&self) -> mpsc::Receiver<Value> {
        let (tell, hear) = channel();
        locked(&self.inner.listeners).push(tell);
        hear
    }

    /// Whether the program has to stay for this.
    pub fn is_on(&self) -> bool {
        locked(&self.inner.wishes).on
    }

    pub fn close(&self) {
        let i = &self.inner;
        if i.stop.swap(true, Ordering::SeqCst) {
            return;
        }
        i.wake();
        i.end_clips();
        i.end_net();
        for work in i.all_works() {
            work.end();
        }
        for conn in locked(&i.conns).values() {
            conn.close();
        }
        i.end_post();
        let ends: Vec<_> = locked(&i.works).drain().filter_map(|(_, (_, thread))| thread).collect();
        for thread in ends.into_iter().chain(locked(&self.threads).drain(..)) {
            let _ = thread.join();
        }
        i.index.close();
    }

    pub fn view(&self) -> Result<View> {
        self.inner.view()
    }

    pub fn call(&self, what: &str, args: &Value) -> Result<Value> {
        let i = &self.inner;
        let id = || given::<i64>(args, "id");
        let done = match what {
            "sync_view" => return value(i.view()?),
            "sync_set" => i.set(args),
            "pair_show" => return i.show_code(),
            "pair_stop" => {
                *locked(&i.code) = None;
                Ok(())
            }
            "pair_with" => {
                let at: Option<String> = given(args, "at")?;
                return i.pair_with(&given::<String>(args, "code")?, &at.unwrap_or_default());
            }
            "device_set" => i.set_device(id()?, args),
            "device_forget" => i.forget_device(id()?),
            "share_new" => return i.new_share(args).map(|n| json!({ "id": n })),
            "share_take" => return i.take_share(args).map(|n| json!({ "id": n })),
            "share_refuse" => i.refuse(given(args, "device")?, &given::<String>(args, "folder")?),
            "share_set" => i.set_share(id()?, args),
            "share_start" => i.start(id()?),
            "share_look" => i.look_again(id()?),
            "share_forget" => i.forget_share(id()?),
            "share_problems" => return value(i.problems(id()?)?),
            "send_new" => return i.send_new(args).map(|n| json!({ "id": n })),
            "send_take" => i.send_take(id()?, args),
            "send_stop" => i.send_stop(id()?),
            "send_clear" => i.send_clear(args),
            "send_clip" => return i.send_clip(args),
            "send_clip_take" => i.take_clip(id()?),
            "send_clip_drop" => {
                i.drop_clip(given(args, "id")?);
                Ok(())
            }
            "send_clip_look" => return i.look_at_clip(id()?),
            "send_problems" => return value(i.send_problems(id()?)?),
            _ => return Err(format!("\"{what}\" is not known.")),
        };
        done?;
        i.changed();
        i.wake();
        value(i.view()?)
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.close();
    }
}

fn spawn(name: &str, work: impl FnOnce() + Send + 'static) -> JoinHandle<()> {
    std::thread::Builder::new().name(name.into()).spawn(work).expect("the system has room for a thread")
}

impl Inner {
    fn stopped(&self) -> bool {
        self.stop.load(Ordering::Relaxed)
    }
    fn wishes(&self) -> Wishes {
        locked(&self.wishes).clone()
    }
    fn changed(&self) {
        self.changed.store(true, Ordering::Relaxed);
    }
    fn wake(&self) {
        *locked(&self.kick.0) = true;
        self.kick.1.notify_all();
    }
    fn tell_news(&self) {
        *locked(&self.news.0) += 1;
        self.news.1.notify_all();
        self.changed();
    }
    fn all_works(&self) -> Vec<Arc<Work>> {
        locked(&self.works).values().map(|(w, _)| w.clone()).collect()
    }
    fn work(&self, share: i64) -> Option<Arc<Work>> {
        locked(&self.works).get(&share).map(|(w, _)| w.clone())
    }
    fn conn(&self, device: i64) -> Option<Arc<Conn>> {
        locked(&self.conns).get(&device).filter(|c| !c.is_closed()).cloned()
    }
    fn all_conns(&self) -> Vec<Arc<Conn>> {
        locked(&self.conns).values().filter(|c| !c.is_closed()).cloned().collect()
    }
    fn recount(&self) {
        for work in self.all_works() {
            work.recount.store(true, Ordering::SeqCst);
        }
    }

    fn set_limits(&self) {
        let w = self.wishes();
        self.up.set(u64::from(w.up) * 1_000_000);
        self.down.set(u64::from(w.down) * 1_000_000);
    }

    // The thread that looks after everything.

    fn keep(self: &Arc<Self>) {
        while !self.stopped() {
            let on = self.wishes().on;
            if on {
                self.begin_net();
                self.look_around();
                self.call_all();
                for conn in self.all_conns() {
                    conn.ping(SIGN);
                }
            } else {
                self.end_net();
                self.all_conns().iter().for_each(|c| c.close());
            }
            self.match_works(on);
            self.look_after_post();
            self.follow_clips(on);
            let over = locked(&self.code).as_ref().is_some_and(|c| c.until <= Instant::now());
            if over {
                *locked(&self.code) = None;
                self.changed();
            }
            let busy = locked(&self.code).is_some() || self.all_works().iter().any(|w| w.is_busy()) || self.has_post();
            if (self.changed.swap(false, Ordering::Relaxed) || busy)
                && !locked(&self.listeners).is_empty()
                && let Ok(view) = self.view()
            {
                let event = json!({ "event": "sync", "sync": view });
                locked(&self.listeners).retain(|l| l.send(event.clone()).is_ok());
            }
            let kick = locked(&self.kick.0);
            let mut kick = self
                .kick
                .1
                .wait_timeout_while(kick, Duration::from_millis(if on { 500 } else { 10_000 }), |k| !*k)
                .unwrap_or_else(|e| e.into_inner())
                .0;
            *kick = false;
        }
    }

    /// Opens the door of this computer.
    fn begin_net(self: &Arc<Self>) {
        let mut net = locked(&self.net);
        if net.stop.is_some() {
            return;
        }
        let wishes = self.wishes();
        let at = self.setup.listen.unwrap_or(SocketAddr::new(IpAddr::V4(Ipv4Addr::UNSPECIFIED), wishes.port));
        let listener = match TcpListener::bind(at).and_then(|l| Ok((l.local_addr()?, l))) {
            Ok((at, listener)) => {
                net.port = Some(at.port());
                listener
            }
            Err(e) => {
                let why = format!("The door {} is not free: {e}", at.port());
                if net.why != why {
                    net.why = why;
                    self.changed();
                }
                return;
            }
        };
        net.why = String::new();
        let stop = Arc::new(AtomicBool::new(false));
        net.stop = Some(stop.clone());
        self.changed();
        let (me, end) = (self.clone(), stop.clone());
        spawn("door", move || {
            for tcp in listener.incoming() {
                if end.load(Ordering::SeqCst) {
                    return;
                }
                let Ok(tcp) = tcp else {
                    std::thread::sleep(Duration::from_millis(100));
                    continue;
                };
                let near = tcp.peer_addr().is_ok_and(|a| is_near(a.ip()));
                if !near || me.greetings.fetch_add(1, Ordering::SeqCst) >= GREETINGS {
                    if near {
                        me.greetings.fetch_sub(1, Ordering::SeqCst);
                    }
                    continue;
                }
                let me = me.clone();
                spawn("greeting", move || me.greet(tcp));
            }
        });
        if wishes.find && self.setup.listen.is_none() {
            let me = self.clone();
            spawn("signs", move || me.answer_questions(wishes.port, &stop));
        }
    }

    fn end_net(&self) {
        let (port, stop) = {
            let mut net = locked(&self.net);
            net.why = String::new();
            (net.port.take(), net.stop.take())
        };
        if let Some(stop) = stop {
            stop.store(true, Ordering::SeqCst);
            // The thread at the door waits for somebody to come.
            let here = self.setup.listen.map_or(IpAddr::V4(Ipv4Addr::LOCALHOST), |l| l.ip());
            let _ = TcpStream::connect_timeout(&(here, port.unwrap_or(1)).into(), Duration::from_millis(500));
            self.changed();
        }
    }

    fn answer_questions(&self, port: u16, stop: &AtomicBool) {
        while !stop.load(Ordering::SeqCst) {
            let Ok(socket) = UdpSocket::bind((Ipv4Addr::UNSPECIFIED, port)) else {
                std::thread::sleep(Duration::from_secs(5));
                continue;
            };
            let _ = socket.set_read_timeout(Some(Duration::from_secs(1)));
            while !stop.load(Ordering::SeqCst) {
                let open = locked(&self.code).is_some();
                // Windows reports here that an earlier answer reached nobody. That is no reason to stop.
                let _ = find::answer(&socket, &Sign { port, mark: self.me.key.mark(), open });
            }
        }
    }

    fn greet(self: &Arc<Self>, tcp: TcpStream) {
        let at = tcp.peer_addr();
        let keeper = Door(self.clone());
        let greeted = greet::receive(tcp, &self.me, &keeper);
        self.greetings.fetch_sub(1, Ordering::SeqCst);
        if let (Ok(Some((sender, receiver, key))), Ok(at)) = (greeted, at) {
            self.talk(sender, receiver, key, false, at);
        }
    }

    /// Asks in the network who is there, if somebody is missing.
    fn look_around(self: &Arc<Self>) {
        if !self.wishes().find || self.setup.listen.is_some() {
            return;
        }
        let missing = self.index.devices().is_ok_and(|d| d.iter().any(|d| !d.paused && self.conn(d.n).is_none()));
        let mut last = locked(&self.looked_around);
        if !missing || last.is_some_and(|l| l.elapsed() < Duration::from_secs(20)) {
            return;
        }
        *last = Some(Instant::now());
        let me = self.clone();
        spawn("look", move || {
            let port = me.wishes().port;
            let mut found = find::look(&find::everywhere(port), Duration::from_millis(1200));
            let devices = me.index.devices().unwrap_or_default();
            let all = devices
                .iter()
                .all(|d| d.paused || me.conn(d.n).is_some() || found.iter().any(|f| f.mark == d.key.mark()));
            let now = !all && {
                let mut last = locked(&me.went_around);
                let now = last.is_none_or(|l| l.elapsed() > GO_AROUND);
                *last = if now { Some(Instant::now()) } else { *last };
                now
            };
            if now {
                found.extend(find::look(&find::one_by_one(port), Duration::from_millis(1500)));
            }
            *locked(&me.found) = found;
            // Whoever was found is called at once.
            for device in me.index.devices().unwrap_or_default() {
                if locked(&me.found).iter().any(|f| f.mark == device.key.mark())
                    && let Some(call) = locked(&me.calls).get_mut(&device.n)
                {
                    call.1 = Instant::now();
                }
            }
            me.wake();
        });
    }

    fn call_all(self: &Arc<Self>) {
        for device in self.index.devices().unwrap_or_default() {
            if device.paused || self.conn(device.n).is_some() {
                continue;
            }
            let places = self.places_of(&device);
            let mut calls = locked(&self.calls);
            let call = calls.entry(device.n).or_insert((false, Instant::now(), 0));
            if call.0 || call.1 > Instant::now() || places.is_empty() {
                continue;
            }
            call.0 = true;
            let me = self.clone();
            spawn("call", move || {
                let line = places.iter().find_map(|at| Some((greet::call(at, &me.me, &device.key).ok()?, *at)));
                let good = line.is_some();
                if let Some(call) = locked(&me.calls).get_mut(&device.n) {
                    let tries = if good { 0 } else { (call.2 + 1).min(4) };
                    *call = (false, Instant::now() + Duration::from_secs(1 << tries), tries);
                }
                if let Some(((sender, receiver), at)) = line {
                    me.talk(sender, receiver, device.key, true, at);
                }
            });
        }
    }

    fn places_of(&self, device: &Device) -> Vec<SocketAddr> {
        let mut out: Vec<SocketAddr> = Vec::new();
        out.extend(locked(&self.found).iter().filter(|f| f.mark == device.key.mark()).map(|f| f.at));
        for at in [&device.at, &device.fixed] {
            out.extend(if at.is_empty() { Vec::new() } else { greet::places(at).unwrap_or_default() });
        }
        let mut seen = HashSet::new();
        out.retain(|a| seen.insert(*a));
        out.truncate(6);
        out
    }

    // A line to another computer.

    /// Stays as long as the line does.
    fn talk(self: &Arc<Self>, sender: Sender, mut receiver: Receiver, key: Key, called: bool, at: SocketAddr) {
        let Ok(Some(device)) = self.index.device_of(&key) else { return };
        if sender.lost_after(LOST).is_err() {
            return;
        }
        let Ok(conn) = Conn::new(device.n, called, sender) else { return };
        let conn = Arc::new(conn);
        let port = locked(&self.net).port.unwrap_or(0);
        let hello = Word::Hello {
            name: self.wishes().name,
            version: engine::VERSION.into(),
            run: self.run,
            port,
            clips: self.setup.clipboard.is_some(),
        };
        if device.paused || self.stopped() || conn.say(&hello, &[]).is_err() {
            return conn.close();
        }
        // First the other one says which run of the program it is. Then it is known which of two lines stays.
        let Ok((Word::Hello { name, run, port, clips, .. }, _)) = receiver.hear() else { return conn.close() };
        if receiver.lost_after(LOST).is_err() {
            return conn.close();
        }
        conn.run.store(run, Ordering::Relaxed);
        conn.clips.store(clips, Ordering::Relaxed);
        {
            let mut conns = locked(&self.conns);
            if let Some(old) = conns.get(&device.n).filter(|c| !c.is_closed()) {
                let ours = |c: &Conn| c.called == (self.me.key < key);
                if old.run.load(Ordering::Relaxed) == run && (ours(old) || !ours(&conn)) {
                    drop(conns);
                    return conn.close();
                }
                old.close();
            }
            conns.insert(device.n, conn.clone());
        }
        let port = if called { at.port() } else { port };
        let _ = self.index.met_device(device.n, &tidy(&name), &SocketAddr::new(at.ip(), port).to_string(), now());
        self.changed();

        let (ask, asked) = channel::<(u64, Want)>();
        let (asked, waiting) = (Arc::new(Mutex::new(asked)), Arc::new(AtomicUsize::new(0)));
        let mut threads = Vec::new();
        for _ in 0..4 {
            let (me, conn, asked, waiting) = (self.clone(), conn.clone(), asked.clone(), waiting.clone());
            threads.push(spawn("answers", move || {
                loop {
                    let Ok((id, want)) = locked(&asked).recv() else { return };
                    if !conn.is_closed() {
                        me.answer(&conn, id, &want);
                    }
                    waiting.fetch_sub(1, Ordering::Relaxed);
                }
            }));
        }
        let (me, to) = (self.clone(), conn.clone());
        threads.push(spawn("lists", move || me.tell_lists(&to)));
        self.tell_folders(&conn);
        self.tell_parcels(&conn);
        self.wake();
        while let Ok((word, data)) = receiver.hear() {
            match word {
                Word::Hello { .. } | Word::Ping => {}
                Word::Folders { folders } => self.hear_folders(&conn, folders),
                Word::Items { folder, epoch, first, upto, items } => {
                    if self.hear_items(&conn, &folder, epoch, first, upto, items).is_err() {
                        break;
                    }
                }
                Word::Parcel { id, say } => self.hear_parcel(&conn, &id, say),
                Word::Clip { auto } => self.hear_clip(&conn, auto, data),
                Word::Ask { id, want } => {
                    if waiting.fetch_add(1, Ordering::Relaxed) >= MOST_ASKED || ask.send((id, want)).is_err() {
                        break;
                    }
                }
                Word::Here { id } => conn.answered(id, Ok(data)),
                Word::Sorry { id, why } => conn.answered(id, Err(tidy(&why))),
            }
            if self.stopped() {
                break;
            }
        }
        conn.close();
        drop(ask);
        self.tell_news();
        for thread in threads {
            let _ = thread.join();
        }
        {
            let mut conns = locked(&self.conns);
            if conns.get(&device.n).is_some_and(|c| Arc::ptr_eq(c, &conn)) {
                conns.remove(&device.n);
            }
        }
        let _ = self.index.met_device(device.n, "", "", now());
        self.recount();
        self.changed();
    }

    /// Tells the other one everything about the folders that both share.
    fn tell_folders(&self, conn: &Conn) {
        let mut folders = Vec::new();
        for share in self.index.shares().unwrap_or_default() {
            if !self.index.partners(share.n).is_ok_and(|p| p.contains(&conn.device)) {
                continue;
            }
            let here = self.work(share.n).and_then(|w| locked(&w.tally).as_ref().map(|t| t.here.clone()));
            let here = here.unwrap_or_default();
            folders.push(Folder {
                id: share.id,
                label: share.label,
                way: share.way,
                started: share.started,
                paused: share.paused,
                looked: share.looked,
                maker: share.maker,
                epoch: share.epoch,
                last: self.index.last(share.n).unwrap_or(0),
                have: self.index.known(share.n, conn.device).unwrap_or_default(),
                files: here.files,
                bytes: here.bytes,
            });
        }
        let _ = conn.say(&Word::Folders { folders }, &[]);
    }

    fn tell_everybody(&self) {
        for conn in self.all_conns() {
            self.tell_folders(&conn);
        }
        self.recount();
        self.changed();
    }

    fn hear_folders(&self, conn: &Conn, mut folders: Vec<Folder>) {
        folders.truncate(MOST_FOLDERS);
        folders.retain(|f| f.id.len() == 32 && f.id.bytes().all(|b| b.is_ascii_hexdigit()));
        let shares = self.index.shares().unwrap_or_default();
        let mut started = false;
        for folder in &mut folders {
            folder.label = tidy(&folder.label);
            let Some(share) = shares.iter().find(|s| s.id == folder.id) else { continue };
            if !self.index.partners(share.n).is_ok_and(|p| p.contains(&conn.device)) {
                continue;
            }
            locked(&self.ways).insert((share.n, conn.device), folder.way);
            // Whoever shared the folder first has asked for this. The others press Start themselves.
            if share.maker && !share.started && folder.started {
                let _ = self.index.set_share(&Share { started: true, ..share.clone() });
                if let Some(work) = self.work(share.n) {
                    work.started.store(true, Ordering::Relaxed);
                }
                started = true;
            }
        }
        *locked(&conn.folders) = folders.into_iter().map(|f| (f.id.clone(), f)).collect();
        self.begin_lists(conn, &shares);
        conn.has_told.store(true, Ordering::Relaxed);
        if started {
            self.tell_everybody();
        }
        self.recount();
        self.tell_news();
    }

    /// Of every folder that both sides share by now, the other one gets the list, from where it knows it. That can begin when
    /// it says so, or when this side says yes to something that was offered long ago.
    fn begin_lists(&self, conn: &Conn, shares: &[Share]) {
        let folders = locked(&conn.folders).clone();
        let mut told = locked(&conn.told);
        // Whoever left a folder and comes back begins anew.
        told.retain(|id, _| folders.contains_key(id));
        for folder in folders.values() {
            let Some(share) = shares.iter().find(|s| s.id == folder.id) else { continue };
            let with = self.index.partners(share.n).is_ok_and(|p| p.contains(&conn.device));
            if !with || told.contains_key(&folder.id) {
                continue;
            }
            let last = self.index.last(share.n).unwrap_or(0);
            let (epoch, seq) = folder.have;
            if epoch == share.epoch && seq > last {
                // They know more of this list than there is: it was lost here. They get a new one.
                let _ = self.index.new_epoch(share.n);
            }
            let from = if epoch == share.epoch && (0..=last).contains(&seq) { seq } else { -1 };
            told.insert(folder.id.clone(), from);
        }
    }

    /// Sends the lists of the shared folders, and later what changes in them.
    fn tell_lists(&self, conn: &Conn) {
        let mut seen = 0;
        while !conn.is_closed() && !self.stopped() {
            let mut any = false;
            for share in self.index.shares().unwrap_or_default() {
                let Some(told) = locked(&conn.told).get(&share.id).copied() else { continue };
                if conn.folder(&share.id).is_none()
                    || !self.index.partners(share.n).is_ok_and(|p| p.contains(&conn.device))
                {
                    continue;
                }
                let Ok((upto, items)) = self.index.after(share.n, told.max(0)) else { continue };
                if told >= 0 && upto == told {
                    continue;
                }
                let first = told < 0;
                let word = Word::Items { folder: share.id.clone(), epoch: share.epoch, first, upto, items };
                if conn.say(&word, &[]).is_err() {
                    return;
                }
                locked(&conn.told).insert(share.id, upto);
                any = true;
            }
            if !any {
                let news = locked(&self.news.0);
                let wait = self.news.1.wait_timeout_while(news, Duration::from_secs(5), |n| *n == seen);
                seen = *wait.unwrap_or_else(|e| e.into_inner()).0;
                // What belongs together is told together: a moved file is a new name and one that is gone.
                std::thread::sleep(Duration::from_millis(150));
            }
        }
    }

    fn hear_items(
        &self,
        conn: &Conn,
        folder: &str,
        epoch: u64,
        first: bool,
        upto: i64,
        items: Vec<crate::words::Item>,
    ) -> Result<()> {
        let shares = self.index.shares()?;
        let Some(share) = shares.iter().find(|s| s.id == folder) else { return Ok(()) };
        if !self.index.partners(share.n)?.contains(&conn.device) {
            return Ok(());
        }
        if !first && self.index.known(share.n, conn.device)?.0 != epoch {
            return Err("a list without its beginning".into());
        }
        let items: Vec<_> = items.into_iter().filter(crate::words::Item::is_sound).collect();
        let work = self.work(share.n);
        let _learning = work.as_ref().map(|w| locked(&w.learning));
        self.index.learn(share.n, conn.device, epoch, first, upto, &items)?;
        if let Some(work) = &work {
            if let Some(puller) = work.puller().filter(|_| work.started.load(Ordering::Relaxed)) {
                puller.want(items.iter().map(|i| names::key(&i.path)));
            }
            work.recount.store(true, Ordering::SeqCst);
        }
        Ok(())
    }

    /// Gives a part of a file to somebody who may have it.
    fn answer(&self, conn: &Conn, id: u64, want: &Want) {
        let answer = match want {
            Want::Trial { size } => Ok(vec![0xA5; (*size as usize).min(2 << 20)]),
            Want::List { .. } | Want::Piece { .. } => self.give_parcel(conn, want),
            Want::Blocks { folder, path, sum } => self.give(conn, folder, path, sum, None),
            Want::Data { folder, path, sum, at, size } => self.give(conn, folder, path, sum, Some((*at, *size))),
        };
        let _ = match answer {
            Ok(data) => conn.say(&Word::Here { id }, &data),
            Err(why) => conn.say(&Word::Sorry { id, why }, &[]),
        };
    }

    fn give(&self, conn: &Conn, folder: &str, path: &str, sum: &str, part: Option<(u64, u32)>) -> Result<Vec<u8>> {
        let no = || "That is not here.".to_string();
        let works = self.all_works();
        let work = works.iter().find(|w| w.share.id == folder).ok_or_else(no)?;
        // Nothing leaves this computer before the user has pressed Start, or to somebody the folder is not shared with.
        if !locked(&work.partners).contains(&conn.device)
            || !work.started.load(Ordering::Relaxed)
            || !work.share.way.gives()
        {
            return Err(no());
        }
        let ground = locked(&work.ground).clone().ok_or_else(no)?;
        if !names::is_sound(path) {
            return Err(no());
        }
        let row = self.index.row(work.share.n, &names::key(path))?.ok_or_else(no)?;
        if row.item.gone || row.item.folder || row.own || row.item.sum != sum {
            return Err(no());
        }
        let Some((at, size)) = part else { return self.index.blocks(sum)?.ok_or_else(no) };
        if size as usize > crate::line::MOST_DATA || at.checked_add(size.into()).is_none_or(|end| end > row.item.size) {
            return Err(no());
        }
        let full = names::below(&ground.root, &row.item.path).map_err(|_| no())?;
        let file = platform::open_source(&full, platform::Way::Usual, false).map_err(|e| e.to_string())?;
        let stamp = platform::stamp(&file.metadata().map_err(|e| e.to_string())?);
        if !scan::is_as_known(&row, &row.item.path, &stamp) {
            work.heard(vec![row.item.path], Duration::ZERO);
            return Err("It has just been changed.".into());
        }
        let mut data = vec![0; size as usize];
        let got = platform::read_at(&file, platform::Way::Usual, &mut data, at).map_err(|e| e.to_string())?;
        if got != data.len() {
            return Err(no());
        }
        self.up.wait(size.into(), &self.stop);
        work.sent.fetch_add(size.into(), Ordering::Relaxed);
        if at == 0 {
            work.sent_files.fetch_add(1, Ordering::Relaxed);
        }
        Ok(data)
    }

    /// How fast the line is, before anything goes over it.
    fn measure(self: &Arc<Self>, conn: &Arc<Conn>) {
        // Once for every line. 1 says that it is being tried.
        if conn.speed.compare_exchange(0, 1, Ordering::SeqCst, Ordering::SeqCst).is_err() {
            return;
        }
        let (me, conn) = (self.clone(), conn.clone());
        spawn("measure", move || {
            const PART: u32 = 1 << 20;
            let (began, mut bytes) = (Instant::now(), 0u64);
            let mut coming: std::collections::VecDeque<_> =
                (0..4).map(|_| conn.ask(Want::Trial { size: PART })).collect();
            while let Some(answer) = coming.pop_front() {
                let Ok(Ok(data)) = answer.recv_timeout(Duration::from_secs(20)) else { break };
                bytes += data.len() as u64;
                if began.elapsed() < Duration::from_millis(1200) && !me.stopped() {
                    coming.push_back(conn.ask(Want::Trial { size: PART }));
                }
            }
            let speed = bytes as f64 / began.elapsed().as_secs_f64();
            conn.speed.store((speed as u64).max(2), Ordering::SeqCst);
            me.changed();
        });
    }

    // Folders.

    /// Each folder that is shared and not paused has somebody who looks after it.
    fn match_works(self: &Arc<Self>, on: bool) {
        let shares = if on && !self.stopped() { self.index.shares().unwrap_or_default() } else { Vec::new() };
        let mut ended = Vec::new();
        {
            let mut works = locked(&self.works);
            works.retain(|n, (work, thread)| {
                let stays = shares.iter().any(|s| s.n == *n && !s.paused && same_wishes(s, &work.share));
                if !stays {
                    work.end();
                    ended.extend(thread.take());
                }
                stays
            });
        }
        // Not while the list is held: who ends may still want to say something.
        for thread in ended {
            let _ = thread.join();
            self.changed();
        }
        for share in shares.into_iter().filter(|s| !s.paused) {
            let partners = self.index.partners(share.n).unwrap_or_default().into_iter().collect();
            if let Some(work) = self.work(share.n) {
                *locked(&work.partners) = partners;
                continue;
            }
            let spins = share.place.volume.spins == Some(true);
            let work = Arc::new(Work {
                stop: AtomicBool::new(false),
                started: AtomicBool::new(share.started),
                partners: Mutex::new(partners),
                ground: Mutex::default(),
                puller: Mutex::default(),
                dirty: Mutex::default(),
                bell: Condvar::new(),
                why: Mutex::default(),
                deaf: Mutex::default(),
                missed: Mutex::default(),
                tally: Mutex::default(),
                recount: AtomicBool::new(true),
                counting: AtomicBool::new(false),
                learning: Mutex::default(),
                counted: Mutex::new((Instant::now(), Duration::ZERO)),
                got: Arc::default(),
                sent: AtomicU64::new(0),
                speed: Mutex::new((Speed::new(0, Vec::new()), Speed::new(0, Vec::new()))),
                pace: Mutex::new((Pace::new(spins), Pace::new(spins))),
                sent_files: AtomicU64::new(0),
                share,
            });
            let (me, its) = (self.clone(), work.clone());
            let thread = spawn("folder", move || me.look_after(&its));
            locked(&self.works).insert(work.share.n, (work, Some(thread)));
            self.changed();
        }
    }

    /// Looks after one folder until it is stopped, also when its drive comes and goes.
    fn look_after(self: &Arc<Self>, work: &Arc<Work>) {
        let share = &work.share;
        while !work.stop.load(Ordering::SeqCst) {
            let root = share.place.now();
            let there = root.filter(|r| scan::marked(r).is_some_and(|id| id == share.id));
            let Some(root) = there else {
                let why = match share.place.now() {
                    None => format!("{} is not connected.", share.place.drive()),
                    Some(root) if !root.exists() => "The folder is not there any more.".into(),
                    Some(_) => "The folder has lost its mark, so it could be another one. Share it again.".into(),
                };
                if *locked(&work.why) != why {
                    *locked(&work.why) = why;
                    self.changed();
                }
                let dirty = locked(&work.dirty);
                drop(work.bell.wait_timeout(dirty, Duration::from_secs(2)));
                continue;
            };
            locked(&work.why).clear();
            self.stay(work, root);
            *locked(&work.puller) = None;
            *locked(&work.ground) = None;
            self.changed();
        }
    }

    fn stay(self: &Arc<Self>, work: &Arc<Work>, root: PathBuf) {
        let me = Arc::downgrade(self);
        let news = {
            let work = Arc::downgrade(work);
            move || {
                if let Some(work) = work.upgrade() {
                    work.recount.store(true, Ordering::SeqCst);
                }
                if let Some(me) = me.upgrade() {
                    me.tell_news();
                }
            }
        };
        let ground = Arc::new(Ground {
            share: work.share.clone(),
            real: platform::true_path(&root).unwrap_or(root.clone()),
            root,
            me: self.me.key.number(),
            computer: self.wishes().name,
            leave: Leave::new(&work.share.leave_out),
            index: self.index.clone(),
            hand: Mutex::default(),
            stop: AtomicBool::new(false),
            show: scan::Show::default(),
            news: Box::new(news),
        });
        let peers = {
            let (me, work) = (Arc::downgrade(self), Arc::downgrade(work));
            move || match (me.upgrade(), work.upgrade()) {
                (Some(me), Some(work)) => me.givers(&work),
                _ => Vec::new(),
            }
        };
        let puller = Arc::new(Puller::new(ground.clone(), Box::new(peers), work.got.clone(), self.down.clone()));
        *locked(&work.ground) = Some(ground.clone());
        *locked(&work.puller) = Some(puller.clone());
        if work.stop.load(Ordering::SeqCst) {
            return;
        }
        let watch = if cfg!(windows) && work.share.place.volume.usb {
            None
        } else {
            let its = Arc::downgrade(work);
            let quiet = Duration::from_secs(self.wishes().quiet.into());
            let hear = move |paths: Option<Vec<String>>| {
                if let Some(work) = its.upgrade() {
                    match paths {
                        Some(paths) => work.heard(paths, quiet),
                        None => work.look_at_all(),
                    }
                }
            };
            let watch = FolderWatch::start(&ground.root, hear);
            *locked(&work.deaf) = watch.as_ref().err().map(|e| e.to_string()).unwrap_or_default();
            watch.ok()
        };
        let mut lanes = Vec::new();
        if work.share.way.takes() {
            let (a, b) = (puller.clone(), puller.clone());
            lanes = vec![spawn("fetch", move || a.small_ones()), spawn("fetch large", move || b.large_ones())];
        }
        self.look_on(work, &ground, watch.is_some());
        ground.stop.store(true, Ordering::SeqCst);
        puller.wake();
        drop(watch);
        for lane in lanes {
            let _ = lane.join();
        }
    }

    /// Those who are connected and give something of this folder.
    fn givers(&self, work: &Work) -> Vec<Arc<Conn>> {
        if !work.started.load(Ordering::Relaxed) {
            return Vec::new();
        }
        let partners = locked(&work.partners).clone();
        let gives = |c: &Arc<Conn>| {
            partners.contains(&c.device)
                && c.folder(&work.share.id).is_some_and(|f| f.started && !f.paused && f.way.gives())
        };
        self.all_conns().into_iter().filter(gives).collect()
    }

    /// Looks at everything once, and then at what is heard of.
    fn look_on(&self, work: &Work, ground: &Arc<Ground>, listens: bool) {
        let every = || {
            let minutes = Duration::from_secs(u64::from(self.wishes().minutes.max(1)) * 60);
            if listens { minutes } else { minutes.min(CABLE) }
        };
        let (mut all, mut tidied) = (Instant::now(), None::<Instant>);
        let mut looked = work.share.looked;
        let mut checked = Instant::now();
        while !work.stop.load(Ordering::SeqCst) {
            let now = Instant::now();
            let (everything, paths) = {
                let mut dirty = locked(&work.dirty);
                let everything = std::mem::take(&mut dirty.all) || all <= now;
                // What was heard of at nearly the same time is looked at together.
                let any = dirty.paths.values().any(|at| *at <= now);
                let until = if any { now + Duration::from_millis(300) } else { now };
                let due: Vec<String> =
                    dirty.paths.iter().filter(|(_, at)| **at <= until).map(|(p, _)| p.clone()).collect();
                dirty.paths.retain(|_, at| !everything && *at > until);
                (everything, due)
            };
            let seen = if everything {
                ground.look_at_all().inspect(|_| locked(&work.missed).clear())
            } else if !paths.is_empty() {
                locked(&work.missed).retain(|p, _| {
                    // Those in a folder that went are no problem any more.
                    let below = |of: &String| p.strip_prefix(of.as_str()).is_some_and(|rest| rest.starts_with('\\'));
                    let is_there = || std::fs::symlink_metadata(platform::long(&names::at(&ground.root, p))).is_ok();
                    !paths.contains(p) && (!paths.iter().any(below) || is_there())
                });
                ground.look_at(&paths)
            } else {
                Ok(Outcome::default())
            };
            match seen {
                Ok(out) => {
                    if !out.missed.is_empty() {
                        self.changed();
                    }
                    locked(&work.missed).extend(out.missed);
                    work.heard(out.later, Duration::from_secs(5));
                }
                Err(End::Gone | End::Stopped) => return,
                Err(End::Broken(why)) => {
                    *locked(&work.why) = why;
                    return std::thread::sleep(Duration::from_secs(2));
                }
            }
            if everything {
                all = Instant::now() + every();
                if !looked {
                    looked = true;
                    let _ = self.index.set_looked(work.share.n);
                }
                work.recount.store(true, Ordering::SeqCst);
                self.tell_everybody();
                if tidied.is_none_or(|t| t.elapsed() > Duration::from_secs(6 * 3600)) {
                    tidied = Some(Instant::now());
                    let _ = tidy_up(ground);
                }
            }
            if checked.elapsed() > Duration::from_secs(3) {
                checked = Instant::now();
                if !ground.is_there() {
                    return;
                }
            }
            let dirty = locked(&work.dirty);
            if !dirty.all {
                let next = dirty.paths.values().min().map(|at| at.saturating_duration_since(Instant::now()));
                let wait =
                    next.unwrap_or(Duration::from_secs(1)).clamp(Duration::from_millis(20), Duration::from_secs(1));
                drop(work.bell.wait_timeout(dirty, wait));
            }
        }
    }

    /// Counts what is still to do, again and again as long as something changes.
    fn count(self: &Arc<Self>) {
        while !self.stopped() {
            let works = self.all_works();
            std::thread::sleep(Duration::from_millis(if works.is_empty() { 1000 } else { 250 }));
            for work in works {
                let (got, sent) = (work.got.load(Ordering::Relaxed), work.sent.load(Ordering::Relaxed));
                {
                    let mut speed = locked(&work.speed);
                    speed.0.look(got);
                    speed.1.look(sent);
                }
                if let (Some(puller), Some((down, up))) = (work.puller(), self.lines(&work)) {
                    let sends = locked(&work.tally).as_ref().is_some_and(|t| t.send.values().any(|a| a.files > 0));
                    let (now, files) = (Instant::now(), puller.files.load(Ordering::Relaxed));
                    let mut pace = locked(&work.pace);
                    pace.0.learn(down, got, files, !puller.is_idle(), now);
                    pace.1.learn(up, sent, work.sent_files.load(Ordering::Relaxed), sends, now);
                }
                let (last, took) = *locked(&work.counted);
                if last.elapsed() < (took * 10).max(Duration::from_millis(400)) || !work.recount.load(Ordering::SeqCst)
                {
                    continue;
                }
                work.counting.store(true, Ordering::SeqCst);
                work.recount.store(false, Ordering::SeqCst);
                let _over = Over(&work.counting);
                let began = Instant::now();
                let partners = locked(&work.partners).clone();
                let ways = locked(&self.ways).clone();
                let way = |d: &i64| ways.get(&(work.share.n, *d)).copied().unwrap_or_default();
                let others: BTreeMap<i64, (Way, bool)> =
                    partners.iter().map(|d| (*d, (way(d), self.conn(*d).is_some()))).collect();
                let Ok(tally) = tally(&self.index, work.share.n, work.share.way, &others, &work.stop) else { continue };
                if work.started.load(Ordering::Relaxed)
                    && let Some(puller) = work.puller()
                {
                    puller.remind(&tally.wanted);
                }
                let settled = tally.wanted.is_empty()
                    && tally.send.iter().all(|(d, a)| a.files == 0 || !others.get(d).is_some_and(|o| o.1));
                let here = tally.here.clone();
                let before = locked(&work.tally).replace(tally);
                *locked(&work.counted) = (Instant::now(), began.elapsed());
                // Whoever has not said yes yet is told how much it would be.
                if before.is_none_or(|b| b.here != here) {
                    for conn in self.all_conns() {
                        if partners.contains(&conn.device) && conn.folder(&work.share.id).is_none() {
                            self.tell_folders(&conn);
                        }
                    }
                }
                if settled && self.is_compared(&work) && work.started.load(Ordering::Relaxed) {
                    let _ = self.index.set_same(work.share.n, now());
                }
                for conn in self.all_conns() {
                    if conn.folder(&work.share.id).is_some() && partners.contains(&conn.device) {
                        self.measure(&conn);
                    }
                }
                self.changed();
            }
        }
    }

    /// What was counted is still true.
    fn is_counted(&self, work: &Work) -> bool {
        let _learning = locked(&work.learning);
        self.is_compared(work) && !work.recount.load(Ordering::SeqCst) && !work.counting.load(Ordering::SeqCst)
    }

    /// At least one of the others is connected, and its whole list is here.
    fn is_compared(&self, work: &Work) -> bool {
        let partners = locked(&work.partners).clone();
        let mut some = false;
        for conn in self.all_conns().iter().filter(|c| partners.contains(&c.device)) {
            let Some(folder) = conn.folder(&work.share.id) else { continue };
            let known = self.index.known(work.share.n, conn.device).unwrap_or_default();
            if !folder.looked || known.0 != folder.epoch || known.1 < folder.last {
                return false;
            }
            some = true;
        }
        some && self.index.share(work.share.n).is_ok_and(|s| s.looked)
    }
}

/// Takes a flag down, however the work ends.
struct Over<'a>(&'a AtomicBool);

impl Drop for Over<'_> {
    fn drop(&mut self) {
        self.0.store(false, Ordering::SeqCst);
    }
}

/// Nothing changed that whoever looks after the folder has to know from the beginning.
fn same_wishes(a: &Share, b: &Share) -> bool {
    (&a.label, a.way, &a.leave_out, a.days, &a.place) == (&b.label, b.way, &b.leave_out, b.days, &b.place)
}

impl Work {
    fn heard(&self, paths: Vec<String>, after: Duration) {
        let mut dirty = locked(&self.dirty);
        let at = Instant::now() + after;
        for path in paths {
            let first = path.split('\\').next().unwrap_or_default();
            if !first.eq_ignore_ascii_case(names::OURS) {
                dirty.paths.insert(path, at);
            }
        }
        // With so many it is quicker to look at everything.
        if dirty.paths.len() > 20_000 {
            *dirty = Dirty { all: true, paths: HashMap::new() };
        }
        self.bell.notify_all();
    }

    fn look_at_all(&self) {
        locked(&self.dirty).all = true;
        self.bell.notify_all();
    }

    fn is_busy(&self) -> bool {
        let looking = locked(&self.ground).as_ref().is_some_and(|g| g.show.looking.load(Ordering::Relaxed));
        let moving = {
            let speed = locked(&self.speed);
            speed.0.now() + speed.1.now() > 0
        };
        looking || moving
    }
}

impl Pace {
    /// After so long, what was seen counts half: a line does not stay as it is for hours.
    const HALF: f64 = 30.0;

    fn new(spins: bool) -> Pace {
        let each = if spins { EACH_SPINNING } else { EACH };
        Pace { each, took: 0.0, meant: 0.0, trust: 5.0, seen: (Instant::now(), 0, 0) }
    }

    /// `bytes` and `files` are all that went over so far.
    fn learn(&mut self, line: f64, bytes: u64, files: u64, busy: bool, now: Instant) {
        let (at, b, f) = self.seen;
        let time = now.duration_since(at).as_secs_f64();
        let (new, count) = (bytes.saturating_sub(b), files.saturating_sub(f));
        if busy && (time < 1.0 || (new == 0 && count == 0)) {
            return;
        }
        self.seen = (now, bytes, files);
        if !busy {
            return;
        }
        // Nothing may have come for a long time because there was nothing to do.
        let time = time.min(3.0);
        let fade = 0.5f64.powf(time / Self::HALF);
        self.trust *= fade;
        self.took = self.took * fade + time;
        self.meant = self.meant * fade + self.plain(line, new, count);
    }

    fn plain(&self, line: f64, bytes: u64, files: u64) -> f64 {
        bytes as f64 / line.max(1.0) + files as f64 * self.each
    }

    fn takes(&self, line: f64, bytes: u64, files: u64) -> f64 {
        let wrong = (self.took + self.trust) / (self.meant + self.trust);
        self.plain(line, bytes, files) * wrong
    }
}

/// Decides at the door who may come in.
struct Door(Arc<Inner>);

impl Keeper for Door {
    fn knows(&self, key: &Key) -> bool {
        self.0.index.device_of(key).is_ok_and(|d| d.is_some_and(|d| !d.paused))
    }
    fn code(&self) -> std::result::Result<String, Trouble> {
        match &*locked(&self.0.code) {
            Some(code) if code.wrong >= TRIES => Err(Trouble::TooOften),
            Some(code) if code.until > Instant::now() => Ok(code.text.clone()),
            _ => Err(Trouble::NoCode),
        }
    }
    fn wrong(&self) {
        if let Some(code) = &mut *locked(&self.0.code) {
            code.wrong += 1;
        }
        self.0.changed();
    }
    fn paired(&self, text: &str, key: Key, name: &str, from: SocketAddr) -> Option<String> {
        let mut code = locked(&self.0.code);
        if !code.as_ref().is_some_and(|c| c.text == text && c.until > Instant::now()) {
            return None;
        }
        // The port is told as soon as they talk.
        let at = SocketAddr::new(from.ip(), PORT).to_string();
        self.0.index.add_device(&key, name, "", &at, now()).ok()?;
        *code = None;
        drop(code);
        self.0.changed();
        self.0.wake();
        Some(self.0.wishes().name)
    }
}

// What the user asks for.
impl Inner {
    fn set(self: &Arc<Self>, args: &Value) -> Result<()> {
        let before = self.wishes();
        let mut all = serde_json::to_value(&before).map_err(|e| e.to_string())?;
        for (name, wish) in args.as_object().into_iter().flatten() {
            if all.get(name).is_none() {
                return Err(format!("\"{name}\" is not known."));
            }
            all[name] = wish.clone();
        }
        let mut wishes: Wishes = serde_json::from_value(all).map_err(|e| format!("That does not fit: {e}"))?;
        wishes.name = tidy(&wishes.name);
        if wishes.name.is_empty() {
            wishes.name = tidy(&self.setup.computer);
        }
        if wishes.port < 1024 {
            return Err("The port has to be 1024 or higher.".into());
        }
        wishes.minutes = wishes.minutes.clamp(1, 7 * 24 * 60);
        wishes.inbox = wishes.inbox.trim().into();
        if !wishes.inbox.is_empty() && !Path::new(&wishes.inbox).is_dir() {
            return Err(format!("{} is not a folder.", wishes.inbox));
        }
        wishes.quiet = wishes.quiet.clamp(1, 600);
        self.index.set_note("wishes", &serde_json::to_vec(&wishes).map_err(|e| e.to_string())?)?;
        *locked(&self.wishes) = wishes.clone();
        self.set_limits();
        if (before.port, before.find) != (wishes.port, wishes.find) {
            self.end_net();
        }
        self.wake();
        Ok(())
    }

    fn needs_on(&self) -> Result<()> {
        if self.wishes().on { Ok(()) } else { Err("Switch on the connection to your other computers first.".into()) }
    }

    fn show_code(self: &Arc<Self>) -> Result<Value> {
        self.needs_on()?;
        // The door opens in a moment, if it was only just switched on.
        self.begin_net();
        let why = locked(&self.net).why.clone();
        if !why.is_empty() {
            return Err(why);
        }
        let text = new_code();
        *locked(&self.code) = Some(Code { text: text.clone(), until: Instant::now() + CODE, wrong: 0 });
        self.changed();
        let port = locked(&self.net).port.unwrap_or(PORT);
        Ok(json!({ "code": text, "seconds": CODE.as_secs(), "addresses": self.addresses(port) }))
    }

    fn addresses(&self, port: u16) -> Vec<String> {
        if let Some(only) = self.setup.listen {
            return vec![SocketAddr::new(only.ip(), port).to_string()];
        }
        let all = find::addresses().into_iter();
        all.map(|ip| if port == PORT { ip.to_string() } else { format!("{ip}:{port}") }).collect()
    }

    /// Connects this computer with one that shows a code. Without an address it is looked for in the network.
    fn pair_with(self: &Arc<Self>, code: &str, at: &str) -> Result<Value> {
        self.needs_on()?;
        self.begin_net();
        if code.chars().filter(char::is_ascii_alphanumeric).count() != 12 {
            return Err("A code has twelve letters and digits, such as K7QF-2M9X-TR4H.".into());
        }
        let places: Vec<SocketAddr> = if at.trim().is_empty() {
            let port = self.wishes().port;
            let look = |ways: Vec<find::Way>, wait| {
                let found = find::look(&ways, Duration::from_millis(wait)).into_iter();
                found.filter(|f| f.open && f.mark != self.me.key.mark()).collect::<Vec<_>>()
            };
            let mut open = look(find::everywhere(port), 1200);
            if open.is_empty() {
                open = look(find::one_by_one(port), 2000);
            }
            if open.is_empty() {
                return Err("No computer that shows a code was found in this network. A firewall can be the reason. Then show the code on this computer and type it on the other one.".into());
            }
            open.iter().map(|f| f.at).collect()
        } else {
            greet::places(at).map_err(|e| e.to_string())?
        };
        let mut why = Trouble::Nobody("nobody is there".into());
        for place in places {
            match greet::pair(&place, &self.me, code, &self.wishes().name) {
                Ok((key, name)) => {
                    let device = self.index.add_device(&key, &name, at.trim(), &place.to_string(), now())?;
                    locked(&self.calls).remove(&device.n);
                    self.changed();
                    self.wake();
                    return Ok(json!({ "id": device.n, "name": device.name }));
                }
                Err(e) => why = e,
            }
        }
        Err(why.to_string())
    }

    fn set_device(&self, id: i64, args: &Value) -> Result<()> {
        let mut device = self.index.device(id)?;
        if let Some(name) = given::<Option<String>>(args, "name")? {
            device.name = tidy(&name);
        }
        if let Some(at) = given::<Option<String>>(args, "at")? {
            if !at.trim().is_empty() {
                greet::places(&at).map_err(|e| e.to_string())?;
            }
            device.fixed = at.trim().into();
        }
        if let Some(paused) = given::<Option<bool>>(args, "paused")? {
            device.paused = paused;
        }
        for (name, wish) in
            [("takes", &mut device.takes), ("clips_out", &mut device.clips_out), ("clips_in", &mut device.clips_in)]
        {
            *wish = given::<Option<bool>>(args, name)?.unwrap_or(*wish);
        }
        if device.clips_out && !self.setup.clipboard.as_ref().is_some_and(|c| c.can_listen()) {
            return Err("This computer can send its clipboard only when you say so.".into());
        }
        self.index.set_device(&device)?;
        if device.paused
            && let Some(conn) = self.conn(id)
        {
            conn.close();
        }
        locked(&self.calls).remove(&id);
        self.wake();
        Ok(())
    }

    fn forget_device(&self, id: i64) -> Result<()> {
        self.index.device(id)?;
        self.forget_post(id);
        self.forget_clips(id);
        self.index.forget_device(id)?;
        if let Some(conn) = locked(&self.conns).remove(&id) {
            conn.close();
        }
        locked(&self.calls).remove(&id);
        for work in self.all_works() {
            locked(&work.partners).remove(&id);
        }
        self.recount();
        Ok(())
    }

    /// Whether a folder can be shared at all.
    fn check_place(&self, path: &Path, id: &str, anyway: bool) -> Result<Place> {
        if !path.is_absolute() {
            return Err("Give the whole path of the folder.".into());
        }
        let meta = std::fs::symlink_metadata(long(path)).map_err(|e| format!("{}: {e}", path.display()))?;
        if !meta.is_dir() || platform::is_link(&meta) {
            return Err(format!("{} is not a folder.", path.display()));
        }
        // The same place can be written in many ways, so they are compared as the system writes them.
        let true_path = |p: &Path| platform::true_path(p).unwrap_or_else(|_| p.into());
        let real = true_path(path);
        if platform::holds_the_system(&real) {
            return Err(format!(
                "This folder holds {} or its programs. Choose a folder with your own files.",
                platform::SYSTEM
            ));
        }
        let data = true_path(&self.setup.data);
        if platform::is_within(&data, &real) || platform::is_within(&real, &data) {
            return Err("Kaeru keeps its own notes in there. Choose another folder.".into());
        }
        for share in self.index.shares()? {
            let Some(there) = share.place.now().filter(|_| share.id != id).map(|p| true_path(&p)) else { continue };
            if platform::is_within(&real, &there) || platform::is_within(&there, &real) {
                return Err(format!(
                    "\"{}\" is shared already, and one of the two would be inside the other.",
                    share.label
                ));
            }
        }
        if let Some(other) = platform::cloud(&real).filter(|_| !anyway) {
            return Err(format!(
                "{other} keeps this folder the same already. Two programs that do this get in each other's way."
            ));
        }
        let place = Place::of(path).map_err(|e| e.to_string())?;
        if place.volume.kind == platform::Kind::Network {
            return Err("This folder is on another computer already. Share it from there.".into());
        }
        Ok(place)
    }

    fn new_share(self: &Arc<Self>, args: &Value) -> Result<i64> {
        let path: PathBuf = given(args, "path")?;
        let devices: Vec<i64> = given(args, "devices")?;
        if devices.is_empty() {
            return Err("Choose at least one computer.".into());
        }
        let id = crate::hex(&platform::random(16));
        self.add_share(&path, id, None, &devices, true, args)
    }

    fn take_share(self: &Arc<Self>, args: &Value) -> Result<i64> {
        let (device, id): (i64, String) = (given(args, "device")?, given(args, "folder")?);
        let offer = self.conn(device).and_then(|c| c.folder(&id)).ok_or("This folder is not offered any more.")?;
        self.index.unrefuse(device, &id)?;
        // It is here already, with somebody else: then only one more takes part.
        if let Some(share) = self.index.shares()?.into_iter().find(|s| s.id == id) {
            self.index.add_partner(share.n, device)?;
            self.match_works(self.wishes().on);
            self.told_anew();
            return Ok(share.n);
        }
        let path: PathBuf = given(args, "path")?;
        if path.is_absolute() && !path.exists() {
            std::fs::create_dir_all(long(&path)).map_err(|e| format!("{}: {e}", path.display()))?;
        }
        self.add_share(&path, id, Some(offer.label), &[device], false, args)
    }

    fn add_share(
        self: &Arc<Self>,
        path: &Path,
        id: String,
        label: Option<String>,
        devices: &[i64],
        maker: bool,
        args: &Value,
    ) -> Result<i64> {
        self.needs_on()?;
        for device in devices {
            self.index.device(*device)?;
        }
        let place = self.check_place(path, &id, given::<Option<bool>>(args, "anyway")?.unwrap_or(false))?;
        let label = given::<Option<String>>(args, "label")?.map(|l| tidy(&l)).filter(|l| !l.is_empty()).or(label);
        let name = path.file_name().map_or_else(|| place.drive(), |n| n.to_string_lossy().into_owned());
        let share = Share {
            n: 0,
            id: id.clone(),
            label: label.unwrap_or(tidy(&name)),
            place,
            way: given::<Option<Way>>(args, "way")?.unwrap_or_default(),
            leave_out: given::<Option<Vec<String>>>(args, "leave_out")?.unwrap_or_else(usual),
            days: given::<Option<u32>>(args, "days")?.unwrap_or(30),
            paused: false,
            started: false,
            looked: false,
            maker,
            epoch: 0,
            created: now(),
            same: None,
        };
        scan::set_mark(path, &id).map_err(|e| format!("{}: {e}", path.display()))?;
        let n = self.index.add_share(&share)?;
        for device in devices {
            self.index.add_partner(n, *device)?;
        }
        self.match_works(true);
        self.told_anew();
        Ok(n)
    }

    /// Folders have come or gone. The others are told, and tell what they have.
    fn told_anew(&self) {
        self.tell_everybody();
        let shares = self.index.shares().unwrap_or_default();
        for conn in self.all_conns() {
            self.begin_lists(&conn, &shares);
        }
        self.tell_news();
        self.wake();
    }

    fn refuse(&self, device: i64, id: &str) -> Result<()> {
        self.index.refuse(device, id)
    }

    fn set_share(self: &Arc<Self>, id: i64, args: &Value) -> Result<()> {
        let before = self.index.share(id)?;
        let mut share = before.clone();
        if let Some(label) = given::<Option<String>>(args, "label")?.map(|l| tidy(&l)).filter(|l| !l.is_empty()) {
            share.label = label;
        }
        share.way = given::<Option<Way>>(args, "way")?.unwrap_or(share.way);
        share.leave_out = given::<Option<Vec<String>>>(args, "leave_out")?.unwrap_or(share.leave_out);
        share.days = given::<Option<u32>>(args, "days")?.unwrap_or(share.days);
        share.paused = given::<Option<bool>>(args, "paused")?.unwrap_or(share.paused);
        if let Some(devices) = given::<Option<Vec<i64>>>(args, "devices")? {
            for device in &devices {
                self.index.device(*device)?;
                self.index.add_partner(id, *device)?;
            }
            for old in self.index.partners(id)?.into_iter().filter(|d| !devices.contains(d)) {
                self.index.drop_partner(id, old)?;
                if let Some(conn) = self.conn(old) {
                    locked(&conn.told).remove(&share.id);
                }
            }
        }
        self.index.set_share(&share)?;
        self.match_works(self.wishes().on);
        if !before.way.gives() && share.way.gives() {
            self.index.own_up(id, self.me.key.number(), (now() / 1000) as u64)?;
        }
        self.told_anew();
        Ok(())
    }

    fn start(&self, id: i64) -> Result<()> {
        let share = self.index.share(id)?;
        self.index.set_share(&Share { started: true, ..share })?;
        if let Some(work) = self.work(id) {
            work.started.store(true, Ordering::Relaxed);
        }
        self.told_anew();
        Ok(())
    }

    fn look_again(&self, id: i64) -> Result<()> {
        self.index.share(id)?;
        self.work(id).ok_or("It is paused, or the connection is switched off.")?.look_at_all();
        Ok(())
    }

    /// The files stay where they are, on every computer. Only Kaeru's mark goes, and the old versions stay as well.
    fn forget_share(self: &Arc<Self>, id: i64) -> Result<()> {
        let share = self.index.share(id)?;
        self.index.set_share(&Share { paused: true, ..share.clone() })?;
        self.match_works(self.wishes().on);
        self.index.forget_share(id)?;
        for conn in self.all_conns() {
            locked(&conn.told).remove(&share.id);
        }
        if let Some(root) = share.place.now().filter(|r| scan::marked(r).is_some_and(|m| m == share.id)) {
            let ours = root.join(names::OURS);
            let _ = std::fs::remove_file(long(&ours.join("folder.json")));
            for part in std::fs::read_dir(long(&ours.join("in"))).into_iter().flatten().flatten() {
                let _ = platform::unlock(&part.path());
                let _ = std::fs::remove_file(long(&part.path()));
            }
            let _ = std::fs::remove_dir(long(&ours.join("in")));
            let _ = std::fs::remove_dir(long(&ours));
        }
        self.told_anew();
        Ok(())
    }

    /// What does not work, and why. The first few hundred.
    fn problems(&self, id: i64) -> Result<Vec<Value>> {
        self.index.share(id)?;
        let Some(work) = self.work(id) else { return Ok(Vec::new()) };
        let mut all: BTreeMap<String, String> = locked(&work.missed).clone();
        if let Some(puller) = work.puller() {
            all.extend(locked(&puller.problems).values().cloned());
        }
        Ok(all.into_iter().take(500).map(|(path, why)| json!({ "path": path, "why": why })).collect())
    }

    // How it looks.

    fn view(&self) -> Result<View> {
        let wishes = self.wishes();
        let devices = self.index.devices()?;
        let shares = self.index.shares()?;
        let (port, why) = {
            let net = locked(&self.net);
            (net.port, net.why.clone())
        };
        let mut offers = Vec::new();
        for conn in self.all_conns() {
            for (id, folder) in &*locked(&conn.folders) {
                let known = shares.iter().find(|s| s.id == *id);
                let with = known.is_some_and(|s| self.index.partners(s.n).is_ok_and(|p| p.contains(&conn.device)));
                if with || self.index.refused(conn.device, id)? {
                    continue;
                }
                offers.push(OfferView {
                    device: conn.device,
                    name: devices.iter().find(|d| d.n == conn.device).map(|d| d.name.clone()).unwrap_or_default(),
                    folder: id.clone(),
                    label: folder.label.clone(),
                    files: folder.files,
                    bytes: folder.bytes,
                    known: known.is_some(),
                });
            }
        }
        offers.sort_by(|a, b| (&a.label, a.device).cmp(&(&b.label, b.device)));
        let (code, code_seconds) = match &*locked(&self.code) {
            Some(c) => (c.text.clone(), c.until.saturating_duration_since(Instant::now()).as_secs()),
            None => (String::new(), 0),
        };
        Ok(View {
            listening: port.is_some(),
            why,
            addresses: if wishes.on { self.addresses(port.unwrap_or(wishes.port)) } else { Vec::new() },
            mark: self.me.key.mark(),
            code,
            code_seconds,
            shares: shares.iter().map(|s| self.share_view(s, &devices, wishes.on)).collect::<Result<_>>()?,
            parcels: self
                .parcel_views(|n| devices.iter().find(|d| d.n == n).map(|d| d.name.clone()).unwrap_or_default()),
            clips: self.clip_views(|n| devices.iter().find(|d| d.n == n).map(|d| d.name.clone()).unwrap_or_default()),
            clipboard: self.setup.clipboard.is_some(),
            hears_copies: self.setup.clipboard.as_ref().is_some_and(|c| c.can_listen()),
            inbox_now: self.inbox().map(|p| p.display().to_string()).unwrap_or_default(),
            devices: devices.into_iter().map(|d| self.device_view(d)).collect(),
            offers,
            wishes,
        })
    }

    fn device_view(&self, d: Device) -> DeviceView {
        let conn = self.conn(d.n);
        DeviceView {
            id: d.n,
            mark: d.key.mark(),
            connected: conn.is_some(),
            speed: conn.map(|c| c.speed.load(Ordering::Relaxed)).filter(|s| *s > 1).unwrap_or(0),
            name: d.name,
            paused: d.paused,
            at: d.at,
            fixed: d.fixed,
            seen: d.seen,
            takes: d.takes,
            clips_out: d.clips_out,
            clips_in: d.clips_in,
        }
    }

    fn share_view(&self, s: &Share, devices: &[Device], on: bool) -> Result<ShareView> {
        let work = self.work(s.n);
        let counted = work.as_ref().is_some_and(|w| self.is_counted(w));
        let tally = work.as_ref().and_then(|w| locked(&w.tally).clone()).unwrap_or_default();
        let ways = locked(&self.ways).clone();
        let mut partners = Vec::new();
        for id in self.index.partners(s.n)? {
            let conn = self.conn(id);
            let folder = conn.as_ref().and_then(|c| c.folder(&s.id));
            partners.push(PartnerView {
                id,
                name: devices.iter().find(|d| d.n == id).map(|d| d.name.clone()).unwrap_or_default(),
                connected: conn.is_some(),
                // Whoever is not connected has said yes before, if anything is known of its list.
                taken: folder.is_some() || (conn.is_none() && self.index.known(s.n, id)?.0 != 0),
                started: folder.as_ref().is_some_and(|f| f.started),
                paused: folder.as_ref().is_some_and(|f| f.paused),
                looked: folder.as_ref().is_some_and(|f| f.looked),
                way: ways.get(&(s.n, id)).copied().unwrap_or_default(),
                needs: tally.send.get(&id).cloned().unwrap_or_default(),
            });
        }
        let puller = work.as_ref().and_then(|w| w.puller());
        let ground = work.as_ref().and_then(|w| locked(&w.ground).clone());
        let flying: u64 = puller.as_ref().map_or(0, |p| locked(&p.flying).values().sum());
        let mut get = tally.get.clone();
        get.bytes = get.bytes.saturating_sub(flying);
        // What somebody needs who is not here now comes later, and is told next to their name.
        let send = partners
            .iter()
            .filter(|p| p.connected)
            .fold(Amount::default(), |a, p| Amount { files: a.files + p.needs.files, bytes: a.bytes + p.needs.bytes });
        let (down, up) = work.as_ref().map_or((0, 0), |w| {
            let speed = locked(&w.speed);
            (speed.0.now(), speed.1.now())
        });
        let reading = ground.as_ref().filter(|g| g.show.looking.load(Ordering::Relaxed)).map(|g| Reading {
            files: g.show.files.load(Ordering::Relaxed),
            bytes: g.show.read.load(Ordering::Relaxed),
            of: g.show.to_read.load(Ordering::Relaxed),
        });
        let problems = work
            .as_ref()
            .map_or(0, |w| locked(&w.missed).len() + puller.as_ref().map_or(0, |p| locked(&p.problems).len()));
        let mut why = work.as_ref().map(|w| locked(&w.why).clone()).unwrap_or_default();
        let there = |p: &&PartnerView| p.connected && p.taken;
        let live = partners.iter().filter(there).any(|p| p.started && !p.paused);
        let to_do = !tally.wanted.is_empty() || send.files > 0;
        let state = if !on {
            "off"
        } else if s.paused {
            "paused"
        } else if !why.is_empty() {
            "missing"
        } else if !s.looked || work.is_none() || tally == Tally::default() && ground.is_none() {
            "looking"
        } else if !partners.iter().any(|p| there(&p)) {
            let names = |f: &dyn Fn(&&PartnerView) -> bool| {
                partners.iter().filter(f).map(|p| p.name.clone()).collect::<Vec<_>>().join(", ")
            };
            let asked = names(&|p| p.connected);
            why = if asked.is_empty() {
                format!("Waits for {}.", names(&|_| true))
            } else {
                format!("{asked} has to say yes to this folder.")
            };
            "waiting"
        } else if work.as_ref().is_none_or(|w| !self.is_compared(w)) || (!counted && !s.started) {
            "comparing"
        } else if !s.started {
            "ready"
        } else if !live {
            why = "The other side has not started yet, or has paused.".into();
            "waiting"
        } else if to_do {
            if down + up == 0 && problems > 0 { "trouble" } else { "busy" }
        } else if problems > 0 {
            "trouble"
        } else if counted {
            "same"
        } else {
            // Something was heard a moment ago, and it is not known yet whether there is anything to do.
            "comparing"
        };
        let kept = s.place.now().map(|r| r.join(names::OURS).join("old")).filter(|p| p.exists());
        Ok(ShareView {
            id: s.n,
            folder: s.id.clone(),
            label: s.label.clone(),
            path: s.place.now().unwrap_or_else(|| s.place.shown()).display().to_string(),
            way: s.way,
            leave_out: s.leave_out.clone(),
            days: s.days,
            paused: s.paused,
            started: s.started,
            looked: s.looked,
            state,
            why,
            deaf: work.as_ref().map(|w| locked(&w.deaf).clone()).unwrap_or_default(),
            left_ms: work.as_ref().filter(|_| to_do).and_then(|w| self.left(w, &get, &send)),
            here: tally.here,
            get,
            send,
            small: tally.small,
            gone: tally.gone,
            old: tally.old,
            conflicts: tally.conflicts,
            now: puller.filter(|_| to_do).map(|p| locked(&p.now).clone()).unwrap_or_default(),
            down,
            up,
            fetched: work.as_ref().map_or(0, |w| w.got.load(Ordering::Relaxed)),
            given: work.as_ref().map_or(0, |w| w.sent.load(Ordering::Relaxed)),
            reading: reading.unwrap_or_default(),
            problems,
            partners,
            same: s.same,
            kept: kept.map(|p| p.display().to_string()).unwrap_or_default(),
        })
    }

    /// How fast something comes and goes at best: as the line was tried out, and as the user and the disk allow.
    fn lines(&self, work: &Work) -> Option<(f64, f64)> {
        let partners = locked(&work.partners).clone();
        let tried = partners.iter().filter_map(|p| self.conn(*p)).map(|c| c.speed.load(Ordering::Relaxed));
        let tried = tried.max().filter(|s| *s > 1)? as f64;
        let tried = if work.share.place.volume.spins == Some(true) { tried.min(SPINNING) } else { tried };
        let wishes = self.wishes();
        let limit = |mb: u32| if mb == 0 { tried } else { tried.min(f64::from(mb) * 1e6) };
        Some((limit(wishes.down), limit(wishes.up)))
    }

    /// How long it still takes. Before it begins this is what the line gave when it was tried out; from then on it is
    /// corrected by what really comes.
    fn left(&self, work: &Work, get: &Amount, send: &Amount) -> Option<i64> {
        let (down, up) = self.lines(work)?;
        let pace = locked(&work.pace);
        let (get, send) = (pace.0.takes(down, get.bytes, get.files), pace.1.takes(up, send.bytes, send.files));
        Some((get.max(send) * 1000.0) as i64)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Plays a transfer second by second and returns how many seconds were said to be left, each time.
    fn play(mut left: Vec<(f64, u64, u64)>, tried: f64) -> Vec<(f64, f64)> {
        let (mut pace, begin) = (Pace::new(false), Instant::now());
        pace.seen.0 = begin;
        let whole = left.len();
        let (mut bytes, mut files, mut out) = (0, 0, Vec::new());
        left.reverse();
        while let Some((_, b, f)) = left.pop() {
            (bytes, files) = (bytes + b, files + f);
            let second = whole - left.len();
            pace.learn(tried, bytes, files, true, begin + Duration::from_secs(second as u64));
            let (b, f) = left.iter().fold((0, 0), |sum, l| (sum.0 + l.1, sum.1 + l.2));
            out.push((left.len() as f64, pace.takes(tried, b, f)));
        }
        out
    }

    #[test]
    fn the_time_that_is_left() {
        let near = |(real, said): (f64, f64), part: f64| (real - said).abs() <= real * part + 1.0;
        // The line is as it was tried out, first with small files and then with large ones: it is right, and stays right.
        let small = (0.0, 20_000_000, 470);
        let large = (0.0, 100_000_000, 0);
        let mixed = [vec![small; 60], vec![large; 60]].concat();
        assert!(play(mixed.clone(), 100e6).into_iter().all(|x| near(x, 0.05)), "{:?}", play(mixed, 100e6));
        // It is four times slower than it was when it was tried out: that is seen within half a minute, without jumping.
        let slow = play(vec![(0.0, 25_000_000, 0); 600], 100e6);
        assert!(near(slow[30], 0.35) && slow[90..].iter().all(|x| near(*x, 0.1)), "{slow:?}");
        assert!(slow.windows(2).all(|w| w[1].1 < w[0].1 * 1.25), "{slow:?}");
        // It begins well and becomes slow in the middle.
        let later = play([vec![large; 120], vec![(0.0, 10_000_000, 0); 600]].concat(), 100e6);
        assert!(later[330..].iter().all(|x| near(*x, 0.15)), "{later:?}");
    }

    #[test]
    fn nothing_to_do_is_not_slow() {
        let (mut pace, begin) = (Pace::new(false), Instant::now());
        let at = |s: u64| begin + Duration::from_secs(s);
        pace.seen.0 = begin;
        pace.learn(100e6, 0, 0, false, at(1));
        pace.learn(100e6, 0, 0, true, at(5000));
        pace.learn(100e6, 1000, 1, true, at(5001));
        assert!(pace.takes(100e6, 1_000_000_000, 0) < 20.0);
    }
}
