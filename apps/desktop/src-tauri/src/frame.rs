//! Where the window stands on the screen, and whether it can still stand there.

use serde::{Deserialize, Serialize};

/// In pixels of the screen, as they are, because two screens can be enlarged differently. On a Mac in points.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
pub struct Frame {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
    /// It fills the screen. The other numbers then say where it goes back to.
    pub full: bool,
}

/// The part of a screen that windows can use.
#[derive(Debug, Clone, Copy)]
pub struct Area {
    pub x: i32,
    pub y: i32,
    pub width: u32,
    pub height: u32,
}

/// So much of the title bar has to be on a screen, or nobody could take hold of the window.
const GRIP: (i64, i64) = (160, 32);

impl Frame {
    /// A screen may have been unplugged, or have become smaller, since the window was last open.
    pub fn is_within_reach(&self, screens: &[Area]) -> bool {
        let sensible = self.width >= 200 && self.height >= 150 && self.width <= 40_000 && self.height <= 40_000;
        sensible
            && screens.iter().any(|s| {
                let (left, right) = (i64::from(self.x), i64::from(self.x) + i64::from(self.width));
                let (from, to) = (i64::from(s.x), i64::from(s.x) + i64::from(s.width));
                let top = i64::from(self.y);
                let (above, below) = (i64::from(s.y), i64::from(s.y) + i64::from(s.height));
                right.min(to) - left.max(from) >= GRIP.0 && top >= above - 8 && top + GRIP.1 <= below
            })
    }
}

/// A screen: all of it, the part that windows can use, and how much it is enlarged.
pub type Screen = (Area, Area, f64);

/// Where a small window of this size goes that belongs to the mouse: beside it, and as a whole on its screen.
pub fn beside(mouse: (i32, i32), size: (f64, f64), screens: impl Iterator<Item = Screen>) -> Option<(i32, i32)> {
    let far = |v: i32, from: i32, long: u32| {
        let last = i64::from(from) + i64::from(long) - 1;
        (i64::from(from) - i64::from(v)).max(i64::from(v) - last).max(0)
    };
    let (_, room, by) =
        screens.min_by_key(|(all, ..)| far(mouse.0, all.x, all.width) + far(mouse.1, all.y, all.height))?;
    let inside = |v: i32, from: i32, long: u32, needs: f64| {
        let most = i64::from(from) + i64::from(long) - (needs * by) as i64 - (12.0 * by) as i64;
        i64::from(v).min(most).max(i64::from(from)) as i32
    };
    let gap = (12.0 * by) as i32;
    Some((
        inside(mouse.0.saturating_add(gap), room.x, room.width, size.0),
        inside(mouse.1.saturating_add(gap), room.y, room.height, size.1),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_small_window_stays_on_the_screen_of_the_mouse() {
        // Below each there is a taskbar.
        let screen = |x, width, height, bar, by| {
            (Area { x, y: 0, width, height }, Area { x, y: 0, width, height: height - bar }, by)
        };
        let (one, two) = (screen(0, 1920, 1080, 40, 1.0), screen(1920, 3840, 2160, 60, 1.5));
        let at = |x, y| beside((x, y), (400.0, 500.0), [one, two].into_iter()).unwrap();
        assert_eq!(at(100, 100), (112, 112));
        assert_eq!(at(1900, 1070), (1920 - 412, 1040 - 512), "also from the taskbar below");
        assert_eq!(at(1930, 50), (1948, 68));
        assert_eq!(at(5700, 2000), (5760 - 618, 2100 - 768));
        assert_eq!(beside((5, 5), (400.0, 500.0), std::iter::empty()), None);
    }

    #[test]
    fn a_window_comes_back_only_where_somebody_can_reach_it() {
        let screens =
            [Area { x: 0, y: 0, width: 3840, height: 2100 }, Area { x: -1920, y: 300, width: 1920, height: 1040 }];
        let at = |x, y| Frame { x, y, width: 1400, height: 900, full: false };
        for (frame, fine) in [
            (at(100, 80), true),
            (at(-1700, 320), true),
            // Half of it hangs over the edge, but its title bar can be reached.
            (at(3600, 500), true),
            (at(3800, 500), false),
            (at(5000, 100), false),
            (at(100, -400), false),
            (at(100, 2090), false),
            (at(-1700, 100), false),
            (Frame { width: 3, ..at(100, 100) }, false),
        ] {
            assert_eq!(frame.is_within_reach(&screens), fine, "{frame:?}");
        }
        assert!(!at(100, 100).is_within_reach(&[]));
        assert!(
            !Frame { x: i32::MIN, y: i32::MAX, width: u32::MAX, height: u32::MAX, full: true }
                .is_within_reach(&screens)
        );
    }
}
