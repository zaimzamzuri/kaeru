//! The door itself. Each system has its own kind, and both let in nobody but this user.

#[cfg(windows)]
#[path = "windows.rs"]
mod kind;
#[cfg(unix)]
#[path = "unix.rs"]
mod kind;

pub use kind::{Door, knock};

use tokio::io::{AsyncRead, AsyncWrite};

pub trait Stream: AsyncRead + AsyncWrite + Send + 'static {}
impl<T: AsyncRead + AsyncWrite + Send + 'static> Stream for T {}
