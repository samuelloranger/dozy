<p align="center">
  <img src="assets/owl.svg" width="96" alt="Dozy owl logo" />
</p>

<h1 align="center">Dozy</h1>

<p align="center">Container updates, watched with one eye open.</p>

<p align="center">
  <a href="LICENSE"><img src="https://img.shields.io/github/license/samuelloranger/dozy" alt="License: Apache-2.0" /></a>
  <a href="https://github.com/samuelloranger/dozy/actions/workflows/ci.yml"><img src="https://github.com/samuelloranger/dozy/actions/workflows/ci.yml/badge.svg" alt="CI" /></a>
  <a href="https://www.rust-lang.org/"><img src="https://img.shields.io/badge/Rust-2024%20edition-000000?logo=rust&logoColor=white" alt="Rust 2024" /></a>
  <a href="https://svelte.dev/"><img src="https://img.shields.io/badge/Svelte-5-FF3E00?logo=svelte&logoColor=white" alt="Svelte 5" /></a>
  <a href="https://docs.docker.com/compose/"><img src="https://img.shields.io/badge/Docker-Compose-2496ED?logo=docker&logoColor=white" alt="Docker Compose" /></a>
  <img src="https://img.shields.io/badge/self--hosted-homelab-52796F" alt="Self-hosted homelab app" />
  <a href="https://buymeacoffee.com/samlo122"><img src="https://img.shields.io/badge/Buy%20me%20a%20coffee-FFDD00?logo=buymeacoffee&logoColor=black" alt="Buy me a coffee" /></a>
</p>

Dozy watches Docker Compose services, finds new images, gathers release notes, and checks whether
an update stayed healthy. It can apply safe updates on a schedule, wait for your approval, or leave
the image untouched. Dozy is an update and deploy guardian, not a general Docker dashboard: it does
not manage stacks, offer an interactive terminal, or operate across hosts.

![Dozy dashboard in dark mode](docs/screenshots/dashboard-dark.png)

<p align="center"><sub>Dashboard preview with sample data · <a href="docs/screenshots/dashboard.png">Light mode</a></sub></p>

## What it does

- **Watches your Compose stacks.** Tracks running services, image changes, health checks, restart
  loops, and optional HTTP probes.
- **Explains image updates.** Collects release notes and scores their risk deterministically
  (0–100, with the exact lines that fired: breaking changes, database migrations, config changes,
  removals, deprecations, security fixes, new permissions). No notes means risk *unknown*, never
  low. An optional summarizer can only raise the score, never lower it — and without one, the
  rules still run.
- **Applies updates carefully.** Choose automatic, approval-required, or excluded update lanes.
  Major versions, a risk score at or above your threshold (60 by default), unknown risk on a
  service with data, immature images, and missing backups can hold an update for review.
- **Plans the batch.** Safe waiting updates are proposed as one operation, ordered by
  Compose dependencies, with the risky ones left out and named, and a maintenance
  window suggested from when you actually apply. Approving runs each step through
  the same guards; a failure stops the batch and offers rollback.
- **Checks the result over time.** A short post-update verification window (10 minutes by
  default) records a deterministic healthy / degraded / failed verdict with evidence —
  container health, restarts, HTTP probe, log-error spike — then configurable checkpoints
  watch to a final verdict (23 hours by default). Degraded or failed recommends a rollback
  on Home and in the notification.
- **Keeps recovery close.** Preserves the previous image for rollback, one click from the
  home card with a journaled reason. Automatic rollback is opt-in per service (off by
  default) and stateless-only. Stateful services require a recent dump before an update
  can apply.
- **Defers on purpose.** Skip a version permanently (a newer one is still proposed),
  snooze an update for 1, 7 or 30 days, or pin a service until a date at most 90 days out —
  each reversible and journaled, with a reminder before a pin expires.
- **Records every decision.** Applies, holds, rollbacks, deploys and settings changes are
  journaled with who decided, when, why, and which guards were overridden — on each update's
  page and in the Decisions tab. Entries are kept for a year and never carry a secret.
- **Gives you a web app.** The Svelte interface supports checks, approvals, rollback, service
  settings, compose tag bumps, deployment webhooks, and an installable PWA.
- **Sends alerts.** Delivers daily digests and update or deploy results through ntfy and Web Push.

## Install

Linux only (Dozy drives the host's Docker CLI), amd64 or arm64:

```sh
curl -fsSL https://samlo.cloud/dozy/install.sh | sh
dozy install service
```

`install.sh` downloads the latest release, verifies its SHA-256 against `checksums.txt`, and
installs to `~/.local/bin` (`DOZY_INSTALL_DIR` to change, `DOZY_VERSION=v0.2.0` to pin).
`dozy install service` writes the systemd user unit itself (backing up a unit it did not
write), enables and restarts it, and health-checks `/healthz`; `dozy uninstall service`
removes only a unit Dozy wrote. Then open the web app and set the stacks directory in
Settings: almost everything is configured there and stored in Dozy's database, no
configuration file required. Only bootstrap (listen address, data directory, proxy
auth, backup command) stays in `dozy.toml`/`brain.toml` under `~/.config/dozy/` by
default; set `DOZY_CONFIG` or pass `--config /path/to/dozy.toml` to use another
location. Existing file configuration is imported into the database on first boot.

### Updating Dozy itself

Dozy applies its own "ask" lane to itself. Turn on **Check for a new Dozy every day** in
Settings (or `self_update_check = true`) and it notifies you — ntfy, Web Push and a banner in
the page, with the release notes — but installs nothing. Approving in the page, or running
`dozy self-update`, downloads the new binary, verifies its SHA-256, keeps the previous one
as `dozy.prev`, restarts the service and rolls the binary back if the new one does not
answer `/healthz`. Approving in the page spawns a detached verifier (a transient systemd
user unit running `dozy.prev`) before exiting, so the post-restart health check and
rollback happen on that path too; without systemd the page asks for a manual restart,
which is unverified. `dozy self-update --check` only reports. Re-running `install.sh`
also works.

### Build from source

With Rust, Bun, Docker Engine, and the Docker Compose plugin installed:

```sh
git clone https://github.com/samuelloranger/dozy.git
cd dozy
cargo build --release
install -Dm755 target/release/dozy ~/.local/bin/dozy
```

## Configure updates

Dozy is observation-only when `update_at` is unset. Add a daily update time to enable scheduled
pulls and applies:

```toml
stacks_dir = "/srv/stacks"
listen = "127.0.0.1:7430"
update_at = "07:30"
default_lane = "ask" # auto, ask, or never
min_age = "3d"
```

Per-service settings use the Compose project and service name:

```toml
[services."media/jellyfin"]
probe = "http://127.0.0.1:8096/health"
notes = "github:jellyfin/jellyfin"
lane = "auto"
min_age = "2d"
```

For a stateful service, configure a backup directory and a service-specific dump prefix. Dozy only
applies an update when it finds a recent dump; `backup_command` lets the web app create one before
applying:

```toml
backup_dir = "/srv/backups"
backup_max_age = "24h"
backup_command = ["/srv/backup.sh"]

[services."media/jellyfin"]
backup = "jellyfin_"
```

The complete examples are in [`examples/dozy.toml`](examples/dozy.toml) and
[`examples/brain.toml`](examples/brain.toml). Settings changed in the web app are stored
in Dozy's database; existing file values are imported there on first boot. The interface, the notifications and digest, the API errors and the
summarizer share one `language` setting: `"en"` by default, `"fr"` for French, changeable in
Settings or in `dozy.toml`.

For deployment hooks, configure the Compose project and services to start. Store only the SHA-256
digest of the hook token:

```toml
[[webhooks]]
name = "deploy-site"
token_sha256 = "<sha256 digest of the token>"
project = "site"
services = ["migrate", "web"]
```

Send `POST /api/webhooks/trigger/<name>` with the token in the `X-Dozy-Token` header. Existing
callers that put the token in the URL must move it to this header. The endpoint allows 10 requests
per minute per source address and answers `429` while throttled. For ntfy, configure `[ntfy]` with
`url` and `topic`, and keep its access token in an environment variable or a separate token file
rather than in the TOML file.

## Summarizer

Set `backend` in Settings (or in `brain.toml` before first import):

| Backend | Setup |
| --- | --- |
| `none` (default) | No model needed. Dozy still observes and reports. |
| `openai` | Any OpenAI-compatible API. Set `base_url`, `model`, and optionally `api_key_env`. |
| `opencode` | The `opencode` CLI and a configured model. Dozy runs it with permissions denied. |

Dozy treats model output as a reason to be more cautious; it cannot authorize an update or run
tools. Use `dozy test-brain` to send sample notes through the configured summarizer.

## Web app and access

The page is served by `dozy serve` on `127.0.0.1:7430` by default. A non-loopback listener is
refused unless both `auth_header` and `proxy_secret` are configured. To expose Dozy through a
reverse proxy, configure the proxy to authenticate users and set `auth_header` to the header it
supplies. Set `proxy_secret` so containers cannot forge that login header; the proxy must add it as
`X-Dozy-Proxy`.

For example, a LAN or wildcard listener needs both settings:

```toml
listen = "0.0.0.0:7430"
auth_header = "Remote-User"
proxy_secret = { token_file = "/etc/dozy/proxy-secret" }
```

The PWA install endpoints (`/manifest.webmanifest`, `/sw.js`, `/apple-touch-icon.png`,
`/assets/icons/*`, and `/assets/owl.svg`) must pass through the proxy without its login redirect so
browsers can install the app. Keep the web pages and other `/api/*` routes behind authentication.
`/healthz` is a public machine endpoint. The webhook endpoint is also public, but requires its
configured token in `X-Dozy-Token` and is rate-limited.

The PWA caches its app shell for offline display. Web Push works in supported browsers; on iPhone
and iPad with iOS 16.4 or later, install Dozy from Safari with **Share → Add to Home Screen** first.
Configure `[ntfy]` for ntfy alerts; installed devices can receive Web Push without ntfy.

## Commands

| Command | What it does |
| --- | --- |
| `dozy serve` | Observe services, send notifications, and serve the web app. |
| `dozy check` | Run one observation and summarization cycle. |
| `dozy update --check` | Find updates and record them without applying. |
| `dozy update --dry-run` | Show what an update run would do. |
| `dozy update` | Find updates and apply those allowed by policy. |
| `dozy apply <id>` / `dozy hold <id>` | Apply or hold a waiting update. |
| `dozy release <id>` / `dozy rollback <id>` | Re-propose or roll back an update. |
| `dozy status` | Show watched services and their current state. |
| `dozy digest --send` | Send the daily digest now. |

The web app also lets you bump a written image tag. Dozy validates the edited Compose project,
pulls the tag, recreates the service, and watches it through the same update flow. Rollback restores
the previous tag.

## Development

```sh
cargo test
cargo build && bun tests/e2e.ts
cargo build && bun tests/ui.ts
bun tests/update.ts
```

The end-to-end suites start containers that intentionally fail. Run them on a host where those
test containers will not interfere with other monitoring tools.

The original [design notes](docs/specs/2026-12-22-dozy-design.md) are kept as project history;
this README describes the current implementation.

## License

[Apache-2.0](LICENSE)
