//! Which dates of a backup stay: many of the last days, fewer of older ones.

use platform::Local;
use serde::{Deserialize, Serialize};

/// The latest ones always stay. Of so many hours, days, weeks and months the last date is kept. Only those count in which there was a backup, so a
/// computer that was off for a while loses nothing. None: all of them, however old.
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct Keep {
    pub latest: u32,
    pub hours: Option<u32>,
    pub days: Option<u32>,
    pub weeks: Option<u32>,
    pub months: Option<u32>,
}

impl Default for Keep {
    fn default() -> Self {
        Keep { latest: 10, hours: Some(24), days: Some(30), weeks: Some(52), months: None }
    }
}

impl Keep {
    /// For each date, the newest first, whether it stays. The newest one always does.
    pub fn stays(&self, dates: &[Local]) -> Vec<bool> {
        let mut out: Vec<bool> = (0..dates.len()).map(|i| i < self.latest.max(1) as usize).collect();
        // The 1st of March of the year 0 was a Wednesday. So a week begins on a Monday.
        let rules: [(Option<u32>, fn(&Local) -> u32); 4] = [
            (self.hours, |t| t.days() * 24 + t.hour),
            (self.days, Local::days),
            (self.weeks, |t| (t.days() + 2) / 7),
            (self.months, |t| t.year * 12 + t.month),
        ];
        for (most, of) in rules {
            let (mut last, mut count) = (None, 0);
            for (date, stays) in dates.iter().zip(&mut out) {
                let now = Some(of(date));
                if now == last {
                    continue;
                }
                (last, count) = (now, count + 1);
                if most.is_some_and(|m| count > m) {
                    break;
                }
                *stays = true;
            }
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(year: u32, month: u32, day: u32, hour: u32, minute: u32) -> Local {
        Local { year, month, day, hour, minute, second: 0 }
    }

    #[test]
    fn weeks_begin_on_a_monday() {
        let week = |t: Local| (t.days() + 2) / 7;
        // The 28th of December 2026 is a Monday.
        assert_eq!(week(at(2026, 12, 28, 0, 0)), week(at(2027, 1, 3, 23, 0)));
        assert_ne!(week(at(2026, 12, 27, 23, 0)), week(at(2026, 12, 28, 0, 0)));
    }

    #[test]
    fn many_of_today_and_few_of_long_ago() {
        // Every half hour for 100 days, the newest first.
        let mut dates = Vec::new();
        for half in 0..100 * 48u32 {
            let minutes = 23 * 60 + 30 + 100 * 1440 - half * 30;
            let (days_ago, of_day) = (100 - minutes / 1440, minutes % 1440);
            // Only the number of the day matters here, so one very long month will do.
            dates.push(at(2026, 1, 200 - days_ago, of_day / 60, of_day % 60));
        }
        let keep = Keep { latest: 1, ..Keep::default() };
        let stays = keep.stays(&dates);
        let kept: Vec<&Local> = dates.iter().zip(&stays).filter(|(_, s)| **s).map(|(d, _)| d).collect();
        assert_eq!(kept[0], &dates[0]);
        assert!(kept[..24].iter().all(|d| d.minute == 30), "the last one of each hour");
        // 24 hours, 29 more days, and the weeks before them.
        assert_eq!(kept.iter().filter(|d| d.day == 200).count(), 24);
        assert_eq!(kept.iter().filter(|d| d.day < 200 && d.day > 170).count(), 29);
        let older = kept.iter().filter(|d| d.day <= 170).count();
        assert!((10..=12).contains(&older), "{older} weeks");
    }

    #[test]
    fn what_is_kept_does_not_depend_on_how_often_it_is_asked() {
        let dates: Vec<Local> = (0..200).map(|i| at(2026, 12 - i / 28, 28 - i % 28, 12, 0)).collect();
        let keep = Keep { latest: 1, hours: Some(2), days: Some(5), weeks: Some(4), months: Some(3) };
        let once: Vec<Local> = dates.iter().zip(keep.stays(&dates)).filter(|(_, s)| *s).map(|(d, _)| *d).collect();
        assert!(keep.stays(&once).iter().all(|s| *s), "nothing more goes the second time");
        assert!(once.len() < 14 && once.len() > 6, "{}", once.len());
        // Nothing but the newest.
        let none = Keep { latest: 0, hours: Some(0), days: Some(0), weeks: Some(0), months: Some(0) };
        assert_eq!(none.stays(&dates).iter().filter(|s| **s).count(), 1);
        assert_eq!(Keep { latest: 7, ..none.clone() }.stays(&dates).iter().filter(|s| **s).count(), 7);
        assert!(Keep { months: None, ..none }.stays(&dates[..3])[0]);
    }
}
