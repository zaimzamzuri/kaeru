//! Looks after the page: switches it on and off, knows what is shared with whom, and tells the window what happens.

use crate::cert::Pass;
use crate::door;
use crate::guests::Gate;
use crate::keep::{May, Shared, Store, What};
use crate::places::Root;
use crate::put::{self, Puts};
use crate::{change, locked};
use qrcodegen::{QrCode, QrCodeEcc};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::net::{IpAddr, Ipv4Addr, SocketAddr};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::mpsc::{self, channel};
use std::sync::{Arc, Condvar, Mutex};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};
use tokio::sync::watch;

type Result<T> = std::result::Result<T, String>;
/// Asks the part of Kaeru that copies files and keeps backups.
pub type Ask = Arc<dyn Fn(&str, &Value) -> Result<Value> + Send + Sync>;

/// Whoever asked for something so lately counts as being here.
const HERE: Duration = Duration::from_secs(20);

pub struct Setup {
    pub data: PathBuf,
    /// Only for tests: listen here and nowhere else.
    pub listen: Option<SocketAddr>,
    pub computer: String,
    pub ask: Ask,
    /// What is removed goes to the Recycle Bin, where it can. Tests leave the one of the user alone.
    pub bin: bool,
    /// Whether this Kaeru can copy files. The one for macOS cannot yet.
    pub copies: bool,
}

#[derive(Default)]
struct Net {
    port: Option<u16>,
    why: String,
    stop: Option<(watch::Sender<bool>, JoinHandle<()>)>,
}

pub struct Inner {
    pub store: Store,
    pub gate: Gate,
    pub puts: Puts,
    pub computer: String,
    /// By these names a browser may call this computer, next to its address.
    pub names: Vec<String>,
    pub ask: Ask,
    pub bin: bool,
    pub copies: bool,
    /// How many are connected, by address.
    pub seats: Mutex<HashMap<IpAddr, usize>>,
    pub packs: AtomicUsize,
    /// What the firewall says, and since when that is known.
    wall: Mutex<Option<(Instant, Option<platform::Gate>)>>,
    data: PathBuf,
    listen: Option<SocketAddr>,
    here: Mutex<HashMap<i64, Instant>>,
    net: Mutex<Net>,
    changed: AtomicBool,
    end: AtomicBool,
    bell: (Mutex<bool>, Condvar),
    listeners: Mutex<Vec<mpsc::Sender<Value>>>,
}

pub struct Hub {
    inner: Arc<Inner>,
    keeper: Mutex<Option<JoinHandle<()>>>,
}

fn given<T: DeserializeOwned>(args: &Value, name: &str) -> Result<T> {
    serde_json::from_value(args.get(name).cloned().unwrap_or(Value::Null))
        .map_err(|e| format!("\"{name}\" is not right: {e}"))
}

/// The commands that belong here.
pub fn knows(what: &str) -> bool {
    what.starts_with("page_")
}

impl Hub {
    pub fn open(setup: Setup) -> Result<Hub> {
        std::fs::create_dir_all(&setup.data).map_err(|e| format!("{}: {e}", setup.data.display()))?;
        let bare: String = setup.computer.chars().filter(|c| c.is_ascii_alphanumeric() || *c == '-').collect();
        let inner = Arc::new(Inner {
            store: Store::open(&setup.data)?,
            gate: Gate::default(),
            puts: Puts::default(),
            names: vec![format!("{bare}.local"), bare],
            computer: setup.computer,
            ask: setup.ask,
            bin: setup.bin && platform::HAS_BIN,
            copies: setup.copies,
            seats: Mutex::default(),
            packs: AtomicUsize::new(0),
            wall: Mutex::default(),
            data: setup.data,
            listen: setup.listen,
            here: Mutex::default(),
            net: Mutex::default(),
            changed: AtomicBool::new(true),
            end: AtomicBool::new(false),
            bell: Default::default(),
            listeners: Mutex::default(),
        });
        let me = inner.clone();
        let keeper =
            std::thread::Builder::new().name("page".into()).spawn(move || me.keep()).map_err(|e| e.to_string())?;
        Ok(Hub { inner, keeper: Mutex::new(Some(keeper)) })
    }

    pub fn listen(&self) -> mpsc::Receiver<Value> {
        let (tell, hear) = channel();
        locked(&self.inner.listeners).push(tell);
        hear
    }

    /// Whether the program has to stay for this.
    pub fn is_on(&self) -> bool {
        self.inner.store.read(|k| k.on)
    }

    pub fn close(&self) {
        self.inner.end.store(true, Ordering::SeqCst);
        self.inner.wake();
        if let Some(keeper) = locked(&self.keeper).take() {
            let _ = keeper.join();
        }
        self.inner.end_net();
        self.inner.puts.close();
    }

    pub fn call(&self, what: &str, args: &Value) -> Result<Value> {
        let i = &self.inner;
        let id = || given::<i64>(args, "id");
        match what {
            "page_view" => {}
            "page_set" => i.set(args)?,
            "page_code" => i.show_code(given::<Option<May>>(args, "may")?.unwrap_or(May::Change))?,
            "page_code_stop" => i.gate.close(),
            "page_share" => i.share(args)?,
            "page_share_set" => {
                let (id, name, may): (_, Option<String>, Option<May>) =
                    (id()?, given(args, "name")?, given(args, "may")?);
                i.store.change(|k| {
                    let share = k.shared.iter_mut().find(|s| s.id == id).ok_or("This is not shared any more.")?;
                    share.name = named(name, &share.name);
                    share.may = may.unwrap_or(share.may);
                    Ok(())
                })?;
            }
            "page_unshare" => {
                let id = id()?;
                i.store.change(|k| {
                    k.shared.retain(|s| s.id != id);
                    Ok(())
                })?;
            }
            "page_guest_set" => {
                let (id, name, may): (_, Option<String>, Option<May>) =
                    (id()?, given(args, "name")?, given(args, "may")?);
                i.store.change(|k| {
                    let guest =
                        k.guests.iter_mut().find(|g| g.id == id).ok_or("This device is not let in any more.")?;
                    guest.name = named(name, &guest.name);
                    guest.may = may.unwrap_or(guest.may);
                    Ok(())
                })?;
            }
            "page_guest_forget" => i.forget_guest(id()?)?,
            _ => return Err(format!("\"{what}\" is not known.")),
        }
        if what != "page_view" {
            i.changed();
        }
        Ok(i.view())
    }
}

impl Drop for Hub {
    fn drop(&mut self) {
        self.close();
    }
}

fn named(new: Option<String>, before: &str) -> String {
    new.map(|n| sync::tidy(&n)).filter(|n| !n.is_empty()).unwrap_or_else(|| before.into())
}

impl Inner {
    pub fn changed(&self) {
        self.changed.store(true, Ordering::SeqCst);
        self.wake();
    }

    fn wake(&self) {
        *locked(&self.bell.0) = true;
        self.bell.1.notify_all();
    }

    pub fn was_here(&self, guest: i64) {
        let before = locked(&self.here).insert(guest, Instant::now());
        if before.is_none_or(|b| b.elapsed() > HERE) {
            self.changed();
        }
    }

    pub fn forget_guest(&self, id: i64) -> Result<()> {
        self.store.change(|k| {
            k.guests.retain(|g| g.id != id);
            Ok(())
        })?;
        self.changed();
        Ok(())
    }

    fn keep(self: &Arc<Self>) {
        let mut tidied: Option<Instant> = None;
        while !self.end.load(Ordering::SeqCst) {
            let on = self.store.read(|k| k.on);
            if on {
                self.begin_net()
            } else {
                self.end_net()
            }
            if on && tidied.is_none_or(|t| t.elapsed() > Duration::from_secs(6 * 3600)) {
                tidied = Some(Instant::now());
                self.tidy();
            }
            let counts = self.gate.now().is_some();
            // When somebody has gone, nothing else tells of it.
            let gone = {
                let mut here = locked(&self.here);
                let before = here.len();
                here.retain(|_, at| at.elapsed() <= HERE);
                before != here.len()
            };
            if (self.changed.swap(false, Ordering::SeqCst) || counts || gone) && !locked(&self.listeners).is_empty() {
                let event = json!({ "event": "page", "page": self.view() });
                locked(&self.listeners).retain(|l| l.send(event.clone()).is_ok());
            }
            let wait = if counts || !locked(&self.here).is_empty() {
                1
            } else if on {
                10
            } else {
                3600
            };
            let bell = locked(&self.bell.0);
            let bell = self.bell.1.wait_timeout_while(bell, Duration::from_secs(wait), |b| !*b);
            *bell.unwrap_or_else(|e| e.into_inner()).0 = false;
            // Many small changes in a row are told once.
            std::thread::sleep(Duration::from_millis(100));
        }
    }

    fn tidy(&self) {
        for share in self.store.read(|k| k.shared.clone()) {
            let What::Folder(path) = &share.what else { continue };
            // Of a folder that is also kept in step, sync looks after the old versions, as long as the user has said there.
            if let Ok(root) = Root::new(path) {
                put::tidy(&root);
                if !path.join(sync::names::OURS).join("folder.json").exists() {
                    sync::old::tidy(path, change::DAYS, &|| Root::new(path).is_ok());
                }
            }
        }
    }

    fn begin_net(self: &Arc<Self>) {
        let mut net = locked(&self.net);
        if net.stop.is_some() {
            return;
        }
        match self.open_door() {
            Ok((port, stop, thread)) => *net = Net { port: Some(port), why: String::new(), stop: Some((stop, thread)) },
            Err(why) if net.why != why => net.why = why,
            Err(_) => return,
        }
        self.changed.store(true, Ordering::SeqCst);
    }

    fn open_door(self: &Arc<Self>) -> Result<(u16, watch::Sender<bool>, JoinHandle<()>)> {
        let port = self.store.read(|k| k.port);
        let at = self.listen.unwrap_or(SocketAddr::new(Ipv4Addr::UNSPECIFIED.into(), port));
        let listener =
            std::net::TcpListener::bind(at).map_err(|e| format!("The door {} is not free: {e}", at.port()))?;
        let port = listener.local_addr().map_err(|e| e.to_string())?.port();
        listener.set_nonblocking(true).map_err(|e| e.to_string())?;
        let tls = self.pass()?.server().map_err(|e| e.to_string())?;
        let (stop, ends) = watch::channel(false);
        let me = self.clone();
        let work = move || {
            let runtime = tokio::runtime::Builder::new_current_thread().enable_all().max_blocking_threads(32).build();
            let Ok(runtime) = runtime else { return };
            runtime.block_on(async {
                let Ok(listener) = tokio::net::TcpListener::from_std(listener) else { return };
                door::serve(me, listener, tls.into(), ends).await;
            });
            // Who is still in the middle of something is not waited for.
            runtime.shutdown_timeout(Duration::from_secs(2));
        };
        let thread = std::thread::Builder::new().name("page door".into()).spawn(work).map_err(|e| e.to_string())?;
        Ok((port, stop, thread))
    }

    /// The certificate, a new one if there is none or if the old one ends soon.
    fn pass(&self) -> Result<Pass> {
        if let Some(pass) = self.store.read(|k| k.pass.clone()).filter(Pass::is_good) {
            return Ok(pass);
        }
        let mut addresses = sync::find::addresses();
        addresses.push(Ipv4Addr::LOCALHOST);
        let pass = Pass::new(&self.names, &addresses).map_err(|e| e.to_string())?;
        self.store.change(|k| {
            k.pass = Some(pass.clone());
            Ok(pass)
        })
    }

    fn end_net(&self) {
        let net = std::mem::take(&mut *locked(&self.net));
        if let Some((stop, thread)) = net.stop {
            let _ = stop.send(true);
            let _ = thread.join();
            self.gate.close();
            self.puts.close();
            self.changed.store(true, Ordering::SeqCst);
        }
    }

    fn set(self: &Arc<Self>, args: &Value) -> Result<()> {
        let (on, port, days): (Option<bool>, Option<u16>, Option<u32>) =
            (given(args, "on")?, given(args, "port")?, given(args, "days")?);
        if port.is_some_and(|p| p < 1024) {
            return Err("A door has a number from 1024 to 65535.".into());
        }
        let before = self.store.read(|k| (k.on, k.port));
        self.store.change(|k| {
            k.on = on.unwrap_or(k.on);
            k.port = port.unwrap_or(k.port);
            k.days = days.unwrap_or(k.days).min(3650);
            Ok(())
        })?;
        let now = self.store.read(|k| (k.on, k.port));
        if !now.0 || now.1 != before.1 {
            self.end_net();
        }
        if now.0 {
            self.begin_net();
        }
        Ok(())
    }

    fn show_code(self: &Arc<Self>, may: May) -> Result<()> {
        if !self.store.read(|k| k.on) {
            return Err("The page is switched off.".into());
        }
        self.begin_net();
        let why = locked(&self.net).why.clone();
        if !why.is_empty() {
            return Err(why);
        }
        self.gate.open(may);
        Ok(())
    }

    fn share(&self, args: &Value) -> Result<()> {
        let may = given::<Option<May>>(args, "may")?.unwrap_or(May::Look);
        let name: Option<String> = given(args, "name")?;
        let (path, backup): (Option<PathBuf>, Option<i64>) = (given(args, "path")?, given(args, "backup")?);
        let (what, usual) = match (path, backup) {
            (Some(path), None) => {
                self.may_share(&path)?;
                let usual =
                    path.file_name().map_or_else(|| path.display().to_string(), |n| n.to_string_lossy().into_owned());
                (What::Folder(path), usual)
            }
            (None, Some(id)) => {
                let about = (self.ask)("backup", &json!({ "id": id }))?;
                (What::Backup(id), about["name"].as_str().unwrap_or("Backup").into())
            }
            _ => return Err("Say which folder.".into()),
        };
        self.store.change(|k| {
            if k.shared.iter().any(|s| s.what == what) {
                return Err("This is shared already.".into());
            }
            let id = k.number();
            let may = if matches!(what, What::Backup(_)) { May::Look } else { may };
            k.shared.push(Shared { id, name: named(name, &usual), what, may });
            Ok(())
        })
    }

    /// Never a whole system, and never the folder in which Kaeru keeps its own keys.
    fn may_share(&self, path: &Path) -> Result<()> {
        if !path.is_absolute() || Root::new(path).is_err() {
            return Err(format!("{} is not a folder that is there.", path.display()));
        }
        let real = platform::true_path(path).map_err(|e| e.to_string())?;
        if platform::holds_the_system(&real) {
            return Err(
                "This holds the whole system or everything of a user. Choose the folder that you really want to share."
                    .into(),
            );
        }
        let own = platform::true_path(&self.data).unwrap_or_else(|_| self.data.clone());
        if platform::is_within(&own, &real) || platform::is_within(&real, &own) {
            return Err("Kaeru keeps its own keys in there.".into());
        }
        Ok(())
    }

    fn view(&self) -> Value {
        let (port, why) = {
            let net = locked(&self.net);
            (net.port, net.why.clone())
        };
        let ips: Vec<String> = match self.listen {
            Some(only) => vec![only.ip().to_string()],
            None => sync::find::addresses().iter().map(Ipv4Addr::to_string).collect(),
        };
        let addresses: Vec<String> =
            port.iter().flat_map(|p| ips.iter().map(move |ip| format!("https://{ip}:{p}/"))).collect();
        let code = self.gate.now();
        // Behind a `#` it stays in the browser: it is in no question that goes over the line, and in no list of addresses.
        let link = code.as_ref().zip(addresses.first()).map(|((code, _), at)| format!("{at}#{code}"));
        let wall = port.and_then(|port| self.wall(port));
        let here =
            locked(&self.here).iter().filter(|(_, at)| at.elapsed() <= HERE).map(|(id, _)| *id).collect::<Vec<_>>();
        self.store.read(|k| {
            let guests: Vec<Value> = k.guests.iter().map(|g| json!({ "id": g.id, "name": g.name, "may": g.may, "since": g.since, "seen": g.seen, "here": here.contains(&g.id) })).collect();
            let shared: Vec<Value> = k.shared.iter().map(|s| {
                let (path, backup) = match &s.what {
                    What::Folder(path) => (Some(path), None),
                    What::Backup(id) => (None, Some(id)),
                };
                json!({ "id": s.id, "name": s.name, "path": path, "backup": backup, "may": s.may, "there": path.is_none_or(|p| Root::new(p).is_ok()) })
            }).collect();
            json!({
                "on": k.on, "port": k.port, "days": k.days, "bin": self.bin, "wall": wall, "listening": port.is_some(), "why": why, "addresses": addresses,
                "fingerprint": k.pass.as_ref().map(Pass::fingerprint), "guests": guests, "shared": shared,
                "code": code.as_ref().map(|c| &c.0), "code_seconds": code.as_ref().map(|c| c.1), "link": link, "picture": link.as_deref().and_then(picture),
            })
        })
    }
}

impl Inner {
    /// Whether the firewall lets a phone come this far. In tests nobody comes from outside.
    fn wall(&self, port: u16) -> Option<platform::Gate> {
        if self.listen.is_some() {
            return None;
        }
        let mut known = locked(&self.wall);
        if let Some((at, wall)) = *known
            && at.elapsed() < Duration::from_secs(4)
        {
            return wall;
        }
        let wall = std::env::current_exe().ok().and_then(|program| platform::gate(&program, port));
        *known = Some((Instant::now(), wall));
        wall
    }
}

/// The dots of the picture that a phone reads with its camera, one text for each line.
fn picture(link: &str) -> Option<Vec<String>> {
    let code = QrCode::encode_text(link, QrCodeEcc::Medium).ok()?;
    let row = |y| (0..code.size()).map(|x| if code.get_module(x, y) { '1' } else { '0' }).collect();
    Some((0..code.size()).map(row).collect())
}
