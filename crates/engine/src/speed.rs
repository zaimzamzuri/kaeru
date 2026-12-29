//! How fast it goes: right now, on average, and as a line over the whole time.

use std::collections::VecDeque;
use std::time::{Duration, Instant};

/// "Right now" is this long.
const WINDOW: Duration = Duration::from_secs(6);
/// The line has at most this many points. Then two become one.
const POINTS: usize = 240;

/// "3.4 GB", as Windows counts.
pub fn size(bytes: u64) -> String {
    const NAMES: [&str; 5] = ["B", "KB", "MB", "GB", "TB"];
    let mut value = bytes as f64;
    let mut name = 0;
    while value >= 999.5 && name < NAMES.len() - 1 {
        value /= 1024.0;
        name += 1;
    }
    if name == 0 || value >= 99.5 {
        format!("{value:.0} {}", NAMES[name])
    } else {
        format!("{value:.1} {}", NAMES[name])
    }
}

pub struct Speed {
    began: Instant,
    /// Milliseconds and bytes from before this run.
    before: i64,
    seen: VecDeque<(Instant, u64)>,
    line: Vec<u32>,
    step: u32,
    last_point: (Instant, u64),
}

impl Speed {
    pub fn new(before: i64, line: Vec<u32>) -> Speed {
        let now = Instant::now();
        // The step of an old line follows from how long it took to draw it.
        let step = if line.is_empty() { 1 } else { ((before / 1000) as u32 / line.len() as u32).max(1) };
        Speed { began: now, before, seen: VecDeque::from([(now, 0)]), line, step, last_point: (now, 0) }
    }

    /// `written`: all bytes since the beginning of this run.
    pub fn look(&mut self, written: u64) {
        let now = Instant::now();
        self.seen.push_back((now, written));
        while self.seen.len() > 2 && now - self.seen[1].0 > WINDOW {
            self.seen.pop_front();
        }
        let since = now - self.last_point.0;
        if since >= Duration::from_secs(u64::from(self.step)) {
            let kilobytes = (written - self.last_point.1) as f64 / 1024.0 / since.as_secs_f64();
            self.line.push(kilobytes as u32);
            self.last_point = (now, written);
            if self.line.len() >= POINTS {
                self.line = self
                    .line
                    .chunks(2)
                    .map(|c| (c.iter().map(|v| u64::from(*v)).sum::<u64>() / c.len() as u64) as u32)
                    .collect();
                self.step *= 2;
            }
        }
    }

    /// Bytes in a second, over the last few.
    pub fn now(&self) -> u64 {
        let (Some(first), Some(last)) = (self.seen.front(), self.seen.back()) else { return 0 };
        let time = (last.0 - first.0).as_secs_f64();
        if time < 0.2 { 0 } else { ((last.1 - first.1) as f64 / time) as u64 }
    }

    /// Milliseconds at work, also those of earlier runs.
    pub fn active(&self) -> i64 {
        self.before + self.began.elapsed().as_millis() as i64
    }

    pub fn line(&self) -> &[u32] {
        &self.line
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_long_line_becomes_a_coarser_one() {
        let mut speed = Speed::new(0, Vec::new());
        for i in 1..=600u64 {
            speed.last_point.0 = Instant::now() - Duration::from_secs(u64::from(speed.step));
            speed.last_point.1 = 0;
            speed.look(i * 1024 * 1024);
        }
        assert!(speed.line().len() < POINTS && speed.step >= 4, "{} points of {} s", speed.line().len(), speed.step);
    }
}
