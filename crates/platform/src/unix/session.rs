//! The user's session: who they are, and a program that goes on by itself.

use super::worked;
use crate::Local;
use std::io;
use std::mem::zeroed;
use std::os::fd::AsRawFd;
use std::os::unix::fs::PermissionsExt;
use std::os::unix::process::CommandExt;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// The number by which the system knows the user.
pub fn user() -> io::Result<String> {
    // SAFETY: it only says a number.
    Ok(unsafe { libc::getuid() }.to_string())
}

pub(crate) fn home() -> Option<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).filter(|h| h.is_absolute())
}

/// Only Windows has a Kaeru that carries its notes with it.
pub fn portable() -> Option<PathBuf> {
    None
}

/// Another name for each computer. Only a portable Kaeru asks for it.
pub fn this_computer() -> String {
    String::new()
}

/// Only this user may look into the folder.
pub fn only_mine(folder: &Path) -> io::Result<()> {
    std::fs::set_permissions(folder, PermissionsExt::from_mode(0o700))
}

/// Starts a program that goes on when this one ends, and when its window is closed.
pub fn start_apart(program: &Path, args: &[&str]) -> io::Result<()> {
    let mut command = Command::new(program);
    command.args(args).current_dir(program.parent().unwrap_or(Path::new("/")));
    command.stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
    // SAFETY: between the two programs only this one function of the system is called, which is allowed there.
    unsafe { command.pre_exec(|| worked(libc::setsid())) };
    command.spawn().map(drop)
}

/// For a program that nobody sees: what goes wrong is written to this file. It starts afresh when it is larger than 1 MB.
pub fn errors_to(file: &Path) -> io::Result<()> {
    let old = std::fs::metadata(file).is_ok_and(|m| m.len() > 1 << 20);
    let log = std::fs::OpenOptions::new().create(true).append(!old).write(true).truncate(old).open(file)?;
    // SAFETY: both are open. The second one leads to the file from now on.
    worked(unsafe { libc::dup2(log.as_raw_fd(), 2) })
}

/// When the system or the user wants this program to end, `act` is called instead. The second time it ends at once.
/// Has to come before every other thread, because they all begin with what the first one listens to.
pub fn when_told_to_end(act: impl FnOnce() + Send + 'static) {
    // SAFETY: the set is filled by the system before it is used, and lives as long as the calls.
    let told = unsafe {
        let mut told: libc::sigset_t = zeroed();
        libc::sigemptyset(&mut told);
        libc::sigaddset(&mut told, libc::SIGTERM);
        libc::sigaddset(&mut told, libc::SIGINT);
        libc::pthread_sigmask(libc::SIG_BLOCK, &told, std::ptr::null_mut());
        told
    };
    let wait = move || {
        let mut which = 0;
        // SAFETY: both live as long as the call.
        unsafe { libc::sigwait(&told, &mut which) }
    };
    std::thread::spawn(move || {
        if wait() == 0 {
            act();
            wait();
        }
        std::process::exit(1);
    });
}

/// The name in the network, without its ending.
pub(crate) fn host_name() -> String {
    let mut room = [0u8; 256];
    // SAFETY: there is as much room as is said, and the last place stays zero.
    unsafe { libc::gethostname(room.as_mut_ptr().cast(), room.len() - 1) };
    String::from_utf8_lossy(&room).split(['\0', '.']).next().unwrap_or_default().into()
}

/// How many letters fit into a line of the window that this program writes to. None: it writes somewhere else.
pub fn columns() -> Option<usize> {
    // SAFETY: zeros are a valid beginning, and the system fills in no more than the structure has.
    let (answer, size) = unsafe {
        let mut size: libc::winsize = zeroed();
        (libc::ioctl(1, libc::TIOCGWINSZ, &raw mut size), size)
    };
    (answer == 0 && size.ws_col > 0).then_some(usize::from(size.ws_col).max(20))
}

/// As long as it lives, what is typed is not shown.
pub struct Unseen(libc::termios);

/// Only where somebody types.
pub fn unseen() -> io::Result<Unseen> {
    // SAFETY: zeros are a valid beginning, and the structures live as long as the calls.
    unsafe {
        let mut now: libc::termios = zeroed();
        worked(libc::tcgetattr(0, &mut now))?;
        let mut hidden = now;
        hidden.c_lflag &= !libc::ECHO;
        worked(libc::tcsetattr(0, libc::TCSAFLUSH, &hidden))?;
        Ok(Unseen(now))
    }
}

impl Drop for Unseen {
    fn drop(&mut self) {
        // SAFETY: it is what the system gave.
        unsafe { libc::tcsetattr(0, libc::TCSAFLUSH, &self.0) };
    }
}

/// Milliseconds since 1970 as people here read them, with the summer time of that day.
pub fn local(ms: i64) -> Local {
    let seconds = ms.div_euclid(1000);
    // SAFETY: zeros are a valid beginning for the structure, and both live as long as the call.
    let t = unsafe {
        let mut t: libc::tm = zeroed();
        libc::localtime_r(&seconds, &mut t);
        t
    };
    let n = |n: i32| n.max(0) as u32;
    Local {
        year: n(t.tm_year + 1900),
        month: n(t.tm_mon + 1),
        day: n(t.tm_mday),
        hour: n(t.tm_hour),
        minute: n(t.tm_min),
        second: n(t.tm_sec),
    }
}

/// So many random bytes, from the system.
pub fn random(size: usize) -> Vec<u8> {
    let mut out = vec![0u8; size];
    for some in out.chunks_mut(256) {
        let (room, size) = (some.as_mut_ptr().cast(), some.len());
        // SAFETY: there is as much room as is said. Up to 256 at a time are always given as a whole.
        #[cfg(target_os = "linux")]
        let fine = unsafe { libc::getrandom(room, size, 0) } == size as isize;
        // SAFETY: the same.
        #[cfg(target_os = "macos")]
        let fine = unsafe { libc::getentropy(room, size) } == 0;
        assert!(fine, "the system has no random numbers: {}", io::Error::last_os_error());
    }
    out
}

/// The beginning of what is kept without a seal.
const OPEN: &[u8] = b"open:";

/// Windows seals a secret with a key of the user. Here it is kept as it is, as programs like `ssh` keep theirs: what protects it is
/// that nobody but this user can open Kaeru's folder.
pub fn seal(data: &[u8]) -> io::Result<Vec<u8>> {
    Ok([OPEN, data].concat())
}

pub fn unseal(data: &[u8]) -> io::Result<Vec<u8>> {
    data.strip_prefix(OPEN).map(<[u8]>::to_vec).ok_or_else(|| io::ErrorKind::InvalidData.into())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::computer;

    #[test]
    fn who_when_and_what() {
        assert!(user().unwrap().parse::<u32>().is_ok() && !computer().is_empty());
        // The 29th of December 2026, 00:30 in London.
        let t = local(1_798_504_200_000);
        assert_eq!((t.year, t.month), (2026, 12));
        assert!((28..=29).contains(&t.day) && t.minute.is_multiple_of(15) && t.second == 0, "{t:?}");
        assert_eq!(local(1_798_504_200_000 + 86_400_000).days() - t.days(), 1);
        assert!(random(300) != random(300) && random(300).len() == 300);
        assert_eq!(unseal(&seal(b"abc").unwrap()).unwrap(), b"abc");
        assert!(unseal(b"abc").is_err());
    }
}
