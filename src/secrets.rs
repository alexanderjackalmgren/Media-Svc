//! Encrypts credentials before they are written to disk.
//!
//! `config.toml` stays a plain, non-secret file. AniList client secrets, access
//! tokens, and authenticator keys are sealed with a machine-local key in
//! `data_dir/secrets.key`.

use std::path::Path;

use aes_gcm::{
    aead::{Aead, KeyInit},
    Aes256Gcm, Nonce,
};
use base64::{engine::general_purpose::STANDARD, Engine};
use sha2::{Digest, Sha256};

const KEY_FILE: &str = "secrets.key";
const KEY_LEN: usize = 32;
const NONCE_LEN: usize = 12;
const PREFIX: &str = "enc:v1:";

#[derive(Clone)]
pub struct SecretsKey {
    key: [u8; KEY_LEN],
}

impl SecretsKey {
    /// Loads `secrets.key` from `data_dir`, creating it on first start.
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
                getrandom::fill(&mut key).map_err(|e| format!("cannot create secrets key: {e}"))?;
                write_key(&path, &key)?;
                key
            }
            Err(e) => return Err(format!("cannot read {}: {e}", path.display())),
        };
        restrict_key(&path);
        Ok(Self { key })
    }

    #[cfg(test)]
    pub fn for_tests() -> Self {
        Self { key: [9u8; KEY_LEN] }
    }

    pub fn seal(&self, plain: &str) -> Result<String, String> {
        if plain.is_empty() {
            return Ok(String::new());
        }
        if is_sealed(plain) {
            return Ok(plain.to_owned());
        }
        let cipher = Aes256Gcm::new_from_slice(&self.key).map_err(|e| e.to_string())?;
        let mut nonce_bytes = [0u8; NONCE_LEN];
        getrandom::fill(&mut nonce_bytes).map_err(|e| format!("cannot seal secret: {e}"))?;
        let nonce = Nonce::from_slice(&nonce_bytes);
        let mut packed = nonce_bytes.to_vec();
        let sealed = cipher
            .encrypt(nonce, plain.as_bytes())
            .map_err(|_| "cannot seal secret".to_string())?;
        packed.extend_from_slice(&sealed);
        Ok(format!("{PREFIX}{}", STANDARD.encode(packed)))
    }

    pub fn open_value(&self, stored: &str) -> Result<String, String> {
        if stored.is_empty() || !is_sealed(stored) {
            return Ok(stored.to_owned());
        }
        let packed = STANDARD
            .decode(stored.trim_start_matches(PREFIX))
            .map_err(|_| "stored secret is not valid".to_string())?;
        if packed.len() <= NONCE_LEN {
            return Err("stored secret is truncated".into());
        }
        let (nonce_bytes, sealed) = packed.split_at(NONCE_LEN);
        let cipher = Aes256Gcm::new_from_slice(&self.key).map_err(|e| e.to_string())?;
        let plain = cipher
            .decrypt(Nonce::from_slice(nonce_bytes), sealed)
            .map_err(|_| "stored secret could not be opened".to_string())?;
        String::from_utf8(plain).map_err(|_| "stored secret is not text".into())
    }
}

pub fn is_sealed(value: &str) -> bool {
    value.starts_with(PREFIX)
}

/// Session cookies stay random; only the hash is stored.
pub fn session_hash(id: &str) -> String {
    let digest = Sha256::digest(id.as_bytes());
    digest.iter().map(|byte| format!("{byte:02x}")).collect()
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
            .and_then(|mut file| std::io::Write::write_all(&mut file, key))
            .map_err(|e| format!("cannot write {}: {e}", path.display()))
    }
    #[cfg(not(unix))]
    {
        std::fs::write(path, key).map_err(|e| format!("cannot write {}: {e}", path.display()))
    }
}

fn restrict_key(path: &Path) {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o600));
    }
    #[cfg(not(unix))]
    {
        let _ = path;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn seal_hides_plaintext_and_round_trips() {
        let key = SecretsKey::for_tests();
        let sealed = key.seal("client-secret").unwrap();
        assert!(is_sealed(&sealed));
        assert!(!sealed.contains("client-secret"));
        assert_eq!(key.open_value(&sealed).unwrap(), "client-secret");
        assert_eq!(key.open_value("legacy").unwrap(), "legacy");
    }

    #[test]
    fn session_hash_is_not_the_cookie() {
        assert_ne!(session_hash("abc"), "abc");
        assert_eq!(session_hash("abc").len(), 64);
    }
}
