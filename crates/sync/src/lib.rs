//! Folders that are the same on several computers.
//!
//! The computers of one person know each other by their keys, and talk straight to each other, sealed. There is no account
//! and no server between them. Each keeps a list of what is in its folders and which computer changed what last; from the
//! lists follows what has to be fetched, and two changes of the same file at the same time are found and both kept.
//!
//! Nothing here opens the network before the user has switched it on.

pub mod clipboard;
pub mod find;
pub mod greet;
pub mod hub;
pub mod index;
pub mod key;
pub mod line;
pub mod names;
pub mod old;
pub mod parcels;
mod pull;
mod scan;
mod talk;
mod tally;
pub mod versions;
pub mod words;

pub use hub::{Hub, Setup};

use std::fmt;
use std::net::{IpAddr, Ipv4Addr};
use std::sync::{Mutex, MutexGuard};

/// Where a computer listens if the user did not choose another door: for calls (TCP) and for the question who is there (UDP).
pub const PORT: u16 = 22837;

/// Why two computers do not talk.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Trouble {
    /// Nobody answers there.
    Nobody(String),
    NotOurs,
    OtherVersion,
    /// Another computer has this address now.
    Other,
    /// They do not know us, or not any more.
    Stranger,
    NoCode,
    WrongCode,
    TooOften,
    Ourselves,
    Broken(String),
}

impl fmt::Display for Trouble {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Trouble::Nobody(e) => write!(f, "No answer: {e}"),
            Trouble::NotOurs => write!(f, "Something else than Kaeru answers there."),
            Trouble::OtherVersion => write!(f, "Kaeru there has another version. Use the same one on both."),
            Trouble::Other => write!(f, "Another computer has this address now."),
            Trouble::Stranger => write!(f, "The other computer does not know this one. Connect them again."),
            Trouble::NoCode => {
                write!(f, "No code is shown there right now. Codes work once and only for a few minutes.")
            }
            Trouble::WrongCode => write!(f, "The code is not right."),
            Trouble::TooOften => write!(f, "The code was wrong too often. Show a new one."),
            Trouble::Ourselves => write!(f, "This is the same computer."),
            Trouble::Broken(e) => write!(f, "The connection broke: {e}"),
        }
    }
}

/// Whether an address can only be nearby: in the user's own network, or in a private tunnel. Nobody else is answered at all,
/// not even with a no.
pub fn is_near(ip: IpAddr) -> bool {
    let near = |ip: Ipv4Addr| {
        let [a, b, ..] = ip.octets();
        ip.is_loopback() || ip.is_private() || ip.is_link_local() || (a == 100 && (64..128).contains(&b))
    };
    match ip {
        IpAddr::V4(ip) => near(ip),
        IpAddr::V6(ip) => ip.to_ipv4_mapped().is_some_and(near) || ip.is_loopback(),
    }
}

/// A name that came from somewhere else, fit to be shown.
pub fn tidy(name: &str) -> String {
    // Some signs turn the direction of what follows, so that an .exe looks like a .txt.
    let turns = |c: char| matches!(c, '\u{200e}' | '\u{200f}' | '\u{202a}'..='\u{202e}' | '\u{2066}'..='\u{2069}');
    let name: String = name.chars().filter(|c| !turns(*c)).collect();
    let words: Vec<&str> =
        name.split(|c: char| c.is_whitespace() || c.is_control()).filter(|w| !w.is_empty()).collect();
    words.join(" ").chars().take(60).collect()
}

/// What a thread that broke has left behind is still good: every change to it is made in one step.
fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn from_hex<const N: usize>(text: &str) -> Option<[u8; N]> {
    let mut out = [0; N];
    if text.len() != 2 * N || !text.is_ascii() {
        return None;
    }
    for (n, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * n..2 * n + 2], 16).ok()?;
    }
    Some(out)
}
