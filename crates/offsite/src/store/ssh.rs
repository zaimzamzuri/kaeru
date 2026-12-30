//! A server that `ssh` reaches: its files are asked for with SFTP, version 3, through the `ssh` program of the system.
//!
//! So the keys stay where they are, servers are known by the same list as always, and Kaeru sees no password.

use super::{Flow, Result, STEP, Store, Trouble};
use crate::locked;
use std::collections::HashMap;
use std::io::{self, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, ChildStdout, Command, Stdio};
use std::sync::{Arc, Mutex};

const INIT: u8 = 1;
const OPEN: u8 = 3;
const CLOSE: u8 = 4;
const READ: u8 = 5;
const WRITE: u8 = 6;
const OPENDIR: u8 = 11;
const READDIR: u8 = 12;
const REMOVE: u8 = 13;
const MKDIR: u8 = 14;
const STAT: u8 = 17;
const RENAME: u8 = 18;
const EXTENDED: u8 = 200;
const VERSION: u8 = 2;
const STATUS: u8 = 101;
const HANDLE: u8 = 102;
const DATA: u8 = 103;
const NAMES: u8 = 104;
const ATTRS: u8 = 105;

/// What every server takes in one piece.
const PIECE: usize = 32 << 10;
/// So many pieces are on their way before an answer is waited for. Without that a server far away would be slow.
const AHEAD: usize = 64;
/// No answer is larger. One that says so is broken.
const LARGEST: usize = 1 << 20;

pub struct Ssh {
    start: Box<dyn Fn() -> Command + Send + Sync>,
    host: String,
    /// What somebody types to get there.
    by_hand: String,
    folder: String,
    line: Mutex<Option<Line>>,
}

impl Ssh {
    pub fn new(host: &str, user: &str, port: u16, folder: &str, identity: &str) -> std::result::Result<Ssh, String> {
        let (host, user, identity) = (host.trim().to_string(), user.trim().to_string(), identity.trim().to_string());
        // A name that begins with a dash would be taken for a switch.
        let right = |text: &str| {
            !text.starts_with('-') && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._:%".contains(&b))
        };
        if host.is_empty() || !right(&host) {
            return Err("The name of the server is not right.".into());
        }
        if !right(&user) {
            return Err("The name of the user is not right.".into());
        }
        let at = host.clone();
        let mut by_hand = "ssh ".to_string();
        if port > 0 {
            by_hand += &format!("-p {port} ");
        }
        if !user.is_empty() {
            by_hand += &format!("{user}@");
        }
        by_hand += &host;
        let start = move || {
            let mut ssh = Command::new(program());
            // It never asks anything: nobody would see the question.
            ssh.args(["-oBatchMode=yes", "-oConnectTimeout=20", "-oServerAliveInterval=15", "-oServerAliveCountMax=4"]);
            ssh.args(["-oClearAllForwardings=yes", "-oForwardAgent=no", "-oControlPath=none", "-oRemoteCommand=none"]);
            if port > 0 {
                ssh.arg("-p").arg(port.to_string());
            }
            if !user.is_empty() {
                ssh.arg("-l").arg(&user);
            }
            if !identity.is_empty() {
                ssh.arg("-i").arg(&identity).arg("-oIdentitiesOnly=yes");
            }
            ssh.args(["-s", "--", &host, "sftp"]);
            ssh
        };
        Ok(Ssh { by_hand, ..Ssh::through(start, at, folder)? })
    }

    /// `start` begins something that speaks SFTP.
    fn through(
        start: impl Fn() -> Command + Send + Sync + 'static,
        host: String,
        folder: &str,
    ) -> std::result::Result<Ssh, String> {
        let folder = folder.trim();
        let folder = if folder.len() > 1 { folder.trim_end_matches('/') } else { folder };
        if folder.is_empty() || folder == "/" || folder.contains('\0') || folder.split('/').any(|p| p == "..") {
            return Err("Give a folder of the server, such as backups/kaeru.".into());
        }
        Ok(Ssh {
            start: Box::new(start),
            by_hand: format!("ssh {host}"),
            host,
            folder: folder.into(),
            line: Mutex::new(None),
        })
    }

    fn at(&self, name: &str) -> String {
        format!("{}/{name}", self.folder)
    }

    /// Does something over the line, which is opened if there is none. One that broke is not used again.
    fn with<T>(&self, work: impl FnOnce(&mut Line) -> std::result::Result<T, Bad>) -> Result<T> {
        let mut line = locked(&self.line);
        if line.is_none() {
            *line = Some(Line::open((self.start)()).map_err(|e| self.no_line(&e))?);
        }
        let Some(open) = line.as_mut() else { return Err(Trouble::Stopped) };
        match work(open) {
            Ok(out) => Ok(out),
            Err(Bad::Says(trouble)) => Err(trouble),
            Err(Bad::Stopped) => {
                *line = None;
                Err(Trouble::Stopped)
            }
            Err(Bad::Broken(e)) => {
                let said = line.take().map(Line::end).unwrap_or_default();
                Err(self.no_line(&(e, said)))
            }
        }
    }

    fn no_line(&self, (e, said): &(io::Error, String)) -> Trouble {
        let (host, by_hand) = (&self.host, &self.by_hand);
        let last = said.lines().map(str::trim).rfind(|l| !l.is_empty()).unwrap_or_default();
        if e.kind() == io::ErrorKind::NotFound {
            Trouble::Refused("The program ssh was not found on this computer.".into())
        } else if said.contains("HOST IDENTIFICATION HAS CHANGED") {
            Trouble::Refused(format!("{host} is not the server that it was. {by_hand} in a terminal says more."))
        } else if (said.contains("Permission denied") || said.contains("ost key")) && has_no_keys() {
            // The service that `install.sh` puts in sees nothing of the homes.
            Trouble::Refused("Kaeru sees no .ssh folder here. Let it read yours: sudo ./install.sh ~/.ssh".into())
        } else if said.contains("Host key verification failed") || said.contains("host key is known") {
            Trouble::Refused(format!(
                "This computer does not know {host} yet. Connect once with {by_hand} in a terminal."
            ))
        } else if said.contains("Permission denied") || said.contains("Too many authentication failures") {
            Trouble::Refused(format!(
                "{host} lets nobody in without a password. It needs a key: {by_hand} has to work without a question."
            ))
        } else if said.contains("subsystem request failed") {
            Trouble::Refused(format!("{host} does not offer SFTP."))
        } else if last.is_empty() {
            Trouble::Away(format!("The line to {host} broke: {e}"))
        } else {
            Trouble::Away(format!("{host} cannot be reached: {last}"))
        }
    }

    /// Something is not there. Perhaps the whole folder is not.
    fn or_away<T>(&self, done: Result<T>) -> Result<T> {
        match done {
            Err(Trouble::Gone) if self.with(|l| l.done(STAT, &[Part::Text(&self.folder)])) == Err(Trouble::Gone) => {
                Err(Trouble::Away(format!("{} is not there on {} right now.", self.folder, self.host)))
            }
            other => other,
        }
    }
}

/// On a server only: elsewhere Kaeru sees what the user sees.
fn has_no_keys() -> bool {
    cfg!(target_os = "linux") && std::env::var_os("HOME").is_some_and(|h| !PathBuf::from(h).join(".ssh").is_dir())
}

/// The one that comes with Windows is taken before any other of that name.
fn program() -> PathBuf {
    let own = std::env::var_os("SystemRoot").map(|r| PathBuf::from(r).join(r"System32\OpenSSH\ssh.exe"));
    own.filter(|p| cfg!(windows) && p.is_file()).unwrap_or_else(|| "ssh".into())
}

impl Store for Ssh {
    fn begin(&self) -> Result<()> {
        self.with(|line| line.folders(&self.folder))
    }

    fn put(&self, name: &str, data: &[u8], flow: &Flow) -> Result<()> {
        let (to, part) = (self.at(name), format!("{}.part", self.at(name)));
        let done = self.with(|line| {
            let handle = match line.handle(OPEN, &[Part::Text(&part), Part::Number(WRITE_NEW), Part::Number(0)]) {
                Err(Bad::Says(Trouble::Gone)) => {
                    // Only the folders below the one of the backup are made. If that one is gone, somebody should hear it.
                    line.done(STAT, &[Part::Text(&self.folder)])?;
                    line.folders(to.rsplit_once('/').map_or("", |t| t.0))?;
                    line.handle(OPEN, &[Part::Text(&part), Part::Number(WRITE_NEW), Part::Number(0)])?
                }
                other => other?,
            };
            line.write(&handle, data, flow)?;
            if line.can_settle {
                line.done(EXTENDED, &[Part::Text("fsync@openssh.com"), Part::Bytes(&handle)])?;
            }
            line.done(CLOSE, &[Part::Bytes(&handle)])?;
            if line.can_replace {
                return line
                    .done(EXTENDED, &[Part::Text("posix-rename@openssh.com"), Part::Text(&part), Part::Text(&to)]);
            }
            match line.done(REMOVE, &[Part::Text(&to)]) {
                Ok(()) | Err(Bad::Says(Trouble::Gone)) => {}
                Err(e) => return Err(e),
            }
            line.done(RENAME, &[Part::Text(&part), Part::Text(&to)])
        });
        self.or_away(done)
    }

    fn get(&self, name: &str, most: u64) -> Result<Vec<u8>> {
        let at = self.at(name);
        let done = self.with(|line| {
            let handle = line.handle(OPEN, &[Part::Text(&at), Part::Number(1), Part::Number(0)])?;
            let out = line.read(&handle, most);
            // A line that broke has nothing to close.
            if !matches!(out, Err(Bad::Broken(_))) {
                line.done(CLOSE, &[Part::Bytes(&handle)])?;
            }
            out
        });
        let out = self.or_away(done)?;
        if out.len() as u64 > most { Err(Trouble::Other(format!("{name} is larger than it can be."))) } else { Ok(out) }
    }

    fn list(&self, folder: &str) -> Result<Vec<(String, u64)>> {
        let (mut out, mut open) = (Vec::new(), vec![folder.to_string()]);
        while let Some(folder) = open.pop() {
            match self.or_away(self.with(|line| line.list(&self.at(&folder)))) {
                Err(Trouble::Gone) => {}
                all => {
                    for (name, size) in all? {
                        let name = format!("{folder}/{name}");
                        match size {
                            Some(size) => out.push((name, size)),
                            None => open.push(name),
                        }
                    }
                }
            }
        }
        Ok(out)
    }

    fn remove(&self, name: &str) -> Result<()> {
        match self.or_away(self.with(|line| line.done(REMOVE, &[Part::Text(&self.at(name))]))) {
            Err(Trouble::Gone) => Ok(()),
            other => other,
        }
    }
}

/// Write, make it, and empty it if it was there.
const WRITE_NEW: u32 = 2 | 8 | 16;

enum Bad {
    /// The server said no, and goes on.
    Says(Trouble),
    Stopped,
    Broken(io::Error),
}

impl From<io::Error> for Bad {
    fn from(e: io::Error) -> Bad {
        Bad::Broken(e)
    }
}

type Heard<T> = std::result::Result<T, Bad>;

enum Part<'a> {
    Text(&'a str),
    Bytes(&'a [u8]),
    Number(u32),
    Long(u64),
}

/// An answer, read from its beginning.
struct Answer {
    kind: u8,
    data: Vec<u8>,
    at: usize,
}

fn odd() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, "the server answered with something that makes no sense")
}

impl Answer {
    fn take(&mut self, n: usize) -> io::Result<&[u8]> {
        let end = self.at.checked_add(n).filter(|e| *e <= self.data.len()).ok_or_else(odd)?;
        let out = &self.data[self.at..end];
        self.at = end;
        Ok(out)
    }
    fn number(&mut self) -> io::Result<u32> {
        Ok(u32::from_be_bytes(self.take(4)?.try_into().map_err(|_| odd())?))
    }
    fn long(&mut self) -> io::Result<u64> {
        Ok(u64::from_be_bytes(self.take(8)?.try_into().map_err(|_| odd())?))
    }
    fn bytes(&mut self) -> io::Result<&[u8]> {
        let n = self.number()? as usize;
        self.take(n)
    }
    /// The size of a file. None: it is a folder.
    fn attributes(&mut self) -> io::Result<Option<u64>> {
        let (has, mut size, mut mode) = (self.number()?, 0, 0);
        if has & 1 != 0 {
            size = self.long()?;
        }
        if has & 2 != 0 {
            self.take(8)?;
        }
        if has & 4 != 0 {
            mode = self.number()?;
        }
        if has & 8 != 0 {
            self.take(8)?;
        }
        if has & 0x8000_0000 != 0 {
            for _ in 0..self.number()? {
                self.bytes()?;
                self.bytes()?;
            }
        }
        Ok((mode & 0o170_000 != 0o040_000).then_some(size))
    }
    fn trouble(&mut self) -> Heard<()> {
        if self.kind != STATUS {
            return Err(odd().into());
        }
        let code = self.number()?;
        let said = self.bytes().map(|b| String::from_utf8_lossy(b).into_owned()).unwrap_or_default();
        Err(Bad::Says(match code {
            0 => return Ok(()),
            // The end of a file or of a list is not a trouble, whoever asks for it knows it.
            1 | 2 => Trouble::Gone,
            3 => Trouble::Refused(format!("The server does not allow it: {said}")),
            _ if said.to_lowercase().contains("space") || said.to_lowercase().contains("quota") => {
                Trouble::Full(format!("The server says: {said}"))
            }
            // Many say nothing but "Failure" when a disk is full.
            4 => Trouble::Other(format!("The server says: {said}. Perhaps its disk is full.")),
            _ => Trouble::Other(format!("The server says: {said}")),
        }))
    }
}

/// An open line to a server.
struct Line {
    child: Child,
    to: Option<ChildStdin>,
    from: BufReader<ChildStdout>,
    said: Arc<Mutex<String>>,
    hears: Option<std::thread::JoinHandle<()>>,
    next: u32,
    can_replace: bool,
    can_settle: bool,
}

impl Line {
    fn open(mut start: Command) -> std::result::Result<Line, (io::Error, String)> {
        #[cfg(windows)]
        {
            use std::os::windows::process::CommandExt;
            // Without a window of its own.
            start.creation_flags(0x0800_0000);
        }
        let bare = |e: io::Error| (e, String::new());
        let mut child =
            start.stdin(Stdio::piped()).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(bare)?;
        let (to, from, errors) = (child.stdin.take(), child.stdout.take(), child.stderr.take());
        let (Some(from), Some(errors)) = (from, errors) else { return Err(bare(odd())) };
        let said = Arc::new(Mutex::new(String::new()));
        let notes = said.clone();
        let hears = std::thread::spawn(move || {
            let (mut errors, mut some) = (errors, [0; 1024]);
            while let Ok(n @ 1..) = errors.read(&mut some) {
                let mut said = locked(&notes);
                // Some servers greet with a whole page.
                if said.len() < 16 << 10 {
                    said.push_str(&String::from_utf8_lossy(&some[..n]));
                }
            }
        });
        let from = BufReader::with_capacity(256 << 10, from);
        let mut line =
            Line { child, to, from, said, hears: Some(hears), next: 0, can_replace: false, can_settle: false };
        match line.greet() {
            Ok(()) => Ok(line),
            Err(e) => {
                let said = line.end();
                Err((e, said))
            }
        }
    }

    fn greet(&mut self) -> io::Result<()> {
        self.send(&[&[INIT], &3u32.to_be_bytes()])?;
        let mut answer = self.hear()?;
        if answer.kind != VERSION || answer.number()? < 3 {
            return Err(odd());
        }
        while answer.at < answer.data.len() {
            let name = answer.bytes()?.to_vec();
            answer.bytes()?;
            self.can_replace |= name == b"posix-rename@openssh.com";
            self.can_settle |= name == b"fsync@openssh.com";
        }
        Ok(())
    }

    /// Ends the line. What was said beside it comes back.
    fn end(mut self) -> String {
        self.to = None;
        // A program that says why it ends needs a moment for that.
        for _ in 0..20 {
            if matches!(self.child.try_wait(), Ok(Some(_))) {
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(50));
        }
        let _ = self.child.kill();
        let _ = self.child.wait();
        if let Some(hears) = self.hears.take() {
            let _ = hears.join();
        }
        locked(&self.said).clone()
    }

    fn send(&mut self, parts: &[&[u8]]) -> io::Result<()> {
        let to = self.to.as_mut().ok_or_else(odd)?;
        let size: usize = parts.iter().map(|p| p.len()).sum();
        let mut all = Vec::with_capacity(size + 4);
        all.extend((size as u32).to_be_bytes());
        parts.iter().for_each(|p| all.extend_from_slice(p));
        to.write_all(&all)
    }

    fn hear(&mut self) -> io::Result<Answer> {
        let mut size = [0; 4];
        self.from.read_exact(&mut size)?;
        let size = u32::from_be_bytes(size) as usize;
        if size == 0 || size > LARGEST {
            return Err(odd());
        }
        let mut data = vec![0; size];
        self.from.read_exact(&mut data)?;
        Ok(Answer { kind: data[0], data, at: 1 })
    }

    fn question(&mut self, kind: u8, parts: &[Part]) -> io::Result<u32> {
        self.next = self.next.wrapping_add(1);
        let mut all = vec![kind];
        all.extend(self.next.to_be_bytes());
        for part in parts {
            let mut text = |bytes: &[u8]| {
                all.extend((bytes.len() as u32).to_be_bytes());
                all.extend_from_slice(bytes);
            };
            match part {
                Part::Text(t) => text(t.as_bytes()),
                Part::Bytes(b) => text(b),
                Part::Number(n) => all.extend(n.to_be_bytes()),
                Part::Long(n) => all.extend(n.to_be_bytes()),
            }
        }
        self.send(&[&all])?;
        Ok(self.next)
    }

    fn ask(&mut self, kind: u8, parts: &[Part]) -> io::Result<Answer> {
        let id = self.question(kind, parts)?;
        let mut answer = self.hear()?;
        if answer.number()? == id { Ok(answer) } else { Err(odd()) }
    }

    /// Something that only succeeds or does not.
    fn done(&mut self, kind: u8, parts: &[Part]) -> Heard<()> {
        let mut answer = self.ask(kind, parts)?;
        if answer.kind == ATTRS { Ok(()) } else { answer.trouble() }
    }

    fn handle(&mut self, kind: u8, parts: &[Part]) -> Heard<Vec<u8>> {
        let mut answer = self.ask(kind, parts)?;
        if answer.kind == HANDLE {
            return Ok(answer.bytes()?.to_vec());
        }
        answer.trouble()?;
        Err(odd().into())
    }

    /// Makes a folder and all on the way to it.
    fn folders(&mut self, path: &str) -> Heard<()> {
        let ends = path.match_indices('/').map(|(at, _)| at).filter(|at| *at > 0).chain([path.len()]);
        for end in ends.collect::<Vec<_>>() {
            let folder = &path[..end];
            if let Err(e) = self.done(STAT, &[Part::Text(folder)]) {
                if !matches!(e, Bad::Says(Trouble::Gone)) {
                    return Err(e);
                }
                self.done(MKDIR, &[Part::Text(folder), Part::Number(0)])?;
            }
        }
        Ok(())
    }

    fn write(&mut self, handle: &[u8], data: &[u8], flow: &Flow) -> Heard<()> {
        let (mut out, mut room, mut at, mut waiting) = (flow.out(data), vec![0; PIECE.min(STEP)], 0u64, 0usize);
        let mut trouble = Ok(());
        loop {
            let n = if trouble.is_ok() { out.read(&mut room).map_err(|_| Bad::Stopped)? } else { 0 };
            if n > 0 {
                self.question(WRITE, &[Part::Bytes(handle), Part::Long(at), Part::Bytes(&room[..n])])?;
                (at, waiting) = (at + n as u64, waiting + 1);
            }
            while waiting >= AHEAD || (n == 0 && waiting > 0) {
                let mut answer = self.hear()?;
                answer.number()?;
                waiting -= 1;
                match answer.trouble() {
                    Err(Bad::Broken(e)) => return Err(e.into()),
                    // The others that are on their way are waited for, so that the line stays good.
                    other => trouble = trouble.and(other),
                }
            }
            if n == 0 {
                return trouble;
            }
        }
    }

    /// Everything, or a little more than `most`.
    fn read(&mut self, handle: &[u8], most: u64) -> Heard<Vec<u8>> {
        let (mut parts, mut open) = (HashMap::<u64, Vec<u8>>::new(), HashMap::<u32, (u64, usize)>::new());
        let (mut next, mut end, mut trouble) = (0u64, u64::MAX, Ok(()));
        let mut again: Vec<(u64, usize)> = Vec::new();
        loop {
            while open.len() < AHEAD && trouble.is_ok() {
                let (at, size) = match again.pop() {
                    Some(some) => some,
                    None if next < end && next <= most => {
                        next += PIECE as u64;
                        (next - PIECE as u64, PIECE)
                    }
                    None => break,
                };
                let id = self.question(READ, &[Part::Bytes(handle), Part::Long(at), Part::Number(size as u32)])?;
                open.insert(id, (at, size));
            }
            if open.is_empty() {
                break;
            }
            let mut answer = self.hear()?;
            let (at, size) = open.remove(&answer.number()?).ok_or_else(odd)?;
            if answer.kind == DATA {
                let data = answer.bytes()?.to_vec();
                if data.is_empty() || data.len() > size {
                    return Err(odd().into());
                }
                // A server may give less than it was asked for.
                if data.len() < size {
                    again.push((at + data.len() as u64, size - data.len()));
                }
                parts.insert(at, data);
                continue;
            }
            match answer.trouble() {
                Err(Bad::Says(Trouble::Gone)) => end = end.min(at),
                Err(Bad::Broken(e)) => return Err(e.into()),
                other => trouble = trouble.and(other),
            }
        }
        trouble?;
        let mut out = Vec::new();
        while let Some(part) = parts.remove(&(out.len() as u64)) {
            out.extend(part);
        }
        if parts.is_empty() { Ok(out) } else { Err(odd().into()) }
    }

    /// The names in a folder. Files with their size, folders without one.
    fn list(&mut self, path: &str) -> Heard<Vec<(String, Option<u64>)>> {
        let handle = self.handle(OPENDIR, &[Part::Text(path)])?;
        let mut out = Vec::new();
        loop {
            let mut answer = self.ask(READDIR, &[Part::Bytes(&handle)])?;
            if answer.kind != NAMES {
                match answer.trouble() {
                    Err(Bad::Says(Trouble::Gone)) => break,
                    Ok(()) => return Err(odd().into()),
                    Err(e) => return Err(e),
                }
            }
            for _ in 0..answer.number()? {
                let name = String::from_utf8_lossy(answer.bytes()?).into_owned();
                answer.bytes()?;
                let size = answer.attributes()?;
                if name != "." && name != ".." && !name.contains('/') {
                    out.push((name, size));
                }
            }
        }
        self.done(CLOSE, &[Part::Bytes(&handle)])?;
        Ok(out)
    }
}

impl Drop for Line {
    fn drop(&mut self) {
        self.to = None;
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The server of `ssh` itself, without a line to it. macOS always has it.
    fn server() -> Option<&'static str> {
        ["/usr/libexec/sftp-server", "/usr/lib/openssh/sftp-server", "/usr/lib/ssh/sftp-server"]
            .into_iter()
            .find(|p| std::path::Path::new(p).is_file())
    }

    #[test]
    fn a_server_does_it_all() {
        let Some(server) = server() else { return };
        let dir = tempfile::tempdir().unwrap();
        let folder = dir.path().join("deep/backup").to_str().unwrap().to_string();
        let store = Ssh::through(move || Command::new(server), "here".into(), &format!("{folder}/")).unwrap();
        // Before it was made it is away, and not empty.
        assert!(matches!(store.list("dates"), Err(Trouble::Away(_))));
        assert!(matches!(store.put("kaeru.json", b"x", &Flow::default()), Err(Trouble::Away(_))));
        for _ in 0..2 {
            store.begin().unwrap();
        }
        super::super::does_it_all(&store);
        // Nobody is left when it is over.
        let id = locked(&store.line).as_ref().map(|l| l.child.id());
        assert!(id.is_some());
        drop(store);
    }

    /// Through a real `ssh`: `KAERU_SSH="host|user|port|folder|identity"`.
    #[test]
    fn a_real_one_does_it_all() {
        let Ok(at) = std::env::var("KAERU_SSH") else { return };
        let at: Vec<&str> = at.split('|').collect();
        let store = Ssh::new(at[0], at[1], at[2].parse().unwrap_or(0), at[3], at[4]).unwrap();
        store.begin().unwrap();
        super::super::does_it_all(&store);
        let nobody = Ssh::new(at[0], "nobody-of-this-name", at[2].parse().unwrap_or(0), at[3], "").unwrap();
        assert!(matches!(nobody.list("dates"), Err(Trouble::Refused(_))), "{:?}", nobody.list("dates"));
    }

    #[test]
    fn what_goes_wrong_is_said() {
        for bad in ["", "-oProxyCommand=x", "a b", "a;b"] {
            assert!(Ssh::new(bad, "", 0, "x", "").is_err(), "{bad}");
        }
        assert!(Ssh::new("host", "-l", 0, "x", "").is_err() && Ssh::new("host", "me", 0, "/", "").is_err());
        assert!(Ssh::new("host", "me", 0, "a/../b", "").is_err() && Ssh::new("[::1]", "", 0, "x", "").is_err());
        let ssh = Ssh::new("host", "", 0, "x", "").unwrap();
        let broke = || io::Error::from(io::ErrorKind::UnexpectedEof);
        let said = |text: &str| ssh.no_line(&(broke(), text.into()));
        let (key, host) = if has_no_keys() { ("install.sh", "install.sh") } else { ("a key", "does not know") };
        assert!(matches!(said("me@host: Permission denied (publickey)."), Trouble::Refused(w) if w.contains(key)));
        assert!(matches!(said("Host key verification failed.\r\n"), Trouble::Refused(w) if w.contains(host)));
        assert!(
            matches!(said("ssh: connect to host x port 22: Connection timed out"), Trouble::Away(w) if w.contains("timed out"))
        );
        assert!(matches!(said(""), Trouble::Away(_)));
        // Something that is no server at all.
        let none = Ssh::through(|| Command::new("kaeru-no-such-program"), "x".into(), "x").unwrap();
        assert!(matches!(none.list("dates"), Err(Trouble::Refused(w)) if w.contains("not found")));
    }
}
