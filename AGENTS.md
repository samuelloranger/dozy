# AGENTS.md

Dozy is a single Rust binary that watches Docker Compose services, scores image updates,
applies the safe ones and verifies them afterwards. The Svelte 5 web app is built and
embedded into the binary; state lives in SQLite. Linux only: it drives the host's `docker`
and `docker compose` CLI through argument arrays.

## Contracts

Read these before changing behavior, and update the matching doc with the change:

- `README.md` — current user-facing behavior and install steps.
- `docs/how-it-works.md` — observation, risk scoring, lanes, verification, rollback, defer.
- `docs/security.md` — trust model, public routes, secrets, the caged summarizer.
- `docs/configuration.md` — what stays in `dozy.toml`, what lives in the DB, env overrides.
- `docs/specs/2026-12-22-dozy-design.md` — original design, kept as project history; the
  README and guide docs describe current behavior.
- `docs/releasing.md` — release asset expectations and the `DOZY_VERSION` contract.

## Commands

Build needs Rust (2024 edition), Bun, Docker Engine + Compose plugin. `build.rs` runs
`bun install --frozen-lockfile` and `bun run build` inside `web/` on every `cargo build`,
so the binary embeds the fresh UI.

```sh
cargo build                 # debug binary at target/debug/dozy
cargo test --locked         # Rust unit tests (inline #[cfg(test)] modules)
cargo clippy --locked --all-targets -- -D warnings   # CI gate; keep it warning-free
bun test web/src            # frontend tests (dictionaries, pure helpers)
cargo build && bun tests/settings.ts   # settings API against the real binary, plain SQLite
cargo build && bun tests/ui.ts         # headless Chromium smoke test, seeded SQLite (DOZY_CHROME to override Chrome)
cargo build && bun tests/e2e.ts        # real failure scenarios on a throwaway compose project
bun tests/update.ts                    # apply/rollback/webhook/restart flows, local registry on :5055
bun run docs:build                     # VitePress docs site
```

- `tests/e2e.ts` and `tests/update.ts` build local images, start containers that
  intentionally fail, and bind local ports (7438/7439, registry 5055). Run them on a test
  host dedicated to those throwaway containers.
- CI (`.github/workflows/ci.yml`) pins Rust 1.101.0 with clippy and runs: `bun test web/src`,
  `cargo clippy --locked --all-targets -- -D warnings`, `cargo test --locked`,
  `cargo build --locked`, `bun tests/settings.ts`, `bun tests/update.ts`. Keep all six green.
- Web tests live next to the code as `*.test.js`; Rust tests live in the module they cover.

## Layout

- `src/main.rs`, `commands.rs`, `app.rs` — CLI (clap), shared `App` state and signals.
- `src/observe/`, `src/policy.rs`, `src/update/` — observation, lanes/guards, apply,
  backup, bump, deploy, rollback, defer.
- `src/risk.rs`, `src/notes.rs`, `src/sources.rs`, `src/enrich.rs`, `src/brain/` —
  release notes, deterministic risk score, optional summarizer (openai/opencode/none).
- `src/planner.rs`, `src/update/planner.rs`, `src/web/planner.rs` — deterministic batch
  planner and its approved-window execution.
- `src/verify.rs` — post-update verification window and verdict.
- `src/store/` — SQLite schema and queries (`mod.rs` holds `SCHEMA` and open-time column
  upgrades); `src/store/decisions.rs` is the audit journal.
- `src/web/` — axum routes and JSON API; `src/web/security.rs` owns auth, CSRF and headers.
- `src/config/` — TOML bootstrap, DB overlay, `DOZY_*` env overrides, encrypted secrets.
- `src/notify.rs`, `src/push.rs`, `src/i18n.rs` — ntfy, Web Push, backend en/fr strings.
- `web/src/` — Svelte 5 (runes) views in `views/`, components in `lib/` (including
  `Planner.svelte`), shareable JS helpers with tests, locales in
  `lib/locales/{app,views}.{en,fr}.json`.
- `assets/` — `style.css` (all styling), service worker, icons, fonts.
- `build.rs` + `src/web/assets.rs` — build the SPA into `OUT_DIR/ui` and embed it.
- `tests/` — Bun end-to-end suites; `docs/` — VitePress site plus maintainer material
  excluded from the site (`releasing.md`, `specs/**`, `screenshots/**` per
  `docs/.vitepress/config.mts`).

## Invariants

- **Score notes deterministically** with quoted findings (`src/risk.rs`), and treat missing
  notes as `unknown`. Bump `RULES_VERSION` when rules change so cached readings are redone.
  Give the summarizer the job of raising risk or adding an explained hold; update
  authorization stays with the deterministic rules and the owner. Run the summarizer
  without tools.
- **Keep batch plans deterministic proposals** (`src/planner.rs`): order safe waiting
  updates by Compose dependency, name what was left out, and run approved steps through the
  same apply path and guards. Keep the summarizer out of ordering and admission.
- **Derive verification from evidence only** (`src/verify.rs`): container state, health,
  restarts, probe, log-error spike. Keep the summarizer out of verdicts; a degraded or
  failed verdict recommends rollback. Keep auto-rollback opt-in per service and stateless.
- **Keep every guard holding on every path** (CLI, web, scheduled runs, force): major
  versions, risk at/above threshold, unknown risk with data, immature images, stateful
  service without a fresh backup (or without a summarizer answer when configured), skipped
  version, active snooze and service pin. Journal any override with the reason and the
  guards overridden.
- **Keep secrets at their source.** Read tokens from env, file, env-file or command; store
  rotated tokens encrypted at rest (AES-256-GCM, `secrets/master.key` mode 0600) and return
  only redacted values from the API; store webhook tokens as SHA-256 digests only. Have the
  settings page edit structured data per item while `backup_command` and opencode paths
  stay file-owned, and keep a secret bound to its address.
- **Fail closed on auth.** Allow a non-loopback listen only with both `auth_header` and
  `proxy_secret` (compared by digest); require the per-process CSRF token on mutations; keep
  pages and `/api/*` behind login. Expose by design only `/healthz`, the PWA install
  endpoints (`/manifest.webmanifest`, `/sw.js`, `/apple-touch-icon.png`, `/assets/icons/*`,
  `/assets/owl.svg`) and `/api/webhooks/trigger/<name>` (token in `X-Dozy-Token`,
  rate-limited, generic 404).
- **Invoke Docker through argument arrays** (`tokio::process::Command`). Keep Compose edits
  surgical: change only the `image:` value, validate the project before starting, and
  restore the file byte-for-byte on error.
- **Write before announcing.** Write status changes to SQLite first, then call
  `Store::changed()` to wake SSE streams. Add schema columns as idempotent `ALTER TABLE`
  statements in `Store::open`, where the schema lives.
- **Provide both languages everywhere.** Backend strings live in `src/i18n.rs` (`strings!`
  macro, an EN/FR pair per field, checked by the parity test). Add frontend keys to all four
  locale JSON files with matching `{placeholders}` (`web/src/lib/i18n.test.js` checks keys
  and every `t()` call). Keep internal reason codes stored in SQLite as stable English and
  translate only display text.
- **Keep all styling in `assets/style.css`.** `web/vite.config.js` builds components
  without component CSS; write styles in the shared sheet. Keep the service worker cache
  limited to the app shell by skipping `/api/*`, `/healthz` and `/sw.js`.
- **Stamp the version from `DOZY_VERSION`** at release build time (`src/version.rs`).
  Self-update downloads the raw binary, verifies it against `checksums.txt`, requires a
  `--version` match before replacing, keeps `dozy.prev`, and rolls back when `/healthz`
  stays silent.

## Conventions

- Commits: Conventional Commits with a scope, as in history — `feat(verify): …`,
  `fix(risk): …`, `docs: …`, `ci: …`. Work lands on a feature branch and a PR against
  `main`; releases are tags `vX.Y.Z` on `main` (see `docs/releasing.md`).
- Make the smallest complete change; reuse what exists and finish every caller, test and
  fixture it breaks. Add a small test for new non-trivial logic (branch, loop, parser,
  money/security path).
- Mark a deliberate limit with a `shortcut: <the limit>, <when to upgrade>` comment (see
  `src/registry.rs`, `src/notes.rs`, `src/verify.rs`). When you touch code carrying a
  `hack`/`FIXME`/`TODO` excuse, fix it or file an issue/board task naming the file, the hack
  and the proper fix.
- Write prose and comments in plain, direct English (`docs/specs/phase0-results.md` is the
  one legacy French file). Address the French UI owner informally ("tu").
- Serve the VitePress docs site under `/dozy/` in production; use `DOCS_BASE=/` only for
  root preview. `bun run docs:build` copies `install.sh` into `docs/public/` first.
- Run git operations inside this repo directory; `~/sites` is a workspace container.