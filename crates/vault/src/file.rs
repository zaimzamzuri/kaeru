//! What is in a file of a vault: a head of 68 bytes with the key of this file, and then parts of 32 KB, each sealed with AES-GCM
//! on its own. So a film can be watched from its middle, and a part that was changed or put elsewhere is noticed.

use crate::keys::Keys;
use ring::aead::{AES_256_GCM, Aad, LessSafeKey, Nonce, UnboundKey};
use std::io::{self, Read, Seek, SeekFrom, Write};
use zeroize::{Zeroize, Zeroizing};

const HEAD: usize = 68;
const PART: usize = 32 << 10;
const NONCE: usize = 12;
const TAG: usize = 16;
const SEALED: usize = NONCE + PART + TAG;
/// So many parts are read or written in one go.
const AT_ONCE: usize = 32;

pub const DAMAGED: &str = "This file is damaged, or it was changed by somebody who does not have the key.";

fn damaged() -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, DAMAGED)
}

fn key(bytes: &[u8]) -> io::Result<LessSafeKey> {
    UnboundKey::new(&AES_256_GCM, bytes).map(LessSafeKey::new).map_err(|_| damaged())
}

/// Which part it is, and of which file.
fn about(number: u64, head: &[u8; NONCE]) -> Aad<[u8; 8 + NONCE]> {
    let mut out = [0; 8 + NONCE];
    out[..8].copy_from_slice(&number.to_be_bytes());
    out[8..].copy_from_slice(head);
    Aad::from(out)
}

/// The size of what is in it, from the size on the disk. None: no file of a vault has this size.
pub fn size_in(sealed: u64) -> Option<u64> {
    let parts = sealed.checked_sub(HEAD as u64)?;
    let (whole, rest) = (parts / SEALED as u64, parts % SEALED as u64);
    // Some programs write an empty part at the end.
    let rest = if rest == 0 { 0 } else { rest.checked_sub((NONCE + TAG) as u64)? };
    Some(whole * PART as u64 + rest)
}

/// How large it gets on the disk.
pub fn size_of(clear: u64) -> u64 {
    HEAD as u64 + clear + clear.div_ceil(PART as u64) * (NONCE + TAG) as u64
}

/// Reads what is in it, from any place.
pub struct Reader<F> {
    file: F,
    key: LessSafeKey,
    head: [u8; NONCE],
    pub size: u64,
    /// The parts that were read last, open.
    room: Zeroizing<Vec<u8>>,
    /// The number of the first of them.
    first: u64,
}

impl<F: Read + Seek> Reader<F> {
    pub fn new(mut file: F, keys: &Keys) -> io::Result<Reader<F>> {
        let sealed = file.seek(SeekFrom::End(0))?;
        let size = size_in(sealed).ok_or_else(damaged)?;
        file.seek(SeekFrom::Start(0))?;
        let mut head = [0; HEAD];
        file.read_exact(&mut head)?;
        let (nonce, rest) = head.split_at_mut(NONCE);
        let nonce: [u8; NONCE] = nonce.try_into().map_err(|_| damaged())?;
        let open = key(keys.seals())?
            .open_in_place(Nonce::assume_unique_for_key(nonce), Aad::empty(), rest)
            .map_err(|_| damaged())?;
        // Eight bytes for later use, and then the key of this file.
        let own = key(&open[8..])?;
        open.zeroize();
        Ok(Reader { file, key: own, head: nonce, size, room: Zeroizing::default(), first: 0 })
    }

    /// Fills the room with the parts from this one on.
    fn fetch(&mut self, first: u64, parts: usize) -> io::Result<()> {
        self.room.clear();
        self.first = first;
        self.file.seek(SeekFrom::Start(HEAD as u64 + first * SEALED as u64))?;
        let mut sealed = Zeroizing::new(Vec::with_capacity(parts * SEALED));
        (&mut self.file).take((parts * SEALED) as u64).read_to_end(&mut sealed)?;
        for (n, part) in sealed.chunks_mut(SEALED).enumerate() {
            let (nonce, part) = part.split_at_mut_checked(NONCE).ok_or_else(damaged)?;
            let nonce = Nonce::try_assume_unique_for_key(nonce).map_err(|_| damaged())?;
            let about = about(first + n as u64, &self.head);
            let open = self.key.open_in_place(nonce, about, part).map_err(|_| damaged())?;
            self.room.extend_from_slice(open);
        }
        Ok(())
    }

    /// Reads from this place on, as much as there is and fits.
    pub fn read_at(&mut self, at: u64, to: &mut [u8]) -> io::Result<usize> {
        let end = self.size.min(at.saturating_add(to.len() as u64));
        let mut done = 0;
        while at + (done as u64) < end {
            let now = at + done as u64;
            let from = self.first * PART as u64;
            if now < from || now >= from + self.room.len() as u64 {
                let wanted = (end - now).div_ceil(PART as u64) as usize + 1;
                self.fetch(now / PART as u64, wanted.min(AT_ONCE))?;
                if now >= self.first * PART as u64 + self.room.len() as u64 {
                    return Err(damaged());
                }
            }
            let here = (now - self.first * PART as u64) as usize;
            let some = (self.room.len() - here).min((end - now) as usize);
            to[done..done + some].copy_from_slice(&self.room[here..here + some]);
            done += some;
        }
        Ok(done)
    }

    /// Everything, one piece after the other. `go` hears how much there was, and says whether it goes on.
    pub fn all(&mut self, to: &mut dyn Write, mut go: impl FnMut(u64) -> bool) -> io::Result<blake3::Hash> {
        let (mut at, mut sum) = (0, blake3::Hasher::new());
        // The largest pieces that one fetch gives.
        let mut some = Zeroizing::new(vec![0; AT_ONCE * PART]);
        while at < self.size {
            let n = self.read_at(at, &mut some)?;
            sum.update(&some[..n]);
            to.write_all(&some[..n])?;
            at += n as u64;
            if !go(n as u64) {
                return Err(io::Error::from(io::ErrorKind::Interrupted));
            }
        }
        Ok(sum.finalize())
    }
}

/// Seals everything that comes. What comes out has the size of what came, and its sum.
pub fn seal(
    keys: &Keys,
    from: &mut dyn Read,
    to: &mut dyn Write,
    mut go: impl FnMut(u64) -> bool,
) -> io::Result<(u64, blake3::Hash)> {
    let secret = Zeroizing::new(platform::random(32));
    let own = key(&secret)?;
    let head: [u8; NONCE] = platform::random(NONCE).try_into().map_err(|_| damaged())?;
    let mut inside = Zeroizing::new(vec![0xff; 8]);
    inside.extend_from_slice(&secret);
    let tag = key(keys.seals())?
        .seal_in_place_separate_tag(Nonce::assume_unique_for_key(head), Aad::empty(), &mut inside)
        .map_err(|_| damaged())?;
    to.write_all(&head)?;
    to.write_all(&inside)?;
    to.write_all(tag.as_ref())?;
    let (mut number, mut size, mut sum) = (0, 0, blake3::Hasher::new());
    let mut clear = Zeroizing::new(vec![0; AT_ONCE * PART]);
    let mut out = Vec::with_capacity(AT_ONCE * SEALED);
    loop {
        let mut full = 0;
        while full < clear.len() {
            match from.read(&mut clear[full..]) {
                Ok(0) => break,
                Ok(n) => full += n,
                Err(e) if e.kind() == io::ErrorKind::Interrupted => {}
                Err(e) => return Err(e),
            }
        }
        sum.update(&clear[..full]);
        // Every part gets a number of its own that is used once.
        let nonces = platform::random(NONCE * full.div_ceil(PART));
        out.clear();
        for (part, nonce) in clear[..full].chunks_mut(PART).zip(nonces.chunks(NONCE)) {
            let once = Nonce::try_assume_unique_for_key(nonce).map_err(|_| damaged())?;
            let tag = own.seal_in_place_separate_tag(once, about(number, &head), part).map_err(|_| damaged())?;
            out.extend_from_slice(nonce);
            out.extend_from_slice(part);
            out.extend_from_slice(tag.as_ref());
            number += 1;
        }
        to.write_all(&out)?;
        size += full as u64;
        if full > 0 && !go(full as u64) {
            return Err(io::Error::from(io::ErrorKind::Interrupted));
        }
        if full < clear.len() {
            return Ok((size, sum.finalize()));
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn sealed(keys: &Keys, data: &[u8]) -> Vec<u8> {
        let mut out = Vec::new();
        let (size, sum) = seal(keys, &mut &data[..], &mut out, |_| true).unwrap();
        assert_eq!((size, sum), (data.len() as u64, blake3::hash(data)));
        out
    }

    #[test]
    fn every_size_comes_back() {
        let keys = Keys::new();
        for size in [0, 1, PART - 1, PART, PART + 1, 3 * PART, AT_ONCE * PART, AT_ONCE * PART + 5] {
            let data = platform::random(size);
            let file = sealed(&keys, &data);
            assert_eq!((size_of(size as u64), size_in(file.len() as u64)), (file.len() as u64, Some(size as u64)));
            let mut reader = Reader::new(Cursor::new(&file), &keys).unwrap();
            let mut back = Vec::new();
            assert_eq!(reader.all(&mut back, |_| true).unwrap(), blake3::hash(&data));
            assert!(back == data, "{size}");
        }
        assert_eq!([size_in(67), size_in(68), size_in(80), size_in(96)], [None, Some(0), None, Some(0)]);
    }

    #[test]
    fn from_the_middle() {
        let keys = Keys::new();
        let data = platform::random(40 * PART + 77);
        let file = sealed(&keys, &data);
        let mut reader = Reader::new(Cursor::new(&file), &keys).unwrap();
        for (at, most) in
            [(5, 10), (PART - 3, 6), (39 * PART, 3 * PART), (0, 40 * PART), (7 * PART, PART), (40 * PART + 70, 100)]
        {
            let mut some = vec![0; most];
            let n = reader.read_at(at as u64, &mut some).unwrap();
            assert_eq!(n, most.min(data.len() - at));
            assert!(some[..n] == data[at..at + n], "{at}");
        }
        assert_eq!(reader.read_at(1 << 40, &mut [0; 10]).unwrap(), 0);
    }

    #[test]
    fn whoever_changes_something_is_noticed() {
        let keys = Keys::new();
        let file = sealed(&keys, &platform::random(3 * PART));
        let read = |file: &[u8], keys: &Keys| {
            Reader::new(Cursor::new(file), keys).and_then(|mut r| r.all(&mut io::sink(), |_| true))
        };
        assert!(read(&file, &keys).is_ok() && read(&file, &Keys::new()).is_err());
        for at in [0, 20, HEAD + 3, HEAD + SEALED + 500, file.len() - 1] {
            let mut bad = file.clone();
            bad[at] ^= 1;
            assert_eq!(read(&bad, &keys).unwrap_err().to_string(), DAMAGED, "{at}");
        }
        // Two parts that have changed places.
        let mut bad = file.clone();
        let (a, b) = bad[HEAD..].split_at_mut(SEALED);
        a.swap_with_slice(&mut b[..SEALED]);
        assert!(read(&bad, &keys).is_err());
        // The parts of one file behind the head of another.
        let other = sealed(&keys, &platform::random(3 * PART));
        assert!(read(&[&other[..HEAD], &file[HEAD..]].concat(), &keys).is_err());
    }

    #[test]
    fn it_can_be_stopped() {
        let keys = Keys::new();
        let mut n = 0;
        let end = seal(&keys, &mut io::repeat(1), &mut io::sink(), |_| {
            n += 1;
            n < 3
        });
        assert_eq!((end.unwrap_err().kind(), n), (io::ErrorKind::Interrupted, 3));
    }
}
