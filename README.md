# Dozy

Dozes, with one eye open: it watches your Docker Compose services, notices when an image changes,
summarizes what is new and gives a verdict after watching for 24 hours.

**Phase 1: observer only.** Dozy reads Docker and never changes anything.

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
cargo build && bun tests/e2e.ts   # throwaway compose project with injected failures
```

The end-to-end test starts containers that crash on purpose; other monitoring tools on the same
host will see them.

The web page and messages are in French. Bundled font: IBM Plex Sans (SIL OFL 1.1).
