//! Seals something so that only this Windows user can read it, on this computer. The keys belong to Windows.

use std::io;
use std::ptr::{null, null_mut};
use windows_sys::Win32::Foundation::LocalFree;
use windows_sys::Win32::Security::Cryptography::{
    CRYPT_INTEGER_BLOB, CRYPTPROTECT_UI_FORBIDDEN, CryptProtectData, CryptUnprotectData,
};

/// So that nothing that another program has sealed is ever taken for ours.
const OURS: &[u8] = b"Kaeru";

fn turn(data: &[u8], seal: bool) -> io::Result<Vec<u8>> {
    let blob = |d: &[u8]| CRYPT_INTEGER_BLOB { cbData: d.len() as u32, pbData: d.as_ptr().cast_mut() };
    if u32::try_from(data.len()).is_err() {
        return Err(io::ErrorKind::FileTooLarge.into());
    }
    let (from, ours) = (blob(data), blob(OURS));
    let mut out = CRYPT_INTEGER_BLOB { cbData: 0, pbData: null_mut() };
    // SAFETY: both inputs are only read, and what comes back is copied as far as it says that it is long, and released.
    unsafe {
        let quiet = CRYPTPROTECT_UI_FORBIDDEN;
        super::worked(if seal {
            CryptProtectData(&from, null(), &ours, null(), null(), quiet, &mut out)
        } else {
            CryptUnprotectData(&from, null_mut(), &ours, null(), null(), quiet, &mut out)
        })?;
        let plain = std::slice::from_raw_parts(out.pbData, out.cbData as usize).to_vec();
        LocalFree(out.pbData.cast());
        Ok(plain)
    }
}

pub fn seal(data: &[u8]) -> io::Result<Vec<u8>> {
    turn(data, true)
}

pub fn unseal(data: &[u8]) -> io::Result<Vec<u8>> {
    turn(data, false)
}

#[test]
fn sealed_and_opened_again() {
    let sealed = seal(b"a secret that is long enough to be found").unwrap();
    assert!(!sealed.windows(8).any(|w| w == b"a secret"));
    assert_eq!(unseal(&sealed).unwrap(), b"a secret that is long enough to be found");
    assert_eq!(unseal(&seal(b"").unwrap()).unwrap(), b"");
    let mut broken = sealed;
    *broken.last_mut().unwrap() ^= 1;
    assert!(unseal(&broken).is_err());
}
