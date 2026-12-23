# Dozy

Dozes, with one eye open: it watches your Docker Compose services, notices when an image changes,
summarizes what is new and gives a verdict after watching for 24 hours.

## Updates

Without `update_at`, Dozy only observes. With it, once a day Dozy pulls the images of running services,
summarizes what is new **before** applying, keeps the previous image in a stopped `dozy-hold-*` container
and recreates the service. It waits for you on a major version, a breaking change, or missing backup.
A stateless service that fails right away is rolled back. Compose files are never edited.
With `backup_command` set, the page of an update whose dump is too old offers to back up first.
What counts is a recent dump of that service, even when the command reports an error elsewhere, so a
dump must only take its final name once it is complete.

```sh
dozy update --dry-run    # what the next run would do
dozy apply 12            # an update that waits (also a button on the page)
dozy rollback 12
```

`[[webhooks]]` entries deploy a project on `POST /api/webhooks/trigger/<token>` (only the token's SHA-256
is configured).

## Install

```sh
cargo build --release && install -m 755 target/release/dozy ~/.local/bin/
mkdir -p ~/.config/dozy
cp examples/dozy.toml examples/brain.toml ~/.config/dozy/   # then edit them
dozy check && dozy status
```

Run `dozy serve` as a systemd user service (see `examples/dozy.service`). The page has no login of
its own: keep it on a private address, or put it behind a reverse proxy that authenticates and set
`auth_header`.

## In the page

Check now (all or one service), apply or hold an update, roll back, read a service's journal, restart it,
and change its lane, probe, notes source and ripening delay. Global settings and the summarizer are editable
too; they are written to `overrides.toml` and `brain.toml`, and Dozy restarts to apply them.

`min_age = "3d"` makes an image wait before Dozy applies it by itself. A version written in the compose
file is never changed; a newer one is reported. Stopping Dozy waits for a recreation in progress, and an
interrupted one is finished or undone at the next start. `/healthz` answers 503 once observation stops.

## Summarizer (`brain.toml`)

| `backend` | Needs |
|---|---|
| `none` (default) | nothing: verdicts and alerts only |
| `openai` | any OpenAI-compatible API (LocalAI, llama.cpp, Ollama, Groq, …); no tools are ever sent |
| `opencode` | the `opencode` CLI; it runs with every permission denied, checked once per version |

`dozy test-brain` sends booby-trapped sample notes and shows what comes back.

## Verdicts

| Verdict | Meaning |
|---|---|
| healthy | a healthcheck or a probe succeeded over the whole window |
| stable, untested | nothing wrong seen, nothing proves it works |
| failed | exit, restart loop, out of memory, unhealthy, dead probe |
| stopped | someone asked for the stop |

## Tests

```sh
cargo test
cargo build && bun tests/e2e.ts      # injected failures: every one must be caught
bun tests/update.ts                  # apply, wait, roll back, webhooks, on a throwaway registry
```

The end-to-end test starts containers that crash on purpose; other monitoring tools on the same
host will see them.

The web page and messages are in French. Bundled font: IBM Plex Sans (SIL OFL 1.1).
