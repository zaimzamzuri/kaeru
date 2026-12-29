//! Which computer is which. Each has a key of its own that never leaves it.

use crate::{Trouble, from_hex, hex};
use std::fmt;

/// The public half of a computer's key. It says which computer it is.
#[derive(Clone, Copy, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub struct Key(pub(crate) [u8; 32]);

impl Key {
    pub fn text(&self) -> String {
        hex(&self.0)
    }
    pub fn read(text: &str) -> Option<Key> {
        from_hex(text).map(Key)
    }
    /// By this a computer is found again in the network when its address is another one. It proves nothing.
    pub fn mark(&self) -> String {
        hex(&self.0[..8])
    }
    /// By this the versions of a file say who made them.
    pub fn number(&self) -> u64 {
        u64::from_be_bytes(self.0[..8].try_into().unwrap_or_default())
    }
}

impl fmt::Debug for Key {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "Key({}…)", self.mark())
    }
}

/// This computer: both halves of its key.
pub struct Identity {
    pub(crate) secret: [u8; 32],
    pub key: Key,
}

impl Identity {
    pub fn new() -> Result<Identity, Trouble> {
        let broken = |e: snow::Error| Trouble::Broken(e.to_string());
        let pair = snow::Builder::new(crate::greet::pattern(crate::greet::TALK)).generate_keypair().map_err(broken)?;
        let sized =
            |half: Vec<u8>| <[u8; 32]>::try_from(half).map_err(|_| Trouble::Broken("a key of another size".into()));
        Ok(Identity { secret: sized(pair.private)?, key: Key(sized(pair.public)?) })
    }

    /// As it is kept. Whoever has these bytes is this computer, so they are sealed before they are written anywhere.
    pub fn bytes(&self) -> Vec<u8> {
        [self.secret, self.key.0].concat()
    }

    pub fn read(bytes: &[u8]) -> Option<Identity> {
        let (secret, public) = bytes.split_at_checked(32)?;
        Some(Identity { secret: secret.try_into().ok()?, key: Key(public.try_into().ok()?) })
    }
}

/// Letters and digits that nobody takes for another one.
const LETTERS: &[u8; 32] = b"23456789ABCDEFGHJKLMNPQRSTUVWXYZ";

/// A code of twelve letters. Nobody guesses 60 bits in the minutes that it is good for.
pub fn new_code() -> String {
    let letters: Vec<char> = platform::random(12).iter().map(|b| char::from(LETTERS[usize::from(b % 32)])).collect();
    letters.chunks(4).map(|four| four.iter().collect::<String>()).collect::<Vec<_>>().join("-")
}

/// The code as the key that both sides mix in. How it was typed does not matter, and letters that are not used stand for the
/// digit that they look like.
pub(crate) fn mixed(code: &str) -> [u8; 32] {
    let typed: String = code.chars().filter(char::is_ascii_alphanumeric).map(|c| c.to_ascii_uppercase()).collect();
    blake3::derive_key("Kaeru 2026-12-29 a code that connects two computers", typed.as_bytes())
}

#[test]
fn keys_and_codes() {
    let (a, b) = (Identity::new().unwrap(), Identity::new().unwrap());
    assert!(a.key != b.key);
    let again = Identity::read(&a.bytes()).unwrap();
    assert!(again.key == a.key && again.secret == a.secret);
    assert_eq!(Key::read(&a.key.text()), Some(a.key));
    assert!(Identity::read(&a.bytes()[1..]).is_none());
    let code = new_code();
    assert_eq!(code.len(), 14, "{code}");
    assert_eq!(mixed(&code), mixed(&code.to_lowercase().replace('-', " ")));
    assert!(mixed(&code) != mixed(&new_code()));
}
