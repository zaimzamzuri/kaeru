//! The small list of what was copied. Its keys open it over any program, and the keyboard goes back there afterwards.

use crate::NAME;
use crate::frame::{Area, beside};
use crate::shell::{self, Shell};
use serde_json::{Value, json};
use std::sync::atomic::{AtomicIsize, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::{AppHandle, Emitter, Manager, PhysicalPosition, PhysicalSize, WebviewWindow, WindowEvent};

const WINDOW: &str = "quick";
const SIZE: (f64, f64) = (420.0, 540.0);
/// It stays ready for so long after it was used, because making it takes a moment.
const READY: Duration = Duration::from_secs(600);

#[derive(Default)]
struct Shortcut {
    wanted: String,
    keys: Option<platform::Keys>,
    wrong: Option<String>,
}

#[derive(Default)]
pub struct Quick {
    shortcut: Mutex<Shortcut>,
    /// The window that was in front before.
    before: AtomicIsize,
    /// Counts how often it was opened or closed.
    turn: AtomicU64,
}

impl Quick {
    /// Hears the keys from the settings, and no others.
    pub fn follow(&self, app: &AppHandle, settings: &Value) {
        let clips = &settings["clipboard"];
        let wanted = if clips["on"] == true { clips["keys"].as_str().unwrap_or_default().trim() } else { "" };
        let mut now = self.shortcut.lock().unwrap();
        if now.wanted != wanted {
            // The old ones first, or they would be in the way of the same ones in another order.
            *now = Shortcut { wanted: wanted.into(), ..Shortcut::default() };
            if !wanted.is_empty() {
                let app = app.clone();
                match platform::Keys::start(wanted, move || turn(&app)) {
                    Ok(keys) => now.keys = Some(keys),
                    Err(e) => now.wrong = Some(e.to_string()),
                }
            }
            let _ = app.emit("kaeru", json!({ "event": "keys", "wrong": now.wrong }));
        }
        drop(now);
        if clips["on"] != true {
            remove(app);
        }
    }

    /// Why its keys do not work, if they do not.
    pub fn wrong(&self) -> Option<String> {
        self.shortcut.lock().unwrap().wrong.clone()
    }
}

fn quick(app: &AppHandle) -> Arc<Quick> {
    app.state::<Arc<Quick>>().inner().clone()
}

fn remove(app: &AppHandle) {
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        if let Some(window) = app.get_webview_window(WINDOW) {
            let _ = window.destroy();
        }
    });
}

/// The keys were pressed: it opens, or closes if it is open.
fn turn(app: &AppHandle) {
    let (app, before) = (app.clone(), platform::front());
    let _ = app.clone().run_on_main_thread(move || {
        let found = app.get_webview_window(WINDOW);
        if found.as_ref().is_some_and(|w| w.is_visible().unwrap_or(false)) {
            return close(&app, true);
        }
        let me = quick(&app);
        me.turn.fetch_add(1, Ordering::SeqCst);
        me.before.store(before, Ordering::SeqCst);
        let window = match found.map_or_else(|| make(&app), Ok) {
            Ok(window) => window,
            Err(e) => return shell::tell(&format!("The list could not be opened: {e}")),
        };
        place(&app, &window);
        let _ = window.emit_to(WINDOW, "kaeru", json!({ "event": "quick" }));
        let _ = window.show();
        let _ = window.set_focus();
    });
}

/// Puts it away. `back`: the window that was in front before gets the keyboard again.
pub fn close(app: &AppHandle, back: bool) {
    let Some(window) = app.get_webview_window(WINDOW) else { return };
    let me = quick(app);
    let turn = me.turn.fetch_add(1, Ordering::SeqCst) + 1;
    let _ = window.hide();
    if back {
        platform::to_front(me.before.load(Ordering::SeqCst));
    }
    let app = app.clone();
    tauri::async_runtime::spawn(async move {
        tokio::time::sleep(READY).await;
        if quick(&app).turn.load(Ordering::SeqCst) == turn {
            remove(&app);
        }
    });
}

fn make(app: &AppHandle) -> tauri::Result<WebviewWindow> {
    let window = app
        .state::<Arc<Shell>>()
        .page(app, WINDOW, "index.html#quick")
        .title(format!("{NAME}: clipboard"))
        .inner_size(SIZE.0, SIZE.1)
        .resizable(false)
        .decorations(false)
        .always_on_top(true)
        .skip_taskbar(true)
        .build()?;
    shell::paint(&window);
    window.on_window_event({
        let (app, window) = (app.clone(), window.clone());
        move |event| match event {
            WindowEvent::ThemeChanged(_) => shell::paint(&window),
            WindowEvent::Focused(false) => leave(&app, &window),
            _ => {}
        }
    });
    Ok(window)
}

/// The keyboard went somewhere else. That is also said when only the page inside gets it, and for a moment Windows may not know
/// who has it. So it is put away only when another window really is in front.
fn leave(app: &AppHandle, window: &WebviewWindow) {
    let (app, Ok(ours)) = (app.clone(), window.hwnd().map(|w| w.0 as isize)) else { return };
    let turn = quick(&app).turn.load(Ordering::SeqCst);
    tauri::async_runtime::spawn(async move {
        for _ in 0..10 {
            tokio::time::sleep(Duration::from_millis(100)).await;
            let front = platform::front();
            if front == ours || quick(&app).turn.load(Ordering::SeqCst) != turn {
                return;
            }
            if front != 0 {
                let _ = app.clone().run_on_main_thread(move || close(&app, false));
                return;
            }
        }
    });
}

/// Near the mouse, and as a whole on the same screen.
fn place(app: &AppHandle, window: &WebviewWindow) {
    let screens = window.available_monitors().unwrap_or_default();
    let areas = screens.iter().map(|m| {
        let area = |at: PhysicalPosition<i32>, size: PhysicalSize<u32>| Area {
            x: at.x,
            y: at.y,
            width: size.width,
            height: size.height,
        };
        let work = m.work_area();
        (area(*m.position(), *m.size()), area(work.position, work.size), m.scale_factor())
    });
    let Ok(mouse) = app.cursor_position() else { return };
    if let Some((x, y)) = beside((mouse.x as i32, mouse.y as i32), SIZE, areas) {
        // Twice, because it grows or shrinks when it arrives on a screen that is enlarged differently.
        for _ in 0..2 {
            let _ = window.set_position(PhysicalPosition::new(x, y));
        }
    }
}
