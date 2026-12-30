//! The door: TLS, HTTP, and one question before every answer. Who is it, may they, and does it really come from Kaeru's own page?

use crate::back::Back;
use crate::change::{self, Moved};
use crate::files::{self, Part};
use crate::hub::Inner;
use crate::keep::{Guest, May, Shared, What};
use crate::places::{No, Root};
use crate::put::{New, PIECE, Wrong};
use http_body_util::{BodyExt, Limited};
use hyper::body::{Body, Bytes, Frame, Incoming, SizeHint};
use hyper::header::{self, HeaderMap, HeaderValue};
use hyper::service::service_fn;
use hyper::{Method, Request, Response, StatusCode};
use hyper_util::rt::{TokioIo, TokioTimer};
use serde::de::DeserializeOwned;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::io::{self, Write};
use std::net::{IpAddr, SocketAddr};
use std::pin::Pin;
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::task::{Context, Poll};
use std::time::Duration;
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::mpsc::{Receiver, Sender, channel};
use tokio::sync::watch;
use tokio::time::timeout;
use tokio_rustls::TlsAcceptor;

/// So many can be connected at once, and so many from one address.
const MOST: usize = 128;
const EACH: usize = 32;
const GREET: Duration = Duration::from_secs(10);
/// How long, and for how many bytes, somebody is heard out whose question has its answer already.
const LINGER: Duration = Duration::from_secs(3);
const MOST_REST: usize = 16 << 20;
/// A question has to be there after this time, and whoever has none for so long is let go.
const ASK: Duration = Duration::from_secs(30);
/// Somebody who takes nothing of an answer for so long, such as a film that was paused, has to ask again.
const TAKE: Duration = Duration::from_secs(300);
const GIVE: Duration = Duration::from_secs(60);
const WORDS: usize = 256 << 10;
const CHUNK: usize = 512 << 10;
/// So many archives are packed at the same time.
const PACKS: usize = 3;
/// The browser keeps this to itself: no program in a page can read it, and no other page can use it.
const COOKIE: &str = "__Host-kaeru";

const PAGE: &str = include_str!("../page/index.html");
const FILES: [(&str, &str, &str); 4] = [
    ("/page.js", "text/javascript; charset=utf-8", include_str!("../page/page.js")),
    ("/page.css", "text/css; charset=utf-8", include_str!("../page/page.css")),
    ("/frog.svg", "image/svg+xml", include_str!("../page/frog.svg")),
    ("/app.webmanifest", "application/manifest+json", include_str!("../page/app.webmanifest")),
];
/// Only Kaeru's own files, and nothing from anywhere else.
const RULES: &str = "default-src 'none'; script-src 'self'; style-src 'self'; img-src 'self' blob:; media-src 'self'; \
    connect-src 'self'; manifest-src 'self'; form-action 'none'; base-uri 'none'; frame-ancestors 'none'";
/// A file of the user can do nothing at all.
const NOTHING: &str =
    "default-src 'none'; style-src 'unsafe-inline'; img-src 'self'; media-src 'self'; frame-ancestors 'none'";

pub enum Out {
    Whole(Option<Bytes>),
    Flow(Receiver<io::Result<Bytes>>),
}

impl Body for Out {
    type Data = Bytes;
    type Error = io::Error;
    fn poll_frame(self: Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<Option<io::Result<Frame<Bytes>>>> {
        match self.get_mut() {
            Out::Whole(data) => Poll::Ready(data.take().map(|d| Ok(Frame::data(d)))),
            Out::Flow(some) => some.poll_recv(cx).map(|d| d.map(|d| d.map(Frame::data))),
        }
    }
    fn is_end_stream(&self) -> bool {
        matches!(self, Out::Whole(None))
    }
    fn size_hint(&self) -> SizeHint {
        match self {
            Out::Whole(data) => SizeHint::with_exact(data.as_ref().map_or(0, |d| d.len() as u64)),
            Out::Flow(_) => SizeHint::default(),
        }
    }
}

type Answer = Result<Response<Out>, Fail>;

struct Fail(StatusCode, Value);

fn fail(code: StatusCode, why: &str) -> Fail {
    Fail(code, json!({ "error": why }))
}
fn not_theirs() -> Fail {
    fail(StatusCode::FORBIDDEN, "This device may not do that here.")
}
fn odd() -> Fail {
    fail(StatusCode::BAD_REQUEST, "This cannot be right.")
}

impl From<No> for Fail {
    fn from(no: No) -> Fail {
        match no {
            No::Bad => fail(StatusCode::FORBIDDEN, "This name does not work here."),
            No::Gone => fail(StatusCode::NOT_FOUND, "It is not there any more."),
            No::Trouble(why) => fail(StatusCode::CONFLICT, &why),
        }
    }
}
impl From<Wrong> for Fail {
    fn from(wrong: Wrong) -> Fail {
        match wrong {
            Wrong::No(no) => no.into(),
            Wrong::Taken(size, modified) => Fail(
                StatusCode::CONFLICT,
                json!({ "error": "This name is taken.", "taken": { "size": size, "modified": modified } }),
            ),
            Wrong::At(at) => {
                Fail(StatusCode::CONFLICT, json!({ "error": "The next piece begins elsewhere.", "at": at }))
            }
        }
    }
}

struct Seat(Arc<Inner>, IpAddr);

impl Drop for Seat {
    fn drop(&mut self) {
        let mut all = crate::locked(&self.0.seats);
        if let Some(n) = all.get_mut(&self.1) {
            *n -= 1;
            if *n == 0 {
                all.remove(&self.1);
            }
        }
    }
}

fn seat(hub: &Arc<Inner>, ip: IpAddr) -> Option<Seat> {
    let mut all = crate::locked(&hub.seats);
    if all.values().sum::<usize>() >= MOST || all.get(&ip).is_some_and(|n| *n >= EACH) {
        return None;
    }
    *all.entry(ip).or_default() += 1;
    Some(Seat(hub.clone(), ip))
}

/// Until `stop` says so.
pub async fn serve(hub: Arc<Inner>, listener: TcpListener, tls: TlsAcceptor, mut stop: watch::Receiver<bool>) {
    loop {
        let came = tokio::select! {
            _ = stop.changed() => return,
            came = listener.accept() => came,
        };
        let Ok((tcp, from)) = came else {
            tokio::time::sleep(Duration::from_millis(100)).await;
            continue;
        };
        // Nobody from the internet, whatever a router lets through.
        if !sync::is_near(from.ip()) {
            continue;
        }
        let Some(seat) = seat(&hub, from.ip()) else { continue };
        let (hub, tls) = (hub.clone(), tls.clone());
        tokio::spawn(async move {
            let _seat = seat;
            let _ = greet(hub, tcp, tls).await;
        });
    }
}

async fn greet(hub: Arc<Inner>, tcp: TcpStream, tls: TlsAcceptor) -> io::Result<()> {
    let here = tcp.local_addr()?;
    let mut first = [0; 1];
    timeout(GREET, tcp.peek(&mut first)).await??;
    if first[0] != 0x16 {
        return show_the_way(tcp, here).await;
    }
    let _ = tcp.set_nodelay(true);
    let tls = timeout(GREET, tls.accept(tcp)).await??;
    let service = service_fn(move |req| {
        let hub = hub.clone();
        async move { Ok::<_, std::convert::Infallible>(answer(hub, req, here).await) }
    });
    let mut http = hyper::server::conn::http1::Builder::new();
    http.timer(TokioTimer::new()).header_read_timeout(ASK).max_buf_size(64 << 10);
    let end = http.serve_connection(TokioIo::new(tls), service).without_shutdown().await.map_err(io::Error::other)?;
    let _ = timeout(LINGER, let_go(end.io.into_inner())).await;
    Ok(())
}

/// Says goodbye and hears the other one out. Whoever was refused may still be sending, and a line that is closed over unread
/// bytes takes the answer with it: a phone would see "no connection" instead of why.
async fn let_go(mut line: impl tokio::io::AsyncRead + tokio::io::AsyncWrite + Unpin) -> io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    line.shutdown().await?;
    let mut rest = [0; 16 << 10];
    let mut left = MOST_REST;
    while left > 0 {
        match line.read(&mut rest).await? {
            0 => break,
            n => left = left.saturating_sub(n),
        }
    }
    Ok(())
}

/// Somebody typed the address without `https`. They get nothing but the right address.
async fn show_the_way(mut tcp: TcpStream, here: SocketAddr) -> io::Result<()> {
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    let mut some = [0; 4096];
    let _ = timeout(GREET, tcp.read(&mut some)).await?;
    let way = format!(
        "HTTP/1.1 308 Permanent Redirect\r\nLocation: https://{here}/\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"
    );
    tcp.write_all(way.as_bytes()).await?;
    tcp.shutdown().await
}

async fn answer(hub: Arc<Inner>, req: Request<Incoming>, here: SocketAddr) -> Response<Out> {
    let mut out = match route(&hub, req, here).await {
        Ok(out) => out,
        Err(Fail(code, why)) => {
            let mut out = words(&why);
            *out.status_mut() = code;
            out
        }
    };
    let head = out.headers_mut();
    let mut set = |name: header::HeaderName, value: &'static str| {
        head.entry(name).or_insert(HeaderValue::from_static(value));
    };
    set(header::CONTENT_SECURITY_POLICY, RULES);
    set(header::X_CONTENT_TYPE_OPTIONS, "nosniff");
    set(header::REFERRER_POLICY, "no-referrer");
    set(header::X_FRAME_OPTIONS, "DENY");
    set(header::CACHE_CONTROL, "no-store");
    set(header::HeaderName::from_static("cross-origin-resource-policy"), "same-origin");
    set(header::HeaderName::from_static("cross-origin-opener-policy"), "same-origin");
    out
}

fn words(value: &Value) -> Response<Out> {
    let mut out = Response::new(Out::Whole(Some(value.to_string().into())));
    out.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static("application/json"));
    out
}

fn text(head: &HeaderMap, name: impl header::AsHeaderName) -> &str {
    head.get(name).and_then(|v| v.to_str().ok()).unwrap_or_default()
}

/// `%C3%A4` and so on. None: this is no text.
fn plain(told: &str) -> Option<String> {
    let mut out = Vec::with_capacity(told.len());
    let mut all = told.bytes();
    while let Some(b) = all.next() {
        out.push(match b {
            b'%' => {
                let two = [all.next()?, all.next()?];
                u8::from_str_radix(std::str::from_utf8(&two).ok().filter(|t| !t.starts_with('+'))?, 16).ok()?
            }
            b'+' => b' ',
            b => b,
        });
    }
    String::from_utf8(out).ok()
}

/// A name for a header, with every letter that means something there written as a number.
fn coded(name: &str) -> String {
    name.bytes()
        .map(|b| {
            if b.is_ascii_alphanumeric() || b"-._~".contains(&b) {
                char::from(b).to_string()
            } else {
                format!("%{b:02X}")
            }
        })
        .collect()
}

fn asked(req: &Request<Incoming>) -> Result<Vec<(String, String)>, Fail> {
    let pairs = req.uri().query().unwrap_or_default().split('&').filter(|p| !p.is_empty());
    pairs
        .map(|p| p.split_once('=').unwrap_or((p, "")))
        .map(|(k, v)| Some((plain(k)?, plain(v)?)))
        .collect::<Option<_>>()
        .ok_or_else(odd)
}

fn one<'a>(all: &'a [(String, String)], name: &str) -> &'a str {
    all.iter().find(|(k, _)| k == name).map_or("", |(_, v)| v)
}

async fn body(req: Request<Incoming>, most: usize) -> Result<Bytes, Fail> {
    let all = timeout(GIVE, Limited::new(req.into_body(), most).collect()).await;
    let all = all.map_err(|_| fail(StatusCode::REQUEST_TIMEOUT, "It took too long."))?;
    Ok(all.map_err(|_| fail(StatusCode::PAYLOAD_TOO_LARGE, "This is too much at once."))?.to_bytes())
}

async fn said<T: DeserializeOwned>(req: Request<Incoming>) -> Result<T, Fail> {
    serde_json::from_slice(&body(req, WORDS).await?).map_err(|_| odd())
}

/// What touches a disk must not keep everybody else waiting.
async fn aside<T: Send + 'static>(work: impl FnOnce() -> Result<T, Fail> + Send + 'static) -> Result<T, Fail> {
    tokio::task::spawn_blocking(work)
        .await
        .map_err(|_| fail(StatusCode::INTERNAL_SERVER_ERROR, "Something went wrong."))?
}

/// The name by which this computer was called has to be its own. Otherwise a page on the internet could give its own name the
/// address of this computer, and the browser would take both for the same place.
fn is_own_name(hub: &Inner, host: &str, here: SocketAddr) -> bool {
    let (name, port) = host.rsplit_once(':').unwrap_or((host, "443"));
    port == here.port().to_string()
        && (name == here.ip().to_string() || hub.names.iter().any(|n| n.eq_ignore_ascii_case(name)))
}

fn word(head: &HeaderMap) -> &str {
    let all = head.get_all(header::COOKIE).iter().filter_map(|c| c.to_str().ok()).flat_map(|c| c.split(';'));
    all.filter_map(|c| c.trim().split_once('=')).find(|(name, _)| *name == COOKIE).map_or("", |(_, word)| word)
}

fn cookie(word: &str, seconds: u64) -> HeaderValue {
    let text = format!("{COOKIE}={word}; Path=/; Secure; HttpOnly; SameSite=Strict; Max-Age={seconds}");
    HeaderValue::from_str(&text).unwrap_or(HeaderValue::from_static(""))
}

async fn route(hub: &Arc<Inner>, req: Request<Incoming>, here: SocketAddr) -> Answer {
    let host = text(req.headers(), header::HOST).to_string();
    if !is_own_name(hub, &host, here) {
        return Err(fail(StatusCode::MISDIRECTED_REQUEST, "This is not the name of this computer."));
    }
    let (method, path) = (req.method().clone(), req.uri().path().to_string());
    let gets = method == Method::GET || method == Method::HEAD;
    // Only Kaeru's own page may change anything.
    if !gets && text(req.headers(), header::ORIGIN) != format!("https://{host}") {
        return Err(not_theirs());
    }
    if gets {
        if path == "/" {
            return Ok(own("text/html; charset=utf-8", PAGE));
        }
        if let Some((_, kind, text)) = FILES.iter().find(|f| f.0 == path) {
            return Ok(own(kind, text));
        }
    }
    if method == Method::POST && path == "/api/enter" {
        return enter(hub, req).await;
    }
    let guest = hub.gate.who(&hub.store, word(req.headers()));
    let Some(guest) = guest else {
        return Err(fail(StatusCode::UNAUTHORIZED, "This device is not let in."));
    };
    hub.was_here(guest.id);
    match (gets, path.as_str()) {
        (true, "/api/state") => state(hub, &guest),
        (true, "/api/list") => {
            let all = asked(&req)?;
            let spot = spot(hub, &guest, one(&all, "share"))?;
            let (path, letters) = (one(&all, "path").to_string(), one(&all, "find").to_string());
            aside(move || {
                let list = match spot {
                    Spot::Back(back) => back.list(&path, &letters),
                    Spot::Folder(root) if letters.trim().is_empty() => files::list(&root, &path),
                    Spot::Folder(root) => files::find(&root, &path, &letters),
                };
                Ok(words(&serde_json::to_value(list?).unwrap_or_default()))
            })
            .await
        }
        (true, "/file") => file(hub, &guest, req).await,
        (true, "/pack") => pack(hub, &guest, &req).await,
        (false, "/api/leave") => {
            hub.forget_guest(guest.id).map_err(|e| fail(StatusCode::INTERNAL_SERVER_ERROR, &e))?;
            let mut out = words(&Value::Null);
            out.headers_mut().insert(header::SET_COOKIE, cookie("", 0));
            Ok(out)
        }
        (false, "/api/put") => {
            let new: New = said(req).await?;
            let least = if new.taken == crate::put::Taken::Replace { May::Change } else { May::Add };
            let (root, hub) = (root(hub, &guest, &new.share.to_string(), least)?, hub.clone());
            aside(move || {
                let (id, at) = hub.puts.begin(&root, guest.id, new)?;
                Ok(words(&json!({ "id": id, "at": at, "piece": PIECE })))
            })
            .await
        }
        (false, "/api/put/add") => {
            let all = asked(&req)?;
            let (id, sum) = (one(&all, "id").to_string(), one(&all, "sum").to_string());
            let at: u64 = one(&all, "at").parse().map_err(|_| odd())?;
            // The folder may have been taken back since the first piece.
            let share = one(&all, "share").to_string();
            root(hub, &guest, &share, May::Add)?;
            let data = body(req, PIECE).await?;
            let hub = hub.clone();
            aside(move || Ok(words(&json!({ "at": hub.puts.add(guest.id, &id, at, &data, &sum)? })))).await
        }
        (false, "/api/put/end" | "/api/put/stop") => {
            let ends = path.ends_with("end");
            let what: Value = said(req).await?;
            let id = what["id"].as_str().unwrap_or_default().to_string();
            let (root, hub) = (root(hub, &guest, &what["share"].to_string(), May::Add)?, hub.clone());
            aside(move || {
                let name = if ends {
                    hub.puts.end(&root, guest.id, &id)?
                } else {
                    hub.puts.stop(guest.id, &id).map(|()| String::new())?
                };
                Ok(words(&json!({ "name": name })))
            })
            .await
        }
        (false, "/api/folder" | "/api/rename" | "/api/move" | "/api/copy" | "/api/remove") => {
            let what: Value = said(req).await?;
            let hub = hub.clone();
            aside(move || change(&hub, &guest, &path, &what)).await
        }
        _ => Err(fail(StatusCode::NOT_FOUND, "There is nothing here.")),
    }
}

fn own(kind: &'static str, text: &'static str) -> Response<Out> {
    let mut out = Response::new(Out::Whole(Some(Bytes::from_static(text.as_bytes()))));
    out.headers_mut().insert(header::CONTENT_TYPE, HeaderValue::from_static(kind));
    out.headers_mut().insert(header::CACHE_CONTROL, HeaderValue::from_static("no-cache"));
    out
}

async fn enter(hub: &Arc<Inner>, req: Request<Incoming>) -> Answer {
    let what: Value = said(req).await?;
    let text = |name: &str| what[name].as_str().unwrap_or_default().to_string();
    let (code, name, hub) = (text("code"), text("name"), hub.clone());
    aside(move || {
        let entered = hub.gate.enter(&hub.store, &code, &name);
        hub.changed();
        let (word, _) = entered.map_err(|why| fail(StatusCode::FORBIDDEN, &why))?;
        let mut out = words(&json!({ "ok": true }));
        // How long it is really good is decided here at every question, and not by the browser.
        out.headers_mut().insert(header::SET_COOKIE, cookie(&word, 400 * 86_400));
        Ok(out)
    })
    .await
}

/// What this device may do in a shared folder: no more than the folder allows, and no more than the device may at all.
fn may(guest: &Guest, share: &Shared) -> May {
    match share.what {
        What::Folder(_) => guest.may.min(share.may),
        What::Backup(_) => May::Look,
    }
}

fn state(hub: &Inner, guest: &Guest) -> Answer {
    let shared: Vec<Value> = hub.store.read(|k| {
        k.shared.iter().map(|s| json!({ "id": s.id, "name": s.name, "may": may(guest, s), "backup": matches!(s.what, What::Backup(_)) })).collect()
    });
    Ok(words(
        &json!({ "computer": hub.computer, "me": guest.name, "shared": shared, "bin": hub.bin, "copies": hub.copies }),
    ))
}

/// Where something is looked at: a folder, or a backup.
enum Spot {
    Folder(Root),
    Back(Back),
}

fn spot(hub: &Inner, guest: &Guest, share: &str) -> Result<Spot, Fail> {
    let id: Option<i64> = share.parse().ok();
    let backup = hub.store.read(|k| match k.shared.iter().find(|s| Some(s.id) == id)?.what {
        What::Backup(id) => Some(id),
        What::Folder(_) => None,
    });
    match backup {
        Some(id) => Ok(Spot::Back(Back { id, ask: hub.ask.clone() })),
        None => root(hub, guest, share, May::Look).map(Spot::Folder),
    }
}

fn root(hub: &Inner, guest: &Guest, share: &str, least: May) -> Result<Root, Fail> {
    let id: i64 = share.parse().map_err(|_| odd())?;
    let share = hub.store.read(|k| k.shared.iter().find(|s| s.id == id).cloned());
    let share = share.ok_or_else(|| fail(StatusCode::NOT_FOUND, "This folder is not shared any more."))?;
    if may(guest, &share) < least {
        return Err(not_theirs());
    }
    let What::Folder(path) = &share.what else { return Err(odd()) };
    Root::new(path)
        .map_err(|_| fail(StatusCode::NOT_FOUND, "This folder is not there right now. Perhaps its drive is unplugged."))
}

/// Whether somebody is still let in, for what takes long.
fn still(hub: &Inner, guest: i64) -> bool {
    hub.store.read(|k| k.on && k.guests.iter().any(|g| g.id == guest))
}

async fn file(hub: &Arc<Inner>, guest: &Guest, req: Request<Incoming>) -> Answer {
    let all = asked(&req)?;
    let spot = spot(hub, guest, one(&all, "share"))?;
    let path = one(&all, "path").to_string();
    let name = path.rsplit('/').next().unwrap_or(&path).to_string();
    let (open, sum) = aside(move || {
        Ok(match spot {
            Spot::Folder(root) => (files::open(&root, &path)?, None),
            Spot::Back(back) => back.open(&path)?,
        })
    })
    .await?;
    let head = req.headers();
    // The rest of a file only fits to its beginning if it is still the same file.
    let fits = head.get(header::IF_RANGE).is_none_or(|tag| tag.as_bytes() == open.tag.as_bytes());
    let range = head.get(header::RANGE).and_then(|r| r.to_str().ok()).filter(|_| fits);
    let (from, to, code) = match files::part(range, open.size) {
        Part::Whole => (0, open.size, StatusCode::OK),
        Part::Some(from, to) => (from, to, StatusCode::PARTIAL_CONTENT),
        Part::Never => {
            let mut out = Response::new(Out::Whole(None));
            *out.status_mut() = StatusCode::RANGE_NOT_SATISFIABLE;
            let all = format!("bytes */{}", open.size);
            out.headers_mut().insert(header::CONTENT_RANGE, HeaderValue::from_str(&all).map_err(|_| odd())?);
            return Ok(out);
        }
    };
    let shows = one(&all, "show") == "1";
    let kind = files::kind(&name).filter(|_| shows);
    let mut out =
        Response::builder().status(code).header(header::ACCEPT_RANGES, "bytes").header(header::ETAG, &open.tag);
    out = out
        .header(header::CONTENT_LENGTH, to - from)
        .header(header::CONTENT_TYPE, kind.unwrap_or("application/octet-stream"));
    let how = if kind.is_some() { "inline" } else { "attachment" };
    out = out.header(header::CONTENT_DISPOSITION, format!("{how}; filename*=UTF-8''{}", coded(&name)));
    out = out.header(header::CONTENT_SECURITY_POLICY, NOTHING).header(header::CACHE_CONTROL, "private, no-cache");
    if code == StatusCode::PARTIAL_CONTENT {
        out = out.header(header::CONTENT_RANGE, format!("bytes {from}-{}/{}", to - 1, open.size));
    }
    let content = if req.method() == Method::HEAD {
        Out::Whole(None)
    } else {
        let (give, take) = channel(2);
        // The whole of a file from a backup is compared with its checksum on the way.
        let check = sum.filter(|_| (from, to) == (0, open.size)).map(|sum| (blake3::Hasher::new(), sum));
        tokio::spawn(send(hub.clone(), guest.id, Arc::new(open.file), (from, to), check, give));
        Out::Flow(take)
    };
    out.body(content).map_err(|_| odd())
}

async fn send(
    hub: Arc<Inner>,
    guest: i64,
    file: Arc<std::fs::File>,
    (mut at, to): (u64, u64),
    mut check: Option<(blake3::Hasher, blake3::Hash)>,
    give: Sender<io::Result<Bytes>>,
) {
    while at < to {
        let (file, size) = (file.clone(), (to - at).min(CHUNK as u64) as usize);
        let some = tokio::task::spawn_blocking(move || {
            let mut data = vec![0; size];
            let got = platform::read_at(&file, platform::Way::Usual, &mut data, at)?;
            // It has become shorter. An answer that ends too early is seen as broken, and that is right.
            if got == 0 {
                Err(io::ErrorKind::UnexpectedEof.into())
            } else {
                data.truncate(got);
                Ok(Bytes::from(data))
            }
        });
        let some = some.await.unwrap_or_else(|e| Err(io::Error::other(e)));
        let mut some = if still(&hub, guest) { some } else { Err(io::ErrorKind::PermissionDenied.into()) };
        if let (Some((hasher, sum)), Ok(data)) = (&mut check, &some) {
            hasher.update(data);
            // The last piece is only given when everything was right. Without it the browser says that the download failed.
            if at + data.len() as u64 >= to && hasher.finalize() != *sum {
                some = Err(io::ErrorKind::InvalidData.into());
            }
        }
        let (size, ends) = (some.as_ref().map_or(0, |s| s.len() as u64), some.is_err());
        if !matches!(timeout(TAKE, give.send(some)).await, Ok(Ok(()))) || ends {
            return;
        }
        at += size;
        hub.was_here(guest);
    }
}

struct Pipe {
    give: Sender<io::Result<Bytes>>,
    some: Vec<u8>,
    on: tokio::runtime::Handle,
}

impl Write for Pipe {
    fn write(&mut self, data: &[u8]) -> io::Result<usize> {
        self.some.extend(data);
        if self.some.len() >= CHUNK {
            self.flush()?;
        }
        Ok(data.len())
    }
    fn flush(&mut self) -> io::Result<()> {
        if self.some.is_empty() {
            return Ok(());
        }
        let some = std::mem::take(&mut self.some);
        match self.on.block_on(timeout(TAKE, self.give.send(Ok(some.into())))) {
            Ok(Ok(())) => Ok(()),
            _ => Err(io::ErrorKind::BrokenPipe.into()),
        }
    }
}

struct Turn(Arc<Inner>);
impl Drop for Turn {
    fn drop(&mut self) {
        self.0.packs.fetch_sub(1, Ordering::SeqCst);
    }
}

fn turn(hub: &Arc<Inner>, packs: &AtomicUsize) -> Option<Turn> {
    let one = Turn(hub.clone());
    if packs.fetch_add(1, Ordering::SeqCst) < PACKS { Some(one) } else { None }
}

async fn pack(hub: &Arc<Inner>, guest: &Guest, req: &Request<Incoming>) -> Answer {
    let all = asked(req)?;
    let spot = spot(hub, guest, one(&all, "share"))?;
    let told: Vec<String> = all.iter().filter(|(k, _)| k == "path").map(|(_, v)| v.clone()).collect();
    if told.is_empty() || told.len() > 1000 {
        return Err(odd());
    }
    // Before the first byte it can still be said what is wrong.
    let paths = told.clone();
    let (root, pieces) = aside(move || match spot {
        Spot::Folder(root) => {
            for path in &paths {
                root.find(path)?;
            }
            Ok((root, None))
        }
        Spot::Back(back) => Ok(back.pieces(&paths).map(|(root, all)| (root, Some(all)))?),
    })
    .await?;
    let name = match &told[..] {
        [only] if !only.is_empty() => only.rsplit('/').next().unwrap_or(only).to_string(),
        _ => "Kaeru".into(),
    };
    let turn = turn(hub, &hub.packs).ok_or_else(|| {
        fail(StatusCode::TOO_MANY_REQUESTS, "Other archives are being packed. Try it again in a moment.")
    })?;
    let (give, take) = channel(2);
    let mut pipe = Pipe { give: give.clone(), some: Vec::new(), on: tokio::runtime::Handle::current() };
    let (hub, guest) = (hub.clone(), guest.id);
    tokio::task::spawn_blocking(move || {
        let _turn = turn;
        let on = || still(&hub, guest) && !give.is_closed();
        let done = match &pieces {
            Some(all) => files::pack_these(&root, all, &mut pipe, &on),
            None => files::pack(&root, &told, &mut pipe, &on),
        };
        let done = done.map_err(|e| io::Error::other(format!("{e:?}"))).and_then(|()| pipe.flush());
        if let Err(e) = done {
            let _ = give.blocking_send(Err(e));
        }
    });
    let out = Response::builder()
        .header(header::CONTENT_TYPE, "application/zip")
        .header(header::CONTENT_DISPOSITION, format!("attachment; filename*=UTF-8''{}.zip", coded(&name)))
        .header(header::CONTENT_SECURITY_POLICY, NOTHING);
    out.body(Out::Flow(take)).map_err(|_| odd())
}

/// Several files at once: what does not work is said by name, and the others are done.
fn change(hub: &Inner, guest: &Guest, path: &str, what: &Value) -> Answer {
    let text = |name: &str| what[name].as_str().ok_or_else(odd);
    let share = what["share"].to_string();
    match path {
        "/api/folder" => change::make_folder(&root(hub, guest, &share, May::Add)?, text("path")?)?,
        "/api/rename" => change::rename(&root(hub, guest, &share, May::Change)?, text("path")?, text("name")?)?,
        _ => {
            let paths: Vec<String> = serde_json::from_value(what["paths"].clone()).map_err(|_| odd())?;
            if paths.is_empty() || paths.len() > 1000 {
                return Err(odd());
            }
            let copies = path == "/api/copy";
            let from = root(hub, guest, &share, if copies { May::Look } else { May::Change })?;
            let mut missed: HashMap<&str, String> = HashMap::new();
            let (mut jobs, mut kept) = (0, 0);
            if path == "/api/remove" {
                for one in &paths {
                    match change::remove(&from, one, hub.bin) {
                        Ok(true) => {}
                        Ok(false) => kept += 1,
                        Err(e) => drop(missed.insert(one, why(e))),
                    }
                }
            } else {
                let (to, folder) = (root(hub, guest, &what["to"].to_string(), May::Add)?, text("folder")?);
                let mut far = Vec::new();
                let target = to.find(folder)?;
                for one in &paths {
                    let done = if copies {
                        if one.is_empty() {
                            Err(No::Bad)
                        } else {
                            from.find(one).map(|at| Moved::Far(at, target.clone()))
                        }
                    } else {
                        change::shift(&from, one, &to, folder)
                    };
                    match done {
                        Ok(Moved::Done) => {}
                        Ok(Moved::Far(at, _)) => far.push(at),
                        Err(e) => drop(missed.insert(one, why(e))),
                    }
                }
                if !far.is_empty() {
                    jobs = far.len();
                    let work = if copies { "copy" } else { "move" };
                    let job =
                        json!({ "work": work, "sources": far, "target": target, "options": { "if_exists": "both" } });
                    (hub.ask)("create", &job).map_err(|e| fail(StatusCode::CONFLICT, &e))?;
                }
            }
            return Ok(words(&json!({ "missed": missed, "jobs": jobs, "kept": kept })));
        }
    }
    Ok(words(&Value::Null))
}

fn why(no: No) -> String {
    let Fail(_, why) = no.into();
    why["error"].as_str().unwrap_or_default().into()
}

#[test]
fn letters_in_addresses() {
    assert_eq!(plain("a%20b%2Fc+d%C3%A4").unwrap(), "a b/c dä");
    for bad in ["%", "%2", "%zz", "%+1", "%ff"] {
        assert_eq!(plain(bad), None, "{bad}");
    }
    assert_eq!(coded("ä b\"\r\n.txt"), "%C3%A4%20b%22%0D%0A.txt");
}
