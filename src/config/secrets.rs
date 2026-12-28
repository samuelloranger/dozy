//! Secrets rotated from the Settings page, encrypted at rest.
//!
//! AES-256-GCM (the `aes-gcm` crate, already in the dependency tree via
//! sad-web-push) with a random nonce per secret. The master key is 32 random
//! bytes in a private `master.key` file (mode 0600) next to the encrypted
//! secrets, generated on first use. This protects a leaked database or a
//! copied secrets directory on its own; it is not a substitute for disk
//! encryption or for an external secret source (env / env file / command),
//! which still wins over anything stored here.

use aes_gcm::aead::Aead;
use aes_gcm::{Aes256Gcm, Key, KeyInit, Nonce};
use anyhow::{Context, Result, bail};
use base64::Engine;
use std::io::{Read, Write};
use std::os::unix::fs::OpenOptionsExt;
use std::path::{Path, PathBuf};

const PREFIX: &str = "dozy-enc-v1:";
const KEY_FILE: &str = "master.key";

fn random(bytes: &mut [u8]) -> Result<()> {
    std::fs::File::open("/dev/urandom")?.read_exact(bytes)?;
    Ok(())
}

/// Writes `content` to a fresh private file (0600), replacing any previous one.
pub fn write_private(path: &Path, content: &str) -> std::io::Result<()> {
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let _ = std::fs::remove_file(path);
    let mut file = std::fs::File::options().write(true).create_new(true).mode(0o600).open(path)?;
    file.write_all(content.as_bytes())
}

fn key_path(beside: &Path) -> PathBuf {
    beside.parent().map(|dir| dir.join(KEY_FILE)).unwrap_or_else(|| PathBuf::from(KEY_FILE))
}

/// Loads the master key next to `beside`, generating it (0600) on first use.
/// A key file that exists but does not decode is an error, never silently
/// replaced: replacing it would orphan every secret it protects.
fn master_key(beside: &Path) -> Result<[u8; 32]> {
    let path = key_path(beside);
    match std::fs::read_to_string(&path) {
        Ok(text) => {
            let decoded = base64::engine::general_purpose::STANDARD
                .decode(text.trim())
                .with_context(|| format!("decoding {}", path.display()))?;
            decoded.try_into().map_err(|_| anyhow::anyhow!("{} is not a 32-byte key", path.display()))
        }
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            let mut key = [0u8; 32];
            random(&mut key)?;
            let encoded = base64::engine::general_purpose::STANDARD.encode(key);
            match write_private(&path, &encoded) {
                Ok(()) => Ok(key),
                // Lost a race with another writer: use the key that won.
                Err(_) => master_key(beside),
            }
        }
        Err(e) => Err(e).with_context(|| format!("reading {}", path.display())),
    }
}

pub fn is_encrypted(content: &str) -> bool {
    content.trim_start().starts_with(PREFIX)
}

/// Encrypts `value` into `path` (0600). The plaintext never touches disk.
pub fn encrypt_to_file(path: &Path, value: &str) -> Result<()> {
    let key = master_key(path)?;
    let mut nonce = [0u8; 12];
    random(&mut nonce)?;
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key));
    let ciphertext = cipher
        .encrypt(Nonce::from_slice(&nonce), value.as_bytes())
        .map_err(|_| anyhow::anyhow!("encrypting secret"))?;
    let engine = base64::engine::general_purpose::STANDARD;
    let content = format!("{PREFIX}{}:{}", engine.encode(nonce), engine.encode(ciphertext));
    write_private(path, &content).with_context(|| format!("writing {}", path.display()))
}

/// Decrypts content written by `encrypt_to_file`; plain content is returned
/// as-is so operator-supplied token files keep working.
pub fn decrypt_content(path: &Path, content: &str) -> Result<String> {
    let Some(rest) = content.trim().strip_prefix(PREFIX) else {
        return Ok(content.to_string());
    };
    let (nonce, ciphertext) = rest.split_once(':').context("malformed encrypted secret")?;
    let engine = base64::engine::general_purpose::STANDARD;
    let nonce = engine.decode(nonce).context("decoding secret nonce")?;
    let ciphertext = engine.decode(ciphertext).context("decoding encrypted secret")?;
    if nonce.len() != 12 {
        bail!("malformed encrypted secret nonce");
    }
    let key = master_key(path)?;
    let cipher = Aes256Gcm::new(Key::<Aes256Gcm>::from_slice(&key));
    let plain = cipher
        .decrypt(Nonce::from_slice(&nonce), ciphertext.as_ref())
        .map_err(|_| anyhow::anyhow!("decrypting {}: wrong or missing master.key?", path.display()))?;
    Ok(String::from_utf8(plain).context("decrypted secret is not UTF-8")?)
}

/// Reads a secret file, decrypting when needed.
pub fn read_secret_file(path: &Path) -> Result<String> {
    let content = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    decrypt_content(path, &content)
}

/// Migration: a plaintext secret file Dozy itself wrote (under its data
/// directory) is encrypted in place. Missing files are left alone; the
/// caller decides whether absence is an error.
pub fn encrypt_in_place(path: &Path) -> Result<()> {
    let content = match std::fs::read_to_string(path) {
        Ok(content) => content,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(()),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    if is_encrypted(&content) || content.trim().is_empty() {
        return Ok(());
    }
    encrypt_to_file(path, content.trim())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn encrypted_secrets_round_trip_and_plaintext_migrates() {
        let dir = std::env::temp_dir().join(format!("dozy-secrets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("github.token");
        encrypt_to_file(&path, "s3cret").unwrap();
        let stored = std::fs::read_to_string(&path).unwrap();
        assert!(is_encrypted(&stored));
        assert!(!stored.contains("s3cret"));
        assert_eq!(read_secret_file(&path).unwrap(), "s3cret");
        // A plaintext file from before encryption is migrated in place.
        let legacy = dir.join("ntfy.token");
        std::fs::write(&legacy, "old-token\n").unwrap();
        encrypt_in_place(&legacy).unwrap();
        assert!(is_encrypted(&std::fs::read_to_string(&legacy).unwrap()));
        assert_eq!(read_secret_file(&legacy).unwrap(), "old-token");
        // Tampering is detected, never silently accepted.
        let mut tampered = stored.clone();
        tampered.push('A');
        assert!(decrypt_content(&path, &tampered).is_err());
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
