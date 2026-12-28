# Security model

Dozy can recreate your containers, so it is built to be conservative about who can tell it
to do anything.

## No Docker socket, no shell

Dozy runs on the host as your user and drives the `docker` / `docker compose` CLI with
argument arrays — no shell, no mounted socket exposed to a container, no interactive
terminal. Compose edits are surgical: only the `image:` value changes, the project is
validated before anything starts, and the original file is restored byte-for-byte on error.

## Authentication is delegated — and fail-closed

Dozy has no user accounts. By default it listens on `127.0.0.1:7430` only. A non-loopback
listener is **refused at startup** unless both are configured:

- `auth_header` — the header your reverse proxy sets after authenticating the user
  (for example Authelia's `Remote-User`). Requests without it are refused.
- `proxy_secret` — a shared secret the proxy adds as `X-Dozy-Proxy`, compared by digest.
  Without it, any container that can reach the listen address could forge the login header.

```toml
listen = "0.0.0.0:7430"
auth_header = "Remote-User"
# proxy_secret is read from the environment/file, never written here in plain text
```

Mutating API calls additionally require a per-process CSRF token. Pages are served with a
strict Content-Security-Policy, `nosniff`, `no-referrer`, and `no-store` on API responses.

Public machine endpoints, by design:

- `/healthz` — liveness only.
- The PWA install endpoints (`/manifest.webmanifest`, `/sw.js`, `/apple-touch-icon.png`,
  `/assets/icons/*`, `/assets/owl.svg`) must pass through the proxy without its login
  redirect so browsers can install the app. Keep the pages and other `/api/*` routes behind
  authentication.
- `/api/webhooks/trigger/<name>` — requires the hook token in the `X-Dozy-Token` header
  (only its SHA-256 digest is stored), rate-limited to 10 requests per minute per source
  address, answering a generic `404` for a wrong token.

## Secrets never sit in config

Tokens (ntfy, GitHub) are read from an environment variable, a file, an env file, or a
command — never stored in the TOML. The settings page cannot set commands
(`backup_command` is read from `dozy.toml` only).

## The summarizer is caged

The optional AI summarizer receives release notes and returns a structured risk assessment.
It has no tools, its output is validated strictly, breaking-change claims need exact quotes,
and it can only make Dozy more cautious — hold an update — never authorize one. Dozy works
fully without it (`backend = "none"`, the default). `dozy test-brain` sends booby-trapped
sample notes through it so you can see the cage hold.

## Self-update

Installing a new Dozy always waits for your approval, the download is verified against the
release `checksums.txt` (SHA-256), the staged binary must report the expected version
before replacing the current one, and the previous binary is kept as `dozy.prev` for
rollback. A checksum protects against a corrupted transfer, not a compromised release —
see [Self-update](/self-update).
