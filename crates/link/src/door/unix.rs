//! A socket in Kaeru's own folder, which only this user can open.

use crate::Home;
use std::fs::{File, OpenOptions, TryLockError};
use std::io;
use std::path::PathBuf;
use tokio::net::{UnixListener, UnixStream};

/// The system takes no longer paths for a socket.
const LONGEST: usize = 100;

pub struct Door {
    free: UnixListener,
    /// Whoever has this is the service. The system lets go of it when the program ends, however that happens.
    _lock: File,
}

fn place(home: &Home) -> io::Result<PathBuf> {
    let at = home.data.join("door");
    if at.as_os_str().len() > LONGEST {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            format!("{}: this path is too long. Choose a shorter one for KAERU_DATA.", home.data.display()),
        ));
    }
    Ok(at)
}

/// Whether the other end belongs to this user.
fn is_mine(stream: &UnixStream) -> io::Result<bool> {
    Ok(stream.peer_cred()?.uid().to_string() == platform::user()?)
}

impl Door {
    pub fn new(home: &Home) -> io::Result<Door> {
        let at = place(home)?;
        std::fs::create_dir_all(&home.data)?;
        platform::only_mine(&home.data)?;
        let lock = home.data.join("door.lock");
        let lock = OpenOptions::new().create(true).write(true).truncate(false).open(lock)?;
        lock.try_lock().map_err(|e| match e {
            TryLockError::WouldBlock => io::ErrorKind::AddrInUse.into(),
            TryLockError::Error(e) => e,
        })?;
        // What a service has left behind that ended without a word.
        match std::fs::remove_file(&at) {
            Err(e) if e.kind() != io::ErrorKind::NotFound => return Err(e),
            _ => {}
        }
        Ok(Door { free: UnixListener::bind(&at)?, _lock: lock })
    }

    pub async fn next(&mut self) -> io::Result<UnixStream> {
        loop {
            let (stream, _) = self.free.accept().await?;
            if is_mine(&stream)? {
                return Ok(stream);
            }
        }
    }
}

pub async fn knock(home: &Home) -> io::Result<UnixStream> {
    let stream = UnixStream::connect(place(home)?).await?;
    if !is_mine(&stream)? {
        return Err(io::Error::new(
            io::ErrorKind::PermissionDenied,
            "Another user of this computer pretends to be Kaeru's service.",
        ));
    }
    Ok(stream)
}
