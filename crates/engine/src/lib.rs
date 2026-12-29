//! The engine behind Kaeru. It knows nothing about windows or command lines: whoever uses it calls `Engine::call`.
//!
//! Copying and backups are only there on Windows so far. Elsewhere there is only what folders in step use as well.

pub mod breaks;
#[cfg(windows)]
pub mod check;
#[cfg(windows)]
pub mod clips;
#[cfg(windows)]
pub mod copy;
#[cfg(windows)]
pub mod engine;
#[cfg(windows)]
pub mod estimate;
#[cfg(windows)]
pub mod hide;
#[cfg(windows)]
pub mod holders;
#[cfg(windows)]
pub mod keep;
pub mod leave;
#[cfg(windows)]
pub mod model;
pub mod place;
#[cfg(windows)]
pub mod run;
#[cfg(windows)]
pub mod scan;
#[cfg(windows)]
pub mod shelf;
pub mod speed;
#[cfg(windows)]
pub mod store;
#[cfg(windows)]
pub mod twins;

#[cfg(windows)]
pub use engine::{Engine, Happened};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
