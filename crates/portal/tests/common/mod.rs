//! A phone that speaks with the page over the real line.
#![allow(dead_code)]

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

pub struct Said {
    pub code: u16,
    pub head: HashMap<String, String>,
    pub body: Vec<u8>,
}

impl Said {
    pub fn json(&self) -> Value {
        serde_json::from_slice(&self.body).unwrap_or_else(|e| panic!("{e}: {}", String::from_utf8_lossy(&self.body)))
    }
    pub fn text(&self) -> String {
        String::from_utf8_lossy(&self.body).into_owned()
    }
}

pub struct Phone {
    pub at: SocketAddr,
    pub tls: Arc<ClientConfig>,
    pub cookie: String,
}

impl Phone {
    pub fn new(view: &Value) -> Phone {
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

    pub fn line(&self) -> StreamOwned<ClientConnection, TcpStream> {
        let tcp = TcpStream::connect(self.at).unwrap();
        tcp.set_read_timeout(Some(Duration::from_secs(20))).unwrap();
        StreamOwned::new(ClientConnection::new(self.tls.clone(), ServerName::from(self.at.ip())).unwrap(), tcp)
    }

    pub fn ask(&self, how: &str, path: &str, more: &[(&str, &str)], body: &[u8]) -> Said {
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
    pub fn get(&self, path: &str) -> Said {
        self.ask("GET", path, &[], b"")
    }
    pub fn post(&self, path: &str, what: Value) -> Said {
        self.ask("POST", path, &[], what.to_string().as_bytes())
    }
    pub fn enter(&mut self, code: &str) -> Said {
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
    pub fn bring(&self, share: i64, name: &str, data: &[u8]) -> Said {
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
    pub fn piece(&self, share: i64, id: &str, at: usize, data: &[u8]) -> Said {
        let sum: String = Sha256::digest(data).iter().map(|b| format!("{b:02x}")).collect();
        self.ask("POST", &format!("/api/put/add?share={share}&id={id}&at={at}&sum={sum}"), &[], data)
    }
}

pub fn whole(mut chunks: &[u8]) -> Vec<u8> {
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

pub fn open(dir: &Path, asked: &Arc<Mutex<Vec<Value>>>) -> Hub {
    let asked = asked.clone();
    open_with(
        dir,
        Arc::new(move |what, args| {
            asked.lock().unwrap().push(json!([what, args]));
            Ok(Value::Null)
        }),
    )
}

pub fn open_with(dir: &Path, ask: portal::Ask) -> Hub {
    Hub::open(Setup {
        data: dir.join("data"),
        listen: Some("127.0.0.1:0".parse().unwrap()),
        computer: "Desk".into(),
        ask,
        bin: false,
        copies: true,
    })
    .unwrap()
}

pub fn until(what: &str, good: impl Fn() -> bool) {
    let began = Instant::now();
    while !good() {
        assert!(began.elapsed() < Duration::from_secs(15), "{what}");
        std::thread::sleep(Duration::from_millis(30));
    }
}
