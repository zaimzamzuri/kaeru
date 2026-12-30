//! A phone, and somebody who should not get in, over the real line. Everything stays on this computer.

use portal::{Hub, Setup};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{ClientConfig, ClientConnection, DigitallySignedStruct, SignatureScheme, StreamOwned};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

/// Takes only the certificate whose fingerprint the window shows, as somebody does who compares both.
#[derive(Debug)]
struct Only(String);

impl ServerCertVerifier for Only {
    fn verify_server_cert(
        &self,
        cert: &CertificateDer<'_>,
        _: &[CertificateDer<'_>],
        _: &ServerName<'_>,
        _: &[u8],
        _: UnixTime,
    ) -> Result<ServerCertVerified, rustls::Error> {
        let sum = Sha256::digest(cert).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":");
        if sum == self.0 {
            Ok(ServerCertVerified::assertion())
        } else {
            Err(rustls::Error::General("another one".into()))
        }
    }
    fn verify_tls12_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn verify_tls13_signature(
        &self,
        _: &[u8],
        _: &CertificateDer<'_>,
        _: &DigitallySignedStruct,
    ) -> Result<HandshakeSignatureValid, rustls::Error> {
        Ok(HandshakeSignatureValid::assertion())
    }
    fn supported_verify_schemes(&self) -> Vec<SignatureScheme> {
        vec![SignatureScheme::ECDSA_NISTP256_SHA256]
    }
}

struct Said {
    code: u16,
    head: HashMap<String, String>,
    body: Vec<u8>,
}

impl Said {
    fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }
    fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

struct Phone {
    at: SocketAddr,
    tls: Arc<ClientConfig>,
    cookie: String,
}

impl Phone {
    fn new(view: &Value) -> Phone {
        let at = view["addresses"][0]
            .as_str()
            .unwrap()
            .trim_start_matches("https://")
            .trim_end_matches('/')
            .parse()
            .unwrap();
        #[allow(deprecated)]
        let provider = Arc::new(rustls::crypto::ring::default_provider());
        let only = Arc::new(Only(view["fingerprint"].as_str().unwrap().into()));
        let config = ClientConfig::builder_with_provider(provider).with_safe_default_protocol_versions().unwrap();
        let tls = Arc::new(config.dangerous().with_custom_certificate_verifier(only).with_no_client_auth());
        Phone { at, tls, cookie: String::new() }
    }

    fn line(&self) -> StreamOwned<ClientConnection, TcpStream> {
        let tcp = TcpStream::connect(self.at).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        StreamOwned::new(ClientConnection::new(self.tls.clone(), ServerName::from(self.at.ip())).unwrap(), tcp)
    }

    fn ask(&self, how: &str, path: &str, more: &[(&str, &str)], body: &[u8]) -> Said {
        let mut line = self.line();
        let mut head: Vec<(String, String)> =
            vec![("host".into(), self.at.to_string()), ("connection".into(), "close".into())];
        if how != "GET" {
            head.push(("origin".into(), format!("https://{}", self.at)));
            head.push(("content-length".into(), body.len().to_string()));
        }
        if !self.cookie.is_empty() {
            head.push(("cookie".into(), format!("other=1; __Host-kaeru={}", self.cookie)));
        }
        for (name, value) in more {
            head.retain(|(n, _)| n != name);
            if !value.is_empty() {
                head.push((name.to_string(), value.to_string()));
            }
        }
        let head: String = head.iter().map(|(n, v)| format!("{n}: {v}\r\n")).collect();
        line.write_all(format!("{how} {path} HTTP/1.1\r\n{head}\r\n").as_bytes()).unwrap();
        let _ = line.write_all(body);
        let mut all = Vec::new();
        let _ = line.read_to_end(&mut all);
        let end = all.windows(4).position(|w| w == b"\r\n\r\n").expect("an answer");
        let head = String::from_utf8_lossy(&all[..end]).into_owned();
        let mut lines = head.lines();
        let code = lines.next().unwrap().split(' ').nth(1).unwrap().parse().unwrap();
        let head: HashMap<_, _> =
            lines.filter_map(|l| l.split_once(": ")).map(|(n, v)| (n.to_lowercase(), v.to_string())).collect();
        let mut body = all[end + 4..].to_vec();
        if head.get("transfer-encoding").is_some_and(|t| t == "chunked") {
            body = whole(&body);
        }
        Said { code, head, body }
    }
    fn get(&self, path: &str) -> Said {
        self.ask("GET", path, &[], b"")
    }
    fn post(&self, path: &str, what: Value) -> Said {
        self.ask("POST", path, &[], what.to_string().as_bytes())
    }
    fn enter(&mut self, code: &str) -> Said {
        let said = self.post("/api/enter", json!({ "code": code, "name": "Test phone" }));
        if said.code == 200 {
            let cookie = &said.head["set-cookie"];
            for part in ["Secure", "HttpOnly", "SameSite=Strict", "Path=/"] {
                assert!(cookie.contains(part), "{cookie}");
            }
            self.cookie = cookie.split(['=', ';']).nth(1).unwrap().into();
        }
        said
    }
    /// The whole way of a file, in pieces.
    fn bring(&self, share: i64, name: &str, data: &[u8]) -> Said {
        let new = json!({ "share": share, "path": "", "name": name, "size": data.len(), "modified": 1_600_000_000_000i64, "taken": "ask" });
        let said = self.post("/api/put", new);
        if said.code != 200 {
            return said;
        }
        let (id, mut at) =
            (said.json()["id"].as_str().unwrap().to_string(), said.json()["at"].as_u64().unwrap() as usize);
        while at < data.len() {
            let piece = &data[at..data.len().min(at + (4 << 20))];
            let said = self.piece(share, &id, at, piece);
            assert_eq!(said.code, 200, "{}", said.text());
            at = said.json()["at"].as_u64().unwrap() as usize;
        }
        self.post("/api/put/end", json!({ "share": share, "id": id }))
    }
    fn piece(&self, share: i64, id: &str, at: usize, data: &[u8]) -> Said {
        let sum: String = Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect();
        self.ask("POST", &format!("/api/put/add?share={share}&id={id}&at={at}&sum={sum}"), &[], data)
    }
}

fn whole(mut chunks: &[u8]) -> Vec<u8> {
    let mut out = Vec::new();
    while let Some(end) = chunks.windows(2).position(|w| w == b"\r\n") {
        let size = usize::from_str_radix(std::str::from_utf8(&chunks[..end]).unwrap(), 16).unwrap();
        if size == 0 || chunks.len() < end + 2 + size {
            break;
        }
        out.extend(&chunks[end + 2..end + 2 + size]);
        chunks = &chunks[end + 4 + size..];
    }
    out
}

fn open(dir: &Path, asked: &Arc<Mutex<Vec<Value>>>) -> Hub {
    let asked = asked.clone();
    Hub::open(Setup {
        data: dir.join("data"),
        listen: Some("127.0.0.1:0".parse().unwrap()),
        computer: "Desk".into(),
        ask: Arc::new(move |what, args| {
            asked.lock().unwrap().push(json!([what, args]));
            Ok(Value::Null)
        }),
    })
    .unwrap()
}

fn until(what: &str, good: impl Fn() -> bool) {
    let began = Instant::now();
    while !good() {
        assert!(began.elapsed() < Duration::from_secs(15), "{what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// A computer with a folder, and a phone that was let in.
fn ready(dir: &Path, may: &str) -> (Hub, Phone, i64) {
    let files = dir.join("files");
    std::fs::create_dir_all(files.join("Fotos/Übung")).unwrap();
    std::fs::write(files.join("Fotos/a b.jpg"), "0123456789").unwrap();
    std::fs::write(files.join("page.html"), "<script>alert(1)</script>").unwrap();
    std::fs::create_dir_all(dir.join("private")).unwrap();
    std::fs::write(dir.join("private/secret.txt"), "secret").unwrap();
    let hub = open(dir, &Arc::default());
    hub.call("page_set", &json!({ "on": true })).unwrap();
    let view = hub.call("page_share", &json!({ "path": files, "may": may })).unwrap();
    let id = view["shared"][0]["id"].as_i64().unwrap();
    let mut phone = Phone::new(&view);
    let view = hub.call("page_code", &json!({})).unwrap();
    assert_eq!(phone.enter(view["code"].as_str().unwrap()).code, 200);
    (hub, phone, id)
}

#[test]
fn nobody_gets_in_without_a_code() {
    let dir = tempfile::tempdir().unwrap();
    let hub = open(dir.path(), &Arc::default());
    let view = hub.call("page_view", &json!({})).unwrap();
    assert_eq!((&view["on"], &view["listening"], &view["addresses"]), (&json!(false), &json!(false), &json!([])));
    assert!(hub.call("page_code", &json!({})).is_err(), "it is off");
    std::fs::create_dir_all(dir.path().join("files")).unwrap();
    std::fs::write(dir.path().join("files/a.txt"), "a").unwrap();
    hub.call("page_share", &json!({ "path": dir.path().join("files"), "may": "change" })).unwrap();
    let view = hub.call("page_set", &json!({ "on": true })).unwrap();
    let mut phone = Phone::new(&view);
    // Kaeru's own page can be seen by everybody in the network. It holds nothing of the user.
    let page = phone.get("/");
    assert_eq!((page.code, page.text().contains("Desk"), page.text().contains("files")), (200, false, false));
    assert!(
        page.head["content-security-policy"].contains("default-src 'none'")
            && page.head["x-content-type-options"] == "nosniff"
    );
    let all = [
        ("GET", "/api/state"),
        ("GET", "/api/list?share=1&path="),
        ("GET", "/file?share=1&path=a.txt"),
        ("GET", "/pack?share=1&path=a.txt"),
        ("GET", "/nothing"),
        ("POST", "/api/put"),
        ("POST", "/api/put/add?share=1&id=x&at=0"),
        ("POST", "/api/remove"),
        ("POST", "/api/leave"),
        ("DELETE", "/file?share=1&path=a.txt"),
    ];
    let nobody = |phone: &Phone| {
        for (how, path) in all {
            assert_eq!(phone.ask(how, path, &[], b"{}").code, 401, "{how} {path}");
        }
    };
    nobody(&phone);
    phone.cookie = "0".repeat(64);
    nobody(&phone);
    let view = hub.call("page_code", &json!({})).unwrap();
    let (code, link) = (view["code"].as_str().unwrap(), view["link"].as_str().unwrap());
    assert!(link.ends_with(&format!("/#{code}")) && view["picture"].as_array().unwrap().len() > 20);
    for _ in 0..5 {
        assert_eq!(phone.enter("AAAA-BBBB-CCCC").code, 403);
    }
    assert_eq!(phone.enter(code).code, 403, "after five wrong ones the right one is gone too");
    let view = hub.call("page_code", &json!({})).unwrap();
    let code = view["code"].as_str().unwrap();
    assert_eq!(phone.enter(code).code, 200);
    assert_eq!(phone.get("/api/state").json()["shared"][0]["name"], "files");
    assert_eq!(Phone::new(&view).enter(code).code, 403, "it works once");
    // Whoever types the address without https gets the right one, and nothing else.
    let mut plain = TcpStream::connect(phone.at).unwrap();
    plain.write_all(b"GET /api/state HTTP/1.1\r\n\r\n").unwrap();
    let mut said = String::new();
    plain.read_to_string(&mut said).unwrap();
    assert!(
        said.starts_with("HTTP/1.1 308") && said.contains(&format!("Location: https://{}/\r\n", phone.at)),
        "{said}"
    );
    // Off means off.
    hub.call("page_set", &json!({ "on": false })).unwrap();
    assert!(TcpStream::connect_timeout(&phone.at, Duration::from_secs(3)).is_err());
}

#[test]
fn only_what_is_shared() {
    let dir = tempfile::tempdir().unwrap();
    let (hub, phone, id) = ready(dir.path(), "change");
    let list = phone.get(&format!("/api/list?share={id}&path=Fotos")).json();
    let names: Vec<_> = list["entries"].as_array().unwrap().iter().map(|e| e["name"].as_str().unwrap()).collect();
    assert!(names.contains(&"a b.jpg") && names.contains(&"Übung"));
    let ways = [
        "../private/secret.txt",
        "..%2fprivate%2fsecret.txt",
        "%2e%2e/private/secret.txt",
        "..%5cprivate%5csecret.txt",
        "Fotos/../../private/secret.txt",
        "/private/secret.txt",
        "%2f%2flocalhost%2fc%24%2fWindows%2fwin.ini",
        "C%3a/Windows/win.ini",
        "a%00.txt",
        "page.html%3a%3a%24DATA",
        ".kaeru/old",
        "nul",
    ];
    for way in ways {
        for path in ["/file", "/api/list", "/pack"] {
            let said = phone.get(&format!("{path}?share={id}&path={way}"));
            assert!((400..500).contains(&said.code) && !said.text().contains("secret"), "{path} {way}: {}", said.code);
        }
        let plain = way
            .replace("%2f", "/")
            .replace("%5c", "\\")
            .replace("%2e", ".")
            .replace("%3a", ":")
            .replace("%24", "$")
            .replace("%00", "\0");
        let said = phone.post("/api/remove", json!({ "share": id, "paths": [plain] }));
        assert_eq!(said.json()["missed"].as_object().map(|m| m.len()), Some(1), "{way}");
        for what in [json!({ "share": id, "path": plain }), json!({ "share": id, "path": "page.html", "name": plain })]
        {
            let path = if what.get("name").is_some() { "/api/rename" } else { "/api/folder" };
            assert!((400..500).contains(&phone.post(path, what).code), "{path} {way}");
        }
    }
    assert_eq!(std::fs::read_to_string(dir.path().join("private/secret.txt")).unwrap(), "secret");
    for share in ["0", "999", "-1", "x", ""] {
        assert!((400..500).contains(&phone.get(&format!("/api/list?share={share}&path=")).code), "{share}");
    }
    // Another page in the same browser, and another name for this computer.
    let at = phone.at.to_string();
    let port = phone.at.port();
    for origin in ["", "null", "https://evil.example", &format!("http://{at}"), &format!("https://localhost:{port}")] {
        assert_eq!(phone.ask("POST", "/api/remove", &[("origin", origin)], b"{}").code, 403, "{origin:?}");
    }
    for host in [
        "evil.example".into(),
        format!("evil.example:{port}"),
        "127.0.0.1".into(),
        format!("192.168.0.1:{port}"),
        String::new(),
    ] {
        assert!((400..500).contains(&phone.ask("GET", "/api/state", &[("host", &host)], b"").code), "{host:?}");
    }
    assert_eq!(phone.ask("GET", "/api/state", &[("host", &format!("desk.local:{port}"))], b"").code, 200);
    // Not shared any more.
    hub.call("page_unshare", &json!({ "id": id })).unwrap();
    assert_eq!(phone.get(&format!("/api/list?share={id}&path=")).code, 404);
    // What must never be shared.
    let data = dir.path().join("data");
    let system = if cfg!(windows) { "C:\\" } else { "/" };
    for bad in [dir.path(), &data, Path::new(system), &dir.path().join("nowhere"), Path::new("files")] {
        assert!(hub.call("page_share", &json!({ "path": bad })).is_err(), "{}", bad.display());
    }
}

#[test]
fn what_a_browser_gets() {
    let dir = tempfile::tempdir().unwrap();
    let (_hub, phone, id) = ready(dir.path(), "look");
    let photo = format!("/file?share={id}&path=Fotos/a%20b.jpg");
    let all = phone.get(&format!("{photo}&show=1"));
    assert_eq!((all.code, all.text().as_str(), all.head["content-type"].as_str()), (200, "0123456789", "image/jpeg"));
    assert!(
        all.head["content-disposition"].starts_with("inline")
            && all.head["content-security-policy"].contains("default-src 'none'")
    );
    let saved = phone.get(&photo);
    assert_eq!(
        (saved.head["content-disposition"].as_str(), saved.head["content-type"].as_str()),
        ("attachment; filename*=UTF-8''a%20b.jpg", "application/octet-stream")
    );
    let page = phone.get(&format!("/file?share={id}&path=page.html&show=1"));
    assert!(
        page.head["content-disposition"].starts_with("attachment")
            && page.head["content-type"] == "application/octet-stream",
        "a page never runs"
    );
    let some =
        |range: &str, more: &[(&str, &str)]| phone.ask("GET", &photo, &[&[("range", range)], more].concat(), b"");
    let middle = some("bytes=2-4", &[]);
    assert_eq!(
        (middle.code, middle.text().as_str(), middle.head["content-range"].as_str()),
        (206, "234", "bytes 2-4/10")
    );
    assert_eq!(some("bytes=-3", &[]).text(), "789");
    assert_eq!(
        (some("bytes=10-", &[]).code, some("bytes=10-", &[]).head["content-range"].as_str()),
        (416, "bytes */10")
    );
    let tag = all.head["etag"].clone();
    assert_eq!(some("bytes=5-", &[("if-range", &tag)]).text(), "56789");
    std::fs::write(dir.path().join("files/Fotos/a b.jpg"), "abcdefghijkl").unwrap();
    let other = some("bytes=5-", &[("if-range", &tag)]);
    assert_eq!(
        (other.code, other.text().as_str()),
        (200, "abcdefghijkl"),
        "the rest of another file is never taken for this one"
    );
    let zip = phone.get(&format!("/pack?share={id}&path=Fotos&path=page.html"));
    assert_eq!((zip.code, zip.head["content-disposition"].as_str()), (200, "attachment; filename*=UTF-8''Kaeru.zip"));
    let zip = zip::ZipArchive::new(std::io::Cursor::new(zip.body)).unwrap();
    assert_eq!(zip.len(), 4);
    let found = phone.get(&format!("/api/list?share={id}&path=&find=%C3%BCBUNG")).json();
    assert_eq!(
        (found["entries"][0]["name"].as_str(), found["entries"][0]["within"].as_str()),
        (Some("Übung"), Some("Fotos"))
    );
}

#[test]
fn who_may_do_what() {
    let dir = tempfile::tempdir().unwrap();
    let (hub, phone, id) = ready(dir.path(), "look");
    let folder = |name: &str| phone.post("/api/folder", json!({ "share": id, "path": name })).code;
    let remove = || phone.post("/api/remove", json!({ "share": id, "paths": ["page.html"] })).code;
    assert_eq!((folder("new"), phone.bring(id, "x", b"x").code, remove()), (403, 403, 403));
    hub.call("page_share_set", &json!({ "id": id, "may": "add" })).unwrap();
    assert_eq!((folder("new"), phone.bring(id, "x.txt", b"x").code, remove()), (200, 200, 403));
    let again = phone.bring(id, "x.txt", b"other");
    assert_eq!((again.code, again.json()["taken"]["size"].as_u64()), (409, Some(1)));
    let replace = json!({ "share": id, "path": "", "name": "x.txt", "size": 1, "modified": 0, "taken": "replace" });
    assert_eq!(phone.post("/api/put", replace.clone()).code, 403, "who may only add replaces nothing");
    let rename = json!({ "share": id, "path": "x.txt", "name": "y.txt" });
    assert_eq!(phone.post("/api/rename", rename.clone()).code, 403);
    hub.call("page_share_set", &json!({ "id": id, "may": "change" })).unwrap();
    assert_eq!(
        (phone.post("/api/put", replace).code, phone.post("/api/rename", rename).code, remove()),
        (200, 200, 200)
    );
    let moved =
        phone.post("/api/move", json!({ "share": id, "paths": ["y.txt", "gone.txt"], "to": id, "folder": "new" }));
    assert_eq!(moved.json()["missed"].as_object().unwrap().keys().collect::<Vec<_>>(), ["gone.txt"]);
    assert!(dir.path().join("files/new/y.txt").exists());
    // The device itself can be held back, whatever the folder allows.
    let guest = hub.call("page_view", &json!({})).unwrap()["guests"][0]["id"].clone();
    hub.call("page_guest_set", &json!({ "id": guest, "may": "look" })).unwrap();
    assert_eq!(
        (folder("other"), remove(), phone.get("/api/state").json()["shared"][0]["may"].as_str()),
        (403, 403, Some("look"))
    );
    // And it can be shut out.
    hub.call("page_guest_forget", &json!({ "id": guest })).unwrap();
    assert_eq!(phone.get("/api/state").code, 401);
}

#[test]
fn copying_is_a_job() {
    let dir = tempfile::tempdir().unwrap();
    let asked = Arc::default();
    let (hub, mut phone, id) = ready(dir.path(), "change");
    drop(hub);
    let hub = open(dir.path(), &asked);
    until("it listens again", || hub.call("page_view", &json!({})).unwrap()["listening"] == true);
    phone.at = Phone::new(&hub.call("page_view", &json!({})).unwrap()).at;
    let said = phone.post("/api/copy", json!({ "share": id, "paths": ["page.html"], "to": id, "folder": "Fotos" }));
    assert_eq!((said.code, said.json()["jobs"].as_u64()), (200, Some(1)), "{}", said.text());
    let asked = asked.lock().unwrap();
    assert_eq!(
        (&asked[0][0], &asked[0][1]["work"], &asked[0][1]["target"]),
        (&json!("create"), &json!("copy"), &json!(dir.path().join("files").join("Fotos")))
    );
}

#[test]
fn a_film_goes_on_after_a_break() {
    let dir = tempfile::tempdir().unwrap();
    let (hub, mut phone, id) = ready(dir.path(), "add");
    let data: Vec<u8> = (0..(9 << 20)).map(|n: u32| (n.wrapping_mul(2_654_435_761) >> 24) as u8).collect();
    let new = json!({ "share": id, "path": "Fotos", "name": "film.mp4", "size": data.len(), "modified": 1_600_000_000_000i64, "taken": "ask" });
    let said = phone.post("/api/put", new.clone()).json();
    let up = said["id"].as_str().unwrap().to_string();
    assert_eq!(phone.piece(id, &up, 0, &data[..4 << 20]).code, 200);
    // Broken on the way, twice the same, too much, and too large a piece.
    let bad = phone.ask("POST", &format!("/api/put/add?share={id}&id={up}&at={}&sum=00", 4 << 20), &[], b"abc");
    assert_eq!((bad.code, bad.json()["at"].as_u64()), (409, Some(4 << 20)));
    assert_eq!(phone.piece(id, &up, 0, &data[..4 << 20]).json()["at"].as_u64(), Some(4 << 20));
    assert_eq!(phone.piece(id, &up, 4 << 20, &vec![0; (4 << 20) + 1]).code, 413);
    assert_eq!(phone.post("/api/put/end", json!({ "share": id, "id": up })).code, 409);
    assert!(!dir.path().join("files/Fotos/film.mp4").exists());
    // The computer starts again. The phone is still known, and the film goes on.
    drop(hub);
    let hub = open(dir.path(), &Arc::default());
    until("it listens again", || hub.call("page_view", &json!({})).unwrap()["listening"] == true);
    phone.at = Phone::new(&hub.call("page_view", &json!({})).unwrap()).at;
    let said = phone.post("/api/put", new).json();
    assert_eq!((said["id"].as_str(), said["at"].as_u64()), (Some(up.as_str()), Some(4 << 20)));
    for at in [4 << 20, 8 << 20] {
        assert_eq!(phone.piece(id, &up, at, &data[at..data.len().min(at + (4 << 20))]).code, 200);
    }
    // While it is on its way the folder is taken back.
    hub.call("page_share_set", &json!({ "id": id, "may": "look" })).unwrap();
    assert_eq!(phone.post("/api/put/end", json!({ "share": id, "id": up })).code, 403);
    hub.call("page_share_set", &json!({ "id": id, "may": "add" })).unwrap();
    assert_eq!(phone.post("/api/put/end", json!({ "share": id, "id": up })).json()["name"], "film.mp4");
    assert!(std::fs::read(dir.path().join("files/Fotos/film.mp4")).unwrap() == data);
}

#[test]
fn who_is_shut_out_gets_no_more_of_a_film() {
    let dir = tempfile::tempdir().unwrap();
    let (hub, phone, id) = ready(dir.path(), "look");
    let size = 96 << 20;
    std::fs::File::create(dir.path().join("files/film.mp4")).unwrap().set_len(size).unwrap();
    let mut line = phone.line();
    write!(
        line,
        "GET /file?share={id}&path=film.mp4 HTTP/1.1\r\nhost: {}\r\ncookie: __Host-kaeru={}\r\n\r\n",
        phone.at, phone.cookie
    )
    .unwrap();
    let mut some = vec![0; 1 << 20];
    line.read_exact(&mut some).unwrap();
    let guest = hub.call("page_view", &json!({})).unwrap()["guests"][0].clone();
    assert_eq!((guest["name"].as_str(), guest["here"].as_bool()), (Some("Test phone"), Some(true)));
    hub.call("page_guest_forget", &json!({ "id": guest["id"] })).unwrap();
    let mut got = some.len() as u64;
    while let Ok(n @ 1..) = line.read(&mut some) {
        got += n as u64;
    }
    assert!(got < size / 2, "{got} of {size} came");
}
