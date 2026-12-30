//! What was copied on one computer, for the clipboard of another: by hand, or by itself for those the user has chosen. What
//! comes waits for a click, unless the user has said for that computer that it may go straight into the clipboard. It is only
//! ever in memory, and its text is told to nobody who does not ask for exactly this one.

use super::{Inner, Result, given, spawn};
use crate::clipboard::{Clipboard, Given, MOST};
use crate::locked;
use crate::talk::Conn;
use crate::words::Word;
use platform::now;
use serde::Serialize;
use serde_json::{Value, json};
use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::sync::mpsc::channel;
use std::sync::{Arc, Mutex};

/// So many of one computer wait at most, and so many bytes of all of them.
const WAITING: usize = 10;
const ROOM: usize = 64 << 20;

#[derive(Default)]
pub struct Clipping {
    waiting: Mutex<Vec<Waiting>>,
    next: AtomicI64,
    listening: AtomicBool,
}

struct Waiting {
    id: i64,
    device: i64,
    /// It was sent without a click there. Only the newest of these is worth waiting.
    auto: bool,
    kind: String,
    data: Vec<u8>,
    at: i64,
}

#[derive(Debug, Serialize)]
pub struct ClipView {
    pub id: i64,
    pub device: i64,
    pub name: String,
    pub kind: String,
    pub bytes: usize,
    pub at: i64,
}

impl Inner {
    fn clipboard(&self) -> Result<&Arc<dyn Clipboard>> {
        self.setup.clipboard.as_ref().ok_or_else(|| "There is no clipboard here.".into())
    }

    /// Sends what is in the clipboard, or an entry of its history. Files that were copied go as files.
    pub(super) fn send_clip(self: &Arc<Self>, args: &Value) -> Result<Value> {
        self.needs_on()?;
        let device = self.index.device(given(args, "device")?)?;
        let conn = self.conn(device.n).ok_or_else(|| format!("{} is not connected right now.", device.name))?;
        match self.clipboard()?.give(given(args, "clip")?)? {
            Given::Files(paths) => {
                let id = self.send_new(&json!({ "device": device.n, "paths": paths }))?;
                Ok(json!({ "files": id }))
            }
            Given::Clip(_) if !conn.clips.load(Ordering::Relaxed) => {
                Err(format!("{} has no clipboard. Send it as a file.", device.name))
            }
            Given::Clip(data) if data.len() > MOST => Err("This is too large for that. Send it as a file.".into()),
            Given::Clip(data) => {
                self.up.wait(data.len() as u64, &self.stop);
                conn.say(&Word::Clip { auto: false }, &data).map_err(|e| format!("The connection broke: {e}"))?;
                Ok(json!({ "bytes": data.len() }))
            }
        }
    }

    /// Whether what is copied here has to be told right now.
    pub(super) fn follow_clips(self: &Arc<Self>, on: bool) {
        let Some(clipboard) = &self.setup.clipboard else { return };
        let wanted = on && self.index.devices().is_ok_and(|all| all.iter().any(|d| d.clips_out && !d.paused));
        if self.clipping.listening.swap(wanted, Ordering::SeqCst) == wanted {
            return;
        }
        if !wanted {
            let _ = clipboard.listen(None);
            return;
        }
        let (tell, heard) = channel::<Vec<u8>>();
        let me = Arc::downgrade(self);
        spawn("copied", move || {
            while let Ok(data) = heard.recv() {
                // Whoever copies faster than the line only wants the last one there.
                let data = heard.try_iter().last().unwrap_or(data);
                let Some(me) = me.upgrade() else { return };
                if data.len() > MOST {
                    continue;
                }
                let all = me.index.devices().unwrap_or_default();
                for conn in all.iter().filter(|d| d.clips_out).filter_map(|d| me.conn(d.n)) {
                    if !conn.clips.load(Ordering::Relaxed) {
                        continue;
                    }
                    me.up.wait(data.len() as u64, &me.stop);
                    let _ = conn.say(&Word::Clip { auto: true }, &data);
                }
            }
        });
        if let Err(e) = clipboard.listen(Some(Box::new(move |data| drop(tell.send(data))))) {
            eprintln!("{e}");
            self.clipping.listening.store(false, Ordering::SeqCst);
        }
    }

    pub(super) fn end_clips(&self) {
        if self.clipping.listening.swap(false, Ordering::SeqCst)
            && let Some(clipboard) = &self.setup.clipboard
        {
            let _ = clipboard.listen(None);
        }
    }

    pub(super) fn hear_clip(&self, conn: &Conn, auto: bool, data: Vec<u8>) {
        let Ok(clipboard) = self.clipboard() else { return };
        // Whatever cannot be read is nothing.
        let Ok(about) = clipboard.about(&data) else { return };
        let Ok(device) = self.index.device(conn.device) else { return };
        if device.clips_in && clipboard.take(&data, &device.name).is_ok() {
            return;
        }
        let mut all = locked(&self.clipping.waiting);
        let id = self.clipping.next.fetch_add(1, Ordering::Relaxed) + 1;
        all.retain(|w| !(auto && w.auto && w.device == device.n));
        all.push(Waiting { id, device: device.n, auto, kind: about.kind, data, at: now() });
        while all.iter().filter(|w| w.device == device.n).count() > WAITING {
            let first = all.iter().position(|w| w.device == device.n).unwrap_or(0);
            all.remove(first);
        }
        while all.len() > 1 && all.iter().map(|w| w.data.len()).sum::<usize>() > ROOM {
            all.remove(0);
        }
        drop(all);
        self.changed();
        self.wake();
    }

    fn waiting<T>(&self, id: i64, look: impl FnOnce(&Waiting) -> T) -> Result<T> {
        let all = locked(&self.clipping.waiting);
        all.iter().find(|w| w.id == id).map(look).ok_or_else(|| "This is not there any more.".into())
    }

    /// Into the clipboard here.
    pub(super) fn take_clip(&self, id: i64) -> Result<()> {
        let (data, device) = self.waiting(id, |w| (w.data.clone(), w.device))?;
        let name = self.index.device(device).map(|d| d.name).unwrap_or_default();
        self.clipboard()?.take(&data, &name)?;
        self.drop_clip(Some(id));
        Ok(())
    }

    pub(super) fn drop_clip(&self, id: Option<i64>) {
        locked(&self.clipping.waiting).retain(|w| id.is_some_and(|id| w.id != id));
    }
    pub(super) fn forget_clips(&self, device: i64) {
        locked(&self.clipping.waiting).retain(|w| w.device != device);
    }

    /// What it is, for somebody who wants to see it before.
    pub(super) fn look_at_clip(&self, id: i64) -> Result<Value> {
        let data = self.waiting(id, |w| w.data.clone())?;
        super::value(self.clipboard()?.about(&data)?)
    }

    pub(super) fn clip_views(&self, name: impl Fn(i64) -> String) -> Vec<ClipView> {
        let view = |w: &Waiting| ClipView {
            id: w.id,
            device: w.device,
            name: name(w.device),
            kind: w.kind.clone(),
            bytes: w.data.len(),
            at: w.at,
        };
        locked(&self.clipping.waiting).iter().rev().map(view).collect()
    }
}
