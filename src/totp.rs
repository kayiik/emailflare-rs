//! RFC 6238 TOTP (SHA-1, 6 digits, 30 s) and backup codes.
//! Implemented locally to avoid pulling an OTP crate.

use hmac::{Hmac, Mac};
use sha1::Sha1;
use sha2::{Digest, Sha256};

const BASE32: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";

pub fn new_secret() -> String {
    let mut bytes = [0u8; 20];
    rand::Rng::fill(&mut rand::thread_rng(), &mut bytes);
    base32_encode(&bytes)
}

pub fn base32_encode(data: &[u8]) -> String {
    let mut out = String::new();
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for byte in data {
        buffer = (buffer << 8) | *byte as u32;
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(BASE32[((buffer >> bits) & 0x1f) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(BASE32[((buffer << (5 - bits)) & 0x1f) as usize] as char);
    }
    out
}

fn base32_decode(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::new();
    let mut buffer: u32 = 0;
    let mut bits = 0;
    for ch in input.trim().to_ascii_uppercase().chars() {
        let value = BASE32.iter().position(|c| *c as char == ch)? as u32;
        buffer = (buffer << 5) | value;
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push(((buffer >> bits) & 0xff) as u8);
        }
    }
    Some(out)
}

fn hotp(secret: &str, counter: u64) -> Option<String> {
    let key = base32_decode(secret)?;
    let mut mac = Hmac::<Sha1>::new_from_slice(&key).ok()?;
    mac.update(&counter.to_be_bytes());
    let digest = mac.finalize().into_bytes();
    let offset = (digest[19] & 0x0f) as usize;
    let code = ((digest[offset] as u32 & 0x7f) << 24)
        | ((digest[offset + 1] as u32) << 16)
        | ((digest[offset + 2] as u32) << 8)
        | (digest[offset + 3] as u32);
    Some(format!("{:06}", code % 1_000_000))
}

pub fn verify(secret: &str, code: &str) -> bool {
    let code = code.trim();
    if code.len() != 6 {
        return false;
    }
    let counter = (chrono::Utc::now().timestamp() / 30) as u64;
    (0..=1).any(|offset| hotp(secret, counter + offset).as_deref() == Some(code))
        || counter > 0 && hotp(secret, counter - 1).as_deref() == Some(code)
}

pub fn otpauth_url(secret: &str, email: &str, issuer: &str) -> String {
    format!(
        "otpauth://totp/{}:{}?secret={}&issuer={}&algorithm=SHA1&digits=6&period=30",
        urlencode(issuer),
        urlencode(email),
        secret,
        urlencode(issuer)
    )
}

fn urlencode(input: &str) -> String {
    crate::util::percent_encode(input)
}

/// Generate `count` single-use backup codes. Store only their hashes.
pub fn new_backup_codes(count: usize) -> Vec<String> {
    (0..count).map(|_| crate::util::random_hex(5)).collect()
}

pub fn hash_backup_code(code: &str) -> String {
    let mut hasher = Sha256::new();
    hasher.update(code.trim().as_bytes());
    hex::encode(hasher.finalize())
}
