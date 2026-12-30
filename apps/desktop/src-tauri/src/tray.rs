//! The frog beside the clock: green while all is well, with a bar while it copies, with a dot when it needs somebody, and grey
//! when everything rests.

use crate::NAME;
use crate::shell::{Brief, bring};
use engine::run::size;
use std::sync::Mutex;
use tauri::image::Image;
use tauri::menu::{MenuBuilder, MenuItemBuilder};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Manager};

const ICON: &str = "frog";
/// The green frog in these sizes, one after the other, and then the grey one. Made by kaeru-testbox/icons.mjs from art/.
const PICTURES: &[u8] = include_bytes!("../icons/tray.bin");
const SIZES: [usize; 6] = [16, 20, 24, 32, 40, 48];

#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    grey: bool,
    /// From 0 to 100.
    bar: Option<u8>,
    dot: bool,
    text: String,
}

impl Look {
    pub fn of<'a>(jobs: impl Iterator<Item = &'a Brief>) -> Look {
        let (mut works, mut asks, mut rests) = (Vec::new(), Vec::new(), 0);
        for job in jobs {
            match job.state.as_str() {
                "scanning" | "running" | "stopping" | "queued" => works.push(job),
                "waiting_answer" | "waiting_device" | "waiting_space" => asks.push(job),
                "paused" => rests += 1,
                _ => {}
            }
        }
        let (all, settled): (u64, u64) = (works.iter().map(|j| j.all).sum(), works.iter().map(|j| j.settled).sum());
        let bar = (!works.is_empty()).then(|| (settled * 100).checked_div(all).unwrap_or(0).min(100) as u8);
        let speed: u64 = works.iter().map(|j| j.speed).sum();
        let mut lines = vec![NAME.to_string()];
        if let Some(bar) = bar {
            let one = if works.len() == 1 { works[0].name.clone() } else { format!("{} copies", works.len()) };
            let speed = if speed > 0 { format!(", {}/s", size(speed)) } else { String::new() };
            lines.push(format!("{bar} %{speed}: {one}"));
        }
        match asks.as_slice() {
            [] => {}
            [one] if one.state == "waiting_answer" => lines.push(format!("Needs your answer: {}", one.name)),
            [one] => lines.push(format!("Waits: {}", one.name)),
            more => lines.push(format!("{} copies wait", more.len())),
        }
        if rests > 0 {
            lines.push(if rests == 1 { "1 is paused".into() } else { format!("{rests} are paused") });
        }
        // Windows shows 127 letters.
        let text: String = lines.join("\n").chars().take(120).collect();
        Look { grey: bar.is_none() && asks.is_empty() && rests > 0, bar, dot: !asks.is_empty(), text }
    }

    /// Four bytes for each dot.
    fn draw(&self, wide: usize) -> Vec<u8> {
        let all: usize = SIZES.iter().map(|s| s * s * 4).sum();
        let before: usize = SIZES.iter().take_while(|s| **s != wide).map(|s| s * s * 4).sum();
        let from = before + if self.grey { all } else { 0 };
        let mut out = PICTURES[from..from + wide * wide * 4].to_vec();
        let mut paint = |x: usize, y: usize, colour: [u8; 3]| {
            let at = (y * wide + x) * 4;
            out[at..at + 4].copy_from_slice(&[colour[0], colour[1], colour[2], 255]);
        };
        if let Some(bar) = self.bar {
            // Black with white in it, so that it is seen on every taskbar.
            let high = wide / 5;
            let edge = (wide / 16).max(1);
            let full = (wide - 2 * edge) * usize::from(bar) / 100;
            for y in wide - high - edge..wide {
                for x in 0..wide {
                    let inside = y >= wide - high && y < wide - edge && x >= edge && x < edge + full;
                    paint(x, y, if inside { [255, 255, 255] } else { [16, 19, 17] });
                }
            }
        }
        if self.dot {
            let round = wide as f32 * 0.24;
            let (cx, cy) = (wide as f32 - round - 0.5, round - 0.5);
            for y in 0..wide {
                for x in 0..wide {
                    let far = ((x as f32 - cx).powi(2) + (y as f32 - cy).powi(2)).sqrt();
                    if far <= round * 0.72 {
                        paint(x, y, [255, 176, 32]);
                    } else if far <= round {
                        paint(x, y, [16, 19, 17]);
                    }
                }
            }
        }
        out
    }
}

/// What is shown now, so that nothing is drawn again that looks the same.
#[derive(Default)]
struct Shown(Mutex<Option<Look>>);

fn picture(look: &Look) -> Image<'static> {
    let wanted = platform::small_icon();
    let wide = SIZES.into_iter().find(|s| *s >= wanted).unwrap_or(48);
    Image::new_owned(look.draw(wide), wide as u32, wide as u32)
}

pub fn make(app: &AppHandle) -> tauri::Result<()> {
    app.manage(Shown::default());
    let item = |id: &str, text: &str| MenuItemBuilder::with_id(id, text).build(app);
    let menu = MenuBuilder::new(app)
        .item(&item("open", "Open Kaeru")?)
        .separator()
        .item(&item("pause", "Pause everything")?)
        .item(&item("resume", "Go on with everything")?)
        .separator()
        .item(&item("quit", "Quit. Copies go on the next time")?)
        .build()?;
    let look = Look::of(std::iter::empty());
    TrayIconBuilder::with_id(ICON)
        .icon(picture(&look))
        .tooltip(&look.text)
        .menu(&menu)
        .show_menu_on_left_click(false)
        .on_tray_icon_event(|icon, event| {
            if let TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } = event {
                bring(icon.app_handle());
            }
        })
        .build(app)?;
    let again = app.clone();
    app.tray_by_id(ICON).map(|icon| {
        icon.with_inner_tray_icon(move |icon| {
            platform::hear_notices(icon.window_handle() as isize, move || bring(&again))
        })
    });
    Ok(())
}

pub fn show(app: &AppHandle, look: Look) {
    let app = app.clone();
    let _ = app.clone().run_on_main_thread(move || {
        let (Some(shown), Some(icon)) = (app.try_state::<Shown>(), app.tray_by_id(ICON)) else { return };
        let mut shown = shown.0.lock().unwrap();
        if shown.as_ref() == Some(&look) {
            return;
        }
        if shown.as_ref().is_none_or(|s| (s.grey, s.bar, s.dot) != (look.grey, look.bar, look.dot)) {
            let _ = icon.set_icon(Some(picture(&look)));
        }
        let _ = icon.set_tooltip(Some(&look.text));
        *shown = Some(look);
    });
}

/// A message of Windows beside the clock.
pub fn say(app: &AppHandle, title: &str, text: &str) {
    let (app, title, text) = (app.clone(), title.to_string(), text.to_string());
    let _ = app.clone().run_on_main_thread(move || {
        let Some(icon) = app.tray_by_id(ICON) else { return };
        let _ = icon.with_inner_tray_icon(move |icon| {
            platform::say_beside_the_clock(icon.window_handle() as isize, &title, &text)
        });
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn brief(state: &str, settled: u64) -> Brief {
        Brief {
            state: state.into(),
            work: "copy".into(),
            name: "x".into(),
            target: String::new(),
            all: 200,
            settled,
            speed: 0,
            left: None,
        }
    }

    #[test]
    fn the_frog_shows_how_things_are() {
        let look = |jobs: &[Brief]| Look::of(jobs.iter());
        let idle = look(&[brief("completed", 200)]);
        assert_eq!((idle.grey, idle.bar, idle.dot, idle.text.as_str()), (false, None, false, "Kaeru"));
        let works = look(&[brief("running", 50), brief("queued", 0), brief("paused", 100)]);
        assert_eq!((works.grey, works.bar, works.dot), (false, Some(12), false));
        assert!(works.text.contains("12 %") && works.text.contains("2 copies") && works.text.contains("1 is paused"));
        assert!(look(&[brief("paused", 1)]).grey && look(&[brief("waiting_answer", 1)]).dot);
        for wide in SIZES {
            let (plain, bar, dot) = (idle.draw(wide), works.draw(wide), look(&[brief("waiting_answer", 1)]).draw(wide));
            assert!(plain.len() == wide * wide * 4 && plain != bar && plain != dot);
            assert_eq!(&bar[bar.len() - 4..], [16, 19, 17, 255], "the edge of the bar");
        }
    }
}
