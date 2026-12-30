//! Who is let in. A device shows the code once and gets a word of its own for it. From then on it is known by that word.

use crate::keep::{Guest, May, Store};
use crate::locked;
use std::sync::Mutex;
use std::time::{Duration, Instant};

/// So long a code can be used.
pub const CODE: Duration = Duration::from_secs(300);
/// After so many wrong ones the right one is gone too.
const TRIES: u32 = 5;
const MOST: usize = 100;
const DAY: i64 = 86_400_000;
/// So often it is written down when somebody was here.
const SEEN: i64 = 3_600_000;

struct Code {
    text: String,
    until: Instant,
    wrong: u32,
    may: May,
}

#[derive(Default)]
pub struct Gate {
    code: Mutex<Option<Code>>,
}

/// How a code was typed does not matter.
fn bare(code: &str) -> String {
    code.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).take(40).collect()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

impl Gate {
    /// A new code. The one before is good for nothing any more.
    pub fn open(&self, may: May) -> String {
        let text = sync::key::new_code();
        *locked(&self.code) = Some(Code { text: text.clone(), until: Instant::now() + CODE, wrong: 0, may });
        text
    }

    pub fn close(&self) {
        *locked(&self.code) = None;
    }

    /// The code that is good right now, and for how many seconds.
    pub fn now(&self) -> Option<(String, u64)> {
        let mut code = locked(&self.code);
        code.take_if(|c| c.until <= Instant::now());
        code.as_ref().map(|c| (c.text.clone(), c.until.saturating_duration_since(Instant::now()).as_secs()))
    }

    /// Lets a device in and returns its word. A code works once.
    pub fn enter(&self, store: &Store, typed: &str, name: &str) -> Result<(String, Guest), String> {
        let may = {
            let mut code = locked(&self.code);
            code.take_if(|c| c.until <= Instant::now());
            let Some(open) = code.as_mut() else {
                return Err("This code is not good any more. Show a new one on the computer.".into());
            };
            // Two sums are compared, so the time that it takes says nothing about the letters.
            if blake3::hash(bare(typed).as_bytes()) != blake3::hash(bare(&open.text).as_bytes()) {
                open.wrong += 1;
                if open.wrong >= TRIES {
                    *code = None;
                }
                return Err("This is not the code that the computer shows.".into());
            }
            let may = open.may;
            *code = None;
            may
        };
        let word = hex(&platform::random(32));
        let now = platform::now();
        let name = Some(sync::tidy(name)).filter(|n| !n.is_empty()).unwrap_or_else(|| "A device".into());
        let guest = store.change(|k| {
            forget_the_lost(k);
            if k.guests.len() >= MOST {
                return Err("Too many devices are let in already. Remove some of them first.".into());
            }
            let guest = Guest { id: k.number(), name, word: sum(&word), since: now, seen: now, may };
            k.guests.push(guest.clone());
            Ok(guest)
        })?;
        Ok((word, guest))
    }

    /// Whose word this is, if it is still good.
    pub fn who(&self, store: &Store, word: &str) -> Option<Guest> {
        let word = blake3::hash(word.as_bytes());
        let now = platform::now();
        let (guest, late) = store.read(|k| {
            let known = |g: &&Guest| blake3::Hash::from_hex(&g.word).is_ok_and(|w| w == word);
            let guest = k.guests.iter().find(known).filter(|g| !is_lost(g, k.days, now))?;
            Some((guest.clone(), now - guest.seen > SEEN))
        })?;
        if late {
            let seen = |k: &mut crate::keep::Kept| {
                k.guests.iter_mut().filter(|g| g.id == guest.id).for_each(|g| g.seen = now);
                Ok(())
            };
            // It is no reason to turn somebody away if this cannot be written down.
            let _ = store.change(seen);
        }
        Some(guest)
    }
}

fn sum(word: &str) -> String {
    blake3::hash(word.as_bytes()).to_hex().to_string()
}

fn is_lost(guest: &Guest, days: u32, now: i64) -> bool {
    days > 0 && now - guest.seen > i64::from(days) * DAY
}

fn forget_the_lost(kept: &mut crate::keep::Kept) {
    let (days, now) = (kept.days, platform::now());
    kept.guests.retain(|g| !is_lost(g, days, now));
}

#[test]
fn who_is_let_in() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let gate = Gate::default();
    assert!(gate.enter(&store, "AAAA-BBBB-CCCC", "x").is_err(), "there is no code yet");
    let code = gate.open(May::Add);
    let (word, guest) = gate.enter(&store, &code.to_lowercase().replace('-', " "), "  My\tphone ").unwrap();
    assert_eq!((guest.name.as_str(), guest.may), ("My phone", May::Add));
    assert!(gate.enter(&store, &code, "again").is_err(), "a code works once");
    assert_eq!(gate.who(&store, &word).unwrap().id, guest.id);
    assert!(gate.who(&store, "").is_none() && gate.who(&store, &guest.word).is_none(), "the sum is not the word");
    // It is still known after a new start, and its word is nowhere in the file.
    let again = Store::open(dir.path()).unwrap();
    assert_eq!(gate.who(&again, &word).unwrap().id, guest.id);
    assert!(!serde_json::to_string(&again.read(Clone::clone)).unwrap().contains(&word));
    // Who has not come for a long time is not known any more, and who was removed is not either.
    again.note(|k| k.guests[0].seen -= 31 * DAY);
    assert!(gate.who(&again, &word).is_none());
    store
        .change(|k| {
            k.guests.clear();
            Ok(())
        })
        .unwrap();
    assert!(gate.who(&store, &word).is_none());
}

#[test]
fn nobody_guesses_a_code() {
    let dir = tempfile::tempdir().unwrap();
    let store = Store::open(dir.path()).unwrap();
    let gate = Gate::default();
    let code = gate.open(May::Look);
    for _ in 0..TRIES {
        assert!(gate.enter(&store, "AAAA-BBBB-CCCC", "x").is_err());
    }
    assert!(gate.now().is_none() && gate.enter(&store, &code, "x").is_err());
    let first = gate.open(May::Look);
    let second = gate.open(May::Look);
    assert!(gate.enter(&store, &first, "x").is_err() && gate.enter(&store, &second, "x").is_ok());
}
