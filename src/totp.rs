//! TOTP codes for optional PIN recovery. Secrets stay on this server.

use hmac::{Hmac, Mac};
use sha1::Sha1;

type HmacSha1 = Hmac<Sha1>;

const STEP_SECS: u64 = 30;
const DIGITS: u32 = 1_000_000;
const SECRET_BYTES: usize = 20;

pub fn generate_secret() -> String {
    let mut bytes = [0u8; SECRET_BYTES];
    getrandom::fill(&mut bytes).expect("OS random source unavailable");
    base32_encode(&bytes)
}

pub fn otpauth_url(account: &str, secret: &str) -> String {
    let label = urlencoding_minimal(account);
    format!("otpauth://totp/Media-Svc:{label}?secret={secret}&issuer=Media-Svc&digits=6&period=30")
}

pub fn verify(secret: &str, code: &str, now_secs: u64) -> bool {
    let code = code.trim();
    if code.len() != 6 || !code.bytes().all(|b| b.is_ascii_digit()) {
        return false;
    }
    let Some(secret) = base32_decode(secret) else { return false };
    let step = now_secs / STEP_SECS;
    let expected = code.parse::<u32>().unwrap_or(u32::MAX);
    // Accept the adjacent windows so a slightly skewed phone still works.
    [step.saturating_sub(1), step, step.saturating_add(1)]
        .into_iter()
        .any(|counter| hotp(&secret, counter) == expected)
}

fn hotp(secret: &[u8], counter: u64) -> u32 {
    let mut mac = HmacSha1::new_from_slice(secret).expect("HMAC accepts any key length");
    mac.update(&counter.to_be_bytes());
    let hash = mac.finalize().into_bytes();
    let offset = (hash[hash.len() - 1] & 0x0f) as usize;
    let binary = u32::from_be_bytes([
        hash[offset] & 0x7f,
        hash[offset + 1],
        hash[offset + 2],
        hash[offset + 3],
    ]);
    binary % DIGITS
}

fn base32_encode(bytes: &[u8]) -> String {
    const ALPHABET: &[u8] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZ234567";
    let mut out = String::new();
    let mut buffer = 0u32;
    let mut bits = 0u32;
    for byte in bytes {
        buffer = (buffer << 8) | u32::from(*byte);
        bits += 8;
        while bits >= 5 {
            bits -= 5;
            out.push(ALPHABET[((buffer >> bits) & 0x1f) as usize] as char);
        }
    }
    if bits > 0 {
        out.push(ALPHABET[((buffer << (5 - bits)) & 0x1f) as usize] as char);
    }
    out
}

fn base32_decode(input: &str) -> Option<Vec<u8>> {
    let mut buffer = 0u32;
    let mut bits = 0u32;
    let mut out = Vec::new();
    for ch in input.chars() {
        if ch == '=' || ch.is_ascii_whitespace() {
            continue;
        }
        let value = match ch.to_ascii_uppercase() {
            'A'..='Z' => ch.to_ascii_uppercase() as u8 - b'A',
            '2'..='7' => ch as u8 - b'2' + 26,
            _ => return None,
        };
        buffer = (buffer << 5) | u32::from(value);
        bits += 5;
        if bits >= 8 {
            bits -= 8;
            out.push((buffer >> bits) as u8);
        }
    }
    (!out.is_empty()).then_some(out)
}

fn urlencoding_minimal(value: &str) -> String {
    let mut out = String::new();
    for byte in value.bytes() {
        match byte {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'_' | b'.' => out.push(byte as char),
            _ => out.push_str(&format!("%{byte:02X}")),
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rfc_6238_sha1_vector() {
        // RFC 6238 appendix B, SHA1, 8 digits at T=59 is 94287082; the 6-digit code is 287082.
        let secret = base32_encode(b"12345678901234567890");
        assert!(verify(&secret, "287082", 59));
        assert!(!verify(&secret, "000000", 59));
    }

    #[test]
    fn generated_secret_round_trips() {
        let secret = generate_secret();
        assert!(secret.len() >= 32);
        assert!(base32_decode(&secret).is_some());
    }
}
