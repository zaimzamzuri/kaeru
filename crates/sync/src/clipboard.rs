//! What this part needs of a clipboard. Whoever owns the clipboard gives it, and then something that was copied can go to
//! another computer.

use serde::Serialize;
use std::path::PathBuf;

/// What is larger goes as a file.
pub const MOST: usize = crate::line::MOST_DATA;

pub enum Given {
    /// All its forms one after the other: a number for the kind, the length in eight bytes, and the data.
    Clip(Vec<u8>),
    /// These files were copied. They are sent as files.
    Files(Vec<PathBuf>),
}

/// What something is, for whoever has to decide about it.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct About {
    /// text, link or picture
    pub kind: String,
    pub text: String,
    /// It looks like a password.
    pub secret: bool,
}

pub type Tell = Box<dyn Fn(Vec<u8>) + Send + Sync>;

pub trait Clipboard: Send + Sync {
    /// What is in it right now, or an entry of its history.
    fn give(&self, entry: Option<i64>) -> Result<Given, String>;
    /// Puts something into it that came from another computer. It is never told as something new.
    fn take(&self, data: &[u8], from: &str) -> Result<(), String>;
    fn about(&self, data: &[u8]) -> Result<About, String>;
    /// Whether it can say by itself that something was copied.
    fn can_listen(&self) -> bool;
    /// Tells everything that is copied from now on, except what nobody should have. None: no more.
    fn listen(&self, tell: Option<Tell>) -> Result<(), String>;
}

/// A text as it goes over the line.
pub fn pack_text(text: &str) -> Vec<u8> {
    [&[1u8][..], &(text.len() as u64).to_le_bytes(), text.as_bytes()].concat()
}

/// The text in something that came over the line, if there is any.
pub fn text_of(mut data: &[u8]) -> Option<String> {
    while let Some((kind, rest)) = data.split_first() {
        let (long, rest) = rest.split_first_chunk::<8>()?;
        let (part, rest) = rest.split_at_checked(usize::try_from(u64::from_le_bytes(*long)).ok()?)?;
        if *kind == 1 {
            return String::from_utf8(part.to_vec()).ok();
        }
        data = rest;
    }
    None
}

#[test]
fn a_text_there_and_back() {
    assert_eq!(text_of(&pack_text("Grüße 🐸")).as_deref(), Some("Grüße 🐸"));
    let before = [&[2, 3, 0, 0, 0, 0, 0, 0, 0][..], b"<b>", &pack_text("b")].concat();
    assert_eq!(text_of(&before).as_deref(), Some("b"));
    for bad in [
        &[1u8][..],
        &[1, 9, 0, 0, 0, 0, 0, 0, 0, 1],
        &[1, 255, 255, 255, 255, 255, 255, 255, 255],
        &[2, 0, 0, 0, 0, 0, 0, 0, 0],
    ] {
        assert_eq!(text_of(bad), None);
    }
}
