//! The lock: `age`, a published format that has its own free program. Nothing of it is made here.
//!
//! Every backup has a pair of keys. With the public one everything is sealed. The secret one opens it, and lies beside the
//! backup, sealed with the user's password. The password itself is stored nowhere.
//!
//! Whoever knows the public key can seal something as well, also the owner of the place. So every date has a mark (HMAC with
//! SHA-256) that only this backup can make: its key follows from the secret one, and nothing follows from it.

use age::pq::{Identity, Recipient};
use age::scrypt;
use age::secrecy::{ExposeSecret, SecretString};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;

/// How hard it is to try out passwords: 2 to the power of this. About a second on a usual computer.
const EFFORT: u8 = 18;
/// A place could ask for so much work that this computer would never come back from it.
const MOST: u8 = 22;

/// Can seal, and not open.
#[derive(Clone)]
pub struct Lock(Recipient);

/// Can open. It is only in memory, while something is brought back.
#[derive(Clone)]
pub struct Key(Identity);

impl Lock {
    pub fn read(public: &str) -> Result<Lock, String> {
        public.parse().map(Lock).map_err(|e| format!("The public key of this backup is damaged: {e}"))
    }

    pub fn seal(&self, data: &[u8]) -> Result<Vec<u8>, String> {
        age::encrypt(&self.0, data).map_err(|e| format!("It could not be sealed: {e}"))
    }
}

/// The keys of a new backup.
pub struct New {
    pub public: String,
    /// The secret one, sealed with the password.
    pub sealed: Vec<u8>,
    pub marker: Marker,
}

pub fn new(password: &str) -> Result<New, String> {
    let key = Key(Identity::generate());
    Ok(New { public: key.public(), sealed: key.with(password)?, marker: key.marker() })
}

/// Marks the dates of a backup, and knows its own marks again.
#[derive(Clone, PartialEq, Eq)]
pub struct Marker(pub [u8; 32]);

fn mac(key: &[u8], data: &[u8]) -> Hmac<Sha256> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("a key of any length is fine");
    mac.update(data);
    mac
}

impl Marker {
    /// The text, and its mark in a line below it.
    pub fn mark(&self, text: &[u8]) -> Vec<u8> {
        let mark = crate::hex(&mac(&self.0, text).finalize().into_bytes());
        [text, b"\n", mark.as_bytes(), b"\n"].concat()
    }

    /// The text, if the mark below it is right.
    pub fn check<'a>(&self, marked: &'a [u8]) -> Result<&'a [u8], String> {
        let wrong =
            || "It was not written by this backup. Somebody else has changed something at the place.".to_string();
        let lines = marked.strip_suffix(b"\n").ok_or_else(wrong)?;
        let at = lines.iter().rposition(|b| *b == b'\n').ok_or_else(wrong)?;
        let mark = std::str::from_utf8(&lines[at + 1..]).ok().and_then(crate::unhex).ok_or_else(wrong)?;
        mac(&self.0, &lines[..at]).verify_slice(&mark).map_err(|_| wrong())?;
        Ok(&lines[..at])
    }
}

fn under(key: &Identity, password: &str) -> Result<Vec<u8>, String> {
    let mut by = scrypt::Recipient::new(SecretString::from(password.to_string()));
    by.set_work_factor(if cfg!(debug_assertions) { 10 } else { EFFORT });
    // With a line end, as the program of `age` writes its keys.
    let text = format!("{}\n", key.to_string().expose_secret());
    age::encrypt(&by, text.as_bytes()).map_err(|e| format!("The key could not be sealed: {e}"))
}

impl Key {
    /// `sealed` is what lies beside the backup. The recovery key opens it as well as the password does.
    pub fn open(sealed: &[u8], password: &str) -> Result<Key, String> {
        let typed = password.trim();
        if typed.to_ascii_uppercase().starts_with("AGE-SECRET-KEY-") {
            let key = typed.to_ascii_uppercase().parse().map(Key);
            return key.map_err(|_| "This recovery key is not complete.".into());
        }
        let mut by = scrypt::Identity::new(SecretString::from(password.to_string()));
        by.set_max_work_factor(MOST);
        let text = age::decrypt(&by, sealed).map_err(|e| match e {
            age::DecryptError::DecryptionFailed | age::DecryptError::KeyDecryptionFailed => {
                "This is not the password of this backup.".to_string()
            }
            e => format!("The key of this backup is damaged: {e}"),
        })?;
        let text = String::from_utf8_lossy(&text);
        text.trim().parse().map(Key).map_err(|e| format!("The key of this backup is damaged: {e}"))
    }

    pub fn unseal(&self, data: &[u8]) -> Result<Vec<u8>, String> {
        age::decrypt(&self.0, data).map_err(|e| format!("It cannot be opened: {e}"))
    }

    /// The public key that belongs to it.
    pub fn public(&self) -> String {
        self.0.to_public().to_string()
    }

    pub fn marker(&self) -> Marker {
        Marker(mac(self.0.to_string().expose_secret().as_bytes(), b"Kaeru dates").finalize().into_bytes().into())
    }

    /// The key as text, for paper or a safe. Whoever has it needs no password.
    pub fn recovery(&self) -> String {
        self.0.to_string().expose_secret().to_string()
    }

    /// The same key under another password.
    pub fn with(&self, password: &str) -> Result<Vec<u8>, String> {
        under(&self.0, password)
    }
}

#[test]
fn only_the_password_opens_it() {
    let New { public, sealed, marker } = new("a red frog").unwrap();
    let lock = Lock::read(&public).unwrap();
    let (one, two) = (lock.seal(b"secret").unwrap(), lock.seal(b"secret").unwrap());
    assert!(one != two && !one.windows(6).any(|w| w == b"secret"), "the same twice looks different");
    let key = Key::open(&sealed, "a red frog").unwrap();
    assert_eq!((key.unseal(&one).unwrap(), key.unseal(&two).unwrap()), (b"secret".to_vec(), b"secret".to_vec()));
    assert_eq!(key.public(), public);
    // Only who has the key can make a mark.
    let marked = marker.mark(b"a date");
    assert_eq!(key.marker().check(&marked).unwrap(), b"a date");
    assert!(key.marker().check(&marked[1..]).is_err() && key.marker().check(b"a date").is_err());
    assert!(new("a red frog").unwrap().marker.check(&marked).is_err());
    assert!(Key::open(&sealed, "a red Frog").is_err_and(|e| e.contains("not the password")));
    // Another password, the same key.
    let again = Key::open(&key.with("a green frog").unwrap(), "a green frog").unwrap();
    assert_eq!(again.unseal(&one).unwrap(), b"secret");
    // The recovery key does the same without a password.
    let paper = key.recovery();
    assert_eq!(Key::open(b"", &format!(" {}\n", paper.to_lowercase())).unwrap().unseal(&one).unwrap(), b"secret");
    assert!(Key::open(&sealed, &paper[..paper.len() - 1]).is_err_and(|e| e.contains("not complete")));
    // One bit is another, or the end is missing.
    let mut wrong = one.clone();
    *wrong.last_mut().unwrap() ^= 1;
    assert!(key.unseal(&wrong).is_err() && key.unseal(&one[..one.len() - 1]).is_err());
    assert!(Lock::read("age1nonsense").is_err() && Key::open(b"nonsense", "x").is_err());
}
