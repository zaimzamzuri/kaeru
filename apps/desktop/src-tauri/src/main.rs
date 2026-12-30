//! The window and the frog beside the clock. The jobs belong to the service: this program only shows them, and may end at any
//! time without stopping one.

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod frame;
mod quick;
mod shell;
mod tray;
mod vault;

use link::{Client, Home};
use quick::Quick;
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
const PASTE: &str = "KaeruPaste";
const CHECK: &str = "KaeruCheck";
const WHO: &str = "KaeruWho";
/// Where the question who uses something makes sense: not in the empty place inside a folder, but on everything else.
const THINGS: &[&str] = &["*", "Directory", "Drive"];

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
fn system(app: AppHandle, home: State<'_, Home>, quick: State<'_, Arc<Quick>>) -> Result<Value, String> {
    let program = this_program()?;
    // What most people want in a backup.
    let of = app.path();
    let folders = [of.document_dir(), of.desktop_dir(), of.picture_dir(), of.video_dir(), of.download_dir()];
    let folders: Vec<PathBuf> = folders.into_iter().flatten().filter(|f| f.is_dir()).collect();
    Ok(json!({
        "autostart": platform::autostarts(platform::RUN, NAME).is_some_and(|c| c == start_command(&program)),
        "menu": menu_programs().iter().all(|p| p.as_ref() == Some(&program)),
        "portable": home.is_portable(),
        "version": engine::VERSION,
        "data": home.data,
        "keys_wrong": quick.wrong(),
        "folders": folders,
    }))
}

/// The small list is done.
#[tauri::command]
fn quick_close(app: AppHandle) -> Result<(), String> {
    app.clone().run_on_main_thread(move || quick::close(&app, true)).map_err(|e| e.to_string())
}

/// The entries in Explorer's menu, or none of them any more.
fn menus(program: Option<&Path>) -> std::io::Result<()> {
    let entry = |title, argument| program.map(|p| (title, p, argument));
    platform::menu(platform::CLASSES, platform::FOLDERS, PASTE, entry("Paste with Kaeru", "--paste"))?;
    platform::menu(platform::CLASSES, platform::FILES, CHECK, entry("Check with Kaeru", "--check"))?;
    platform::menu(platform::CLASSES, THINGS, WHO, entry("See who uses it (Kaeru)", "--who"))
}

/// The Kaeru that each of our entries starts.
fn menu_programs() -> [Option<PathBuf>; 3] {
    [(platform::FOLDERS, PASTE), (platform::FILES, CHECK), (THINGS, WHO)]
        .map(|(things, id)| platform::menu_program(platform::CLASSES, things, id))
}

/// The page that somebody wanted to see before there was a window to say so.
#[tauri::command]
fn first_page(shell: State<'_, Arc<Shell>>) -> Option<String> {
    shell.page.lock().unwrap().take()
}

#[tauri::command]
fn set_system(
    app: AppHandle,
    home: State<'_, Home>,
    quick: State<'_, Arc<Quick>>,
    name: String,
    on: bool,
) -> Result<Value, String> {
    let program = this_program()?;
    match name.as_str() {
        "autostart" => platform::autostart(platform::RUN, NAME, on.then(|| start_command(&program)).as_deref()),
        "menu" => menus(on.then_some(&*program)),
        _ => return Err(format!("Kaeru does not know \"{name}\".")),
    }
    .map_err(|e| e.to_string())?;
    system(app, home, quick)
}

#[tauri::command]
fn open_folder(path: PathBuf) -> Result<(), String> {
    // Only a folder that is there. Explorer would take other words for commands.
    let folder =
        std::path::absolute(&path).ok().filter(|p| p.is_dir()).ok_or(format!("{} is not there.", path.display()))?;
    std::process::Command::new("explorer.exe").arg(folder).spawn().map(drop).map_err(|e| e.to_string())
}

/// The page of Windows' settings on which the user says who may reach which program. Changing it is up to them.
#[tauri::command]
fn open_firewall() -> Result<(), String> {
    let system = std::env::var_os("SystemRoot").map_or("C:\\Windows".into(), PathBuf::from);
    let page = ["/name", "Microsoft.WindowsFirewall", "/page", "pageConfigureApps"];
    let mut command = std::process::Command::new(system.join("System32\\control.exe"));
    command.args(page).spawn().map(drop).map_err(|e| e.to_string())
}

/// Opens a copy from a vault in its program. Only from the folder where those copies are, whatever is asked.
#[tauri::command]
async fn open_copy(home: State<'_, Home>, path: PathBuf) -> Result<(), String> {
    let ours = home.data.join(platform::LENT);
    let whole = !path.components().any(|c| c == std::path::Component::ParentDir);
    if !whole || path.parent().and_then(Path::parent) != Some(&*ours) || !path.is_file() {
        return Err(format!("{} is no copy from a vault.", path.display()));
    }
    platform::open_in_its_program(&path).map_err(|e| e.to_string())
}

/// Opens the folder of a file, with the file chosen in it.
#[tauri::command]
fn show_file(path: PathBuf) -> Result<(), String> {
    use std::os::windows::process::CommandExt;
    let file = std::path::absolute(&path).ok().filter(|p| std::fs::symlink_metadata(platform::long(p)).is_ok());
    let file = file.ok_or(format!("{} is not there any more.", path.display()))?;
    // No name can have a quotation mark in it.
    let words = format!("/select,\"{}\"", file.display());
    std::process::Command::new("explorer.exe").raw_arg(words).spawn().map(drop).map_err(|e| e.to_string())
}

/// Explorer writes a whole drive as "C:\", and the last two letters of that mean something else here.
fn whole(path: String) -> PathBuf {
    path.strip_suffix('"').map_or(path.clone(), |f| format!("{f}\\")).into()
}

#[derive(Debug, Default, PartialEq)]
struct Wishes {
    background: bool,
    paste: Option<PathBuf>,
    check: Option<PathBuf>,
    who: Option<PathBuf>,
    clean_up: bool,
    quit: bool,
}

impl Wishes {
    /// The page that belongs to the wish, before anything was asked.
    fn page(&self) -> Option<&'static str> {
        self.check.as_ref().map(|_| "check").or(self.who.as_ref().map(|_| "tools"))
    }

    fn read(mut args: impl Iterator<Item = String>) -> Result<Wishes, String> {
        let mut out = Wishes::default();
        while let Some(word) = args.next() {
            match word.as_str() {
                "--background" => out.background = true,
                "--clean-up" => out.clean_up = true,
                "--quit" => out.quit = true,
                "--paste" => {
                    out.paste = Some(whole(args.next().ok_or("After --paste comes a folder.")?));
                }
                "--check" => out.check = Some(args.next().ok_or("After --check comes a file.")?.into()),
                "--who" => out.who = Some(whole(args.next().ok_or("After --who comes a file or a folder.")?)),
                other => {
                    return Err(format!(
                        "Kaeru does not know {other}. There are --background, --paste FOLDER, --check FILE, --who FILE, --clean-up and --quit."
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

/// Does what was asked for in Explorer, and says which page shows it.
async fn grant(client: &Client, wishes: &Wishes) -> Result<Option<&'static str>, String> {
    if let Some(folder) = &wishes.paste {
        paste(client, folder).await?;
        return Ok(Some("transfers"));
    }
    if let Some(file) = &wishes.check {
        client.call("check", json!({ "what": "files", "files": [file] })).await?;
        return Ok(Some("check"));
    }
    if let Some(path) = &wishes.who {
        client.call("who", json!({ "paths": [path] })).await?;
        return Ok(Some("tools"));
    }
    Ok(None)
}

/// Keeps the way to the service open and tells everybody what happens there. It starts the service again if it ended.
async fn stay_linked(app: AppHandle, home: Home, link: Arc<Link>) {
    let shell = app.state::<Arc<Shell>>().inner().clone();
    let quick = app.state::<Arc<Quick>>().inner().clone();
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
                    quick.follow(&app, &settings);
                }
                shell.jobs(&app, &client.call("jobs", json!({})).await.unwrap_or_default());
                shell.backups(&client.call("backups", json!({})).await.unwrap_or_default());
                shell.fars(&client.call("offsite", json!({})).await.unwrap_or_default());
                shell.sync(&app, &client.call("sync_view", json!({})).await.unwrap_or_default());
                // It may have been started because an agent waits for an answer.
                shell.agents(&app, &client.call("agents", json!({})).await.unwrap_or_default());
                while let Some(event) = events.recv().await {
                    match event["event"].as_str() {
                        Some("show") => {
                            let page = event["page"].as_str().map(String::from);
                            if app.get_webview_window("main").is_none() {
                                *shell.page.lock().unwrap() = page;
                            }
                            shell::bring(&app);
                        }
                        Some("leave") => {
                            shell.ending.store(true, Ordering::SeqCst);
                            app.exit(0);
                        }
                        Some("settings") => {
                            shell.settings(&app, &event["settings"]);
                            quick.follow(&app, &event["settings"]);
                        }
                        Some("job") => shell.job(&app, &event["job"]),
                        Some("gone") => shell.gone(&app, event["id"].as_i64().unwrap_or(0)),
                        Some("check") => shell.check(&app, &event["check"]),
                        Some("backup") => shell.backup(&app, &event["backup"]),
                        Some("offsite") => shell.far(&app, &event),
                        Some("sync") => shell.sync(&app, &event["sync"]),
                        Some("agents") => shell.agents(&app, &event["agents"]),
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
    let page = grant(&client, wishes).await?;
    if !wishes.background {
        client.call("show", json!({ "page": page })).await?;
    }
    Ok(())
}

/// For whoever removes Kaeru: takes back what it has put into Windows.
fn clean_up() -> Result<(), String> {
    // A Kaeru with notes of its own, as for a trial, leaves the entries of the usual one alone. So does every other one: only
    // its own entries go, and those that lead nowhere any more.
    if std::env::var_os("KAERU_DATA").is_none_or(|d| d.is_empty()) {
        let this = this_program()?;
        let ours = |p: PathBuf| p == this || !p.exists();
        if platform::autostarts(platform::RUN, NAME).and_then(|c| platform::program_in(&c)).is_some_and(ours) {
            platform::autostart(platform::RUN, NAME, None).map_err(|e| e.to_string())?;
        }
        if menu_programs().into_iter().flatten().any(ours) {
            menus(None).map_err(|e| e.to_string())?;
        }
    }
    // Folders that it has hidden would be hard to find without it.
    let home = Home::usual().map_err(|e| e.to_string())?;
    if !home.data.join("kaeru.db").is_file() {
        return Ok(());
    }
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let left = runtime.block_on(async {
        let (client, _events) = Client::connect_or_start(&home, engine::VERSION).await?;
        client.call("hide_clear", json!({})).await
    })?;
    let left: Vec<&str> = left.as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    if left.is_empty() { Ok(()) } else { Err(format!("These folders are still hidden:\n{}", left.join("\n"))) }
}

/// For whoever brings a newer Kaeru or removes this one: the window and the service end, and every job notes how far it is.
fn quit() -> Result<(), String> {
    let home = Home::usual().map_err(|e| e.to_string())?;
    let runtime = tokio::runtime::Builder::new_current_thread().enable_all().build().map_err(|e| e.to_string())?;
    let began = std::time::Instant::now();
    loop {
        let runs = runtime.block_on(async {
            let Ok((client, _events)) = Client::connect(&home).await else { return false };
            let _ =
                tokio::time::timeout(Duration::from_secs(20), client.call("quit", json!({ "everybody": true }))).await;
            true
        });
        // Whoever has this name is the window. It goes back when this program ends.
        if !runs && platform::first_one(&format!("{}-window", home.door)) {
            return Ok(());
        }
        if began.elapsed() > Duration::from_secs(30) {
            return Err("Kaeru is still open. Close it at the frog beside the clock.".into());
        }
        std::thread::sleep(Duration::from_millis(200));
    }
}

/// A portable Kaeru writes beside itself, and Windows does not allow that everywhere.
fn may_write(home: &Home) -> Result<(), String> {
    std::fs::create_dir_all(&home.own).and_then(|()| {
        let probe = home.own.join(format!("probe-{}", std::process::id()));
        std::fs::write(&probe, [])?;
        std::fs::remove_file(&probe)
    })
    .map_err(|e| {
        let at = home.data.display();
        if home.is_portable() {
            format!(
                "Kaeru may not write into its own folder:\n{at}\n\nWindows protects some places, such as Documents and the desktop. Put the folder of Kaeru somewhere else, or allow Kaeru.exe and kaeru-service.exe in Windows Security under \"Controlled folder access\".\n\n{e}"
            )
        } else {
            format!("{at}: {e}")
        }
    })
}

/// Windows 11 has it, and nearly every Windows 10. Without it there would be no window and no word about why.
fn has_web_view() -> bool {
    if tauri::webview_version().is_ok() {
        return true;
    }
    let text = "The window of Kaeru needs WebView2 from Microsoft, and this Windows does not have it.\n\nOpen the page where Microsoft offers it?";
    let asked = rfd::MessageDialog::new().set_title(NAME).set_description(text).set_buttons(rfd::MessageButtons::YesNo);
    if asked.show() == rfd::MessageDialogResult::Yes {
        let page = "https://developer.microsoft.com/microsoft-edge/webview2/consumer/";
        let _ = std::process::Command::new("explorer.exe").arg(page).spawn();
    }
    false
}

fn start() -> Result<i32, String> {
    let wishes = Wishes::read(std::env::args().skip(1))?;
    if wishes.clean_up {
        return clean_up().map(|()| 0);
    }
    if wishes.quit {
        return quit().map(|()| 0);
    }
    let home = Home::usual().map_err(|e| e.to_string())?;
    may_write(&home)?;
    if !has_web_view() {
        return Ok(1);
    }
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
    let (link, shell) = (Arc::new(Link::default()), Arc::new(Shell::new(&home.own)));
    let app = tauri::Builder::default()
        .manage(link.clone())
        .manage(shell.clone())
        .manage(Arc::new(Quick::default()))
        .manage(home.clone())
        .invoke_handler(tauri::generate_handler![
            ask,
            choose,
            clipboard,
            system,
            set_system,
            open_folder,
            open_firewall,
            show_file,
            open_copy,
            first_page,
            quick_close
        ])
        .register_asynchronous_uri_scheme_protocol(vault::SCHEME, vault::answer)
        .on_menu_event(|app, event| shell::chosen(app, event.id().as_ref()))
        .build(tauri::generate_context!())
        .map_err(|e| format!("The window could not be prepared: {e}"))?;
    let handle = app.handle().clone();
    runtime.spawn(stay_linked(handle.clone(), home, link.clone()));
    let background = wishes.background;
    if let Some(page) = wishes.page() {
        *shell.page.lock().unwrap() = Some(page.into());
    }
    if wishes.paste.is_some() || wishes.page().is_some() {
        let link = link.clone();
        runtime.spawn(async move {
            let done = match link.client().await {
                Ok(client) => grant(&client, &wishes).await,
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
            if !background {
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
        assert_eq!(read(&["--check", r"E:\a b.gguf"]).unwrap().check, Some(PathBuf::from(r"E:\a b.gguf")));
        assert_eq!(read(&["--who", "E:\""]).unwrap(), Wishes { who: Some(r"E:\".into()), ..Wishes::default() });
        assert_eq!(read(&["--who", r"E:\a"]).unwrap().page(), Some("tools"));
        assert!(read(&["--quit"]).unwrap().quit);
        assert!(read(&["--paste"]).is_err() && read(&["--check"]).is_err() && read(&["--fly"]).is_err());
        assert_eq!(start_command(Path::new(r"C:\a b\Kaeru.exe")), r#""C:\a b\Kaeru.exe" --background"#);
    }
}
