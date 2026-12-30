//! The program in the background that owns the jobs.
//!
//! It has no window. It stays as long as somebody is connected or something is left to do, and ends by itself otherwise.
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
    let _ = platform::errors_to(&home.data.join("service.log"));
    if let Err(e) = run(&home) {
        eprintln!("{e}");
        std::process::exit(1);
    }
}

fn run(home: &Home) -> Result<(), String> {
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    runtime.block_on(async {
        // Whoever has the door is the only service. A second one that starts at the same moment ends here.
        let Ok(server) = Server::new(home).inspect_err(|e| eprintln!("{}: {e}", home.door)) else { return Ok(()) };
        let (events, _) = broadcast::channel::<Arc<str>>(1024);
        let jobs = Jobs::open(&home.data, events.clone())?;
        // Without it everything else goes on, and whoever asks for it hears why it is not there.
        let listen: Option<SocketAddr> = std::env::var("KAERU_LISTEN").ok().and_then(|at| at.parse().ok());
        let board: Option<Arc<dyn sync::clipboard::Clipboard>> = Some(Arc::new(board::Board(jobs.clone())));
        let setup = sync::Setup { data: home.data.clone(), listen, computer: platform::computer(), clipboard: board };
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
        let (clients, quit) = (server.clients(), Arc::new(Notify::new()));
        let (asks, ends, folders, pages) = (jobs.clone(), quit.clone(), hub.clone(), page.clone());
        // Backups that come by themselves, folders that are kept the same, and phones need somebody who is there.
        let stays = || {
            let in_step = hub.as_ref().as_ref().is_ok_and(sync::Hub::is_on);
            jobs.has_timetable() || in_step || page.as_ref().as_ref().is_ok_and(portal::Hub::is_on)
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
                    () = tokio::time::sleep(ALONE) => if clients.count.load(Ordering::SeqCst) == 0 && jobs.is_idle() && !stays() { return },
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
