//! AI agents may ask Kaeru for something.
//!
//! They see only the folders that the user chose for them, by name and size and never what is in a file. Whatever changes
//! something becomes a request, and only the user can say yes to it, in the window. There is no way here to a clipboard, a
//! vault, a password, a setting, or to removing anything.

mod hub;
mod keep;
mod scope;
mod tools;

pub use hub::{Ask, Hub, Setup, knows};

use std::sync::{Mutex, MutexGuard};

/// Why something was not done. The word stays the same for ever, so that a program can go by it.
#[derive(Debug, Clone, PartialEq)]
pub struct No {
    pub code: &'static str,
    pub why: String,
    /// The same question can have another answer later.
    pub later: bool,
    /// The place that it is about, for the user's list.
    pub place: String,
}

pub(crate) fn no(code: &'static str, why: impl Into<String>) -> No {
    No { code, why: why.into(), later: false, place: String::new() }
}

impl From<String> for No {
    fn from(why: String) -> No {
        no("did_not_work", why)
    }
}

pub(crate) fn locked<T>(what: &Mutex<T>) -> MutexGuard<'_, T> {
    what.lock().unwrap_or_else(|e| e.into_inner())
}
