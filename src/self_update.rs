//! Dozy updating itself, in its own "ask" lane: a daily check (opt-in) only notifies;
//! replacing the binary always waits for the owner's approval, in the page or on the CLI.
//! The release asset is the raw binary plus `checksums.txt` (SHA-256) — no archive
//! unpacking, so no new dependency. The previous binary stays as `dozy.prev`.

use crate::i18n::{fill, s};
use crate::version::Version;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::PathBuf;
use std::time::Duration;

const REPO: &str = "samuelloranger/dozy";

#[derive(Debug, Clone)]
pub struct Available {
    /// Release tag, e.g. `v0.2.0`.
    pub tag: String,
    binary_url: String,
    checksums_url: String,
}

pub fn asset_name() -> Result<&'static str> {
    match std::env::consts::ARCH {
        "x86_64" => Ok("dozy_linux_amd64"),
        "aarch64" => Ok("dozy_linux_arm64"),
        other => bail!("{}", fill(s().self_update_unsupported_arch, &[("arch", other.to_string())])),
    }
}

/// Numeric comparison of `vX.Y.Z` tags; suffixes (pre-releases) never count as newer.
pub fn newer(candidate: &str, current: &str) -> bool {
    let (Some(a), Some(b)) = (Version::parse(candidate), Version::parse(current)) else {
        return false;
    };
    a.suffix.is_empty() && a.numbers > b.numbers
}

fn request(http: &reqwest::Client, token: Option<&str>, url: &str, accept: &str) -> reqwest::RequestBuilder {
    let mut request = http.get(url).header("user-agent", "dozy").header("accept", accept).timeout(Duration::from_secs(60));
    if let Some(token) = token {
        request = request.bearer_auth(token);
    }
    request
}

/// The latest release, when it is newer than the running binary.
pub async fn check(http: &reqwest::Client, token: Option<&str>) -> Result<Option<Available>> {
    let url = format!("https://api.github.com/repos/{REPO}/releases/latest");
    let response = request(http, token, &url, "application/vnd.github+json").send().await?;
    if response.status().as_u16() == 404 {
        return Ok(None); // No release yet, or a private repository without a token.
    }
    if !response.status().is_success() {
        bail!("GitHub answered {}", response.status());
    }
    let release: Value = response.json().await?;
    if release["draft"].as_bool().unwrap_or(false) || release["prerelease"].as_bool().unwrap_or(false) {
        return Ok(None);
    }
    let tag = release["tag_name"].as_str().unwrap_or_default().to_string();
    if !newer(&tag, crate::version::CURRENT) {
        return Ok(None);
    }
    let asset = |name: &str| -> Option<String> {
        release["assets"].as_array()?.iter().find(|a| a["name"].as_str() == Some(name)).map(|a| {
            // The API asset URL works for private repositories too (with a token).
            a["url"].as_str().unwrap_or_default().to_string()
        })
    };
    let (Some(binary_url), Some(checksums_url)) = (asset(asset_name()?), asset("checksums.txt")) else {
        bail!("{}", fill(s().self_update_no_asset, &[("tag", tag.clone())]));
    };
    Ok(Some(Available { tag, binary_url, checksums_url }))
}

/// The expected SHA-256 of `name` in a `checksums.txt` body.
pub fn expected_checksum(body: &str, name: &str) -> Option<String> {
    body.lines().find_map(|line| {
        let mut parts = line.split_whitespace();
        let (hash, file) = (parts.next()?, parts.next()?);
        (file.trim_start_matches('*') == name).then(|| hash.to_ascii_lowercase())
    })
}

async fn download(http: &reqwest::Client, token: Option<&str>, url: &str) -> Result<Vec<u8>> {
    let response = request(http, token, url, "application/octet-stream").send().await?;
    if !response.status().is_success() {
        bail!("GitHub answered {} downloading {url}", response.status());
    }
    Ok(response.bytes().await?.to_vec())
}

/// Downloads, verifies and atomically installs the new binary next to the current one,
/// keeping the previous as `dozy.prev`. Does not restart anything: the caller decides
/// (the page exits for systemd to restart; the CLI restarts the service itself).
pub async fn apply(http: &reqwest::Client, token: Option<&str>, available: &Available) -> Result<PathBuf> {
    let binary = std::env::current_exe().context("finding the dozy binary")?;
    let dir = binary.parent().context("the dozy binary has no directory")?.to_path_buf();
    let checksums = String::from_utf8(download(http, token, &available.checksums_url).await?)?;
    let name = asset_name()?;
    let expected = expected_checksum(&checksums, name)
        .with_context(|| fill(s().self_update_no_checksum, &[("tag", available.tag.clone())]))?;
    let bytes = download(http, token, &available.binary_url).await?;
    let actual: String = Sha256::digest(&bytes).iter().map(|b| format!("{b:02x}")).collect();
    if actual != expected {
        bail!("{}", s().self_update_checksum_mismatch);
    }
    let staged = dir.join(format!(".dozy.new-{}", std::process::id()));
    std::fs::write(&staged, &bytes).with_context(|| format!("writing {}", staged.display()))?;
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(&staged, std::fs::Permissions::from_mode(0o755))?;
    }
    // The staged binary must run and report the tag before it replaces anything.
    let reported = std::process::Command::new(&staged).arg("--version").output();
    let ok = reported.is_ok_and(|o| {
        o.status.success() && String::from_utf8_lossy(&o.stdout).contains(available.tag.trim_start_matches('v'))
    });
    if !ok {
        let _ = std::fs::remove_file(&staged);
        bail!("{}", fill(s().self_update_staged_refused, &[("tag", available.tag.clone())]));
    }
    let previous = dir.join("dozy.prev");
    std::fs::rename(&binary, &previous).with_context(|| format!("keeping {}", previous.display()))?;
    if let Err(e) = std::fs::rename(&staged, &binary) {
        let _ = std::fs::rename(&previous, &binary); // Put the old binary back.
        return Err(e).context("installing the new binary");
    }
    Ok(binary)
}

/// Puts `dozy.prev` back, after a new binary that does not come up healthy.
pub fn rollback_binary() -> Result<()> {
    let binary = std::env::current_exe().context("finding the dozy binary")?;
    let previous = binary.with_file_name("dozy.prev");
    if !previous.exists() {
        bail!("no dozy.prev next to {}", binary.display());
    }
    let failed = binary.with_file_name("dozy.failed");
    std::fs::rename(&binary, &failed)?;
    std::fs::rename(&previous, &binary).inspect_err(|_| {
        let _ = std::fs::rename(&failed, &binary);
    })?;
    Ok(())
}

/// CLI approval path: check, apply, restart the service when it runs under systemd,
/// health-check, and roll the binary back when the new one does not answer.
pub async fn apply_from_cli(http: &reqwest::Client, token: Option<&str>, listen: &str) -> Result<String> {
    let Some(available) = check(http, token).await? else {
        return Ok(fill(s().self_update_up_to_date, &[("version", crate::version::CURRENT.to_string())]));
    };
    let tag = available.tag.clone();
    apply(http, token, &available).await?;
    if !crate::install::service_active() {
        return Ok(fill(s().self_update_installed_restart, &[("tag", tag)]));
    }
    crate::install::restart_service()?;
    if crate::install::healthy(listen, Duration::from_secs(15)) {
        Ok(fill(s().self_update_installed_healthy, &[("tag", tag)]))
    } else {
        rollback_binary()?;
        crate::install::restart_service()?;
        bail!("{}", fill(s().self_update_rolled_back, &[("tag", tag)]));
    }
}


#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_plain_newer_version_counts() {
        assert!(newer("v0.2.0", "0.1.0"));
        assert!(newer("v1.0.0", "v0.9.9"));
        assert!(!newer("v0.1.0", "0.1.0"));
        assert!(!newer("v0.1.0-rc1", "0.0.9"));
        assert!(!newer("latest", "0.1.0"));
    }

    #[test]
    fn checksums_are_read_by_asset_name() {
        let body = "abc123  dozy_linux_amd64.tar.gz\ndef456 *dozy_linux_amd64\n";
        assert_eq!(expected_checksum(body, "dozy_linux_amd64").as_deref(), Some("def456"));
        assert_eq!(expected_checksum(body, "dozy_linux_arm64"), None);
    }
}
