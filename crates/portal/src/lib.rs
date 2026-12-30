//! A page for phones and other computers in the home network.
//!
//! Nothing listens before the user switches it on. Then it shows the folders that they shared and nothing else, and only to
//! devices that they let in with a code.

pub mod back;
mod cert;
pub mod change;
pub mod door;
pub mod files;
pub mod guests;
pub mod hub;
pub mod keep;
pub mod places;
pub mod put;

pub use hub::{Ask, Hub, Setup, knows};

use std::sync::{Mutex, MutexGuard};

/// A thread that ended badly while it had something does not keep it from all others.
pub(crate) fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}
