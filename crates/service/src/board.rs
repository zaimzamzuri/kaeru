//! The clipboard of this computer, for what goes to other computers and comes from them.

use crate::jobs::Jobs;
use sync::clipboard::{About, Clipboard, Given, Tell};

pub struct Board(#[cfg(windows)] Jobs);

impl Board {
    #[cfg(windows)]
    pub fn new(jobs: &Jobs) -> Board {
        Board(jobs.clone())
    }
    #[cfg(not(windows))]
    pub fn new(_: &Jobs) -> Board {
        Board()
    }
}

#[cfg(windows)]
impl Clipboard for Board {
    fn give(&self, entry: Option<i64>) -> Result<Given, String> {
        Ok(match self.0.clips().going(entry)? {
            engine::clips::Going::Clip(data) => Given::Clip(data),
            engine::clips::Going::Files(files) => Given::Files(files),
        })
    }
    fn take(&self, data: &[u8], from: &str) -> Result<(), String> {
        self.0.clips().arrive(data, from)
    }
    fn about(&self, data: &[u8]) -> Result<About, String> {
        let (kind, text, secret) = engine::clips::Clips::about(data)?;
        let kind = match kind {
            engine::clips::Kind::Link => "link",
            engine::clips::Kind::Picture => "picture",
            _ => "text",
        };
        Ok(About { kind: kind.into(), text, secret })
    }
    fn can_listen(&self) -> bool {
        true
    }
    fn listen(&self, tell: Option<Tell>) -> Result<(), String> {
        self.0.clips().relay(tell)
    }
}

/// On a Mac only texts, and only when the user says so.
#[cfg(not(windows))]
impl Clipboard for Board {
    fn give(&self, _: Option<i64>) -> Result<Given, String> {
        let text = platform::clipboard_text().map_err(|e| e.to_string())?;
        if text.is_empty() {
            return Err("There is no text in the clipboard.".into());
        }
        Ok(Given::Clip(sync::clipboard::pack_text(&text)))
    }
    fn take(&self, data: &[u8], _: &str) -> Result<(), String> {
        let text = sync::clipboard::text_of(data).ok_or("On a Mac only texts can go into the clipboard so far.")?;
        platform::set_clipboard_text(&text).map_err(|e| e.to_string())
    }
    fn about(&self, data: &[u8]) -> Result<About, String> {
        let text = sync::clipboard::text_of(data).ok_or("On a Mac only texts can go into the clipboard so far.")?;
        Ok(About { kind: "text".into(), text, secret: false })
    }
    fn can_listen(&self) -> bool {
        false
    }
    fn listen(&self, _: Option<Tell>) -> Result<(), String> {
        Ok(())
    }
}
