//! Files are cut where their content says so. What is put in or taken out at one place only changes the parts around it, and
//! all others are known already.

use crate::name_of;
use crate::seal::Lock;
use fastcdc::v2020::{FastCDC, Normalization, StreamCDC};
use std::borrow::Cow;
use std::io::{self, Read};

/// Never change these: with other sizes nothing would be known any more, and everything would go once more.
const SMALLEST: usize = 256 << 10;
const USUAL: usize = 1 << 20;
const LARGEST: usize = 4 << 20;
/// A pack is closed when it has this much.
pub const PACK: usize = 16 << 20;
/// `zstd` can do more, but then it is slower than most lines.
const EFFORT: i32 = 3;

/// The checksum of a part, by which it is known.
pub type Sum = [u8; 32];

/// Reads to the end and hands over every part, one after the other. `size` is about how much there is.
pub fn parts<E: From<io::Error>>(
    mut from: impl Read,
    size: u64,
    mut take: impl FnMut(&[u8]) -> Result<(), E>,
) -> Result<(), E> {
    let level = Normalization::Level1;
    if size < LARGEST as u64 {
        // Most files are small, and need no room for large parts.
        let mut whole = Vec::with_capacity(size as usize + 1);
        from.read_to_end(&mut whole)?;
        for part in FastCDC::with_level(&whole, SMALLEST, USUAL, LARGEST, level) {
            take(&whole[part.offset..part.offset + part.length])?;
        }
        return Ok(());
    }
    for part in StreamCDC::with_level(from, SMALLEST, USUAL, LARGEST, level) {
        take(&part.map_err(io::Error::from)?.data)?;
    }
    Ok(())
}

/// Makes a part smaller. If that does not help it stays as it is.
pub fn squeeze(part: &[u8]) -> io::Result<Cow<'_, [u8]>> {
    let small = zstd::bulk::compress(part, EFFORT)?;
    Ok(if small.len() < part.len() { small.into() } else { part.into() })
}

/// Where a part lies in its pack. If `size` and `raw` are the same it was not made smaller.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Spot {
    pub at: u32,
    pub size: u32,
    pub raw: u32,
}

/// Parts that go together. One file for each would be too many: small ones are slow, and cost money at some places.
#[derive(Default)]
pub struct Pack {
    data: Vec<u8>,
    pub parts: Vec<(Sum, Spot)>,
}

/// A pack that is sealed and has its name.
pub struct Sealed {
    pub name: String,
    pub data: Vec<u8>,
    pub parts: Vec<(Sum, Spot)>,
}

impl Pack {
    pub fn is_empty(&self) -> bool {
        self.parts.is_empty()
    }
    pub fn is_full(&self) -> bool {
        self.data.len() >= PACK
    }

    /// `small` is the part after `squeeze`, and `raw` its size before that.
    pub fn add(&mut self, sum: Sum, small: &[u8], raw: usize) {
        let spot = Spot { at: self.data.len() as u32, size: small.len() as u32, raw: raw as u32 };
        self.data.extend_from_slice(small);
        self.parts.push((sum, spot));
    }

    pub fn seal(self, lock: &Lock) -> Result<Sealed, String> {
        let data = lock.seal(&self.data)?;
        Ok(Sealed { name: name_of(&data), data, parts: self.parts })
    }
}

/// Takes one part out of an opened pack.
pub fn take(pack: &[u8], spot: Spot) -> Result<Vec<u8>, String> {
    let (from, to) = (spot.at as usize, spot.at as usize + spot.size as usize);
    let part = pack.get(from..to).ok_or("a part is outside of its pack")?;
    if spot.size == spot.raw {
        return Ok(part.into());
    }
    if spot.raw as usize > LARGEST {
        return Err("a part is too large".into());
    }
    let whole = zstd::bulk::decompress(part, spot.raw as usize).map_err(|e| e.to_string())?;
    if whole.len() == spot.raw as usize { Ok(whole) } else { Err("a part is too short".into()) }
}

/// Where a pack lies.
pub fn place_of(pack: &str) -> String {
    format!("packs/{}/{pack}.age", &pack[..2])
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    fn noise(seed: u64, size: usize) -> Vec<u8> {
        let mut out = vec![0; size];
        blake3::Hasher::new().update(&seed.to_be_bytes()).finalize_xof().fill(&mut out);
        out
    }

    fn cut(data: &[u8], size: u64) -> Vec<Vec<u8>> {
        let mut out = Vec::new();
        parts::<io::Error>(data, size, |part| {
            out.push(part.to_vec());
            Ok(())
        })
        .unwrap();
        out
    }

    #[test]
    fn a_small_change_changes_few_parts() {
        let one = noise(1, 24 << 20);
        let sums = |data: &[u8]| -> Vec<Sum> {
            cut(data, data.len() as u64).iter().map(|p| *blake3::hash(p).as_bytes()).collect()
        };
        let known: HashSet<Sum> = sums(&one).into_iter().collect();
        assert!((8..40).contains(&known.len()), "{} parts", known.len());
        // Some bytes more in the middle move everything behind them.
        let mut two = one.clone();
        two.splice(9_000_000..9_000_000, *b"a frog jumps in");
        let new = sums(&two).iter().filter(|s| !known.contains(*s)).count();
        assert!((1..=3).contains(&new), "{new} new parts");
        assert!(cut(&two, 24 << 20).concat() == two && cut(b"", 0).is_empty());
        assert_eq!(cut(b"small", 5), [b"small"]);
        // A file that grew over the border between the two ways to read keeps its parts, also when it grew meanwhile.
        assert!(cut(&one[..6 << 20], 6 << 20) == cut(&one[..6 << 20], 100));
    }

    #[test]
    fn what_goes_into_a_pack_comes_out_again() {
        let mut pack = Pack::default();
        let all = [noise(2, 300_000), vec![7; 1_000_000], b"x".to_vec()];
        for part in &all {
            pack.add(*blake3::hash(part).as_bytes(), &squeeze(part).unwrap(), part.len());
        }
        assert!(pack.data.len() < 302_000 && !pack.is_full());
        for ((sum, spot), part) in pack.parts.iter().zip(&all) {
            let out = take(&pack.data, *spot).unwrap();
            assert!(out == *part && blake3::hash(&out).as_bytes() == sum);
        }
        // What is damaged is never taken for something else, and never for more memory than there is.
        let spot = pack.parts[1].1;
        assert!(take(&pack.data, Spot { at: u32::MAX, ..spot }).is_err());
        assert!(take(&pack.data, Spot { raw: spot.raw + 1, ..spot }).is_err());
        assert!(take(&pack.data, Spot { raw: u32::MAX, ..spot }).is_err());
    }
}
