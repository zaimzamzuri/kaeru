//! The certificate of the page. No authority vouches for a computer at home, so it vouches for itself, and a browser asks once
//! whether that is all right. It stays the same for as long as it may, so that the browser does not ask again.

use rcgen::{CertificateParams, DistinguishedName, DnType, ExtendedKeyUsagePurpose, KeyPair, KeyUsagePurpose};
use rustls::ServerConfig;
use rustls::crypto::ring;
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use serde::{Deserialize, Serialize};
use sha2::{Digest, Sha256};
use std::net::Ipv4Addr;
use std::sync::Arc;

/// Phones take no certificate that is good for longer than 825 days.
const DAYS: i64 = 800;
/// So long before its end a new one is made.
const SPARE: i64 = 30;
const DAY: i64 = 86_400_000;

/// The other library needs more tools to be built than this one, and what goes over the line here is not worth keeping for the
/// computers of the far future.
#[allow(deprecated)]
fn ring_only() -> rustls::crypto::CryptoProvider {
    ring::default_provider()
}

/// Both halves. Whoever has the secret one can pretend to be this computer, so it is sealed before it is written anywhere.
#[derive(Clone, Serialize, Deserialize)]
pub struct Pass {
    pub public: Vec<u8>,
    pub secret: Vec<u8>,
    /// Milliseconds since 1970.
    pub until: i64,
}

impl Pass {
    pub fn new(names: &[String], addresses: &[Ipv4Addr]) -> Result<Pass, rcgen::Error> {
        let now = platform::now();
        let day = |ms: i64| {
            let at = platform::local(ms);
            rcgen::date_time_ymd(at.year as i32, at.month as u8, at.day as u8)
        };
        let all = names.iter().cloned().chain(addresses.iter().map(Ipv4Addr::to_string));
        let mut params = CertificateParams::new(all.collect::<Vec<_>>())?;
        let mut name = DistinguishedName::new();
        name.push(DnType::CommonName, "Kaeru on this network");
        params.distinguished_name = name;
        params.key_usages = vec![KeyUsagePurpose::DigitalSignature];
        params.extended_key_usages = vec![ExtendedKeyUsagePurpose::ServerAuth];
        // The clock of a phone can be a little behind.
        params.not_before = day(now - 2 * DAY);
        params.not_after = day(now + DAYS * DAY);
        // The kind that every browser knows, also on old phones.
        let key = KeyPair::generate_for(&rcgen::PKCS_ECDSA_P256_SHA256)?;
        let public = params.self_signed(&key)?.der().to_vec();
        Ok(Pass { public, secret: key.serialize_der(), until: now + DAYS * DAY })
    }

    pub fn is_good(&self) -> bool {
        self.until - platform::now() > SPARE * DAY
    }

    /// What a browser shows as the SHA-256 fingerprint, in the same way to write it.
    pub fn fingerprint(&self) -> String {
        Sha256::digest(&self.public).iter().map(|b| format!("{b:02X}")).collect::<Vec<_>>().join(":")
    }

    pub fn server(&self) -> Result<Arc<ServerConfig>, rustls::Error> {
        let secret = PrivatePkcs8KeyDer::from(self.secret.clone());
        let mut config = ServerConfig::builder_with_provider(Arc::new(ring_only()))
            .with_safe_default_protocol_versions()?
            .with_no_client_auth()
            .with_single_cert(vec![CertificateDer::from(self.public.clone())], secret.into())?;
        config.alpn_protocols = vec![b"http/1.1".to_vec()];
        Ok(Arc::new(config))
    }
}

#[test]
fn a_pass_for_this_computer() {
    let pass = Pass::new(&["kaeru.local".into()], &[Ipv4Addr::new(192, 168, 0, 5)]).unwrap();
    assert!(pass.is_good() && !Pass { until: platform::now() + 20 * DAY, ..pass.clone() }.is_good());
    assert_eq!(pass.fingerprint().len(), 32 * 3 - 1, "{}", pass.fingerprint());
    pass.server().unwrap();
    // 1.2.840.10045.3.1.7 is the name of the curve P-256.
    let curve = [0x06, 0x08, 0x2a, 0x86, 0x48, 0xce, 0x3d, 0x03, 0x01, 0x07];
    assert!(pass.public.windows(curve.len()).any(|w| w == curve));
    let again: Pass = serde_json::from_str(&serde_json::to_string(&pass).unwrap()).unwrap();
    assert_eq!(again.fingerprint(), pass.fingerprint());
    assert!(again.fingerprint() != Pass::new(&[], &[]).unwrap().fingerprint());
}
