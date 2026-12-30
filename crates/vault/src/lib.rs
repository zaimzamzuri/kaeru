//! Folders that are really locked. Every file, every name and the order of the folders in a vault are sealed, in the published
//! format 8 of Cryptomator, so that a vault never depends on Kaeru. Decision 15 says why it is like that.
//!
//! `keys` opens a vault, `file` seals what is in a file, `tree` knows where everything lies, `lent` looks after the copies that
//! other programs have open, and `hub` is what the window and the command line ask.

pub mod file;
pub mod hub;
pub mod keys;
mod lent;
pub mod moves;
pub mod tree;

pub use hub::{Hub, Setup};

use std::sync::{Mutex, MutexGuard};

/// Somebody who failed while they had it leaves it as it was.
pub(crate) fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(std::sync::PoisonError::into_inner)
}

pub(crate) fn hex(data: &[u8]) -> String {
    data.iter().map(|b| format!("{b:02x}")).collect()
}

/// A number by which something is known everywhere: `xxxxxxxx-xxxx-4xxx-xxxx-xxxxxxxxxxxx`.
pub(crate) fn new_id() -> String {
    let mut b = platform::random(16);
    b[6] = b[6] & 0x0f | 0x40;
    b[8] = b[8] & 0x3f | 0x80;
    let h = hex(&b);
    format!("{}-{}-{}-{}-{}", &h[..8], &h[8..12], &h[12..16], &h[16..20], &h[20..])
}
