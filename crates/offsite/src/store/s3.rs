//! Storage that speaks S3: Amazon, Backblaze B2, Cloudflare R2, Wasabi, MinIO and many others.
//!
//! Every question is signed with the secret key (Amazon calls it Signature Version 4). The key itself never goes over the line.

use super::{Flow, Result, Store, Trouble};
use crate::{hex, name_of};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha256;
use std::fmt::Write as _;
use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use ureq::tls::{RootCerts, TlsConfig, TlsProvider};
use ureq::{Agent, SendBody, http};

pub struct S3 {
    agent: Agent,
    /// `https://host`, without a slash at the end.
    base: String,
    host: String,
    region: String,
    bucket: String,
    /// With a slash at the end, or empty.
    folder: String,
    key: String,
    secret: String,
}

/// Whoever says nothing for so long is not there any more.
const SILENCE: Duration = Duration::from_secs(60);
/// The answer to a list, or what went wrong.
const TEXT: u64 = 4 << 20;

impl S3 {
    pub fn new(
        endpoint: &str,
        region: &str,
        bucket: &str,
        folder: &str,
        key: &str,
        secret: &str,
    ) -> std::result::Result<S3, String> {
        let endpoint = endpoint.trim().trim_end_matches('/');
        let base = if endpoint.contains("://") { endpoint.to_string() } else { format!("https://{endpoint}") };
        let (way, host) = base.split_once("://").unwrap_or_default();
        let right =
            |text: &str| !text.is_empty() && text.bytes().all(|b| b.is_ascii_alphanumeric() || b"-._:[]".contains(&b));
        if !right(host) {
            return Err("The address of the storage is not right. It looks like s3.eu-central-1.amazonaws.com.".into());
        }
        match way {
            "https" => {}
            // What goes over the line is sealed, but everybody on the way could see how much and when.
            "http" if is_at_home(host) => {}
            "http" => return Err("Without https only storage in your own network is used.".into()),
            _ => return Err("The address of the storage has to begin with https://.".into()),
        }
        if !right(bucket) || bucket.contains([':', '[', ']']) {
            return Err("The name of the bucket is not right.".into());
        }
        let folder = folder.trim().trim_matches('/');
        if folder.split('/').any(|part| part == "." || part == "..") || folder.contains(['\\', '\0']) {
            return Err("The folder in the bucket is not right.".into());
        }
        if key.trim().is_empty() || secret.trim().is_empty() {
            return Err("The storage needs the number of a key, and the key.".into());
        }
        // It warns that others could keep what goes over the line and open it in many years. It is sealed for that already.
        #[allow(deprecated)]
        let ring = Arc::new(rustls::crypto::ring::default_provider());
        let tls = TlsConfig::builder()
            .provider(TlsProvider::Rustls)
            .root_certs(RootCerts::WebPki)
            .unversioned_rustls_crypto_provider(ring)
            .build();
        let config = Agent::config_builder()
            .tls_config(tls)
            .http_status_as_error(false)
            .max_redirects(0)
            .user_agent("Kaeru")
            .timeout_connect(Some(Duration::from_secs(20)))
            .timeout_per_read(Some(SILENCE))
            .timeout_per_write(Some(SILENCE))
            .timeout_recv_response(Some(2 * SILENCE))
            .build();
        Ok(S3 {
            agent: config.new_agent(),
            host: host.to_lowercase(),
            region: if region.trim().is_empty() { "auto".into() } else { region.trim().into() },
            bucket: bucket.into(),
            folder: if folder.is_empty() { String::new() } else { format!("{folder}/") },
            key: key.trim().into(),
            secret: secret.trim().into(),
            base,
        })
    }

    /// Asks one question. `query` has to be in the order of its letters.
    fn ask(
        &self,
        method: &str,
        name: &str,
        query: &[(&str, &str)],
        body: Option<(&[u8], &Flow)>,
        most: u64,
    ) -> Result<Vec<u8>> {
        let path = format!("/{}/{}", self.bucket, name);
        let path = if name.is_empty() { format!("/{}", self.bucket) } else { path };
        let sum = name_of(body.map_or(&[], |b| b.0));
        let now = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_secs();
        let time = moment(now);
        let who = Who { key: &self.key, secret: &self.secret, region: &self.region };
        let sign = who.sign(&time, method, &self.host, &path, query, &sum);
        let address = format!("{}{}{}", self.base, in_address(&path, true), after(query));
        let question = http::Request::builder()
            .method(method)
            .uri(address)
            .header("x-amz-date", &time)
            .header("x-amz-content-sha256", &sum)
            .header("authorization", sign);
        let bad = |e: http::Error| Trouble::Other(e.to_string());
        let over = body.is_some_and(|b| b.1.is_over());
        let answer = match body {
            Some((data, flow)) => {
                let mut out = flow.out(data);
                let question = question.header("content-length", data.len()).body(SendBody::from_reader(&mut out));
                self.agent.run(question.map_err(bad)?)
            }
            None => self.agent.run(question.body(()).map_err(bad)?),
        };
        let away = |e: ureq::Error| {
            if over || body.is_some_and(|b| b.1.is_over()) {
                return Trouble::Stopped;
            }
            match e {
                ureq::Error::HostNotFound => {
                    Trouble::Away(format!("{} was not found. Is there a way to the internet?", self.host))
                }
                ureq::Error::Rustls(e) => {
                    Trouble::Refused(format!("{} has no certificate that can be trusted: {e}", self.host))
                }
                e => Trouble::Away(format!("{} cannot be reached: {e}", self.host)),
            }
        };
        let mut answer = answer.map_err(away)?;
        let code = answer.status().as_u16();
        if (200..300).contains(&code) {
            let mut out = Vec::new();
            let mut from = answer.body_mut().with_config().limit(most + 1).reader();
            std::io::Read::read_to_end(&mut from, &mut out)
                .map_err(|e| Trouble::Away(format!("{}: {e}", self.host)))?;
            return if out.len() as u64 > most {
                Err(Trouble::Other(format!("{name} is larger than it can be.")))
            } else {
                Ok(out)
            };
        }
        let text = answer.body_mut().with_config().limit(TEXT).read_to_string().unwrap_or_default();
        Err(self.trouble(code, &text))
    }

    fn trouble(&self, code: u16, text: &str) -> Trouble {
        let (kind, said) = (inner(text, "Code").unwrap_or_default(), inner(text, "Message").unwrap_or_default());
        let says = if said.is_empty() {
            format!("{} answered with {code} {kind}.", self.host)
        } else {
            format!("{}: {said}", self.host)
        };
        match (code, kind.as_str()) {
            (_, "NoSuchBucket") => Trouble::Refused(format!("There is no bucket called {} there.", self.bucket)),
            (404, _) => Trouble::Gone,
            (_, "RequestTimeTooSkewed") => Trouble::Refused("The clock of this computer is wrong.".into()),
            (507, _) | (_, "QuotaExceeded") => Trouble::Full(says),
            (301 | 307 | 308, _) | (_, "AuthorizationHeaderMalformed" | "PermanentRedirect") => {
                Trouble::Refused(format!("The region or the address does not fit to the bucket. {says}"))
            }
            (408 | 429 | 500..=599, _) | (_, "SlowDown" | "RequestTimeout") => Trouble::Away(says),
            (401 | 403, _) => Trouble::Refused(says),
            _ => Trouble::Other(says),
        }
    }
}

impl Store for S3 {
    fn put(&self, name: &str, data: &[u8], flow: &Flow) -> Result<()> {
        // Without this an empty one would never ask whether it is over.
        if flow.is_over() {
            return Err(Trouble::Stopped);
        }
        self.ask("PUT", &format!("{}{name}", self.folder), &[], Some((data, flow)), TEXT).map(drop)
    }

    fn get(&self, name: &str, most: u64) -> Result<Vec<u8>> {
        self.ask("GET", &format!("{}{name}", self.folder), &[], None, most)
    }

    fn list(&self, folder: &str) -> Result<Vec<(String, u64)>> {
        let (prefix, mut out, mut next) = (format!("{}{folder}/", self.folder), Vec::new(), None::<String>);
        loop {
            let mut query = vec![("list-type", "2"), ("prefix", &prefix)];
            if let Some(next) = &next {
                query.insert(0, ("continuation-token", next));
            }
            let text = self.ask("GET", "", &query, None, TEXT)?;
            let text = String::from_utf8_lossy(&text);
            let odd = || Trouble::Other(format!("{} answered with something that is no list.", self.host));
            if !text.contains("<ListBucketResult") {
                return Err(odd());
            }
            for one in text.split("<Contents>").skip(1) {
                let name = inner(one, "Key").ok_or_else(odd)?;
                let size = inner(one, "Size").and_then(|s| s.parse().ok()).ok_or_else(odd)?;
                if let Some(name) = name.strip_prefix(&self.folder) {
                    out.push((name.to_string(), size));
                }
            }
            if inner(&text, "IsTruncated").as_deref() != Some("true") {
                return Ok(out);
            }
            let after = inner(&text, "NextContinuationToken").ok_or_else(odd)?;
            // One that goes in circles would never come to an end.
            if next.as_ref() == Some(&after) {
                return Err(odd());
            }
            next = Some(after);
        }
    }

    fn remove(&self, name: &str) -> Result<()> {
        match self.ask("DELETE", &format!("{}{name}", self.folder), &[], None, TEXT) {
            Err(Trouble::Gone) => Ok(()),
            other => other.map(drop),
        }
    }
}

/// An address in the network of a home, or this very computer.
fn is_at_home(host: &str) -> bool {
    let bare =
        host.rsplit_once(':').filter(|(_, port)| port.bytes().all(|b| b.is_ascii_digit())).map_or(host, |(h, _)| h);
    match bare.trim_matches(['[', ']']).parse() {
        Ok(IpAddr::V4(ip)) => ip.is_private() || ip.is_loopback() || ip.is_link_local(),
        Ok(IpAddr::V6(ip)) => ip.is_loopback() || ip.is_unique_local() || ip.is_unicast_link_local(),
        Err(_) => bare == "localhost" || bare.ends_with(".local") || !bare.contains('.'),
    }
}

/// The text between two marks of an answer.
fn inner(text: &str, mark: &str) -> Option<String> {
    let from = text.split_once(&format!("<{mark}>"))?.1;
    let text = from.split_once(&format!("</{mark}>"))?.0;
    let plain = text.replace("&lt;", "<").replace("&gt;", ">").replace("&quot;", "\"").replace("&apos;", "'");
    Some(plain.replace("&#39;", "'").replace("&#34;", "\"").replace("&amp;", "&"))
}

/// As it is written in an address. In a path the slashes stay.
fn in_address(text: &str, path: bool) -> String {
    let mut out = String::new();
    for b in text.bytes() {
        if b.is_ascii_alphanumeric() || b"-._~".contains(&b) || (path && b == b'/') {
            out.push(b as char);
        } else {
            let _ = write!(out, "%{b:02X}");
        }
    }
    out
}

fn joined(query: &[(&str, &str)]) -> String {
    let all: Vec<String> =
        query.iter().map(|(k, v)| format!("{}={}", in_address(k, false), in_address(v, false))).collect();
    all.join("&")
}

fn after(query: &[(&str, &str)]) -> String {
    if query.is_empty() { String::new() } else { format!("?{}", joined(query)) }
}

/// `20261230T143005Z`, from the seconds since 1970.
fn moment(seconds: u64) -> String {
    let (days, rest) = (seconds / 86_400, seconds % 86_400);
    // Days since the 1st of March of the year 0. A year that begins in March has its odd day at the end.
    let days = days + 719_468;
    let (era, of_era) = (days / 146_097, days % 146_097);
    let year = (of_era - of_era / 1460 + of_era / 36_524 - of_era / 146_096) / 365;
    let of_year = of_era - (365 * year + year / 4 - year / 100);
    let month = (5 * of_year + 2) / 153;
    let day = of_year - (153 * month + 2) / 5 + 1;
    let (month, more) = if month < 10 { (month + 3, 0) } else { (month - 9, 1) };
    let year = era * 400 + year + more;
    format!("{year:04}{month:02}{day:02}T{:02}{:02}{:02}Z", rest / 3600, rest / 60 % 60, rest % 60)
}

struct Who<'a> {
    key: &'a str,
    secret: &'a str,
    region: &'a str,
}

impl Who<'_> {
    fn sign(&self, time: &str, method: &str, host: &str, path: &str, query: &[(&str, &str)], sum: &str) -> String {
        const SIGNED: &str = "host;x-amz-content-sha256;x-amz-date";
        let question = format!(
            "{method}\n{}\n{}\nhost:{host}\nx-amz-content-sha256:{sum}\nx-amz-date:{time}\n\n{SIGNED}\n{sum}",
            in_address(path, true),
            joined(query)
        );
        let day = &time[..8];
        let scope = format!("{day}/{}/s3/aws4_request", self.region);
        let what = format!("AWS4-HMAC-SHA256\n{time}\n{scope}\n{}", name_of(question.as_bytes()));
        let mut key = format!("AWS4{}", self.secret).into_bytes();
        for part in [day, self.region, "s3", "aws4_request"] {
            key = mac(&key, part);
        }
        let sign = hex(&mac(&key, &what));
        format!("AWS4-HMAC-SHA256 Credential={}/{scope},SignedHeaders={SIGNED},Signature={sign}", self.key)
    }
}

fn mac(key: &[u8], text: &str) -> Vec<u8> {
    let mut mac = Hmac::<Sha256>::new_from_slice(key).expect("a key of any length is fine");
    mac.update(text.as_bytes());
    mac.finalize().into_bytes().to_vec()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The examples that Amazon has published for this.
    #[test]
    fn it_signs_as_amazon_says() {
        let who = Who {
            key: "AKIAIOSFODNN7EXAMPLE",
            secret: "wJalrXUtnFEMI/K7MDENG/bPxRfiCYEXAMPLEKEY",
            region: "us-east-1",
        };
        let sign = |query: &[(&str, &str)]| {
            let all = who.sign("20130524T000000Z", "GET", "examplebucket.s3.amazonaws.com", "/", query, &name_of(b""));
            assert!(all.contains("Credential=AKIAIOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request,"));
            all.rsplit('=').next().unwrap().to_string()
        };
        assert_eq!(sign(&[("lifecycle", "")]), "fea454ca298b7da1c68078a5d1bdbfbbe0d65c699e0f91ac7a200a0136783543");
        assert_eq!(
            sign(&[("max-keys", "2"), ("prefix", "J")]),
            "34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
        );
    }

    #[test]
    fn times_and_addresses() {
        assert_eq!(moment(1_369_353_600), "20130524T000000Z");
        assert_eq!((moment(0), moment(951_782_399)), ("19700101T000000Z".into(), "20000228T235959Z".into()));
        assert_eq!(
            (moment(951_782_400), moment(1_798_675_199)),
            ("20000229T000000Z".into(), "20261230T235959Z".into())
        );
        assert_eq!(in_address("/a b/ä+c.age", true), "/a%20b/%C3%A4%2Bc.age");
        assert_eq!(in_address("a/b=", false), "a%2Fb%3D");
        assert_eq!(inner("<A><Key>a &amp;amp; b</Key></A>", "Key").unwrap(), "a &amp; b");
        assert_eq!(inner("<Key>half", "Key"), None);
    }

    #[test]
    fn what_makes_no_sense_is_refused() {
        let new = |endpoint: &str, bucket: &str, folder: &str| S3::new(endpoint, "", bucket, folder, "k", "s");
        for good in [
            "s3.eu-central-1.amazonaws.com",
            "https://x.r2.cloudflarestorage.com/",
            "http://192.168.0.9:9000",
            "http://nas:9000",
            "http://[::1]:9000",
        ] {
            assert!(new(good, "my-bucket", "/pc/work/").is_ok(), "{good}");
        }
        for bad in ["", "http://s3.amazonaws.com", "ftp://x", "https://a b", "https://x/y", "http://8.8.8.8"] {
            assert!(new(bad, "my-bucket", "").is_err(), "{bad}");
        }
        assert!(
            new("x.com", "", "").is_err() && new("x.com", "a/b", "").is_err() && new("x.com", "b", "a/../b").is_err()
        );
        assert!(S3::new("x.com", "", "b", "", "k", " ").is_err());
    }

    #[test]
    fn what_a_storage_says_is_understood() {
        let s3 = S3::new("x.com", "eu", "b", "", "k", "s").unwrap();
        let said = |code: &str, text: &str| format!("<Error><Code>{code}</Code><Message>{text}</Message></Error>");
        assert_eq!(s3.trouble(404, &said("NoSuchKey", "no")), Trouble::Gone);
        assert!(matches!(s3.trouble(404, &said("NoSuchBucket", "no")), Trouble::Refused(w) if w.contains("called b")));
        assert!(
            matches!(s3.trouble(403, &said("AccessDenied", "Cap exceeded")), Trouble::Refused(w) if w.contains("Cap exceeded"))
        );
        assert!(matches!(s3.trouble(503, &said("SlowDown", "slow")), Trouble::Away(_)));
        assert!(
            matches!(s3.trouble(403, &said("RequestTimeTooSkewed", "x")), Trouble::Refused(w) if w.contains("clock"))
        );
        assert!(matches!(s3.trouble(500, "<html>"), Trouble::Away(w) if w.contains("500")));
    }

    /// Against a real server: `KAERU_S3="http://127.0.0.1:9000|region|bucket|key|secret"`.
    #[test]
    fn a_real_one_does_it_all() {
        let Ok(at) = std::env::var("KAERU_S3") else { return };
        let at: Vec<&str> = at.split('|').collect();
        for folder in ["", "deep/a folder & more"] {
            super::super::does_it_all(&S3::new(at[0], at[1], at[2], folder, at[3], at[4]).unwrap());
        }
        let wrong = S3::new(at[0], at[1], at[2], "", at[3], "wrong").unwrap();
        assert!(matches!(wrong.list("packs"), Err(Trouble::Refused(_))), "{:?}", wrong.list("packs"));
        let none = S3::new(at[0], at[1], "no-such-bucket", "", at[3], at[4]).unwrap();
        assert!(matches!(none.get("kaeru.json", 9), Err(Trouble::Refused(_))), "{:?}", none.get("kaeru.json", 9));
        let away = S3::new("http://127.0.0.1:1", at[1], at[2], "", at[3], at[4]).unwrap();
        assert!(matches!(away.list("packs"), Err(Trouble::Away(_))));
    }
}
