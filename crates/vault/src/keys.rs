//! The two keys of a vault and the two small files in it that say how to get them:
//!
//! - `masterkey.cryptomator` has both keys, wrapped with a key that scrypt makes of the password (AES Key Wrap, RFC 3394).
//! - `vault.cryptomator` says which format the vault has, and is signed with both keys.
//!
//! Names are sealed with AES-SIV (RFC 5297): the same name in the same folder always looks the same, so it can be found.

use aes_kw::KwAes256;
use aes_siv::KeyInit;
use aes_siv::siv::Aes256Siv;
use data_encoding::{BASE32, BASE32_NOPAD, BASE64, BASE64URL, BASE64URL_NOPAD};
use ring::digest::{SHA1_FOR_LEGACY_USE_ONLY, SHA256, digest};
use ring::hmac;
use serde::{Deserialize, Serialize};
use serde_json::json;
use zeroize::Zeroizing;

pub const CONFIG: &str = "vault.cryptomator";
pub const MASTER: &str = "masterkey.cryptomator";
const FORMAT: u32 = 8;
/// Longer sealed names are put into a folder of their own.
const SHORTEN: usize = 220;
/// 32 MB of memory for one try. Phones can still open it.
const COST: u32 = 1 << 15;
const BLOCK: u32 = 8;
/// The number that stands in the file since the format is said in `vault.cryptomator`.
const VERSION: u32 = 999;
const RECOVERY: &str = "KAERU-VAULT-1";

type Result<T> = std::result::Result<T, String>;

pub struct Keys {
    /// For the keys of the files, and for names.
    seals: Zeroizing<[u8; 32]>,
    /// For telling whether something is as it was.
    marks: Zeroizing<[u8; 32]>,
}

#[derive(Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct Master {
    version: u32,
    scrypt_salt: String,
    scrypt_cost_param: u32,
    scrypt_block_size: u32,
    primary_master_key: String,
    hmac_master_key: String,
    version_mac: String,
}

/// What `vault.cryptomator` says.
#[derive(Debug, Clone, PartialEq)]
pub struct Config {
    pub id: String,
    pub shorten: usize,
}

/// The key for the keys, from a password. A person writes ä in one way or in another, and means the same.
fn from_password(password: &str, salt: &[u8], cost: u32, block: u32) -> Result<Zeroizing<[u8; 32]>> {
    // A file that somebody has made up must not use up the memory.
    if !cost.is_power_of_two() || !(2..=1 << 20).contains(&cost) || !(1..=32).contains(&block) {
        return Err(format!("{MASTER} asks for something strange."));
    }
    let params = scrypt::Params::new(cost.trailing_zeros() as u8, block, 1).map_err(|e| e.to_string())?;
    let mut out = Zeroizing::new([0; 32]);
    let password = Zeroizing::new(platform::composed(password).into_owned());
    scrypt::scrypt(password.as_bytes(), salt, &params, &mut *out).map_err(|e| e.to_string())?;
    Ok(out)
}

fn wrapper(key: &[u8; 32]) -> KwAes256 {
    KwAes256::new(key.into())
}

fn random<const N: usize>() -> Zeroizing<[u8; N]> {
    let mut out = Zeroizing::new([0; N]);
    out.copy_from_slice(&Zeroizing::new(platform::random(N)));
    out
}

impl Keys {
    pub fn new() -> Keys {
        Keys { seals: random(), marks: random() }
    }

    pub(crate) fn seals(&self) -> &[u8; 32] {
        &self.seals
    }

    /// Both, one after the other.
    fn both(&self) -> Zeroizing<[u8; 64]> {
        let mut out = Zeroizing::new([0; 64]);
        out[..32].copy_from_slice(&*self.seals);
        out[32..].copy_from_slice(&*self.marks);
        out
    }

    fn from_both(both: &[u8]) -> Option<Keys> {
        let (mut seals, mut marks) = (Zeroizing::new([0; 32]), Zeroizing::new([0; 32]));
        seals.copy_from_slice(both.get(..32)?);
        marks.copy_from_slice(both.get(32..64)?);
        (both.len() == 64).then_some(Keys { seals, marks })
    }

    // The password

    /// `masterkey.cryptomator` for this password.
    pub fn lock(&self, password: &str) -> Result<Vec<u8>> {
        let salt = platform::random(8);
        let wraps = wrapper(&*from_password(password, &salt, COST, BLOCK)?);
        let wrap = |key: &[u8; 32]| {
            let mut out = [0; 40];
            wraps.wrap_key(key, &mut out).map_err(|e| e.to_string())?;
            Ok::<_, String>(BASE64.encode(&out))
        };
        let mark = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &*self.marks), &VERSION.to_be_bytes());
        let master = Master {
            version: VERSION,
            scrypt_salt: BASE64.encode(&salt),
            scrypt_cost_param: COST,
            scrypt_block_size: BLOCK,
            primary_master_key: wrap(&self.seals)?,
            hmac_master_key: wrap(&self.marks)?,
            version_mac: BASE64.encode(mark.as_ref()),
        };
        serde_json::to_vec_pretty(&master).map_err(|e| e.to_string())
    }

    /// Ok(None): it is another password.
    pub fn open(master: &[u8], password: &str) -> Result<Option<Keys>> {
        let broken = || format!("{MASTER} is damaged.");
        let master: Master = serde_json::from_slice(master).map_err(|_| broken())?;
        let read = |text: &str| BASE64.decode(text.as_bytes()).map_err(|_| broken());
        let key =
            from_password(password, &read(&master.scrypt_salt)?, master.scrypt_cost_param, master.scrypt_block_size)?;
        let wraps = wrapper(&key);
        let (seals, marks) = (read(&master.primary_master_key)?, read(&master.hmac_master_key)?);
        if seals.len() != 40 || marks.len() != 40 {
            return Err(broken());
        }
        let mut keys = Keys { seals: Zeroizing::new([0; 32]), marks: Zeroizing::new([0; 32]) };
        let fits =
            wraps.unwrap_key(&seals, &mut *keys.seals).is_ok() && wraps.unwrap_key(&marks, &mut *keys.marks).is_ok();
        if !fits {
            return Ok(None);
        }
        let mark = hmac::Key::new(hmac::HMAC_SHA256, &*keys.marks);
        hmac::verify(&mark, &master.version.to_be_bytes(), &read(&master.version_mac)?).map_err(|_| broken())?;
        Ok(Some(keys))
    }

    // The recovery key

    /// Both keys as a text that can be printed, with a sum at its end that finds mistakes in typing.
    pub fn recovery(&self) -> Zeroizing<String> {
        let both = self.both();
        let sum = digest(&SHA256, &*both);
        let mut all = Zeroizing::new([0; 67]);
        all[..64].copy_from_slice(&*both);
        all[64..].copy_from_slice(&sum.as_ref()[..3]);
        let text = Zeroizing::new(BASE32_NOPAD.encode(&*all));
        let mut out = Zeroizing::new(String::from(RECOVERY));
        for n in (0..text.len()).step_by(6) {
            out.push('-');
            out.push_str(&text[n..(n + 6).min(text.len())]);
        }
        out
    }

    /// None: this text is no recovery key at all, so it is taken for a password.
    pub fn from_recovery(text: &str) -> Option<Result<Keys>> {
        let small: Zeroizing<String> =
            Zeroizing::new(text.chars().filter(|c| c.is_ascii_alphanumeric()).collect::<String>().to_uppercase());
        // Whoever gives the whole file with its explanation means the key in it.
        let begins = RECOVERY.replace('-', "");
        let at = small.rfind(&begins)?;
        let letters: Zeroizing<String> = Zeroizing::new(small[at + begins.len()..].chars().take(108).collect());
        let wrong = || "There is a mistake in this recovery key. Compare it with the paper once more.".to_string();
        let read = || {
            // What looks like one of its letters is taken for it.
            let letters = Zeroizing::new(letters.replace('0', "O").replace('1', "I").replace('8', "B"));
            let all = Zeroizing::new(BASE32_NOPAD.decode(letters.as_bytes()).map_err(|_| wrong())?);
            let keys = all.get(..64).and_then(Keys::from_both).ok_or_else(wrong)?;
            if all.len() == 67 && digest(&SHA256, &all[..64]).as_ref()[..3] == all[64..] {
                Ok(keys)
            } else {
                Err(wrong())
            }
        };
        Some(read())
    }

    // What the vault says of itself

    /// `vault.cryptomator` of a new vault.
    pub fn config(&self, id: &str) -> String {
        let head = json!({ "kid": format!("masterkeyfile:{MASTER}"), "typ": "JWT", "alg": "HS256" });
        let body = json!({ "format": FORMAT, "shorteningThreshold": SHORTEN, "jti": id, "cipherCombo": "SIV_GCM" });
        let text = [head, body].map(|v| BASE64URL_NOPAD.encode(v.to_string().as_bytes())).join(".");
        let mark = hmac::sign(&hmac::Key::new(hmac::HMAC_SHA256, &*self.both()), text.as_bytes());
        format!("{text}.{}", BASE64URL_NOPAD.encode(mark.as_ref()))
    }

    /// Whether the vault belongs to these keys, and what it is like.
    pub fn read_config(&self, text: &str) -> Result<Config> {
        let broken = || format!("{CONFIG} is damaged.");
        let (text, mark) = text.trim().rsplit_once('.').ok_or_else(broken)?;
        let (head, body) = text.split_once('.').ok_or_else(broken)?;
        let part = |text: &str| -> Result<serde_json::Value> {
            let text = BASE64URL_NOPAD.decode(text.trim_end_matches('=').as_bytes()).map_err(|_| broken())?;
            serde_json::from_slice(&text).map_err(|_| broken())
        };
        let (head, body) = (part(head)?, part(body)?);
        let way = match head["alg"].as_str() {
            Some("HS256") => hmac::HMAC_SHA256,
            Some("HS384") => hmac::HMAC_SHA384,
            Some("HS512") => hmac::HMAC_SHA512,
            _ => return Err(broken()),
        };
        let mark = BASE64URL_NOPAD.decode(mark.trim_end_matches('=').as_bytes()).map_err(|_| broken())?;
        hmac::verify(&hmac::Key::new(way, &*self.both()), text.as_bytes(), &mark)
            .map_err(|_| "This key does not belong to the vault in this folder.".to_string())?;
        if body["format"] != FORMAT {
            return Err(format!("This vault has the format {}, and Kaeru knows only {FORMAT}.", body["format"]));
        }
        if body["cipherCombo"] != "SIV_GCM" {
            return Err("This vault was made by an old version of Cryptomator, whose way of sealing files Kaeru does not know. Make a new vault and move the files into it.".into());
        }
        let shorten = body["shorteningThreshold"].as_u64().unwrap_or(SHORTEN as u64) as usize;
        Ok(Config { id: body["jti"].as_str().unwrap_or_default().into(), shorten })
    }

    // Names

    fn siv(&self) -> Aes256Siv {
        // This library wants the key for the marks first.
        let mut both = Zeroizing::new([0; 64]);
        both[..32].copy_from_slice(&*self.marks);
        both[32..].copy_from_slice(&*self.seals);
        Aes256Siv::new((&*both).into())
    }

    /// Where the things in a folder lie, from the number of that folder: `BZ` and `R4VZSS5PEF7TU3PMFIMON5GJRNBDWA`.
    pub fn place(&self, folder: &str) -> (String, String) {
        let none: [&[u8]; 0] = [];
        // It cannot fail for something so short.
        let sealed = self.siv().encrypt(none, folder.as_bytes()).unwrap_or_default();
        let text = BASE32.encode(digest(&SHA1_FOR_LEGACY_USE_ONLY, &sealed).as_ref());
        (text[..2].into(), text[2..].into())
    }

    /// The sealed name of something in the folder with this number.
    pub fn seal_name(&self, name: &str, folder: &str) -> String {
        let name = platform::composed(name);
        let sealed = self.siv().encrypt([folder.as_bytes()], name.as_bytes()).unwrap_or_default();
        format!("{}.c9r", BASE64URL.encode(&sealed))
    }

    /// None: it is not a name from this folder.
    pub fn open_name(&self, sealed: &str, folder: &str) -> Option<String> {
        let sealed = BASE64URL.decode(sealed.strip_suffix(".c9r")?.as_bytes()).ok()?;
        String::from_utf8(self.siv().decrypt([folder.as_bytes()], &sealed).ok()?).ok()
    }
}

impl Default for Keys {
    fn default() -> Self {
        Keys::new()
    }
}

/// The short stand-in for a name that is too long.
pub fn short(sealed: &str) -> String {
    format!("{}.c9s", BASE64URL.encode(digest(&SHA1_FOR_LEGACY_USE_ONLY, sealed.as_bytes()).as_ref()))
}

/// A second copy of `masterkey.cryptomator` has this name, for when the first one gets lost.
pub fn spare(master: &[u8]) -> String {
    format!("{MASTER}.{}.bkup", crate::hex(&digest(&SHA256, master).as_ref()[..4]).to_uppercase())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_password_opens_what_it_has_locked() {
        let keys = Keys::new();
        let master = keys.lock("Gr\u{fc}ner Frosch").unwrap();
        // An ü can be one letter or two.
        for (password, fits) in
            [("Gr\u{fc}ner Frosch", true), ("Gru\u{308}ner Frosch", true), ("gruener Frosch", false)]
        {
            let found = Keys::open(&master, password).unwrap();
            assert_eq!(found.map(|k| *k.both()), fits.then(|| *keys.both()), "{password}");
        }
        assert!(Keys::open(b"{}", "x").is_err());
        let greedy = String::from_utf8(master).unwrap().replace("32768", "1073741824");
        assert!(Keys::open(greedy.as_bytes(), "x").is_err_and(|e| e.contains("strange")));
    }

    #[test]
    fn the_recovery_key_survives_paper() {
        let keys = Keys::new();
        let text = keys.recovery();
        let worn = text.to_lowercase().replace('-', " ").replacen('o', "0", 3);
        for good in [&*text, &worn, &format!("Recovery key of \"KAERU-VAULT-1\":\r\n\r\n    {}\r\n\r\nKeep it.", *text)]
        {
            assert_eq!(*Keys::from_recovery(good).unwrap().unwrap().both(), *keys.both(), "{good}");
        }
        let last = if text.ends_with('A') { "B" } else { "A" };
        assert!(Keys::from_recovery(&format!("{}{last}", &text[..text.len() - 1])).unwrap().is_err());
        assert!(Keys::from_recovery(&text[..60]).unwrap().is_err());
        assert!(Keys::from_recovery("a flat green frog").is_none());
    }

    #[test]
    fn a_vault_knows_its_own_key() {
        let keys = Keys::new();
        let config = keys.config("one");
        assert_eq!(keys.read_config(&config).unwrap(), Config { id: "one".into(), shorten: 220 });
        assert!(Keys::new().read_config(&config).is_err_and(|e| e.contains("does not belong")));
        let (text, _) = config.rsplit_once('.').unwrap();
        assert!(keys.read_config(&format!("{text}.AAAA")).is_err() && keys.read_config("nonsense").is_err());
    }

    #[test]
    fn names() {
        let keys = Keys::new();
        let sealed = keys.seal_name("a\u{308}.txt", "folder");
        assert_eq!(keys.open_name(&sealed, "folder").as_deref(), Some("\u{e4}.txt"));
        assert_eq!(keys.seal_name("\u{e4}.txt", "folder"), sealed, "the same name looks the same");
        assert_eq!(keys.open_name(&sealed, "another"), None);
        assert_eq!(keys.open_name("letter.txt", "folder"), None);
        assert!(keys.seal_name("x", "") != keys.seal_name("x", "f") && keys.place("") != keys.place("f"));
        assert_eq!((keys.place("").0.len(), keys.place("").1.len()), (2, 30));
    }

    /// What another program makes of it is tried with whole vaults, in `tests/others.rs`.
    #[test]
    fn the_short_stand_in_has_28_letters() {
        assert_eq!(short("x.c9r").len(), 28 + 4);
        assert!(spare(b"x").starts_with("masterkey.cryptomator.") && spare(b"x").ends_with(".bkup"));
    }
}
