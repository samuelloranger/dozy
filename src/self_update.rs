//! Dozy updating itself, in its own "ask" lane: a daily check (opt-in) only notifies;
//! replacing the binary always waits for the owner's approval, in the page or on the CLI.
//! The release asset is the raw binary plus `checksums.txt` (SHA-256) — no archive
//! unpacking, so no new dependency. The previous binary stays as `dozy.prev`.
//!
//! Both approval paths health-check the new binary and roll back when it does not
//! answer. The CLI restarts the service itself and checks from the same process.
//! The page cannot: it has to exit for systemd to start the new binary, so before
//! exiting it spawns a detached verifier (a transient systemd user unit running
//! `dozy.prev`, the old binary) that waits for the old process to go down, then
//! for /healthz to answer, and rolls back + restarts when it does not. A plain
//! child process would not survive: it would stay in the service's cgroup and be
//! killed on restart (`KillMode=mixed` in the unit Dozy writes).

use crate::i18n::{fill, s};
use crate::version::Version;
use anyhow::{Context, Result, bail};
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::path::{Path, PathBuf};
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

/// The recorded available tag, only while it is still newer than the running
/// binary. A CLI update cannot always clear the record (the service's database
/// may not be reachable from it), so what the page serves is filtered here:
/// after updating to the recorded tag, the banner must not come back.
pub fn served_available(recorded: Option<String>) -> Option<String> {
    recorded.filter(|tag| newer(tag, crate::version::CURRENT))
}

/// Best-effort clearing of the recorded available tag after a CLI update, when
/// the service's database is known. An absent database is left absent.
fn clear_recorded_available(data_dir: Option<&Path>) {
    let Some(db) = data_dir.map(|dir| dir.join("dozy.db")).filter(|db| db.exists()) else {
        return;
    };
    match crate::store::Store::open(&db) {
        Ok(store) => {
            if let Err(e) = store.set_meta("self_update_available", "") {
                eprintln!("self-update: clearing the recorded available version failed: {e:#}");
            }
        }
        Err(e) => eprintln!("self-update: opening {} to clear the recorded available version failed: {e:#}", db.display()),
    }
}

/// Puts `dozy.prev` back, after a new binary that does not come up healthy.
pub fn rollback_binary() -> Result<()> {
    let binary = std::env::current_exe().context("finding the dozy binary")?;
    rollback_binary_at(&binary)
}

/// As `rollback_binary`, for a caller that is not the installed binary itself:
/// the page path's verifier runs as `dozy.prev`, so `current_exe` would point
/// at the previous binary instead of the one to replace.
pub fn rollback_binary_at(binary: &Path) -> Result<()> {
    let previous = binary.with_file_name("dozy.prev");
    if !previous.exists() {
        bail!("no dozy.prev next to {}", binary.display());
    }
    let failed = binary.with_file_name("dozy.failed");
    std::fs::rename(binary, &failed)?;
    std::fs::rename(&previous, binary).inspect_err(|_| {
        let _ = std::fs::rename(&failed, binary);
    })?;
    Ok(())
}

/// CLI approval path: check, apply, restart the service when it runs under systemd,
/// health-check, and roll the binary back when the new one does not answer.
/// `data_dir`, when the config loaded, is where the recorded available tag is
/// cleared on success so the page banner does not outlive the update.
pub async fn apply_from_cli(http: &reqwest::Client, token: Option<&str>, listen: &str, data_dir: Option<&Path>) -> Result<(String, Option<String>)> {
    let Some(available) = check(http, token).await? else {
        clear_recorded_available(data_dir);
        return Ok((fill(s().self_update_up_to_date, &[("version", crate::version::CURRENT.to_string())]), None));
    };
    let tag = available.tag.clone();
    apply(http, token, &available).await?;
    if !crate::install::service_active() {
        clear_recorded_available(data_dir);
        return Ok((fill(s().self_update_installed_restart, &[("tag", tag.clone())]), Some(tag)));
    }
    crate::install::restart_service()?;
    if crate::install::healthy(listen, Duration::from_secs(15)) {
        clear_recorded_available(data_dir);
        Ok((fill(s().self_update_installed_healthy, &[("tag", tag.clone())]), Some(tag)))
    } else {
        // The recorded tag stays: it is still the available update.
        rollback_binary()?;
        crate::install::restart_service()?;
        bail!("{}", fill(s().self_update_rolled_back, &[("tag", tag)]));
    }
}

/// Page approval path, second half: start the detached verifier that health-checks
/// the new binary after systemd restarts the service, and rolls back when it does
/// not answer. Runs `dozy.prev` (the old binary, whose code this is) as a transient
/// systemd user unit, so it lives outside the service's cgroup and survives the
/// restart it is watching. Call after `apply`, before exiting; when this fails the
/// caller must not restart blind — it puts `dozy.prev` back and stays up.
pub fn spawn_verifier(binary: &Path, listen: &str, tag: &str, language: &str) -> Result<()> {
    let previous = binary.with_file_name("dozy.prev");
    if !previous.exists() {
        bail!("no dozy.prev next to {}", binary.display());
    }
    let unit = format!("dozy-self-update-verify-{}-{}", std::process::id(), crate::now());
    let status = std::process::Command::new("systemd-run")
        .args(["--user", "--collect", &format!("--unit={unit}")])
        .arg("--description=Dozy self-update verification: rolls the binary back if the new one does not answer /healthz")
        .arg("--")
        .arg(&previous)
        .args(["self-update-verify", "--listen", listen, "--tag", tag, "--language", language])
        .arg("--binary")
        .arg(binary)
        .status()
        .context("running systemd-run to start the self-update verifier")?;
    if !status.success() {
        bail!("systemd-run failed to start the self-update verifier ({status})");
    }
    Ok(())
}

/// The verifier itself (`dozy self-update-verify`, hidden): wait for the old
/// process to go down, then for the new binary to answer /healthz; roll
/// `dozy.prev` back and restart the service when it does not. The down wait is
/// generous because a clean shutdown first finishes any container change in
/// progress (the unit's TimeoutStopSec is 1800s); the health wait covers
/// RestartSec plus startup and bind retries. Success is only declared after
/// the down was seen, so the old process answering can never pass for the new
/// one; the unit's RestartSec=5 makes that down window seconds wide.
pub fn verify_after_restart(listen: &str, binary: &Path, tag: &str, language: &str) -> Result<()> {
    crate::i18n::set_language(language);
    eprintln!("self-update verify: waiting for dozy {tag} to answer http://{listen}/healthz after the restart");
    let down_deadline = std::time::Instant::now() + Duration::from_secs(35 * 60);
    loop {
        if crate::install::health_probe(listen) == crate::install::Health::Down {
            break;
        }
        if std::time::Instant::now() >= down_deadline {
            bail!("self-update verify: the old process still answers after 35m; leaving {tag} installed unverified");
        }
        std::thread::sleep(Duration::from_millis(250));
    }
    if crate::install::healthy(listen, Duration::from_secs(60)) {
        eprintln!("self-update verify: dozy {tag} is up and healthy");
        return Ok(());
    }
    eprintln!("self-update verify: dozy {tag} did not answer /healthz; rolling the previous binary back");
    rollback_binary_at(binary)?;
    crate::install::restart_service()?;
    if crate::install::healthy(listen, Duration::from_secs(15)) {
        eprintln!("self-update verify: the previous binary is back and healthy");
    } else {
        eprintln!("self-update verify: the previous binary is back but /healthz still does not answer; see: journalctl --user -u dozy");
    }
    bail!("{}", fill(s().self_update_rolled_back, &[("tag", tag.to_string())]))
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
    fn only_a_still_newer_recorded_tag_is_served() {
        // CURRENT is the crate version in tests; a tag equal to it (the state
        // after a CLI update to the recorded tag) must not be served again.
        assert_eq!(served_available(Some(format!("v{}", crate::version::CURRENT))), None);
        assert_eq!(served_available(Some(String::new())), None);
        assert_eq!(served_available(None), None);
        assert_eq!(served_available(Some("v999.0.0".into())).as_deref(), Some("v999.0.0"));
    }

    #[test]
    fn rollback_at_replaces_the_named_binary_not_the_running_one() {
        let dir = std::env::temp_dir().join(format!("dozy-rollback-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let binary = dir.join("dozy");
        std::fs::write(&binary, "new").unwrap();
        std::fs::write(dir.join("dozy.prev"), "old").unwrap();
        rollback_binary_at(&binary).unwrap();
        assert_eq!(std::fs::read_to_string(&binary).unwrap(), "old");
        assert_eq!(std::fs::read_to_string(dir.join("dozy.failed")).unwrap(), "new");
        assert!(!dir.join("dozy.prev").exists());
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn checksums_are_read_by_asset_name() {
        let body = "abc123  dozy_linux_amd64.tar.gz\ndef456 *dozy_linux_amd64\n";
        assert_eq!(expected_checksum(body, "dozy_linux_amd64").as_deref(), Some("def456"));
        assert_eq!(expected_checksum(body, "dozy_linux_arm64"), None);
    }
}
