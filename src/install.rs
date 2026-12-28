//! `dozy install service` / `uninstall service`: the systemd user unit, managed by Dozy
//! itself (the Glim pattern). A unit Dozy did not write is backed up, never overwritten
//! silently; drop-ins are never touched.

use anyhow::{Context, Result, bail};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

pub const MARKER: &str = "# dozy:managed";

fn home() -> Result<PathBuf> {
    std::env::var_os("HOME").map(PathBuf::from).context("HOME is not set")
}

pub fn unit_path() -> Result<PathBuf> {
    Ok(home()?.join(".config/systemd/user/dozy.service"))
}

/// The unit Dozy writes. The binary path is absolute so the service survives PATH changes.
pub fn unit(binary: &Path) -> String {
    format!(
        "{MARKER} — written by `dozy install service`; edits are overwritten on reinstall.\n\
         [Unit]\n\
         Description=Dozy, watches container updates\n\
         After=network-online.target\n\
         Wants=network-online.target\n\
         StartLimitIntervalSec=0\n\
         \n\
         [Service]\n\
         ExecStart={} serve\n\
         Restart=always\n\
         RestartSec=5\n\
         KillMode=mixed\n\
         TimeoutStopSec=1800\n\
         \n\
         [Install]\n\
         WantedBy=default.target\n",
        systemd_path(binary)
    )
}

/// systemd splits ExecStart on whitespace; quote a path that needs it.
fn systemd_path(path: &Path) -> String {
    let text = path.display().to_string();
    if text.chars().any(|c| c.is_whitespace() || c == '"' || c == '\\') {
        format!("\"{}\"", text.replace('\\', "\\\\").replace('"', "\\\""))
    } else {
        text
    }
}

/// A build in a temp directory or a debug target would vanish or change under the service.
fn refuse_temporary(binary: &Path) -> Result<()> {
    let text = binary.display().to_string();
    if binary.starts_with(std::env::temp_dir()) || text.contains("/target/debug/") {
        bail!("{text} looks like a temporary build; install the binary first (see install.sh), then run `dozy install service` from the installed copy");
    }
    Ok(())
}

fn systemctl(args: &[&str]) -> Result<()> {
    let status = Command::new("systemctl").arg("--user").args(args).status().context("running systemctl --user")?;
    if !status.success() {
        bail!("systemctl --user {} failed ({status})", args.join(" "));
    }
    Ok(())
}

pub fn service_active() -> bool {
    Command::new("systemctl")
        .args(["--user", "is-active", "--quiet", "dozy"])
        .status()
        .is_ok_and(|s| s.success())
}

pub fn restart_service() -> Result<()> {
    systemctl(&["restart", "dozy"])
}

/// Polls /healthz on the listen address for up to `wait`.
pub fn healthy(listen: &str, wait: Duration) -> bool {
    let deadline = std::time::Instant::now() + wait;
    loop {
        if health_once(listen) {
            return true;
        }
        if std::time::Instant::now() >= deadline {
            return false;
        }
        std::thread::sleep(Duration::from_millis(500));
    }
}

fn health_once(listen: &str) -> bool {
    let Ok(mut stream) = std::net::TcpStream::connect(listen) else { return false };
    let _ = stream.set_read_timeout(Some(Duration::from_secs(2)));
    if stream.write_all(b"GET /healthz HTTP/1.0\r\nHost: localhost\r\n\r\n").is_err() {
        return false;
    }
    let mut answer = String::new();
    stream.read_to_string(&mut answer).is_ok() && answer.starts_with("HTTP/1.1 200") || answer.starts_with("HTTP/1.0 200")
}

fn linger_warning() {
    let user = std::env::var("USER").unwrap_or_default();
    let out = Command::new("loginctl").args(["show-user", &user, "-p", "Linger"]).output();
    let lingering = out.is_ok_and(|o| String::from_utf8_lossy(&o.stdout).contains("Linger=yes"));
    if !lingering {
        println!("note: user lingering is off, so Dozy stops at logout; enable it with: loginctl enable-linger {user}");
    }
}

/// Writes the unit (backing up a foreign one), reloads, enables, restarts and health-checks.
/// `listen` is where /healthz should answer; pass the configured address when known.
pub fn install_service(listen: &str) -> Result<()> {
    let binary = std::env::current_exe().context("finding the dozy binary")?;
    refuse_temporary(&binary)?;
    let path = unit_path()?;
    if let Some(existing) = std::fs::read_to_string(&path).ok().filter(|t| !t.contains(MARKER)) {
        let backup = path.with_extension("service.bak");
        std::fs::write(&backup, existing).with_context(|| format!("writing {}", backup.display()))?;
        println!("kept your existing unit as {}", backup.display());
    }
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    std::fs::write(&path, unit(&binary)).with_context(|| format!("writing {}", path.display()))?;
    systemctl(&["daemon-reload"])?;
    systemctl(&["enable", "dozy"])?;
    systemctl(&["restart", "dozy"])?;
    if healthy(listen, Duration::from_secs(10)) {
        println!("dozy {} is running ({}), health check OK", crate::version::CURRENT, path.display());
    } else {
        bail!("the service started but http://{listen}/healthz did not answer in 10s; see: journalctl --user -u dozy");
    }
    linger_warning();
    Ok(())
}

pub fn uninstall_service() -> Result<()> {
    let path = unit_path()?;
    match std::fs::read_to_string(&path) {
        Ok(text) if text.contains(MARKER) => {}
        Ok(_) => bail!("{} was not written by Dozy (no {MARKER} marker); leaving it alone", path.display()),
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
            println!("no unit at {}; nothing to uninstall", path.display());
            return Ok(());
        }
        Err(e) => return Err(e.into()),
    }
    let _ = systemctl(&["disable", "--now", "dozy"]);
    std::fs::remove_file(&path).with_context(|| format!("removing {}", path.display()))?;
    systemctl(&["daemon-reload"])?;
    println!("dozy service removed (config and data were left in place)");
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn unit_carries_the_marker_and_the_absolute_binary() {
        let text = unit(Path::new("/home/sam/.local/bin/dozy"));
        assert!(text.contains(MARKER));
        assert!(text.contains("ExecStart=/home/sam/.local/bin/dozy serve"));
        assert!(text.contains("Restart=always"));
    }

    #[test]
    fn a_path_with_spaces_is_quoted() {
        assert!(unit(Path::new("/home/sam my bin/dozy")).contains("ExecStart=\"/home/sam my bin/dozy\" serve"));
    }

    #[test]
    fn temporary_builds_are_refused() {
        assert!(refuse_temporary(&std::env::temp_dir().join("dozy")).is_err());
        assert!(refuse_temporary(Path::new("/home/sam/dozy/target/debug/dozy")).is_err());
        assert!(refuse_temporary(Path::new("/home/sam/.local/bin/dozy")).is_ok());
    }
}
