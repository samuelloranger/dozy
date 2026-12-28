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

## Full reference

Durations use `s`, `m`, `h`, or `d` suffixes (`30s`, `10m`, `24h`, `3d`). Unknown keys are
rejected at startup, so typos fail loudly instead of being ignored.

### `dozy.toml`

| Key | Default | Meaning |
| --- | --- | --- |
| `stacks_dir` | required | Only Compose projects under this directory are watched. |
| `data_dir` | `~/.local/share/dozy` | Update history, verdicts, push subscriptions, VAPID keys. |
| `listen` | `127.0.0.1:7430` | Web app address. Non-loopback requires `auth_header` + `proxy_secret`. |
| `public_url` | — | Link put in notifications. |
| `auth_header` | — | Header the reverse proxy sets after login; requests without it are refused. |
| `proxy_secret` | — | Secret the proxy adds as `X-Dozy-Proxy` (read via env/file, see Secrets). |
| `interval` | `30s` | Observation cycle period. |
| `checkpoints` | `["10m","1h","6h","23h"]` | Watch checkpoints after an apply; the last one gives the verdict. |
| `digest_at` | `07:30` | Daily digest time (also the self-update check time). |
| `language` | `en` | `en` or `fr` for UI, notifications, digest, API errors, summarizer. |
| `self_update_check` | `false` | Daily check for a newer Dozy; notifies only. |
| `heartbeat_url` | — | Pinged after each successful cycle. |
| `update_at` | — | Daily time to fetch and apply. Unset = observation-only. |
| `default_lane` | `ask` | `auto`, `ask`, or `never` for services without their own lane. |
| `auto_rollback` | `true` | Roll back a stateless service that breaks before the first checkpoint. |
| `min_age` | `0s` | How long a new image must have been seen before auto-apply (try `3d`). |
| `backup_dir` | — | Where your backup job writes dumps. |
| `backup_max_age` | `24h` | A dump older than this does not count as fresh. |
| `backup_command` | — | Command that makes the dumps; enables "back up, then apply". `dozy.toml` only. |

### `[services."project/service"]`

| Key | Meaning |
| --- | --- |
| `probe` | HTTP URL that must answer while an update is watched. |
| `notes` | `github:owner/repo` release-notes source override. |
| `ignore` | Exclude the service entirely. |
| `lane` | `auto`, `ask`, or `never` for this service. |
| `backup` | Dump filename prefix under `backup_dir`; declaring it makes the service stateful. |
| `min_age` | Per-service maturity delay. |

### `[ntfy]`, `[github]`, `[[webhooks]]`

`[ntfy]` takes `url`, `topic`, and a token source. `[github]` takes a token source, used
for release notes. Each `[[webhooks]]` entry takes `name`, `token_sha256`, `project`, and
`services` (pulled and started in order).

### Secrets

Token values never sit in the TOML. A token source is one of:

| Key | Meaning |
| --- | --- |
| `token_env` | Environment variable holding the token. |
| `token_file` | File holding the token. |
| `env_file` + `env_key` | A `KEY=value` file and the key to read from it. |
| `token_command` | Command printing the token, e.g. `["gh", "auth", "token"]`. |

### `brain.toml`

| Key | Default | Meaning |
| --- | --- | --- |
| `backend` | `none` | `none`, `openai`, or `opencode`. |
| `model` | — | Required unless the backend is `none`. |
| `base_url` | — | Required for `openai` (any OpenAI-compatible API). |
| `api_key_env` / `api_key_file` | — | Where the API key comes from. |
| `timeout` | `240s` | Summarizer call timeout. |
| `max_input_chars` | `60000` | Release-notes input cap. |
| `opencode_bin` / `opencode_data_dir` | — | `opencode` backend only: binary and credentials directory. |

A missing `brain.toml` means no summaries; measurements and alerts still run.
