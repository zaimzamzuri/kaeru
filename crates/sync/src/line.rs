//! The line between two computers that know each other. Everything on it is sealed, comes in the right order, and nothing of
//! it can be left out or repeated without being noticed.

use crate::words::Word;
use snow::StatelessTransportState;
use std::io::{self, Read, Write};
use std::net::{Shutdown, TcpStream};
use std::sync::Arc;
use std::time::Duration;

/// The most that fits into one sealed piece.
const PIECE: usize = 65_535 - SEAL;
const SEAL: usize = 16;
/// Words are short, except the lists of files, and those are sent in parts.
const MOST_WORDS: usize = 8 << 20;
/// The largest block of a file, or the list of its blocks.
pub const MOST_DATA: usize = 16 << 20;

pub struct Sender {
    tcp: TcpStream,
    noise: Arc<StatelessTransportState>,
    next: u64,
    plain: Vec<u8>,
    sealed: Vec<u8>,
}

pub struct Receiver {
    tcp: io::BufReader<TcpStream>,
    noise: Arc<StatelessTransportState>,
    next: u64,
    /// What came and was not read yet, from `at` on.
    plain: Vec<u8>,
    at: usize,
    sealed: Vec<u8>,
}

/// Both ends of a line, for one thread each.
pub fn line(tcp: TcpStream, noise: StatelessTransportState) -> io::Result<(Sender, Receiver)> {
    let noise = Arc::new(noise);
    let read = tcp.try_clone()?;
    let sender = Sender { tcp, noise: noise.clone(), next: 0, plain: Vec::new(), sealed: Vec::new() };
    let receiver = Receiver {
        tcp: io::BufReader::with_capacity(256 << 10, read),
        noise,
        next: 0,
        plain: Vec::new(),
        at: 0,
        sealed: vec![0; 65_535],
    };
    Ok((sender, receiver))
}

fn broken(e: snow::Error) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, e.to_string())
}
fn wrong(what: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, what)
}

impl Sender {
    pub fn send(&mut self, word: &Word, data: &[u8]) -> io::Result<()> {
        let word = serde_json::to_vec(word)?;
        if word.len() > MOST_WORDS || data.len() > MOST_DATA {
            return Err(wrong("too much for one message"));
        }
        self.plain.clear();
        self.plain.extend((word.len() as u32).to_be_bytes());
        self.plain.extend((data.len() as u32).to_be_bytes());
        self.plain.extend(&word);
        self.plain.extend(data);
        let pieces = self.plain.len().div_ceil(PIECE);
        self.sealed.resize(self.plain.len() + pieces * (2 + SEAL), 0);
        let mut at = 0;
        for piece in self.plain.chunks(PIECE) {
            let size = self.noise.write_message(self.next, piece, &mut self.sealed[at + 2..]).map_err(broken)?;
            self.next += 1;
            self.sealed[at..at + 2].copy_from_slice(&(size as u16).to_be_bytes());
            at += 2 + size;
        }
        self.tcp.write_all(&self.sealed[..at])
    }

    /// Both ends hear at once that it is over.
    pub fn close(&self) {
        let _ = self.tcp.shutdown(Shutdown::Both);
    }

    /// Windows keeps such limits for each handle, so both ends of a line have to be told, and not a copy of one of them.
    pub fn lost_after(&self, time: Duration) -> io::Result<()> {
        self.tcp.set_write_timeout(Some(time))
    }

    /// For somebody who wants to end the line while another one writes.
    pub fn handle(&self) -> io::Result<TcpStream> {
        self.tcp.try_clone()
    }
}

impl Receiver {
    pub fn lost_after(&self, time: Duration) -> io::Result<()> {
        self.tcp.get_ref().set_read_timeout(Some(time))
    }

    fn fill(&mut self) -> io::Result<()> {
        let mut size = [0; 2];
        self.tcp.read_exact(&mut size)?;
        let size = usize::from(u16::from_be_bytes(size));
        if size <= SEAL {
            return Err(wrong("an empty piece"));
        }
        self.tcp.read_exact(&mut self.sealed[..size])?;
        self.plain.resize(size, 0);
        let got = self.noise.read_message(self.next, &self.sealed[..size], &mut self.plain).map_err(broken)?;
        self.next += 1;
        self.plain.truncate(got);
        self.at = 0;
        Ok(())
    }

    fn take(&mut self, out: &mut [u8]) -> io::Result<()> {
        let mut done = 0;
        while done < out.len() {
            if self.at == self.plain.len() {
                self.fill()?;
            }
            let n = (out.len() - done).min(self.plain.len() - self.at);
            out[done..done + n].copy_from_slice(&self.plain[self.at..self.at + n]);
            self.at += n;
            done += n;
        }
        Ok(())
    }

    /// Room is only made for what has come: whoever says that much is coming has to send it.
    fn some(&mut self, size: usize) -> io::Result<Vec<u8>> {
        let mut out = Vec::new();
        while out.len() < size {
            let from = out.len();
            out.resize((from + (1 << 20)).min(size), 0);
            self.take(&mut out[from..])?;
        }
        Ok(out)
    }

    pub fn hear(&mut self) -> io::Result<(Word, Vec<u8>)> {
        let mut sizes = [0; 8];
        self.take(&mut sizes)?;
        let word = u32::from_be_bytes([sizes[0], sizes[1], sizes[2], sizes[3]]) as usize;
        let data = u32::from_be_bytes([sizes[4], sizes[5], sizes[6], sizes[7]]) as usize;
        if word > MOST_WORDS || data > MOST_DATA {
            return Err(wrong("too much for one message"));
        }
        let word = self.some(word)?;
        let data = self.some(data)?;
        Ok((serde_json::from_slice(&word)?, data))
    }
}
