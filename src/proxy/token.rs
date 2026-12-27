//! Unforgeable, expiring tickets for proxied segment URLs.
//!
//! The segment endpoint only fetches a URL this process signed after seeing it
//! in a playlist (or as the user's attached source). That keeps the relay from
//! becoming an open proxy.

use std::{
    path::Path,
    time::{SystemTime, UNIX_EPOCH},
};

use base64::{engine::general_purpose::URL_SAFE_NO_PAD, Engine};
use hmac::{Hmac, Mac};
use sha2::Sha256;

type HmacSha256 = Hmac<Sha256>;

const KEY_FILE: &str = "proxy.key";
const KEY_LEN: usize = 32;
const TTL_SECS: u64 = 6 * 60 * 60;
const MAX_TOKEN_LEN: usize = 8192;

#[derive(Clone)]
pub struct Tokens {
    key: [u8; KEY_LEN],
}

#[derive(Debug, PartialEq)]
pub struct Ticket {
    pub provider: String,
    pub url: String,
}

impl Tokens {
    /// Loads `proxy.key` from `data_dir`, creating it on first start.
    pub fn open(data_dir: &Path) -> Result<Self, String> {
        let path = data_dir.join(KEY_FILE);
        let key = match std::fs::read(&path) {
            Ok(bytes) if bytes.len() == KEY_LEN => {
                let mut key = [0u8; KEY_LEN];
                key.copy_from_slice(&bytes);
                key
            }
            Ok(_) => return Err(format!("{}: expected {KEY_LEN} bytes", path.display())),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                let mut key = [0u8; KEY_LEN];
                getrandom::fill(&mut key).map_err(|e| format!("cannot create proxy key: {e}"))?;
                write_key(&path, &key)?;
                key
            }
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        Ok(Self { key })
    }

    pub fn issue(&self, provider: &str, url: &str) -> String {
        self.issue_at(provider, url, now_secs().saturating_add(TTL_SECS))
    }

    fn issue_at(&self, provider: &str, url: &str, exp: u64) -> String {
        let payload = format!("{exp}\n{provider}\n{url}");
        let mut mac = HmacSha256::new_from_slice(&self.key).expect("HMAC accepts a 32-byte key");
        mac.update(payload.as_bytes());
        let tag = mac.finalize().into_bytes();
        format!("{}.{}", URL_SAFE_NO_PAD.encode(payload.as_bytes()), URL_SAFE_NO_PAD.encode(tag))
    }

    pub fn verify(&self, token: &str) -> Result<Ticket, &'static str> {
        if token.is_empty() || token.len() > MAX_TOKEN_LEN {
            return Err("invalid token");
        }
        let (payload_b64, tag_b64) = token.split_once('.').ok_or("invalid token")?;
        let payload = URL_SAFE_NO_PAD.decode(payload_b64).map_err(|_| "invalid token")?;
        let tag = URL_SAFE_NO_PAD.decode(tag_b64).map_err(|_| "invalid token")?;
        let mut mac = HmacSha256::new_from_slice(&self.key).expect("HMAC accepts a 32-byte key");
        mac.update(&payload);
        mac.verify_slice(&tag).map_err(|_| "invalid token")?;
        let payload = String::from_utf8(payload).map_err(|_| "invalid token")?;
        let mut parts = payload.splitn(3, '\n');
        let exp: u64 = parts.next().and_then(|s| s.parse().ok()).ok_or("invalid token")?;
        let provider = parts.next().filter(|s| !s.is_empty()).ok_or("invalid token")?;
        let url = parts.next().filter(|s| !s.is_empty()).ok_or("invalid token")?;
        if exp < now_secs() {
            return Err("expired token");
        }
        Ok(Ticket { provider: provider.to_owned(), url: url.to_owned() })
    }
}

fn now_secs() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map_or(0, |d| d.as_secs())
}

fn write_key(path: &Path, key: &[u8; KEY_LEN]) -> Result<(), String> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        std::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .mode(0o600)
            .open(path)
            .and_then(|mut f| std::io::Write::write_all(&mut f, key))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, key).map_err(|e| format!("cannot write {}: {e}", path.display()))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tokens() -> Tokens {
        Tokens { key: [7u8; KEY_LEN] }
    }

    #[test]
    fn round_trip_and_reject_tampering() {
        let t = tokens();
        let token = t.issue("direct", "https://cdn.example/seg.ts");
        assert_eq!(
            t.verify(&token).unwrap(),
            Ticket { provider: "direct".into(), url: "https://cdn.example/seg.ts".into() }
        );
        let mut bad = token.clone();
        bad.push('x');
        assert!(t.verify(&bad).is_err());
        assert!(t.verify("not-a-token").is_err());
    }

    #[test]
    fn expired_tokens_are_rejected() {
        let t = tokens();
        let token = t.issue_at("p", "https://a.example/x", 1);
        assert_eq!(t.verify(&token), Err("expired token"));
    }
}
