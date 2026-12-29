//! What has to happen with a file, and how much that is altogether. Nothing here reads or writes: it only compares.

use crate::index::{Index, Result, Row};
use crate::versions::Than;
use crate::words::{Item, Way};
use serde::Serialize;
use std::collections::{BTreeMap, BTreeSet};
use std::ops::ControlFlow;
use std::sync::atomic::{AtomicBool, Ordering};

#[derive(Debug, Clone, PartialEq)]
pub enum Step {
    /// The content is here. Only what is known of it changes, and perhaps its time or how its name is written.
    Adopt(Item),
    /// It has to be fetched, made, or removed. `keep`: what is here was changed as well and stays under a second name.
    Get { item: Item, keep: bool },
}

/// `away`: what those have from whom something may be taken.
pub fn decide<'a>(way: Way, here: Option<&Row>, away: impl Iterator<Item = &'a Item>) -> Option<Step> {
    if !way.takes() {
        return None;
    }
    let mut best: Option<Item> = None;
    for item in away {
        let Some(now) = &mut best else {
            best = Some(item.clone());
            continue;
        };
        let than = item.versions.than(&now.versions);
        let same = item.same_content(now);
        if than == Than::Newer || (matches!(than, Than::Apart | Than::Same) && !same && item.wins(now)) {
            *now = item.clone();
        } else if than == Than::Apart && same {
            join(now, item);
        }
    }
    let mut best = best?;
    let Some(Row { item: here, own, .. }) = here else {
        return Some(if best.gone { Step::Adopt(best) } else { Step::Get { item: best, keep: false } });
    };
    let same = best.same_content(here);
    match best.versions.than(&here.versions) {
        Than::Older => None,
        Than::Same if same || *own => None,
        Than::Newer if same => Some(Step::Adopt(best)),
        Than::Newer => Some(Step::Get { item: best, keep: false }),
        Than::Apart if same => {
            join(&mut best, here);
            Some(Step::Adopt(best))
        }
        Than::Apart | Than::Same => {
            if !best.wins(here) {
                return None;
            }
            best.versions.join(&here.versions);
            Some(Step::Get { item: best, keep: !here.gone && !here.folder && !*own })
        }
    }
}

/// Two that have the same content, made without knowing of each other: the later time stays, and both are known from now on.
fn join(a: &mut Item, b: &Item) {
    let mut versions = a.versions.clone();
    versions.join(&b.versions);
    if b.wins(a) {
        *a = b.clone();
    }
    a.versions = versions;
}

#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Amount {
    pub files: u64,
    pub bytes: u64,
}

impl Amount {
    fn add(&mut self, item: &Item) {
        self.files += 1;
        self.bytes += item.size;
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct Tally {
    pub here: Amount,
    /// Files whose content has to come over the network.
    pub get: Amount,
    /// What is done without the network: folders, new names, what is removed.
    pub small: u64,
    /// So many of `small` are files or folders that are removed here.
    pub gone: u64,
    /// So many files that are here now go into the folder with the old versions.
    pub old: u64,
    /// Both sides changed them. Each of these gets a second file.
    pub conflicts: u64,
    /// What each of the others still needs from here.
    pub send: BTreeMap<i64, Amount>,
    /// The names that something has to happen with.
    pub wanted: Vec<String>,
}

/// `others`: with whom the folder is shared, what they do with it, and whether they are connected.
pub fn tally(
    index: &Index,
    share: i64,
    way: Way,
    others: &BTreeMap<i64, (Way, bool)>,
    stop: &AtomicBool,
) -> Result<Tally> {
    let mut out = Tally::default();
    let mut had: BTreeSet<String> = BTreeSet::new();
    index.each(share, |key, here, away| {
        if let Some(row) = here
            && !row.item.gone
            && !row.item.folder
        {
            out.here.add(&row.item);
        }
        let from = away.iter().filter(|(d, _)| others.get(d).is_some_and(|o| o.1)).map(|(_, i)| i);
        if let Some(step) = decide(way, here, from) {
            out.wanted.push(key.to_string());
            match step {
                Step::Get { item, keep } => {
                    out.conflicts += u64::from(keep);
                    out.gone += u64::from(item.gone);
                    out.old += u64::from(!keep && here.is_some_and(|r| !r.item.gone && !r.item.folder));
                    // The same content under another name comes from here.
                    if item.gone || item.folder || !had.insert(item.sum.clone()) {
                        out.small += 1;
                    } else {
                        out.get.add(&item);
                    }
                }
                Step::Adopt(_) => {}
            }
        }
        if let Some(row) = here
            && way.gives()
            && !row.own
        {
            for (device, (theirs, is_here)) in others {
                let there = away.iter().find(|(d, _)| d == device);
                let there = there.map(|(_, i)| Row { item: i.clone(), disk: 0, own: false });
                if let Some(Step::Get { item, keep }) = decide(*theirs, there.as_ref(), std::iter::once(&row.item)) {
                    let send = out.send.entry(*device).or_default();
                    out.conflicts += u64::from(keep && *is_here);
                    if !item.gone && !item.folder {
                        send.add(&item);
                    }
                }
            }
        }
        if stop.load(Ordering::Relaxed) { ControlFlow::Break(()) } else { ControlFlow::Continue(()) }
    })?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::versions::Versions;

    fn item(sum: char, modified: u64, versions: &str) -> Item {
        let (gone, folder) = (sum == '-', sum == '/');
        let sum = if gone || folder { String::new() } else { sum.to_string().repeat(64) };
        Item { path: "a".into(), gone, folder, modified, sum, versions: Versions::read(versions), ..Item::default() }
    }
    fn both(here: &Item, away: &Item) -> Option<Step> {
        decide(Way::Both, Some(&Row { item: here.clone(), disk: 0, own: false }), std::iter::once(away))
    }

    #[test]
    fn the_newer_one_is_fetched() {
        let (old, new) = (item('a', 1, "[[1,1]]"), item('b', 2, "[[1,1],[2,1]]"));
        assert_eq!(both(&old, &new), Some(Step::Get { item: new.clone(), keep: false }));
        assert_eq!(both(&new, &old), None);
        assert_eq!(both(&new, &new), None);
        assert_eq!(decide(Way::Send, None, std::iter::once(&new)), None);
        assert_eq!(decide(Way::Take, None, std::iter::once(&new)), Some(Step::Get { item: new.clone(), keep: false }));
        let gone = item('-', 3, "[[1,1],[2,2]]");
        assert_eq!(both(&new, &gone), Some(Step::Get { item: gone.clone(), keep: false }));
        assert_eq!(decide(Way::Both, None, std::iter::once(&gone)), Some(Step::Adopt(gone)));
    }

    /// Whatever two computers have, after each has done what is decided both have the same.
    #[test]
    fn both_sides_come_to_the_same() {
        let versions = ["[[1,1]]", "[[2,1]]", "[[1,1],[2,1]]", "[[1,2],[2,1]]", "[[1,1],[2,2]]"];
        let mut all = Vec::new();
        for v in versions {
            for (sum, time) in [('a', 1), ('a', 2), ('b', 1), ('b', 2), ('-', 1), ('-', 3), ('/', 1)] {
                all.push(item(sum, time, v));
            }
        }
        for a in &all {
            for b in &all {
                let (mut x, mut y) = (a.clone(), b.clone());
                for _ in 0..3 {
                    if let Some(Step::Adopt(i) | Step::Get { item: i, .. }) = both(&x, &y) {
                        x = i;
                    }
                    if let Some(Step::Adopt(i) | Step::Get { item: i, .. }) = both(&y, &x) {
                        y = i;
                    }
                }
                assert!(
                    x.same_content(&y) && both(&x, &y).is_none() && both(&y, &x).is_none(),
                    "{a:?} {b:?}: {x:?} {y:?}"
                );
                // A change is never lost in silence: a file that nobody knew of stays under a second name.
                if a.versions.than(&b.versions) == Than::Apart
                    && !a.gone
                    && !b.gone
                    && !a.folder
                    && !b.folder
                    && a.sum != b.sum
                {
                    let kept = |step| matches!(step, Some(Step::Get { keep: true, .. }));
                    assert!(kept(both(a, b)) != kept(both(b, a)));
                }
            }
        }
    }

    #[test]
    fn what_was_changed_here_only() {
        let row = Row { item: item('c', 5, "[[1,1]]"), disk: 0, own: true };
        let (same, newer) = (item('a', 1, "[[1,1]]"), item('b', 2, "[[1,2]]"));
        assert_eq!(decide(Way::Take, Some(&row), std::iter::once(&same)), None);
        assert_eq!(
            decide(Way::Take, Some(&row), std::iter::once(&newer)),
            Some(Step::Get { item: newer.clone(), keep: false })
        );
    }
}
