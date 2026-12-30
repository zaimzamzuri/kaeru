//! The program in the background that owns the jobs.
//!
//! It has no window. It stays as long as somebody is connected or something is left to do, and ends by itself otherwise.
//! `kaeru-service stay` never ends by itself and tells its troubles to whoever has started it: for systemd and containers.
#![windows_subsystem = "windows"]

mod board;
mod jobs;

use jobs::Jobs;
use link::{Home, Server};
use serde_json::Value;
use std::net::SocketAddr;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::sync::mpsc::Receiver;
use std::time::Duration;
use tokio::sync::{Notify, broadcast};

/// Nobody is connected and nothing is left to do: it ends after this time.
const ALONE: Duration = Duration::from_secs(20);

fn main() {
    let home = match Home::usual() {
        Ok(home) => home,
        Err(e) => return eprintln!("{e}"),
    };
    let _ = std::fs::create_dir_all(&home.data);
    let _ = platform::only_mine(&home.data);
    let stays = std::env::args().nth(1).is_some_and(|word| word == "stay");
    if !stays {
        let _ = platform::errors_to(&home.data.join("service.log"));
    }
    let end = Arc::new(Notify::new());
    #[cfg(unix)]
    {
        let end = end.clone();
        platform::when_told_to_end(move || end.notify_one());
    }
    if let Err(e) = run(&home, stays, end) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run(home: &Home, stays: bool, quit: Arc<Notify>) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    runtime.block_on(async {
        // Whoever has the door is the only service. A second one that starts at the same moment ends here.
        let server = match Server::new(home) {
            Ok(server) => server,
            // Whoever wants it to stay tries again later, when the other one has ended.
            Err(e) if stays => return Err(format!("Kaeru's service runs already, or cannot begin: {e}")),
            Err(e) => {
                eprintln!("{}: {e}", home.door);
                return Ok(());
            }
        };
        let (events, _) = broadcast::channel::<Arc<str>>(1024);
        let jobs = Jobs::open(&home.data, events.clone())?;
        // Without it everything else goes on, and whoever asks for it hears why it is not there.
        let listen: Option<SocketAddr> = std::env::var("KAERU_LISTEN").ok().and_then(|at| at.parse().ok());
        let setup = sync::Setup { data: home.data.clone(), listen, computer: platform::computer(), clipboard: board::board(&jobs) };
        let hub = Arc::new(sync::Hub::open(setup).inspect_err(|e| eprintln!("{e}")));
        if let Ok(hub) = &*hub {
            pass_on(hub.listen(), events.clone());
        }
        // The page for phones. Its files are copied and its backups are read by the same jobs as everything else.
        let asks = jobs.clone();
        let setup = portal::Setup {
            data: home.data.clone(),
            listen: std::env::var("KAERU_PAGE_LISTEN").ok().and_then(|at| at.parse().ok()).or(listen.map(|at| SocketAddr::new(at.ip(), 0))),
            computer: platform::computer(),
            ask: Arc::new(move |what, args| asks.call(what, args)),
            bin: listen.is_none(),
            copies: cfg!(windows),
        };
        let page = Arc::new(portal::Hub::open(setup).inspect_err(|e| eprintln!("{e}")));
        if let Ok(page) = &*page {
            pass_on(page.listen(), events.clone());
        }
        // Backups somewhere else.
        let far = offsite::Hub::open(offsite::Setup::usual(home.data.clone()));
        let far = Arc::new(far.inspect_err(|e| eprintln!("{e}")));
        if let Ok(far) = &*far {
            pass_on(far.listen(), events.clone());
        }
        // Folders that are really locked.
        let vaults = vault::Hub::open(vault::Setup { data: home.data.clone(), moments: listen.is_none() });
        let vaults = Arc::new(vaults.inspect_err(|e| eprintln!("{e}")));
        if let Ok(vaults) = &*vaults {
            pass_on(vaults.listen(), events.clone());
        }
        let clients = server.clients();
        let (asks, ends, folders, pages, away) = (jobs.clone(), quit.clone(), hub.clone(), page.clone(), far.clone());
        let sealed = vaults.clone();
        // Backups that come by themselves, folders that are kept the same, and phones need somebody who is there.
        let is_needed = || {
            let in_step = hub.as_ref().as_ref().is_ok_and(sync::Hub::is_on);
            let far = far.as_ref().as_ref().is_ok_and(offsite::Hub::is_on);
            // An open vault has to be locked by somebody.
            let open = vaults.as_ref().as_ref().is_ok_and(vault::Hub::is_on);
            jobs.has_timetable() || in_step || far || open || page.as_ref().as_ref().is_ok_and(portal::Hub::is_on)
        };
        let call = move |what: &str, args: &Value| match what {
            "quit" => {
                // Every job notes how far it is. Then the answer is written, and then nobody is here any more.
                asks.close();
                ends.notify_one();
                Ok(Value::Null)
            }
            _ if sync::hub::knows(what) => match &*folders {
                Ok(hub) => hub.call(what, args),
                Err(why) => Err(why.clone()),
            },
            _ if portal::knows(what) => match &*pages {
                Ok(page) => page.call(what, args),
                Err(why) => Err(why.clone()),
            },
            _ if offsite::hub::knows(what) => match &*away {
                Ok(far) => far.call(what, args),
                Err(why) => Err(why.clone()),
            },
            _ if vault::hub::knows(what) => match &*sealed {
                Ok(vaults) => vaults.call(what, args),
                Err(why) => Err(why.clone()),
            },
            _ => asks.call(what, args),
        };
        let alone = async {
            loop {
                let changed = clients.changed.notified();
                if clients.count.load(Ordering::SeqCst) > 0 {
                    changed.await;
                    continue;
                }
                tokio::select! {
                    () = changed => {}
                    () = tokio::time::sleep(ALONE) => if clients.count.load(Ordering::SeqCst) == 0 && jobs.is_idle() && !stays && !is_needed() { return },
                }
            }
        };
        tokio::select! {
            end = server.serve(Arc::new(call), events) => end.map_err(|e| e.to_string())?,
            () = alone => {}
            () = quit.notified() => tokio::time::sleep(Duration::from_millis(100)).await,
        }
        if let Ok(page) = &*page {
            page.close();
        }
        if let Ok(vaults) = &*vaults {
            vaults.close();
        }
        if let Ok(far) = &*far {
            far.close();
        }
        if let Ok(hub) = &*hub {
            hub.close();
        }
        jobs.close();
        Ok(())
    })
}

/// What happens there is told to everybody who listens.
fn pass_on(heard: Receiver<Value>, tell: broadcast::Sender<Arc<str>>) {
    std::thread::spawn(move || {
        for event in heard {
            if tell.receiver_count() > 0 {
                let _ = tell.send(event.to_string().into());
            }
        }
    });
}
