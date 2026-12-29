//! Jobs as text.

use serde_json::Value;

pub use engine::speed::size;

pub fn text(value: &Value) -> &str {
    value.as_str().unwrap_or_default()
}

fn number(value: &Value) -> u64 {
    value.as_u64().unwrap_or(0)
}

/// How wide the console is.
#[cfg(windows)]
pub fn width() -> usize {
    use windows_sys::Win32::System::Console::{
        CONSOLE_SCREEN_BUFFER_INFO, GetConsoleScreenBufferInfo, GetStdHandle, STD_OUTPUT_HANDLE,
    };
    let mut info = CONSOLE_SCREEN_BUFFER_INFO::default();
    // SAFETY: the structure is as large as it has to be, and without a console the call only says no.
    #[allow(unsafe_code)]
    let known = unsafe { GetConsoleScreenBufferInfo(GetStdHandle(STD_OUTPUT_HANDLE), &mut info) } != 0;
    if known { (info.srWindow.Right - info.srWindow.Left).max(20) as usize } else { 79 }
}

#[cfg(not(windows))]
pub fn width() -> usize {
    platform::columns().unwrap_or(79)
}

pub fn time(ms: i64) -> String {
    let s = (ms + 500) / 1000;
    match s {
        0..60 => format!("{s} s"),
        60..3600 => format!("{} min {:02} s", s / 60, s % 60),
        3600..86_400 => format!("{} h {:02} min", s / 3600, s % 3600 / 60),
        86_400..172_800 => format!("1 day {} h", s % 86_400 / 3600),
        _ => format!("{} days {} h", s / 86_400, s % 86_400 / 3600),
    }
}

fn names(job: &Value) -> String {
    let all: Vec<&str> = job["names"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
    match all.as_slice() {
        [] => String::new(),
        [one] => (*one).into(),
        [first, rest @ ..] => format!("{first} and {} more", rest.len()),
    }
}

pub fn state(job: &Value) -> &'static str {
    match text(&job["state"]) {
        "queued" => "waits for its turn",
        "scanning" => "looks at the files",
        "running" if job["now"]["phase"] == "arranging" => "puts the backup together",
        "running" if job["work"] == "backup" => "backs up",
        "running" if job["work"] == "restore" => "restores",
        "running" => "copies",
        "stopping" => "stops",
        "paused" => "paused",
        "waiting_device" => "waits for a drive",
        "waiting_space" => "waits for room",
        "waiting_answer" => "waits for an answer",
        "completed" => "done",
        "problems" => "done with problems",
        "cancelled" => "cancelled",
        _ => "failed",
    }
}

/// None as long as nobody knows how much there is.
fn percent(job: &Value) -> Option<u64> {
    let (all, settled) = (number(&job["tally"]["all"]["bytes"]), number(&job["settled"]));
    (job["scanned"] == true && all > 0).then(|| settled * 100 / all)
}

/// The moving line. It never becomes longer than the console, otherwise each step would leave a line behind.
pub fn progress(job: &Value, width: usize) -> String {
    let mut parts = vec![percent(job).map_or(state(job).to_string(), |p| format!("{p:>3} %"))];
    if job["scanned"] == true {
        parts.push(format!("{} of {}", size(number(&job["settled"])), size(number(&job["tally"]["all"]["bytes"]))));
    }
    if number(&job["speed"]) > 0 {
        parts.push(format!("{}/s", size(number(&job["speed"]))));
    }
    if let Some(left) = job["left"].as_i64() {
        parts.push(format!("{} left", time(left)));
    }
    match text(&job["now"]["phase"]) {
        "checking" => parts.push("checks the copy".into()),
        "arranging" => parts = vec![state(job).into()],
        _ => {}
    }
    if text(&job["state"]).starts_with("waiting") {
        parts = vec![state(job).into()];
    }
    let line = parts.join("   ");
    let room = width.saturating_sub(line.chars().count() + 3);
    let name = text(&job["now"]["name"]);
    let name: String = match name.chars().count() {
        long if long <= room => name.into(),
        // The end of a path says more than its beginning.
        long if room > 8 => format!("…{}", name.chars().skip(long + 1 - room).collect::<String>()),
        _ => String::new(),
    };
    let line: String = format!("{line}   {name}").chars().take(width).collect();
    format!("{line:<width$}")
}

pub fn job_line(job: &Value) -> String {
    let done = percent(job).map(|p| format!("{p} %")).unwrap_or_default();
    format!("{:>4}  {:<20} {done:>5}  {} → {}", job["id"], state(job), names(job), text(&job["target"]))
}

pub fn summary(job: &Value) -> String {
    let tally = &job["tally"];
    let mut out = format!("Job {}: {} → {}, {}.\n", job["id"], names(job), text(&job["target"]), state(job));
    let reason = text(&job["reason"]);
    if !reason.is_empty() {
        out += &format!("  {reason}\n");
    }
    let verb = match text(&job["work"]) {
        "move" => "moved",
        "restore" => "restored",
        "backup" => "backed up",
        _ => "copied",
    };
    for (name, what) in [
        ("done", verb),
        ("same", "were there already"),
        ("skipped", "left out"),
        ("question", "wait for an answer"),
        ("busy", "in use by other programs"),
        ("failed", "failed"),
        ("left", "left"),
    ] {
        let (files, bytes) = (number(&tally[name]["files"]), number(&tally[name]["bytes"]));
        if files > 0 {
            out += &format!("  {files} {} ({}) {what}\n", if files == 1 { "file" } else { "files" }, size(bytes));
        }
    }
    let active = job["active"].as_i64().unwrap_or(0);
    if active >= 1000 && number(&job["average"]) > 0 {
        out += &format!("  {} at {}/s\n", time(active), size(number(&job["average"])));
    }
    if number(&job["kept"]) > 0 {
        out += &format!("  {} did not have to be copied again\n", size(number(&job["kept"])));
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn the_moving_line_fits() {
        let job = json!({
            "scanned": true, "settled": 40u64 << 30, "speed": 512 << 20, "left": 117_000, "state": "running",
            "tally": { "all": { "bytes": 100u64 << 30 } }, "now": { "name": "models\\very long name of a model.gguf", "phase": "copying" },
        });
        for width in [20, 50, 60, 79, 200] {
            assert_eq!(progress(&job, width).chars().count(), width);
        }
        let line = progress(&job, 70);
        assert!(
            line.starts_with(" 40 %   40.0 GB of 100 GB   512 MB/s   1 min 57 s left   …")
                && line.trim_end().ends_with("gguf"),
            "{line}"
        );
        let times = [400, 3_725_000, 86_399_000, 86_400_000, 273_600_000].map(time);
        assert_eq!(times, ["0 s", "1 h 02 min", "23 h 59 min", "1 day 0 h", "3 days 4 h"]);
    }
}
