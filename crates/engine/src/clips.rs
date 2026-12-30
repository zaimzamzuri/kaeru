//! What was copied: kept only if the user wants it, only on this computer, and sealed so that only this Windows user can read
//! it. Nothing of it ever goes into a log or an event: those only say that something has changed.

use crate::store::now;
use platform::{Clip, Heard, Picture, Watch, copied_now, seal, unseal};
use rusqlite::{Connection, params};
use serde::{Deserialize, Serialize};
use std::collections::VecDeque;
use std::path::{Path, PathBuf};
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, MutexGuard, Weak};

/// What is larger is not kept.
const MOST: usize = 32 << 20;
/// What is larger lies in a file of its own.
const LARGE: usize = 256 << 10;
/// So many letters can be searched and are always at hand. All of it is there when it is needed.
const AT_HAND: usize = 20_000;
/// So many letters are shown in the list.
const SHOWN: usize = 600;
const PAGE: usize = 60;
/// A small picture fits in here.
const SMALL: (u32, u32) = (360, 200);

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct Wishes {
    pub on: bool,
    pub paused: bool,
    pub count: u32,
    /// 0: for as long as there is room.
    pub days: u32,
    pub megabytes: u32,
    pub pictures: bool,
    /// Do not show what looks like a password or a key before it was asked for.
    pub hide: bool,
    /// Files of programs of which nothing is kept.
    pub skip: Vec<String>,
    /// The keys that open the small list, or nothing.
    pub keys: String,
}

impl Default for Wishes {
    fn default() -> Self {
        let skip = ["KeePass.exe", "KeePassXC.exe", "1Password.exe", "Bitwarden.exe"].map(String::from).to_vec();
        let keys = "Win+Shift+V".into();
        Wishes {
            on: false,
            paused: false,
            count: 500,
            days: 30,
            megabytes: 200,
            pictures: true,
            hide: true,
            skip,
            keys,
        }
    }
}

impl Wishes {
    pub fn sane(mut self) -> Wishes {
        self.count = self.count.clamp(10, 5_000);
        self.days = self.days.min(3_650);
        self.megabytes = self.megabytes.clamp(10, 10_000);
        self.skip = self.skip.iter().map(|s| s.trim().to_string()).filter(|s| !s.is_empty()).collect();
        self
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    Text,
    Link,
    Picture,
    Files,
}

/// The sealed part of an entry that is always at hand.
#[derive(Debug, Clone, Serialize, Deserialize)]
struct Head {
    kind: Kind,
    text: String,
    /// There is more text than that.
    more: bool,
    /// The file of the program it came from, and what people call it.
    from: Option<(String, String)>,
    secret: bool,
    width: u32,
    height: u32,
    files: usize,
    /// It has looks: letters of another size, colours, tables.
    #[serde(default)]
    rich: bool,
    /// To know it again. It stays under the seal, because it would tell a short text.
    print: String,
}

#[derive(Debug, Clone)]
struct Entry {
    id: i64,
    at: i64,
    pinned: bool,
    bytes: i64,
    head: Head,
}

/// An entry as others see it.
#[derive(Debug, Clone, Serialize)]
pub struct View {
    pub id: i64,
    pub at: i64,
    pub pinned: bool,
    pub bytes: i64,
    pub kind: Kind,
    /// Empty if it is hidden.
    pub text: String,
    pub more: bool,
    pub hidden: bool,
    pub from: Option<String>,
    pub program: Option<String>,
    pub width: u32,
    pub height: u32,
    pub files: usize,
    pub rich: bool,
}

#[derive(Debug, Clone, Serialize)]
pub struct List {
    pub clips: Vec<View>,
    /// How many fit the search, how many there are, and how much room they take.
    pub found: usize,
    pub all: usize,
    pub bytes: i64,
}

struct Book {
    db: Connection,
    entries: Vec<Entry>,
}

pub struct Clips {
    dir: PathBuf,
    book: Mutex<Option<Book>>,
    watch: Mutex<Option<Watch>>,
    wishes: Mutex<Wishes>,
    /// Whoever wants to hear of everything that is copied, to take it to another computer.
    relay: Mutex<Option<Relay>>,
    /// What came from other computers lately. It never goes back by itself, also if another program copies it once more.
    came: Mutex<VecDeque<blake3::Hash>>,
    changed: Box<dyn Fn() + Send + Sync>,
    me: Weak<Clips>,
}

pub type Relay = Box<dyn Fn(Vec<u8>) + Send + Sync>;

/// Something for another computer.
pub enum Going {
    /// All its forms, packed.
    Clip(Vec<u8>),
    Files(Vec<PathBuf>),
}

/// So much of what came from other computers is known again.
const KNOWN: usize = 50;

type Result<T> = std::result::Result<T, String>;

fn say(e: impl std::fmt::Display) -> String {
    format!("The clipboard history cannot be used: {e}")
}

/// Whether a text looks like a password or a key. It only hides the text, so being wrong does no harm.
fn looks_secret(text: &str) -> bool {
    let text = text.trim();
    const BEGIN: [&str; 9] = ["sk-", "sk_", "ghp_", "gho_", "github_pat_", "xoxb-", "AKIA", "AIza", "-----BEGIN"];
    if BEGIN.iter().any(|b| text.starts_with(b)) && text.len() >= 16 {
        return true;
    }
    if text.len() < 10 || text.len() > 200 || text.contains(char::is_whitespace) {
        return false;
    }
    // Links, paths, mail addresses, names of files.
    let word = |part: &str| !part.is_empty() && part.chars().all(|c| c.is_alphanumeric() || "-_".contains(c));
    let name = text.split('.').count() > 1 && text.split('.').all(word);
    if text.contains("://") || text.contains(":\\") || text.contains('/') || name {
        return false;
    }
    if text.split('@').count() == 2 && text.split('@').all(|p| p.split('.').all(word)) {
        return false;
    }
    let has = |f: fn(&char) -> bool| usize::from(text.chars().any(|c| f(&c)));
    let kinds = has(|c| c.is_ascii_lowercase())
        + has(|c| c.is_ascii_uppercase())
        + has(|c| c.is_ascii_digit())
        + has(|c| c.is_ascii_punctuation());
    kinds >= 3 && has(|c| c.is_ascii_digit()) == 1
}

fn is_link(text: &str) -> bool {
    let text = text.trim();
    let starts = ["http://", "https://", "mailto:", "www."].iter().any(|s| text.to_lowercase().starts_with(s));
    starts && text.len() > 8 && !text.contains(char::is_whitespace)
}

/// The first letters, never half of one.
fn first(text: &str, most: usize) -> String {
    text.chars().take(most).collect()
}

fn to_png(picture: &Picture, quick: bool) -> Result<Vec<u8>> {
    let mut out = Vec::new();
    let mut coder = png::Encoder::new(&mut out, picture.width, picture.height);
    coder.set_color(png::ColorType::Rgba);
    coder.set_depth(png::BitDepth::Eight);
    coder.set_compression(if quick { png::Compression::Fast } else { png::Compression::Balanced });
    coder.write_header().and_then(|mut w| w.write_image_data(&picture.dots)).map_err(|e| e.to_string())?;
    Ok(out)
}

fn from_png(data: &[u8]) -> Result<Picture> {
    let mut coder = png::Decoder::new(std::io::Cursor::new(data));
    coder.set_transformations(png::Transformations::normalize_to_color8() | png::Transformations::ALPHA);
    coder.set_limits(png::Limits { bytes: 1 << 29 });
    let mut reader = coder.read_info().map_err(|e| e.to_string())?;
    let mut dots = vec![0; reader.output_buffer_size().ok_or("This picture is too large.")?];
    let about = reader.next_frame(&mut dots).map_err(|e| e.to_string())?;
    dots.truncate(about.buffer_size());
    if about.color_type == png::ColorType::GrayscaleAlpha {
        dots = dots.as_chunks::<2>().0.iter().flat_map(|[g, a]| [*g, *g, *g, *a]).collect();
    }
    Ok(Picture { width: about.width, height: about.height, dots })
}

fn base64(data: &[u8]) -> String {
    const LETTERS: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
    let mut out = String::with_capacity(data.len().div_ceil(3) * 4);
    for part in data.chunks(3) {
        let all = part.iter().enumerate().fold(0u32, |n, (i, b)| n | u32::from(*b) << (16 - 8 * i));
        for i in 0..4 {
            let letter = LETTERS[(all >> (18 - 6 * i)) as usize & 63];
            out.push(if i <= part.len() { letter.into() } else { '=' });
        }
    }
    out
}

/// Each dot is the middle of all that fall on it.
fn smaller(p: &Picture) -> Picture {
    let by = (f64::from(p.width) / f64::from(SMALL.0)).max(f64::from(p.height) / f64::from(SMALL.1)).max(1.0);
    let (width, height) = ((f64::from(p.width) / by).max(1.0) as u32, (f64::from(p.height) / by).max(1.0) as u32);
    let mut dots = Vec::with_capacity((width * height * 4) as usize);
    let part = |i: u32, all: u32, of: u32| {
        let from = (u64::from(i) * u64::from(of) / u64::from(all)) as usize;
        let to = (u64::from(i + 1) * u64::from(of) / u64::from(all)) as usize;
        from..to.max(from + 1)
    };
    for y in 0..height {
        for x in 0..width {
            let (mut sum, mut count) = ([0u64; 4], 0);
            for sy in part(y, height, p.height) {
                for sx in part(x, width, p.width) {
                    let at = (sy * p.width as usize + sx) * 4;
                    for (s, d) in sum.iter_mut().zip(&p.dots[at..at + 4]) {
                        *s += u64::from(*d);
                    }
                    count += 1;
                }
            }
            dots.extend(sum.map(|s| (s / count) as u8));
        }
    }
    Picture { width, height, dots }
}

/// All forms of a clip one after the other, each with its kind and its length before it.
fn pack(clip: &Clip) -> Vec<u8> {
    let files = (!clip.files.is_empty()).then(|| serde_json::to_vec(&clip.files).unwrap_or_default());
    let parts = [
        clip.text.as_ref().map(|t| t.as_bytes().to_vec()),
        clip.html.clone(),
        clip.rtf.clone(),
        clip.png.clone(),
        files,
    ];
    let mut out = Vec::new();
    for (kind, part) in (1u8..).zip(parts) {
        if let Some(part) = part {
            out.push(kind);
            out.extend((part.len() as u64).to_le_bytes());
            out.extend(part);
        }
    }
    out
}

/// By this it is known again. The looks do not count: other programs like to leave them out.
fn sum_of(clip: &Clip) -> blake3::Hash {
    match (&clip.text, &clip.png) {
        (Some(text), _) => blake3::hash(text.replace("\r\n", "\n").as_bytes()),
        (None, Some(png)) => blake3::hash(png),
        (None, None) => blake3::hash(b""),
    }
}

fn unpack(mut data: &[u8]) -> Option<Clip> {
    let mut clip = Clip::default();
    while let Some((kind, rest)) = data.split_first() {
        let (long, rest) = rest.split_first_chunk::<8>()?;
        let (part, rest) = rest.split_at_checked(usize::try_from(u64::from_le_bytes(*long)).ok()?)?;
        match kind {
            1 => clip.text = Some(String::from_utf8(part.to_vec()).ok()?),
            2 => clip.html = Some(part.to_vec()),
            3 => clip.rtf = Some(part.to_vec()),
            4 => clip.png = Some(part.to_vec()),
            5 => clip.files = serde_json::from_slice(part).ok()?,
            _ => return None,
        }
        data = rest;
    }
    Some(clip)
}

impl Book {
    fn open(dir: &Path) -> Result<Book> {
        std::fs::create_dir_all(dir).map_err(say)?;
        let db = Connection::open(dir.join("clips.db")).map_err(say)?;
        db.execute_batch(
            "PRAGMA journal_mode = WAL; PRAGMA synchronous = NORMAL; PRAGMA secure_delete = ON;
             CREATE TABLE IF NOT EXISTS clips (
                id INTEGER PRIMARY KEY AUTOINCREMENT, at INTEGER NOT NULL, pinned INTEGER NOT NULL DEFAULT 0,
                bytes INTEGER NOT NULL, head BLOB NOT NULL, small BLOB, body BLOB
             ) STRICT;",
        )
        .map_err(say)?;
        let entries = {
            let mut all = db.prepare("SELECT id, at, pinned, bytes, head FROM clips ORDER BY at").map_err(say)?;
            let rows = all
                .query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?, r.get::<_, Vec<u8>>(4)?)))
                .map_err(say)?;
            // What another user or another computer has sealed cannot be read here, and is left alone.
            rows.flatten()
                .filter_map(|(id, at, pinned, bytes, head)| {
                    let head = serde_json::from_slice(&unseal(&head).ok()?).ok()?;
                    Some(Entry { id, at, pinned, bytes, head })
                })
                .collect()
        };
        Ok(Book { db, entries })
    }

    fn remove(&mut self, dir: &Path, ids: &[i64]) -> Result<()> {
        for id in ids {
            self.db.execute("DELETE FROM clips WHERE id = ?1", [id]).map_err(say)?;
            let _ = std::fs::remove_file(dir.join(id.to_string()));
        }
        self.entries.retain(|e| !ids.contains(&e.id));
        Ok(())
    }

    /// Lets go of what is too old or too much. What is pinned stays.
    fn tidy(&mut self, dir: &Path, wishes: &Wishes) -> Result<bool> {
        let oldest = if wishes.days == 0 { 0 } else { now() - i64::from(wishes.days) * 86_400_000 };
        let (mut count, mut bytes) = (0, 0);
        self.entries.sort_by_key(|e| e.at);
        let mut gone = Vec::new();
        for e in self.entries.iter().rev().filter(|e| !e.pinned) {
            (count, bytes) = (count + 1, bytes + e.bytes);
            if e.at < oldest || count > wishes.count || bytes > i64::from(wishes.megabytes) << 20 {
                gone.push(e.id);
            }
        }
        self.remove(dir, &gone)?;
        Ok(!gone.is_empty())
    }
}

impl Clips {
    /// `changed` is called when the list is another one than before.
    pub fn new(data: &Path, changed: impl Fn() + Send + Sync + 'static) -> Arc<Clips> {
        Arc::new_cyclic(|me| Clips {
            dir: data.join("clips"),
            book: Mutex::default(),
            watch: Mutex::default(),
            wishes: Mutex::default(),
            relay: Mutex::default(),
            came: Mutex::default(),
            changed: Box::new(changed),
            me: me.clone(),
        })
    }

    /// Does what the settings say from now on.
    pub fn follow(&self, wishes: &Wishes) -> Result<()> {
        *self.wishes.lock().unwrap() = wishes.clone();
        let mut watch = self.watch.lock().unwrap();
        if !wishes.on && self.relay.lock().unwrap().is_none() {
            *watch = None;
        } else if watch.is_none() {
            // Sealing a large picture takes a moment. Meanwhile the next thing can be copied already.
            let (tell, hear) = channel::<Heard>();
            let me = self.me.clone();
            let work = move || {
                for heard in hear {
                    let Some(me) = me.upgrade() else { return };
                    if let Heard::Copied(clip, from) = heard
                        && let Err(e) = me.add(*clip, from)
                    {
                        eprintln!("{e}");
                    }
                }
            };
            std::thread::Builder::new().name("clips".into()).spawn(work).map_err(say)?;
            *watch = Some(Self::listen(tell).map_err(say)?);
        }
        drop(watch);
        // Fewer or for a shorter time than before.
        if self.dir.join("clips.db").exists() {
            let mut book = self.book()?;
            if let Some(book) = book.as_mut()
                && book.tidy(&self.dir, wishes)?
            {
                (self.changed)();
            }
        }
        Ok(())
    }

    fn listen(tell: Sender<Heard>) -> std::io::Result<Watch> {
        Watch::start(MOST, move |heard| drop(tell.send(heard)))
    }

    fn book(&self) -> Result<MutexGuard<'_, Option<Book>>> {
        let mut book = self.book.lock().unwrap();
        if book.is_none() {
            *book = Some(Book::open(&self.dir)?);
        }
        Ok(book)
    }

    /// Tells somebody everything that is copied from now on, except what looks like a password and what is never kept. None:
    /// no more. The history is a wish of its own.
    pub fn relay(&self, to: Option<Relay>) -> Result<()> {
        *self.relay.lock().unwrap() = to;
        let wishes = self.wishes.lock().unwrap().clone();
        self.follow(&wishes)
    }

    /// Something for another computer: an entry, or what is in the clipboard right now.
    pub fn going(&self, entry: Option<i64>) -> Result<Going> {
        let mut clip = match entry {
            Some(id) => self.body(id)?,
            None => {
                let busy = |e| format!("The clipboard is in use by another program: {e}");
                match copied_now(MOST).map_err(busy)? {
                    Some(Heard::Copied(clip, _)) => *clip,
                    Some(Heard::KeepOut) => {
                        return Err("The program that this comes from does not want it to go anywhere.".into());
                    }
                    Some(Heard::TooLarge) => return Err("This is too large for that. Send it as a file.".into()),
                    None => return Err("There is nothing in the clipboard that can be sent.".into()),
                }
            }
        };
        if !clip.files.is_empty() {
            return Ok(Going::Files(clip.files));
        }
        if let (None, Some(p)) = (&clip.png, clip.picture.take()) {
            clip.png = Some(to_png(&p, p.dots.len() > 8 << 20)?);
        }
        Ok(Going::Clip(pack(&clip)))
    }

    /// What came from another computer. Names of files are left out: there they lead to nothing.
    fn arrived(data: &[u8]) -> Result<Clip> {
        let mut clip = unpack(data).ok_or("This cannot be read.")?;
        clip.files.clear();
        if let Some(png) = clip.png.as_deref().filter(|_| clip.text.is_none()) {
            clip.picture = Some(from_png(png)?);
        }
        if clip.text.is_none() && clip.picture.is_none() {
            return Err("There is nothing in it.".into());
        }
        Ok(clip)
    }

    /// Its kind, its text, and whether that looks like a password.
    pub fn about(data: &[u8]) -> Result<(Kind, String, bool)> {
        let clip = Self::arrived(data)?;
        let Some(text) = clip.text else { return Ok((Kind::Picture, String::new(), false)) };
        let kind = if is_link(&text) { Kind::Link } else { Kind::Text };
        Ok((kind, first(&text, AT_HAND), looks_secret(&text)))
    }

    /// Puts something from another computer into the clipboard, and into the history if there is one.
    pub fn arrive(&self, data: &[u8], from: &str) -> Result<()> {
        let clip = Self::arrived(data)?;
        {
            let mut came = self.came.lock().unwrap();
            came.push_front(sum_of(&clip));
            came.truncate(KNOWN);
        }
        self.put(clip.clone())?;
        let wishes = self.wishes.lock().unwrap().clone();
        if wishes.on && !wishes.paused && (clip.text.is_some() || wishes.pictures) {
            self.keep_clip(clip, Some((String::new(), from.into())), &wishes)?;
        }
        Ok(())
    }

    fn put(&self, clip: Clip) -> Result<()> {
        let watch = self.watch.lock().unwrap();
        match &*watch {
            Some(watch) => watch.put(clip),
            None => Watch::start(0, |_| {}).and_then(|w| w.put(clip)),
        }
        .map_err(|e| format!("The clipboard is in use by another program: {e}"))
    }

    /// Keeps something that was copied, if it is wanted, and tells whoever takes it to another computer.
    fn add(&self, clip: Clip, from: Option<(String, String)>) -> Result<()> {
        let wishes = self.wishes.lock().unwrap().clone();
        let left_out = from.as_ref().is_some_and(|f| wishes.skip.iter().any(|s| s.eq_ignore_ascii_case(&f.0)));
        let picture = clip.png.is_some() || clip.picture.is_some();
        if wishes.paused || left_out || picture && !wishes.pictures {
            return Ok(());
        }
        self.keep_clip(clip, from, &wishes)
    }

    fn keep_clip(&self, mut clip: Clip, from: Option<(String, String)>, wishes: &Wishes) -> Result<()> {
        let mut seen = clip.picture.take();
        if let (None, Some(p)) = (&clip.png, &seen) {
            clip.png = Some(to_png(p, p.dots.len() > 8 << 20)?);
        }
        if let (Some(png), None) = (&clip.png, &seen) {
            seen = Some(from_png(png)?);
        }
        let body = pack(&clip);
        if body.len() > MOST {
            return Ok(());
        }
        let secret = clip.text.as_deref().is_some_and(looks_secret);
        let fresh = || !self.came.lock().unwrap().contains(&sum_of(&clip));
        if clip.files.is_empty()
            && !secret
            && let Some(relay) = &*self.relay.lock().unwrap()
            && fresh()
        {
            relay(body.clone());
        }
        if !wishes.on {
            return Ok(());
        }
        let names = || clip.files.iter().map(|f| f.to_string_lossy()).collect::<Vec<_>>().join("\n");
        let text = clip.text.clone().unwrap_or_else(names);
        let kind = match () {
            () if !clip.files.is_empty() => Kind::Files,
            () if seen.is_some() => Kind::Picture,
            () if is_link(&text) => Kind::Link,
            () => Kind::Text,
        };
        let head = Head {
            kind,
            more: text.chars().nth(AT_HAND).is_some(),
            secret: kind == Kind::Text && looks_secret(&text),
            text: first(&text, AT_HAND),
            from,
            width: seen.as_ref().map_or(0, |p| p.width),
            height: seen.as_ref().map_or(0, |p| p.height),
            files: clip.files.len(),
            rich: clip.html.is_some() || clip.rtf.is_some(),
            print: blake3::hash(&body).to_hex().to_string(),
        };
        let small = seen.map(|p| to_png(&smaller(&p), false)).transpose()?;
        self.keep(head, &body, small.as_deref(), wishes)?;
        (self.changed)();
        Ok(())
    }

    fn keep(&self, head: Head, body: &[u8], small: Option<&[u8]>, wishes: &Wishes) -> Result<()> {
        let mut book = self.book()?;
        let book = book.as_mut().ok_or("closed")?;
        let at = now();
        if let Some(e) = book.entries.iter_mut().find(|e| e.head.print == head.print) {
            // It was copied before. That one comes to the top again.
            e.at = at;
            book.db.execute("UPDATE clips SET at = ?1 WHERE id = ?2", params![at, e.id]).map_err(say)?;
            return Ok(());
        }
        let sealed = |d: &[u8]| seal(d).map_err(say);
        let (sealed_head, small) = (sealed(&serde_json::to_vec(&head).map_err(say)?)?, small.map(sealed).transpose()?);
        let body = sealed(body)?;
        let bytes = (sealed_head.len() + small.as_ref().map_or(0, Vec::len) + body.len()) as i64;
        let inside = (body.len() <= LARGE).then_some(&body);
        let add = "INSERT INTO clips (at, bytes, head, small, body) VALUES (?1, ?2, ?3, ?4, ?5)";
        book.db.execute(add, params![at, bytes, sealed_head, small, inside]).map_err(say)?;
        let id = book.db.last_insert_rowid();
        if inside.is_none()
            && let Err(e) = std::fs::write(self.dir.join(id.to_string()), &body)
        {
            book.remove(&self.dir, &[id])?;
            return Err(say(e));
        }
        book.entries.push(Entry { id, at, pinned: false, bytes, head });
        book.tidy(&self.dir, wishes).map(drop)
    }

    /// A page of the list: what is pinned first, and then the newest first.
    pub fn list(&self, search: &str, kind: Option<Kind>, from: usize) -> Result<List> {
        let wishes = self.wishes.lock().unwrap().clone();
        let mut book = self.book()?;
        let book = book.as_mut().ok_or("closed")?;
        book.tidy(&self.dir, &wishes)?;
        let words: Vec<String> = search.to_lowercase().split_whitespace().map(String::from).collect();
        let fits = |e: &&Entry| {
            let is = kind.is_none_or(|k| k == e.head.kind);
            // Somebody who looks over a shoulder must not find out a password by searching for it.
            let shown = if e.head.secret && wishes.hide { "" } else { &e.head.text };
            let from = e.head.from.as_ref().map_or("", |f| &f.1);
            is && (words.is_empty() || {
                let all = format!("{shown}\n{from}").to_lowercase();
                words.iter().all(|w| all.contains(w))
            })
        };
        let mut found: Vec<&Entry> = book.entries.iter().filter(fits).collect();
        found.sort_by_key(|e| (!e.pinned, -e.at, -e.id));
        let view = |e: &&Entry| {
            let hidden = e.head.secret && wishes.hide;
            View {
                id: e.id,
                at: e.at,
                pinned: e.pinned,
                bytes: e.bytes,
                kind: e.head.kind,
                text: if hidden { String::new() } else { first(&e.head.text, SHOWN) },
                more: e.head.more || e.head.text.chars().nth(SHOWN).is_some(),
                hidden,
                from: e.head.from.as_ref().map(|f| f.1.clone()),
                program: e.head.from.as_ref().map(|f| f.0.clone()),
                width: e.head.width,
                height: e.head.height,
                files: e.head.files,
                rich: e.head.rich,
            }
        };
        Ok(List {
            clips: found.iter().skip(from).take(PAGE).map(view).collect(),
            found: found.len(),
            all: book.entries.len(),
            bytes: book.entries.iter().map(|e| e.bytes).sum(),
        })
    }

    fn body(&self, id: i64) -> Result<Clip> {
        let mut book = self.book()?;
        let book = book.as_mut().ok_or("closed")?;
        let inside: Option<Vec<u8>> = book
            .db
            .query_row("SELECT body FROM clips WHERE id = ?1", [id], |r| r.get(0))
            .map_err(|_| "This entry is not there any more.".to_string())?;
        let body = match inside {
            Some(body) => body,
            None => std::fs::read(self.dir.join(id.to_string())).map_err(say)?,
        };
        unpack(&unseal(&body).map_err(say)?).ok_or(say("an entry is damaged"))
    }

    /// Puts an entry into the clipboard again. `plain`: only its text, without looks.
    pub fn copy(&self, id: i64, plain: bool) -> Result<()> {
        let mut clip = self.body(id)?;
        if plain {
            clip = Clip { text: clip.text, ..Clip::default() };
            if clip.text.is_none() {
                return Err("There is no text in it.".into());
            }
        }
        clip.picture = clip.png.as_deref().and_then(|p| from_png(p).ok());
        self.put(clip)?;
        let mut book = self.book()?;
        let book = book.as_mut().ok_or("closed")?;
        let at = now();
        book.db.execute("UPDATE clips SET at = ?1 WHERE id = ?2", params![at, id]).map_err(say)?;
        if let Some(e) = book.entries.iter_mut().find(|e| e.id == id) {
            e.at = at;
        }
        (self.changed)();
        Ok(())
    }

    /// All of its text, for somebody who wants to see it.
    pub fn text(&self, id: i64) -> Result<String> {
        let clip = self.body(id)?;
        Ok(clip.text.unwrap_or_default())
    }

    /// Its small picture, as a page can show it.
    pub fn small(&self, id: i64) -> Result<String> {
        let mut book = self.book()?;
        let book = book.as_mut().ok_or("closed")?;
        let small: Option<Vec<u8>> = book
            .db
            .query_row("SELECT small FROM clips WHERE id = ?1", [id], |r| r.get(0))
            .map_err(|_| "This entry is not there any more.".to_string())?;
        let small = unseal(&small.ok_or("This is no picture.")?).map_err(say)?;
        Ok(format!("data:image/png;base64,{}", base64(&small)))
    }

    pub fn pin(&self, id: i64, on: bool) -> Result<()> {
        let mut book = self.book()?;
        let book = book.as_mut().ok_or("closed")?;
        book.db.execute("UPDATE clips SET pinned = ?1 WHERE id = ?2", params![on, id]).map_err(say)?;
        if let Some(e) = book.entries.iter_mut().find(|e| e.id == id) {
            e.pinned = on;
        }
        (self.changed)();
        Ok(())
    }

    pub fn delete(&self, id: i64) -> Result<()> {
        self.book()?.as_mut().ok_or("closed")?.remove(&self.dir, &[id])?;
        (self.changed)();
        Ok(())
    }

    /// Forgets everything, or everything that is not pinned.
    pub fn clear(&self, pinned: bool) -> Result<()> {
        let mut book = self.book()?;
        let open = book.as_mut().ok_or("closed")?;
        if pinned {
            // Also what could not be read here.
            *book = None;
            match std::fs::remove_dir_all(&self.dir) {
                Err(e) if e.kind() != std::io::ErrorKind::NotFound => return Err(say(e)),
                _ => {}
            }
        } else {
            let ids: Vec<i64> = open.entries.iter().filter(|e| !e.pinned).map(|e| e.id).collect();
            open.remove(&self.dir, &ids)?;
        }
        drop(book);
        (self.changed)();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn what_looks_like_a_password() {
        for yes in
            ["Tr0ub4dor&3xyz", "sk-proj-abcdefghijklmnop", "ghp_16C7e42F292c6912E7710c838347Ae178B4a", "aB3$kk29Qm"]
        {
            assert!(looks_secret(yes), "{yes}");
        }
        for no in [
            "Hello there, how are you?",
            "https://example.com/A1b2C3?x=1",
            r"C:\Users\A1\file.txt",
            "Some.One99@example.com",
            "Kaeru-0.1.0.exe",
            "abcdefghijkl",
            "short1A",
            "+60 12-345 6789",
        ] {
            assert!(!looks_secret(no), "{no}");
        }
        assert!(is_link("https://zaimzamzuri.my/") && is_link(" www.example.com ") && !is_link("https://a b.com/x"));
    }

    #[test]
    fn packed_and_unpacked() {
        let clip = Clip {
            text: Some("ä text".into()),
            html: Some(b"<b>".to_vec()),
            files: vec![r"C:\a.txt".into()],
            ..Clip::default()
        };
        assert_eq!(unpack(&pack(&clip)), Some(clip));
        assert_eq!((unpack(&[1, 9, 0, 0]), unpack(&[9; 40])), (None, None));
    }

    #[test]
    fn letters_for_a_page() {
        let all = ["", "f", "fo", "foo", "foob", "fooba", "foobar"].map(|t| base64(t.as_bytes()));
        assert_eq!(all, ["", "Zg==", "Zm8=", "Zm9v", "Zm9vYg==", "Zm9vYmE=", "Zm9vYmFy"]);
    }

    #[test]
    fn pictures_become_small_and_come_back() {
        let dots = (0..800u32 * 100).flat_map(|i| [(i % 800 / 4) as u8, 7, 9, 255]).collect();
        let picture = Picture { width: 800, height: 100, dots };
        assert_eq!(from_png(&to_png(&picture, true).unwrap()).unwrap(), picture);
        let small = smaller(&picture);
        assert_eq!((small.width, small.height), (360, 45));
        assert_eq!((small.dots.len(), small.dots[1], small.dots[3]), (360 * 45 * 4, 7, 255));
        assert_eq!(smaller(&small), small);
    }
}
