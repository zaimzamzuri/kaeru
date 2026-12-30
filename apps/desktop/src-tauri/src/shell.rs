//! The window: when it is there, where it stands, and what is said while it is closed.

use crate::frame::{Area, Frame};
use crate::{NAME, tray};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};
use tauri::utils::config::Color;
use tauri::webview::NewWindowResponse;
use tauri::{
    AppHandle, DragDropEvent, Emitter, Manager, PhysicalPosition, PhysicalSize, Theme, WebviewUrl, WebviewWindow,
    WebviewWindowBuilder, WindowEvent, Wry,
};

const WINDOW: &str = "main";
/// The colours of the page, so that no white flash comes before it.
const DAY: Color = Color(0xf3, 0xf5, 0xf3, 0xff);
const NIGHT: Color = Color(0x0e, 0x10, 0x0f, 0xff);

/// What the window keeps for the next time, in a file of its own.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
struct Kept {
    frame: Option<Frame>,
    /// The user was told that Kaeru goes on when its window is closed. Once is enough.
    told: bool,
}

/// The little that is needed of a job without a window.
#[derive(Debug, Clone, PartialEq)]
pub struct Brief {
    pub state: String,
    /// Copy, move, backup or restore.
    pub work: String,
    pub name: String,
    pub target: String,
    pub all: u64,
    pub settled: u64,
    pub speed: u64,
    pub left: Option<i64>,
}

impl Brief {
    fn of(job: &Value) -> Brief {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let names = job["names"].as_array().map_or(0, Vec::len);
        let first = text(&job["names"][0]);
        let name = if names > 1 { format!("{first} and {} more", names - 1) } else { first };
        Brief {
            state: text(&job["state"]),
            name: if job["work"] == "backup" { format!("Backup of {name}") } else { name },
            work: text(&job["work"]),
            target: text(&job["target"]),
            all: if job["scanned"] == true { job["tally"]["all"]["bytes"].as_u64().unwrap_or(0) } else { 0 },
            settled: job["settled"].as_u64().unwrap_or(0),
            speed: job["speed"].as_u64().unwrap_or(0),
            left: job["left"].as_i64(),
        }
    }
}

pub struct Shell {
    data: PathBuf,
    kept: Mutex<Kept>,
    jobs: Mutex<BTreeMap<i64, Brief>>,
    backups: Mutex<BTreeMap<i64, Known>>,
    fars: Mutex<BTreeMap<i64, Known>>,
    others: Mutex<Option<Others>>,
    /// The page with which the next window begins.
    pub page: Mutex<Option<String>>,
    theme: Mutex<String>,
    notify: AtomicBool,
    /// The newest request of an agent that was spoken of.
    asked: std::sync::atomic::AtomicI64,
    pub ending: AtomicBool,
    /// The service ends too.
    pub with_service: AtomicBool,
}

/// A message of Windows, for when there is no window.
pub fn tell(text: &str) {
    rfd::MessageDialog::new().set_level(rfd::MessageLevel::Info).set_title(NAME).set_description(text).show();
}

fn theme(name: &str) -> Option<Theme> {
    match name {
        "light" => Some(Theme::Light),
        "dark" => Some(Theme::Dark),
        _ => None,
    }
}

pub fn paint(window: &WebviewWindow) {
    let dark = window.theme().is_ok_and(|t| t == Theme::Dark);
    let _ = window.set_background_color(Some(if dark { NIGHT } else { DAY }));
}

/// What is said about a job that is over or waits, if the window is closed. None: nothing worth a message.
fn news(before: Option<&Brief>, now: &Brief) -> Option<(&'static str, String)> {
    // The first time it is heard of it is no news, except when it was done in one go.
    if before.is_none_or(|b| b.state == now.state) {
        return None;
    }
    let place = Path::new(&now.target).file_name().map_or(now.target.clone(), |n| n.to_string_lossy().into_owned());
    let title = match now.state.as_str() {
        // Every hour the same message helps nobody. How a backup is doing is said in `told`.
        "completed" | "problems" | "failed" if now.work == "backup" => return None,
        "completed" => "Everything is there",
        "problems" if now.work == "restore" => "Some files could not be restored",
        "problems" => "Some files could not be copied",
        "waiting_answer" => "Kaeru needs your answer",
        "waiting_device" => "Kaeru waits for a drive",
        "waiting_space" => "Kaeru waits for room",
        "failed" => "A copy has failed",
        _ => return None,
    };
    Some((title, format!("{} to {place}", now.name)))
}

/// What is known of a backup.
#[derive(Debug, Clone, Copy, PartialEq)]
struct Known {
    /// It was whole at least once.
    done: bool,
    trouble: bool,
}

/// What is said about a backup, if the window is closed: that there is one now, and when it begins to have trouble.
fn told(before: Option<Known>, backup: &Value) -> (Known, Option<(&'static str, String)>) {
    let state = backup["job"]["state"].as_str().unwrap_or_default();
    let trouble = match state {
        "problems" | "failed" => true,
        "" => backup["problem"].as_str().is_some_and(|p| !p.is_empty()),
        // On its way: nobody knows yet, so it stays as it was.
        _ => before.is_some_and(|b| b.trouble),
    };
    let now = Known { done: !backup["done"].is_null(), trouble };
    let name = backup["name"].as_str().unwrap_or_default();
    let news = before.and_then(|b| {
        if now.trouble && !b.trouble {
            let why = [&backup["problem"], &backup["job"]["reason"]];
            let why =
                why.iter().filter_map(|w| w.as_str()).find(|w| !w.is_empty()).unwrap_or("Some files are not in it.");
            Some(("A backup needs a look", format!("{name}: {why}")))
        } else if now.done && !b.done {
            Some(("The first backup is done", format!("{name} is safe now.")))
        } else {
            None
        }
    });
    (now, news)
}

/// The same for one far away. A line that is away for a moment is no trouble: it tries again by itself.
fn far_told(before: Option<Known>, far: &Value) -> (Known, Option<(&'static str, String)>) {
    let trouble = match far["work"].is_null() {
        true => far["vain"].as_u64().unwrap_or(0) >= 3,
        false => before.is_some_and(|b| b.trouble),
    };
    let now = Known { done: !far["done"].is_null(), trouble };
    let name = far["name"].as_str().unwrap_or_default();
    let news = before.and_then(|b| {
        if now.trouble && !b.trouble {
            Some(("An offsite backup is behind", format!("{name}: {}", far["problem"].as_str().unwrap_or_default())))
        } else if now.done && !b.done {
            Some(("The first offsite backup is done", format!("{name} is safe there now.")))
        } else {
            None
        }
    });
    (now, news)
}

/// What is known of the folders that are shared with other computers.
#[derive(Debug, Default)]
struct Others {
    offers: BTreeSet<String>,
    /// What was sent once: whatever waits here for an answer, and what has arrived.
    parcels: BTreeSet<String>,
    /// The computers with something for the clipboard here. One that sends all it copies is only told once.
    clips: BTreeSet<i64>,
    /// Those that were the same everywhere at least once.
    done: BTreeSet<i64>,
    /// Since when something is not in step, and whether that was said.
    trouble: BTreeMap<i64, (Instant, bool)>,
}

/// A document that is open somewhere is not in step for a while. That helps nobody to know.
const PATIENCE: Duration = Duration::from_secs(600);

impl Others {
    /// What is said, if the window is closed: who offers something, that a folder is the same for the first time, and what is
    /// not in step for long.
    fn hear(before: Option<Others>, sync: &Value, now: Instant) -> (Others, Vec<(&'static str, String)>) {
        let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
        let (first, before) = (before.is_none(), before.unwrap_or_default());
        let (mut out, mut news) = (Others::default(), Vec::new());
        for offer in sync["offers"].as_array().into_iter().flatten() {
            let id = format!("{} {}", offer["device"], offer["folder"]);
            if !before.offers.contains(&id) {
                news.push((
                    "A folder is offered to you",
                    format!("{} shares {}.", text(&offer["name"]), text(&offer["label"])),
                ));
            }
            out.offers.insert(id);
        }
        for parcel in sync["parcels"].as_array().into_iter().flatten() {
            let (name, label, stage) = (text(&parcel["name"]), text(&parcel["label"]), text(&parcel["stage"]));
            let about = match (parcel["out"] == true, stage.as_str()) {
                (false, "asked") => {
                    ("Something was sent to you", format!("{name} sends {label}. Open Kaeru to take it."))
                }
                (false, "done") => ("It is here", format!("{label} came from {name}.")),
                (true, "done") => ("It is there", format!("{name} has {label} now.")),
                (true, "refused") => ("It was not taken", format!("{name} said no to {label}.")),
                _ => continue,
            };
            let id = format!("{} {stage}", parcel["id"]);
            if !before.parcels.contains(&id) {
                news.push(about);
            }
            out.parcels.insert(id);
        }
        for clip in sync["clips"].as_array().into_iter().flatten() {
            let from = clip["device"].as_i64().unwrap_or(0);
            if !before.clips.contains(&from) && !out.clips.contains(&from) {
                let what =
                    format!("{} copied a {} for you. Open Kaeru to take it.", text(&clip["name"]), text(&clip["kind"]));
                news.push(("For your clipboard", what));
            }
            out.clips.insert(from);
        }
        for share in sync["shares"].as_array().into_iter().flatten() {
            let (id, label) = (share["id"].as_i64().unwrap_or(0), text(&share["label"]));
            if !share["same"].is_null() {
                if !before.done.contains(&id) {
                    news.push((
                        "The folders are the same",
                        format!("From now on every change of {label} goes over by itself."),
                    ));
                }
                out.done.insert(id);
            }
            if share["state"] == "trouble" {
                let (since, mut said) = before.trouble.get(&id).copied().unwrap_or((now, false));
                if !said && now.duration_since(since) > PATIENCE {
                    said = true;
                    news.push(("A folder is not in step", format!("Open Kaeru to see what stops {label}.")));
                }
                out.trouble.insert(id, (since, said));
            }
        }
        if first {
            news.clear();
        }
        (out, news)
    }
}

/// What is said about a check that is over, if the window is closed.
fn verdict(check: &Value) -> Option<(&'static str, String)> {
    let count = |kind: &str| check["counts"][kind].as_u64().unwrap_or(0);
    let last = |path: &Value| {
        let path = path.as_str().unwrap_or_default();
        Path::new(path).file_name().map_or(path.to_string(), |n| n.to_string_lossy().into_owned())
    };
    if check["what"] == "twins" {
        let bytes = check["twins"]["bytes"].as_u64().unwrap_or(0);
        return match check["state"].as_str()? {
            "failed" => Some(("The search for duplicates could not go on", last(&check["places"][0]))),
            "done" if bytes == 0 => Some(("No file is there twice", last(&check["places"][0]))),
            "done" => Some(("Kaeru has found duplicates", format!("They take {}.", engine::run::size(bytes)))),
            _ => None,
        };
    }
    if check["what"] == "backup" {
        let name = format!("{} of {}", last(&check["folder"]), check["date"].as_str().unwrap_or_default());
        return match check["state"].as_str()? {
            "failed" => Some(("A backup could not be checked", name)),
            "done" if count("wrong") + count("missing") + count("unread") > 0 => {
                Some(("Something in a backup is not as it should be", name))
            }
            "done" => Some(("The backup is as it was written", name)),
            _ => None,
        };
    }
    let files = check["files"].as_array().map_or(0, Vec::len);
    let name = match files {
        0 => format!("{} and {}", last(&check["first"]), last(&check["second"])),
        1 => last(&check["files"][0]),
        n => format!("{} and {} more", last(&check["files"][0]), n - 1),
    };
    let title = match check["state"].as_str()? {
        "failed" => "A check could not go on",
        "done" if files == 0 => {
            let other = ["different", "only_first", "only_second", "unread"].iter().any(|k| count(k) > 0);
            if other { "The folders are different" } else { "The folders are the same" }
        }
        "done" if count("wrong") + count("missing") + count("unread") > 0 => "Something is not as it should be",
        "done" if count("match") > 0 => "It matches",
        "done" => "The sums are there",
        _ => return None,
    };
    Some((title, name))
}

impl Shell {
    pub fn new(data: &Path) -> Shell {
        let kept = std::fs::read(data.join("window.json"))
            .ok()
            .and_then(|t| serde_json::from_slice(&t).ok())
            .unwrap_or_default();
        Shell {
            data: data.into(),
            kept: Mutex::new(kept),
            jobs: Mutex::default(),
            backups: Mutex::default(),
            fars: Mutex::default(),
            others: Mutex::default(),
            page: Mutex::default(),
            theme: Mutex::new("system".into()),
            notify: AtomicBool::new(true),
            asked: std::sync::atomic::AtomicI64::new(0),
            ending: AtomicBool::new(false),
            with_service: AtomicBool::new(false),
        }
    }

    fn keep(&self, change: impl FnOnce(&mut Kept)) {
        let mut kept = self.kept.lock().unwrap();
        let before = kept.clone();
        change(&mut kept);
        if *kept != before
            && let Ok(text) = serde_json::to_vec(&*kept)
            && let Err(e) = std::fs::write(self.data.join("window.json"), text)
        {
            eprintln!("the place of the window could not be kept: {e}");
        }
    }

    pub fn settings(&self, app: &AppHandle, settings: &Value) {
        let name = settings["theme"].as_str().unwrap_or("system").to_string();
        self.notify.store(settings["notify"] != false, Ordering::Relaxed);
        *self.theme.lock().unwrap() = name.clone();
        let app = app.clone();
        let _ = app.clone().run_on_main_thread(move || {
            for window in app.webview_windows().values() {
                let _ = window.set_theme(theme(&name));
                paint(window);
            }
        });
    }

    pub fn jobs(&self, app: &AppHandle, all: &Value) {
        let all =
            all.as_array().into_iter().flatten().filter_map(|j| Some((j["id"].as_i64()?, Brief::of(j)))).collect();
        *self.jobs.lock().unwrap() = all;
        self.show(app);
    }

    pub fn job(&self, app: &AppHandle, job: &Value) {
        let (id, now) = (job["id"].as_i64().unwrap_or(0), Brief::of(job));
        let before = self.jobs.lock().unwrap().insert(id, now.clone());
        self.show(app);
        if let Some((title, text)) = news(before.as_ref(), &now)
            && self.notify.load(Ordering::Relaxed)
            && app.get_webview_window(WINDOW).is_none()
        {
            tray::say(app, title, &text);
        }
    }

    /// How all backups are. That is no news.
    pub fn backups(&self, all: &Value) {
        let all = all.as_array().into_iter().flatten().filter_map(|b| Some((b["id"].as_i64()?, told(None, b).0)));
        *self.backups.lock().unwrap() = all.collect();
    }

    pub fn backup(&self, app: &AppHandle, backup: &Value) {
        let id = backup["id"].as_i64().unwrap_or(0);
        let news = {
            let mut all = self.backups.lock().unwrap();
            let (now, news) = told(all.get(&id).copied(), backup);
            all.insert(id, now);
            news
        };
        if let Some((title, text)) = news
            && self.notify.load(Ordering::Relaxed)
            && app.get_webview_window(WINDOW).is_none()
        {
            tray::say(app, title, &text);
        }
    }

    pub fn fars(&self, all: &Value) {
        let all = all.as_array().into_iter().flatten().filter_map(|f| Some((f["id"].as_i64()?, far_told(None, f).0)));
        *self.fars.lock().unwrap() = all.collect();
    }

    pub fn far(&self, app: &AppHandle, event: &Value) {
        if let Some(gone) = event["gone"].as_i64() {
            self.fars.lock().unwrap().remove(&gone);
            return;
        }
        let far = &event["backup"];
        let id = far["id"].as_i64().unwrap_or(0);
        let news = {
            let mut all = self.fars.lock().unwrap();
            let (now, news) = far_told(all.get(&id).copied(), far);
            all.insert(id, now);
            news
        };
        if let Some((title, text)) = news
            && self.notify.load(Ordering::Relaxed)
            && app.get_webview_window(WINDOW).is_none()
        {
            tray::say(app, title, &text);
        }
    }

    /// An agent waits for an answer. This is said whatever the settings are, because without it nobody would ever answer.
    pub fn agents(&self, app: &AppHandle, agents: &Value) {
        let open = agents["requests"].as_array().map_or(&[][..], Vec::as_slice);
        let last = open.iter().filter_map(|r| r["id"].as_i64()).max().unwrap_or(0);
        if last <= self.asked.fetch_max(last, Ordering::SeqCst) || app.get_webview_window(WINDOW).is_some() {
            return;
        }
        let one = open.iter().max_by_key(|r| r["id"].as_i64());
        if let Some(one) = one {
            let text = |v: &Value| v.as_str().unwrap_or_default().to_string();
            let title = format!("{} asks for your yes", text(&one["agent"]));
            tray::say(app, &title, &format!("{}. Open Kaeru to answer.", text(&one["title"])));
        }
    }

    /// How it is with the other computers.
    pub fn sync(&self, app: &AppHandle, sync: &Value) {
        let news = {
            let mut others = self.others.lock().unwrap();
            let (now, news) = Others::hear(others.take(), sync, Instant::now());
            *others = Some(now);
            news
        };
        if self.notify.load(Ordering::Relaxed) && app.get_webview_window(WINDOW).is_none() {
            for (title, text) in news {
                tray::say(app, title, &text);
            }
        }
    }

    /// A check says something. Only its end is worth a message, and it comes once.
    pub fn check(&self, app: &AppHandle, check: &Value) {
        if let Some((title, text)) = verdict(check)
            && self.notify.load(Ordering::Relaxed)
            && app.get_webview_window(WINDOW).is_none()
        {
            tray::say(app, title, &text);
        }
    }

    pub fn gone(&self, app: &AppHandle, id: i64) {
        self.jobs.lock().unwrap().remove(&id);
        self.show(app);
    }

    fn show(&self, app: &AppHandle) {
        tray::show(app, tray::Look::of(self.jobs.lock().unwrap().values()));
    }

    pub fn ids(&self, wanted: impl Fn(&str) -> bool) -> Vec<i64> {
        self.jobs.lock().unwrap().iter().filter(|(_, j)| wanted(&j.state)).map(|(id, _)| *id).collect()
    }

    /// What all windows of Kaeru have in common.
    pub fn page<'a>(&self, app: &'a AppHandle, window: &str, page: &str) -> WebviewWindowBuilder<'a, Wry, AppHandle> {
        let look = self.theme.lock().unwrap().clone();
        WebviewWindowBuilder::new(app, window, WebviewUrl::App(page.into()))
            .visible(false)
            .theme(theme(&look))
            .background_color(if look == "light" { DAY } else { NIGHT })
            .general_autofill_enabled(false)
            .data_directory(self.data.join("webview"))
            // It shows its own page and nothing else.
            .on_navigation(|url| {
                url.host_str() == Some("tauri.localhost") || url.scheme() == "tauri" || url.as_str() == "about:blank"
            })
            .on_new_window(|_, _| NewWindowResponse::Deny)
    }

    fn make(self: &Arc<Self>, app: &AppHandle) -> tauri::Result<WebviewWindow> {
        let window = self
            .page(app, WINDOW, "index.html")
            .title(NAME)
            .inner_size(1120.0, 760.0)
            .min_inner_size(560.0, 440.0)
            .center()
            .prevent_overflow()
            .build()?;
        paint(&window);
        self.place(&window);
        window.on_window_event({
            let (me, app, window) = (self.clone(), app.clone(), window.clone());
            move |event| me.happened(&app, &window, event)
        });
        Ok(window)
    }

    /// Puts the window where it was the last time, if that place is still on a screen.
    fn place(&self, window: &WebviewWindow) {
        let Some(frame) = self.kept.lock().unwrap().frame else { return };
        let screens: Vec<Area> = window
            .available_monitors()
            .unwrap_or_default()
            .iter()
            .map(|m| m.work_area())
            .map(|a| Area { x: a.position.x, y: a.position.y, width: a.size.width, height: a.size.height })
            .collect();
        if !frame.is_within_reach(&screens) {
            return;
        }
        // Twice, because a window that arrives on a screen that is enlarged differently is given another size.
        for _ in 0..2 {
            let _ = window.set_position(PhysicalPosition::new(frame.x, frame.y));
            let _ = window.set_size(PhysicalSize::new(frame.width, frame.height));
        }
        if frame.full {
            let _ = window.maximize();
        }
    }

    fn keep_frame(&self, window: &WebviewWindow) {
        if window.is_minimized().unwrap_or(true) || !window.is_visible().unwrap_or(false) {
            return;
        }
        if window.is_maximized().unwrap_or(false) {
            return self.keep(|k| {
                if let Some(frame) = &mut k.frame {
                    frame.full = true;
                }
            });
        }
        if let (Ok(at), Ok(size)) = (window.outer_position(), window.inner_size()) {
            self.keep(|k| {
                k.frame = Some(Frame { x: at.x, y: at.y, width: size.width, height: size.height, full: false })
            });
        }
    }

    fn happened(&self, app: &AppHandle, window: &WebviewWindow, event: &WindowEvent) {
        let say = |event: Value| drop(window.emit("kaeru", event));
        match event {
            WindowEvent::DragDrop(DragDropEvent::Enter { .. }) => say(json!({ "event": "over", "on": true })),
            WindowEvent::DragDrop(DragDropEvent::Leave) => say(json!({ "event": "over", "on": false })),
            WindowEvent::DragDrop(DragDropEvent::Drop { paths, .. }) => say(json!({ "event": "drop", "paths": paths })),
            WindowEvent::ThemeChanged(_) => paint(window),
            WindowEvent::Focused(false) => self.keep_frame(window),
            WindowEvent::CloseRequested { .. } => {
                self.keep_frame(window);
                if !self.kept.lock().unwrap().told {
                    self.keep(|k| k.told = true);
                    tray::say(app, "Kaeru stays beside the clock", "Copies go on. Right-click the frog to quit.");
                }
            }
            _ => {}
        }
    }
}

/// Shows the window, and makes it if there is none. From any thread.
pub fn bring(app: &AppHandle) {
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        let shell = app.state::<Arc<Shell>>().inner().clone();
        let window = match app.get_webview_window(WINDOW) {
            Some(window) => window,
            None => match shell.make(&app) {
                Ok(window) => window,
                Err(e) => return tell(&format!("The window could not be opened: {e}")),
            },
        };
        let _ = window.show();
        if window.is_minimized().unwrap_or(false) {
            let _ = window.unminimize();
        }
        let _ = window.set_focus();
    });
}

/// Something was chosen in the menu of the frog.
pub fn chosen(app: &AppHandle, what: &str) {
    let shell = app.state::<Arc<Shell>>().inner().clone();
    let each = |what: &'static str, ids: Vec<i64>| {
        let link = app.state::<Arc<crate::Link>>().inner().clone();
        tauri::async_runtime::spawn(async move {
            let Ok(client) = link.client().await else { return };
            for id in ids {
                let _ = client.call(what, json!({ "id": id })).await;
            }
        });
    };
    match what {
        "open" => bring(app),
        "pause" => each(
            "pause",
            shell.ids(|s| matches!(s, "queued" | "scanning" | "running" | "waiting_device" | "waiting_space")),
        ),
        "resume" => each("resume", shell.ids(|s| s == "paused")),
        "quit" => {
            shell.with_service.store(true, Ordering::SeqCst);
            shell.ending.store(true, Ordering::SeqCst);
            if let Some(window) = app.get_webview_window(WINDOW) {
                shell.keep_frame(&window);
            }
            app.exit(0);
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_what_is_new_is_worth_a_message() {
        let brief = |state: &str| Brief::of(&json!({ "state": state, "names": ["a", "b"], "target": "E:\\back up" }));
        let (runs, done) = (brief("running"), brief("completed"));
        assert_eq!(news(Some(&runs), &done), Some(("Everything is there", "a and 1 more to back up".into())));
        assert_eq!(news(Some(&done), &done), None);
        assert_eq!(news(None, &done), None);
        assert_eq!(news(Some(&runs), &brief("paused")), None, "the user did that");
        assert!(news(Some(&runs), &brief("waiting_answer")).is_some());
    }

    #[test]
    fn one_far_away_is_behind_only_after_some_tries() {
        let f = |vain: u32, done: Value, works: bool| json!({ "name": "Mine", "done": done, "vain": vain, "problem": "no line", "work": if works { json!({}) } else { Value::Null } });
        let mut before = None;
        let mut say = |f: Value| {
            let (now, news) = far_told(before, &f);
            before = Some(now);
            news.map(|n| n.0)
        };
        assert_eq!((say(f(0, Value::Null, true)), say(f(1, Value::Null, false))), (None, None));
        assert_eq!(say(f(0, json!(5), false)), Some("The first offsite backup is done"));
        assert_eq!(
            (say(f(2, json!(5), false)), say(f(3, json!(5), false))),
            (None, Some("An offsite backup is behind"))
        );
        assert_eq!((say(f(3, json!(5), true)), say(f(4, json!(5), false))), (None, None));
    }

    #[test]
    fn a_backup_says_only_what_changes() {
        let b = |state: &str, problem: &str, done: Value| json!({ "id": 1, "name": "Mine", "done": done, "problem": problem, "job": if state.is_empty() { Value::Null } else { json!({ "state": state, "reason": "" }) } });
        let mut before = None;
        let mut say = |b: Value| {
            let (now, news) = told(before, &b);
            before = Some(now);
            news.map(|n| n.0)
        };
        assert_eq!(say(b("queued", "", Value::Null)), None);
        assert_eq!(say(b("running", "", Value::Null)), None);
        assert_eq!(say(b("", "", json!(5))), Some("The first backup is done"));
        assert_eq!(say(b("running", "", json!(5))), None);
        assert_eq!(say(b("problems", "", json!(6))), Some("A backup needs a look"));
        // The same trouble every hour is said once.
        assert_eq!((say(b("running", "", json!(6))), say(b("problems", "", json!(7)))), (None, None));
        assert_eq!(
            (say(b("", "", json!(8))), say(b("failed", "E: is full", json!(8)))),
            (None, Some("A backup needs a look"))
        );
        let run =
            |state: &str| Brief::of(&json!({ "state": state, "work": "backup", "names": ["a"], "target": "E:\\b" }));
        assert_eq!(news(Some(&run("running")), &run("completed")), None);
        assert_eq!(news(Some(&run("running")), &run("waiting_space")).unwrap().1, "Backup of a to b");
        let check = json!({ "what": "backup", "folder": r"E:\Mine", "date": "2026-12-29 14.30", "state": "done", "counts": { "match": 3 } });
        assert_eq!(verdict(&check), Some(("The backup is as it was written", "Mine of 2026-12-29 14.30".into())));
    }

    #[test]
    fn other_computers_are_quiet() {
        let begin = Instant::now();
        let view = |offers: Value, state: &str, same: Value| json!({ "offers": offers, "shares": [{ "id": 1, "label": "Work", "state": state, "same": same }] });
        let offer = || json!([{ "device": 2, "folder": "ab", "name": "Laptop", "label": "Music" }]);
        let mut before = None;
        let mut hear = |v: Value, minutes: u64| {
            let (now, news) = Others::hear(before.take(), &v, begin + Duration::from_secs(minutes * 60));
            before = Some(now);
            news.into_iter().map(|n| n.0).collect::<Vec<_>>()
        };
        let none: [&str; 0] = [];
        assert_eq!(hear(view(json!([]), "busy", Value::Null), 0), none);
        assert_eq!(hear(view(json!([]), "same", json!(5)), 1), ["The folders are the same"]);
        assert_eq!(hear(view(offer(), "same", json!(6)), 1), ["A folder is offered to you"]);
        assert_eq!(hear(view(offer(), "trouble", json!(6)), 2), none);
        assert_eq!(hear(view(offer(), "same", json!(7)), 9), none, "it was open somewhere, and that is over");
        assert_eq!(hear(view(offer(), "trouble", json!(7)), 20), none);
        assert_eq!(hear(view(offer(), "trouble", json!(7)), 31), ["A folder is not in step"]);
        assert_eq!(hear(view(offer(), "trouble", json!(7)), 60), none, "once is enough");
        let sent = |out: bool, stage: &str, clips: Value| json!({ "clips": clips, "parcels": [{ "id": 3, "out": out, "name": "Laptop", "label": "Trip", "stage": stage }] });
        let copied = |id: i64| json!([{ "id": id, "device": 2, "name": "Laptop", "kind": "text" }]);
        assert_eq!(hear(sent(false, "asked", json!([])), 61), ["Something was sent to you"]);
        assert_eq!(hear(sent(false, "going", json!([])), 62), none);
        assert_eq!(hear(sent(false, "done", copied(1)), 63), ["It is here", "For your clipboard"]);
        assert_eq!(hear(sent(false, "done", copied(2)), 64), none, "something is waiting already");
        assert_eq!(hear(sent(true, "asked", json!([])), 65), none);
        assert_eq!(hear(sent(true, "refused", copied(3)), 66), ["It was not taken", "For your clipboard"]);
        // What was there already when Kaeru began is no news.
        assert!(Others::hear(None, &view(offer(), "same", json!(7)), begin).1.is_empty());
    }

    #[test]
    fn a_check_is_only_worth_a_message_when_it_is_over() {
        let check =
            |state: &str, counts: Value| json!({ "state": state, "files": [r"E:\a\film.mkv"], "counts": counts });
        assert_eq!(verdict(&check("running", json!({}))), None);
        assert_eq!(verdict(&check("done", json!({ "match": 1 }))), Some(("It matches", "film.mkv".into())));
        assert_eq!(
            verdict(&check("done", json!({ "match": 1, "wrong": 1 }))).unwrap().0,
            "Something is not as it should be"
        );
        let two = json!({ "state": "done", "first": r"E:\a", "second": r"F:\", "counts": { "same": 3 } });
        assert_eq!(verdict(&two), Some(("The folders are the same", r"a and F:\".into())));
        let twins = json!({ "what": "twins", "state": "done", "places": [r"E:\a"], "twins": { "bytes": 3u64 << 30 }});
        assert_eq!(verdict(&twins), Some(("Kaeru has found duplicates", "They take 3.0 GB.".into())));
    }
}
