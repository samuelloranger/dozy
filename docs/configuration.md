# Configuration

Dozy reads `dozy.toml` and `brain.toml` from `~/.config/dozy/` by default; set `DOZY_CONFIG`
or pass `--config /path/to/dozy.toml` to use another location. Settings changed in the web
app are stored in `overrides.toml`; summarizer settings live in `brain.toml`. The complete
examples are `examples/dozy.toml` and `examples/brain.toml` in the repository.

## Updates

Dozy is observation-only when `update_at` is unset. Add a daily update time to enable
scheduled pulls and applies:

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

For a stateful service, configure a backup directory and a service-specific dump prefix.
Dozy only applies an update when it finds a recent dump; `backup_command` lets the web app
create one before applying:

```toml
backup_dir = "/srv/backups"
backup_max_age = "24h"
backup_command = ["/srv/backup.sh"]

[services."media/jellyfin"]
backup = "jellyfin_"
```

## Language

The interface, notifications and digest, API errors, and the summarizer share one
`language` setting: `"en"` by default, `"fr"` for French, changeable in Settings or in
`dozy.toml`.

## Summarizer (optional)

Set `backend` in `brain.toml`:

| Backend | Setup |
| --- | --- |
| `none` (default) | No model needed. Dozy still observes and reports. |
| `openai` | Any OpenAI-compatible API. Set `base_url`, `model`, and optionally `api_key_env`. |
| `opencode` | The `opencode` CLI and a configured model. Dozy runs it with permissions denied. |

Model output is treated as a reason to be more cautious; it cannot authorize an update or
run tools. Use `dozy test-brain` to send sample notes through the configured summarizer.

## Web app and access

The page is served by `dozy serve` on `127.0.0.1:7430` by default. A non-loopback listener
is refused unless both `auth_header` and `proxy_secret` are configured: the reverse proxy
authenticates users and supplies the login header, and must add the shared secret as
`X-Dozy-Proxy` so containers cannot forge that header. `/healthz` is a public machine
endpoint. The PWA install endpoints must pass through the proxy without its login redirect
so browsers can install the app; keep the web pages and other `/api/*` routes behind
authentication.

Configure `[ntfy]` for ntfy alerts (keep its access token in an environment variable or a
token file, not in the TOML); installed devices can receive Web Push without ntfy. On
iPhone and iPad with iOS 16.4 or later, install Dozy from Safari with
**Share → Add to Home Screen** first.

## Deployment webhooks

Configure the Compose project and services to start, storing only the SHA-256 digest of the
hook token:

```toml
[[webhooks]]
name = "deploy-site"
token_sha256 = "<sha256 digest of the token>"
project = "site"
services = ["migrate", "web"]
```

Send `POST /api/webhooks/trigger/<name>` with the token in the `X-Dozy-Token` header. The
endpoint allows 10 requests per minute per source address and answers `429` while
throttled.
