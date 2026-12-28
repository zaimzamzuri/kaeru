//! The door itself: a named pipe that lets in nobody but this user, and nobody from another computer.

use std::io;
use std::time::Duration;
use tokio::io::{AsyncRead, AsyncWrite};
use tokio::net::windows::named_pipe::{ClientOptions, NamedPipeClient, NamedPipeServer, ServerOptions};

pub trait Stream: AsyncRead + AsyncWrite + Send + 'static {}
impl<T: AsyncRead + AsyncWrite + Send + 'static> Stream for T {}

/// All ends of the pipe are taken: somebody else is just being let in.
const BUSY: i32 = 231;

pub struct Door {
    name: String,
    only_me: platform::OnlyMe,
    free: NamedPipeServer,
}

fn whole(name: &str) -> String {
    format!(r"\\.\pipe\{name}")
}

fn open(name: &str, only_me: &platform::OnlyMe, first: bool) -> io::Result<NamedPipeServer> {
    let mut options = ServerOptions::new();
    options.first_pipe_instance(first).reject_remote_clients(true);
    // SAFETY: `raw` points to a finished structure that lives as long as `only_me`, which is longer than this call.
    #[allow(unsafe_code)]
    unsafe {
        options.create_with_security_attributes_raw(name, only_me.raw())
    }
}

impl Door {
    pub fn new(name: &str) -> io::Result<Door> {
        let (name, only_me) = (whole(name), platform::OnlyMe::new()?);
        let free = open(&name, &only_me, true)?;
        Ok(Door { name, only_me, free })
    }

    pub async fn next(&mut self) -> io::Result<NamedPipeServer> {
        self.free.connect().await?;
        // The next end is there before this one is given away, so that nobody finds a closed door.
        let next = open(&self.name, &self.only_me, false)?;
        Ok(std::mem::replace(&mut self.free, next))
    }
}

pub async fn knock(name: &str) -> io::Result<NamedPipeClient> {
    let name = whole(name);
    let mut tries = 0;
    let pipe = loop {
        match ClientOptions::new().open(&name) {
            Err(e) if e.raw_os_error() == Some(BUSY) && tries < 200 => tries += 1,
            other => break other?,
        }
        tokio::time::sleep(Duration::from_millis(10)).await;
    };
    // Another user could have made a door of this name before the service did. Tell them nothing.
    if !platform::is_mine(&pipe)? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Another user of this computer pretends to be Kaeru's service.",
        ));
    }
    Ok(pipe)
}
