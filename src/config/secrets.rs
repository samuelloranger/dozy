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
use std::sync::atomic::{AtomicU64, Ordering};

const PREFIX: &str = "dozy-enc-v1:";
const KEY_FILE: &str = "master.key";

fn random(bytes: &mut [u8]) -> Result<()> {
    std::fs::File::open("/dev/urandom")?.read_exact(bytes)?;
    Ok(())
}

/// Writes `content` to a private file (0600). The previous file stays in
/// place until the new one is complete on disk.
fn write_private(path: &Path, content: &str) -> std::io::Result<()> {
    let temporary = write_temporary(path, content)?;
    std::fs::rename(&temporary, path).inspect_err(|_| {
        let _ = std::fs::remove_file(&temporary);
    })
}

fn write_temporary(path: &Path, content: &str) -> std::io::Result<PathBuf> {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    if let Some(parent) = path.parent() {
        std::fs::create_dir_all(parent)?;
    }
    let temporary = path.with_extension(format!("tmp-{}-{}", std::process::id(), NEXT.fetch_add(1, Ordering::Relaxed)));
    let mut file = std::fs::File::options().write(true).create_new(true).mode(0o600).open(&temporary)?;
    if let Err(e) = file.write_all(content.as_bytes()).and_then(|()| file.sync_all()) {
        let _ = std::fs::remove_file(&temporary);
        return Err(e);
    }
    Ok(temporary)
}

fn key_path(beside: &Path) -> PathBuf {
    beside.parent().map(|dir| dir.join(KEY_FILE)).unwrap_or_else(|| PathBuf::from(KEY_FILE))
}

/// A key file that exists but does not decode is an error, never silently
/// replaced: replacing it would orphan every secret it protects.
fn read_key(path: &Path) -> Result<Option<[u8; 32]>> {
    let text = match std::fs::read_to_string(path) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(e) => return Err(e).with_context(|| format!("reading {}", path.display())),
    };
    let decoded = base64::engine::general_purpose::STANDARD
        .decode(text.trim())
        .with_context(|| format!("decoding {}", path.display()))?;
    let key = decoded.try_into().map_err(|_| anyhow::anyhow!("{} is not a 32-byte key", path.display()))?;
    Ok(Some(key))
}

/// Only encrypting may create the key: a fresh one could never open an
/// existing secret.
fn load_or_create_key(path: &Path) -> Result<[u8; 32]> {
    if let Some(key) = read_key(path)? {
        return Ok(key);
    }
    let mut key = [0u8; 32];
    random(&mut key)?;
    let encoded = base64::engine::general_purpose::STANDARD.encode(key);
    let temporary = write_temporary(path, &encoded).with_context(|| format!("writing {}", path.display()))?;
    // A link never overwrites: of two writers, one key wins and both use it.
    let linked = std::fs::hard_link(&temporary, path);
    let _ = std::fs::remove_file(&temporary);
    match linked {
        Ok(()) => Ok(key),
        Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => read_key(path)?.context("master key vanished"),
        Err(e) => Err(e).with_context(|| format!("writing {}", path.display())),
    }
}

/// Encrypts `value` into `path` (0600). The plaintext never touches disk.
pub fn encrypt_to_file(path: &Path, value: &str) -> Result<()> {
    let key = load_or_create_key(&key_path(path))?;
    let mut nonce = [0u8; 12];
    random(&mut nonce)?;
    let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(key));
    let ciphertext = cipher
        .encrypt(&Nonce::from(nonce), value.as_bytes())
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
    let Ok(nonce) = <[u8; 12]>::try_from(nonce) else {
        bail!("malformed encrypted secret nonce");
    };
    let key_file = key_path(path);
    let key = read_key(&key_file)?.with_context(|| format!("{} is missing", key_file.display()))?;
    let cipher = Aes256Gcm::new(&Key::<Aes256Gcm>::from(key));
    let plain = cipher
        .decrypt(&Nonce::from(nonce), ciphertext.as_ref())
        .map_err(|_| anyhow::anyhow!("decrypting {}: wrong or missing master.key?", path.display()))?;
    Ok(String::from_utf8(plain).context("decrypted secret is not UTF-8")?)
}

/// Reads a secret file, decrypting when needed.
pub fn read_secret_file(path: &Path) -> Result<String> {
    let content = std::fs::read_to_string(path).with_context(|| format!("reading {}", path.display()))?;
    decrypt_content(path, &content)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    fn encrypted_secrets_round_trip_and_plaintext_migrates() {
        let dir = std::env::temp_dir().join(format!("dozy-secrets-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("github.token");
        encrypt_to_file(&path, "s3cret").unwrap();
        let stored = std::fs::read_to_string(&path).unwrap();
        assert!(stored.starts_with(PREFIX));
        assert!(!stored.contains("s3cret"));
        assert_eq!(read_secret_file(&path).unwrap(), "s3cret");
        // Operator-supplied plaintext files are read as they are.
        let plain = dir.join("ntfy.token");
        std::fs::write(&plain, "old-token\n").unwrap();
        assert_eq!(read_secret_file(&plain).unwrap().trim(), "old-token");
        // Tampering is detected, never silently accepted.
        let mut tampered = stored.clone();
        tampered.push('A');
        assert!(decrypt_content(&path, &tampered).is_err());
        // A lost key is an error, not a reason to make another one.
        std::fs::remove_file(dir.join(KEY_FILE)).unwrap();
        assert!(read_secret_file(&path).is_err());
        assert!(!dir.join(KEY_FILE).exists());
        // A directory that cannot be written fails instead of retrying forever.
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o500)).unwrap();
        assert!(encrypt_to_file(&path, "s3cret").is_err());
        std::fs::set_permissions(&dir, std::fs::Permissions::from_mode(0o700)).unwrap();
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
