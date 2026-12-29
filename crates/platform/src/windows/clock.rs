//! What the clock on the wall says.

use crate::Local;
use std::mem::zeroed;
use std::ptr::null;
use windows_sys::Win32::Foundation::{FILETIME, SYSTEMTIME};
use windows_sys::Win32::System::Time::{FileTimeToSystemTime, SystemTimeToTzSpecificLocalTime};

/// Milliseconds since 1970 as people here read them, with the summer time of that day.
pub fn local(ms: i64) -> Local {
    let ticks = (ms.max(0) as u64 + 11_644_473_600_000) * 10_000;
    let time = FILETIME { dwLowDateTime: ticks as u32, dwHighDateTime: (ticks >> 32) as u32 };
    // SAFETY: zeros are a valid beginning for these structures, and all three live as long as the calls.
    let t = unsafe {
        let (mut world, mut here): (SYSTEMTIME, SYSTEMTIME) = (zeroed(), zeroed());
        FileTimeToSystemTime(&time, &mut world);
        if SystemTimeToTzSpecificLocalTime(null(), &world, &mut here) != 0 { here } else { world }
    };
    Local {
        year: u32::from(t.wYear),
        month: u32::from(t.wMonth),
        day: u32::from(t.wDay),
        hour: u32::from(t.wHour),
        minute: u32::from(t.wMinute),
        second: u32::from(t.wSecond),
    }
}

/// How this computer calls itself.
pub fn computer() -> String {
    std::env::var("COMPUTERNAME").unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_clock_here_is_never_more_than_a_day_away() {
        // The 29th of December 2026, 00:30 in London.
        let t = local(1_798_504_200_000);
        assert_eq!((t.year, t.month), (2026, 12));
        assert!((28..=29).contains(&t.day) && t.minute.is_multiple_of(15) && t.second == 0, "{t:?}");
        assert_eq!(local(1_798_504_200_000 + 86_400_000).days() - t.days(), 1);
    }
}
