//! Local password/PIN hashing. AniList passwords never reach this process.

use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

const ITERATIONS: u32 = 80_000;
const SALT_LEN: usize = 16;
const HASH_LEN: usize = 32;

pub fn hash_password(password: &str) -> String {
    let mut salt = [0u8; SALT_LEN];
    getrandom::fill(&mut salt).expect("OS random source unavailable");
    let hash = pbkdf2(password.as_bytes(), &salt, ITERATIONS);
    format!("pbkdf2${ITERATIONS}${}${}", hex(&salt), hex(&hash))
}

pub fn verify_password(password: &str, stored: &str) -> bool {
    let mut parts = stored.split('$');
    if parts.next() != Some("pbkdf2") {
        return false;
    }
    let Some(iterations) = parts.next().and_then(|v| v.parse::<u32>().ok()) else { return false };
    let Some(salt) = parts.next().and_then(unhex) else { return false };
    let Some(expected) = parts.next().and_then(unhex) else { return false };
    if parts.next().is_some() || iterations == 0 || expected.len() != HASH_LEN {
        return false;
    }
    let actual = pbkdf2(password.as_bytes(), &salt, iterations);
    actual.len() == expected.len() && actual.iter().zip(expected.iter()).fold(0u8, |acc, (a, b)| acc | (a ^ b)) == 0
}

fn pbkdf2(password: &[u8], salt: &[u8], iterations: u32) -> [u8; HASH_LEN] {
    let mut block = Vec::with_capacity(salt.len() + 4);
    block.extend_from_slice(salt);
    block.extend_from_slice(&1u32.to_be_bytes());
    let mut u = hmac(password, &block);
    let mut out = u;
    for _ in 1..iterations {
        u = hmac(password, &u);
        for (dst, src) in out.iter_mut().zip(u.iter()) {
            *dst ^= *src;
        }
    }
    out
}

fn hmac(password: &[u8], data: &[u8]) -> [u8; HASH_LEN] {
    let mut mac = HmacSha256::new_from_slice(password).expect("HMAC accepts any key length");
    mac.update(data);
    mac.finalize().into_bytes().into()
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

fn unhex(text: &str) -> Option<Vec<u8>> {
    if !text.len().is_multiple_of(2) || !text.bytes().all(|b| b.is_ascii_hexdigit()) {
        return None;
    }
    (0..text.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&text[i..i + 2], 16).ok())
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hash_round_trip_rejects_wrong_password() {
        let stored = hash_password("lan-pin");
        assert!(stored.starts_with("pbkdf2$"));
        assert!(!stored.contains("lan-pin"));
        assert!(verify_password("lan-pin", &stored));
        assert!(!verify_password("other", &stored));
        assert!(!verify_password("lan-pin", "not-a-hash"));
    }
}
