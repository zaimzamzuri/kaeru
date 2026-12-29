//! Who changed a file last. Each computer counts its own changes, and a version is all these counts together. So it is known
//! whether one version was made out of another, or both at the same time without knowing of each other.

use serde::{Deserialize, Serialize};

/// Sorted by computer.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Versions(Vec<(u64, u64)>);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Than {
    Same,
    Newer,
    Older,
    /// Neither knew of the other.
    Apart,
}

/// More computers than this never change one file.
const MOST: usize = 64;

impl Versions {
    /// What came from somebody else is only taken if it can be right.
    pub fn is_sound(&self) -> bool {
        self.0.len() <= MOST && self.0.windows(2).all(|w| w[0].0 < w[1].0) && self.0.iter().all(|(_, n)| *n > 0)
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }

    fn count(&self, who: u64) -> u64 {
        self.0.binary_search_by_key(&who, |(w, _)| *w).map_or(0, |at| self.0[at].1)
    }

    pub fn than(&self, other: &Versions) -> Than {
        let more = self.0.iter().any(|(who, n)| *n > other.count(*who));
        let less = other.0.iter().any(|(who, n)| *n > self.count(*who));
        match (more, less) {
            (false, false) => Than::Same,
            (true, false) => Than::Newer,
            (false, true) => Than::Older,
            (true, true) => Than::Apart,
        }
    }

    /// `who` changed it. The count follows the clock, so that it is a new one even if the last ones were lost with a power cut.
    pub fn change(&mut self, who: u64, seconds: u64) {
        match self.0.binary_search_by_key(&who, |(w, _)| *w) {
            Ok(at) => self.0[at].1 = (self.0[at].1 + 1).max(seconds),
            Err(at) => self.0.insert(at, (who, seconds.max(1))),
        }
    }

    /// Knows of both from now on.
    pub fn join(&mut self, other: &Versions) {
        for (who, n) in &other.0 {
            match self.0.binary_search_by_key(who, |(w, _)| *w) {
                Ok(at) => self.0[at].1 = self.0[at].1.max(*n),
                Err(at) => self.0.insert(at, (*who, *n)),
            }
        }
    }

    pub fn text(&self) -> String {
        serde_json::to_string(self).unwrap_or_default()
    }
    pub fn read(text: &str) -> Versions {
        serde_json::from_str(text).unwrap_or_default()
    }
}

#[test]
fn which_one_is_newer() {
    let mut a = Versions::default();
    a.change(7, 100);
    let mut b = a.clone();
    assert_eq!(a.than(&b), Than::Same);
    b.change(3, 100);
    assert_eq!((b.than(&a), a.than(&b)), (Than::Newer, Than::Older));
    a.change(7, 100);
    assert_eq!(a.than(&b), Than::Apart);
    a.join(&b);
    assert_eq!((a.than(&b), b.than(&a)), (Than::Newer, Than::Older));
    assert_eq!(a.text(), "[[3,100],[7,101]]");
    assert_eq!(Versions::read(&a.text()), a);
    assert!(a.is_sound() && !Versions::read("[[7,1],[3,1]]").is_sound() && !Versions::read("[[7,0]]").is_sound());
    assert_eq!(Versions::default().than(&a), Than::Older);
}
