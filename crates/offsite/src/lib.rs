//! Backups somewhere else: sealed before they leave the computer, and nothing goes twice. Decision 14 says why it is like that.
//!
//! `run` makes a date and `back` brings something out of one. `store` is the place, `seal` the lock, `cut` the parts, `list`
//! what a date holds, and `notes` what this computer knows of it all. `hub` is what the window and the command line ask.

pub mod back;
pub mod cut;
pub mod hub;
pub mod list;
pub mod notes;
pub mod run;
pub mod seal;
pub mod store;

pub use hub::{Hub, Setup};

use std::sync::{Mutex, MutexGuard};

/// Somebody who failed while they had it leaves it as it was.
pub(crate) fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

pub(crate) fn unhex(text: &str) -> Option<[u8; 32]> {
    let mut out = [0; 32];
    if text.len() != 64 || !text.is_ascii() {
        return None;
    }
    for (n, byte) in out.iter_mut().enumerate() {
        *byte = u8::from_str_radix(&text[2 * n..2 * n + 2], 16).ok()?;
    }
    Some(out)
}

/// By this name something lies there, and by it anybody can check it: the SHA-256 of what is in it.
pub(crate) fn name_of(data: &[u8]) -> String {
    use sha2::Digest;
    hex(&sha2::Sha256::digest(data))
}
