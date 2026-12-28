//! The window and the frog beside the clock. The jobs belong to the service: this program only shows them, and may end at any
//! time without stopping one.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod frame;
mod shell;
mod tray;

use link::{Client, Home};
use serde_json::{Value, json};
use shell::Shell;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, RunEvent, State, WebviewWindow};
use tokio::sync::{Mutex, Notify};

pub const NAME: &str = "Kaeru";
const MENU: &str = "KaeruPaste";

/// The way to the service. None: it is not there right now.
#[derive(Default)]
struct Link {
    client: Mutex<Option<Arc<Client>>>,
    /// Somebody wants it back at once.
    hurry: Notify,
    back: Notify,
}

impl Link {
    async fn client(&self) -> Result<Arc<Client>, String> {
        for _ in 0..2 {
            let back = self.back.notified();
            if let Some(client) = self.client.lock().await.clone() {
                return Ok(client);
            }
            self.hurry.notify_one();
            let _ = tokio::time::timeout(Duration::from_secs(8), back).await;
        }
        Err("Kaeru's service does not answer.".into())
    }
}

#[tauri::command]
async fn ask(link: State<'_, Arc<Link>>, what: String, args: Value) -> Result<Value, String> {
    // The window has no business with this one.
    if what == "quit" {
        return Err("Quit Kaeru with the frog beside the clock.".into());
    }
    link.client().await?.call(&what, args).await
}

#[tauri::command]
async fn choose(window: WebviewWindow, what: String) -> Vec<PathBuf> {
    let dialog = rfd::AsyncFileDialog::new().set_parent(&window);
    let files = match what.as_str() {
        "files" => dialog.set_title("Choose files").pick_files().await,
        _ => dialog.set_title("Choose a folder").pick_folder().await.map(|f| vec![f]),
    };
    files.into_iter().flatten().map(|f| f.path().to_path_buf()).collect()
}

/// Only when the user asks for it. What is in the clipboard is never kept or written down.
#[tauri::command]
async fn clipboard() -> Result<Value, String> {
    let (files, cut) = platform::clipboard_files().map_err(|e| e.to_string())?;
    Ok(json!({ "files": files, "cut": cut }))
}

fn this_program() -> Result<PathBuf, String> {
    std::env::current_exe().map_err(|e| e.to_string())
}

fn start_command(program: &Path) -> String {
    format!("\"{}\" --background", program.display())
}

#[tauri::command]
fn system(home: State<'_, Home>) -> Result<Value, String> {
    let ours = start_command(&this_program()?);
    Ok(json!({
        "autostart": platform::autostarts(platform::RUN, NAME).is_some_and(|c| c == ours),
        "menu": platform::has_folder_menu(platform::CLASSES, MENU),
        "version": engine::VERSION,
        "data": home.data,
    }))
}

#[tauri::command]
fn set_system(home: State<'_, Home>, name: String, on: bool) -> Result<Value, String> {
    let program = this_program()?;
    match name.as_str() {
        "autostart" => platform::autostart(platform::RUN, NAME, on.then(|| start_command(&program)).as_deref()),
        "menu" => {
            platform::folder_menu(platform::CLASSES, MENU, on.then_some(("Paste with Kaeru", &*program, "--paste")))
        }
        _ => return Err(format!("Kaeru does not know \"{name}\".")),
    }
    .map_err(|e| e.to_string())?;
    system(home)
}

#[tauri::command]
fn open_folder(path: PathBuf) -> Result<(), String> {
    // Only a folder that is there. Explorer would take other words for commands.
    let folder =
        std::path::absolute(&path).ok().filter(|p| p.is_dir()).ok_or(format!("{} is not there.", path.display()))?;
    std::process::Command::new("explorer.exe").arg(folder).spawn().map(drop).map_err(|e| e.to_string())
}

#[derive(Debug, Default, PartialEq)]
struct Wishes {
    background: bool,
    paste: Option<PathBuf>,
    clean_up: bool,
}

impl Wishes {
    fn read(mut args: impl Iterator<Item = String>) -> Result<Wishes, String> {
        let mut out = Wishes::default();
        while let Some(word) = args.next() {
            match word.as_str() {
                "--background" => out.background = true,
                "--clean-up" => out.clean_up = true,
                "--paste" => {
                    let folder = args.next().ok_or("After --paste comes a folder.")?;
                    // Explorer writes a whole drive as "C:\", and the last two letters of that mean something else here.
                    out.paste = Some(folder.strip_suffix('"').map_or(folder.clone(), |f| format!("{f}\\")).into());
                }
                other => {
                    return Err(format!(
                        "Kaeru does not know {other}. There are --background, --paste FOLDER and --clean-up."
                    ));
                }
            }
        }
        Ok(out)
    }
}

/// Makes the job for "Paste with Kaeru" in Explorer.
async fn paste(client: &Client, folder: &Path) -> Result<(), String> {
    let (files, cut) = platform::clipboard_files().map_err(|e| e.to_string())?;
    if files.is_empty() {
        return Err("There are no files to paste. Copy or cut some in Explorer first.".into());
    }
    let options = client.call("settings", json!({})).await?["options"].take();
    let new =
        json!({ "work": if cut { "move" } else { "copy" }, "sources": files, "target": folder, "options": options });
    client.call("create", new).await.map(drop)
}

/// Keeps the way to the service open and tells everybody what happens there. It starts the service again if it ended.
async fn stay_linked(app: AppHandle, home: Home, link: Arc<Link>) {
    let shell = app.state::<Arc<Shell>>().inner().clone();
    let mut wait = Duration::from_millis(500);
    while !shell.ending.load(Ordering::SeqCst) {
        let found = Client::connect_or_start(&home, engine::VERSION).await;
        let found = match found {
            Ok((client, events)) => match client.call("listen", json!({})).await {
                Ok(_) => Ok((Arc::new(client), events)),
                Err(e) => Err(e),
            },
            Err(e) => Err(e),
        };
        match found {
            Ok((client, mut events)) => {
                *link.client.lock().await = Some(client.clone());
                link.back.notify_waiters();
                wait = Duration::from_millis(500);
                let _ = app.emit("kaeru", json!({ "event": "link", "up": true }));
                if let Ok(settings) = client.call("settings", json!({})).await {
                    shell.settings(&app, &settings);
                }
                shell.jobs(&app, &client.call("jobs", json!({})).await.unwrap_or_default());
                while let Some(event) = events.recv().await {
                    match event["event"].as_str() {
                        Some("show") => shell::bring(&app),
                        Some("settings") => shell.settings(&app, &event["settings"]),
                        Some("job") => shell.job(&app, &event["job"]),
                        Some("gone") => shell.gone(&app, event["id"].as_i64().unwrap_or(0)),
                        Some("afresh") => shell.jobs(&app, &client.call("jobs", json!({})).await.unwrap_or_default()),
                        _ => {}
                    }
                    let _ = app.emit("kaeru", event);
                }
                *link.client.lock().await = None;
            }
            Err(why) => {
                eprintln!("{why}");
                let _ = app.emit("kaeru", json!({ "event": "link", "up": false, "why": why }));
                wait = (wait * 2).min(Duration::from_secs(30));
            }
        }
        let _ = tokio::time::timeout(wait, link.hurry.notified()).await;
    }
}

/// Another Kaeru is open already. It gets the wish of the user, and this one ends.
async fn hand_over(home: &Home, wishes: &Wishes) -> Result<(), String> {
    let (client, _events) = Client::connect_or_start(home, engine::VERSION).await?;
    if let Some(folder) = &wishes.paste {
        paste(&client, folder).await?;
    }
    if !wishes.background {
        client.call("show", json!({})).await?;
    }
    Ok(())
}

/// For whoever removes Kaeru: takes back what it has put into Windows.
fn clean_up() -> Result<(), String> {
    platform::autostart(platform::RUN, NAME, None).map_err(|e| e.to_string())?;
    platform::folder_menu(platform::CLASSES, MENU, None).map_err(|e| e.to_string())
}

fn start() -> Result<i32, String> {
    let wishes = Wishes::read(std::env::args().skip(1))?;
    if wishes.clean_up {
        return clean_up().map(|()| 0);
    }
    let home = Home::usual().map_err(|e| e.to_string())?;
    std::fs::create_dir_all(&home.data).map_err(|e| format!("{}: {e}", home.data.display()))?;
    #[cfg(not(debug_assertions))]
    let _ = platform::errors_to(&home.data.join("window.log"));
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .enable_all()
        .build()
        .map_err(|e| e.to_string())?;
    if !platform::first_one(&format!("{}-window", home.door)) {
        return runtime.block_on(hand_over(&home, &wishes)).map(|()| 0);
    }
    tauri::async_runtime::set(runtime.handle().clone());
    let (link, shell) = (Arc::new(Link::default()), Arc::new(Shell::new(&home.data)));
    let app = tauri::Builder::default()
        .manage(link.clone())
        .manage(shell.clone())
        .manage(home.clone())
        .invoke_handler(tauri::generate_handler![ask, choose, clipboard, system, set_system, open_folder])
        .on_menu_event(|app, event| shell::chosen(app, event.id().as_ref()))
        .build(tauri::generate_context!())
        .map_err(|e| format!("The window could not be prepared: {e}"))?;
    let handle = app.handle().clone();
    runtime.spawn(stay_linked(handle.clone(), home, link.clone()));
    if let Some(folder) = wishes.paste {
        let link = link.clone();
        runtime.spawn(async move {
            let done = match link.client().await {
                Ok(client) => paste(&client, &folder).await,
                Err(e) => Err(e),
            };
            if let Err(e) = done {
                shell::tell(&e);
            }
        });
    }
    let code = app.run_return(move |app, event| match event {
        RunEvent::Ready => {
            if let Err(e) = tray::make(app) {
                eprintln!("the icon beside the clock could not be made: {e}");
            }
            if !wishes.background {
                shell::bring(app);
            }
        }
        // The frog stays when the window is closed.
        RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
        _ => {}
    });
    shell.ending.store(true, Ordering::SeqCst);
    if shell.with_service.load(Ordering::SeqCst) {
        runtime.block_on(async {
            if let Some(client) = link.client.lock().await.clone() {
                // Every job notes how far it is, and goes on the next time.
                let _ = tokio::time::timeout(Duration::from_secs(20), client.call("quit", json!({}))).await;
            }
        });
    }
    runtime.shutdown_timeout(Duration::from_millis(500));
    Ok(code)
}

fn main() -> ExitCode {
    match start() {
        Ok(code) => ExitCode::from(u8::try_from(code).unwrap_or(1)),
        Err(message) => {
            shell::tell(&message);
            ExitCode::FAILURE
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_windows_and_explorer_ask_for() {
        let read = |words: &[&str]| Wishes::read(words.iter().map(|w| w.to_string()));
        assert_eq!(read(&["--background"]).unwrap(), Wishes { background: true, ..Wishes::default() });
        for (written, meant) in [("E:\"", r"E:\"), (r"E:\a b", r"E:\a b")] {
            assert_eq!(read(&["--paste", written]).unwrap().paste, Some(PathBuf::from(meant)));
        }
        assert!(read(&["--paste"]).is_err() && read(&["--fly"]).is_err());
        assert_eq!(start_command(Path::new(r"C:\a b\Kaeru.exe")), r#""C:\a b\Kaeru.exe" --background"#);
    }
}
