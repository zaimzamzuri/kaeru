//! The engine behind Kaeru. It knows nothing about windows or command lines: whoever uses it calls `Engine::call`.

pub mod breaks;
pub mod check;
pub mod clips;
pub mod copy;
pub mod engine;
pub mod estimate;
pub mod hide;
pub mod holders;
pub mod keep;
pub mod leave;
pub mod model;
pub mod run;
pub mod scan;
pub mod shelf;
pub mod speed;
pub mod store;
pub mod twins;

pub use engine::{Engine, Happened};

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
