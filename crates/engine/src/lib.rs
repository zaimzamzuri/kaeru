//! The engine behind Kaeru. It knows nothing about windows or command lines: whoever uses it calls `Engine::call`.

mod breaks;
pub mod check;
pub mod clips;
pub mod copy;
pub mod engine;
pub mod hide;
pub mod holders;
pub mod model;
pub mod run;
pub mod scan;
pub mod speed;
pub mod store;
pub mod twins;

pub use engine::{Engine, Happened};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
