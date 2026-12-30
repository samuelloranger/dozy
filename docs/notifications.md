# Notifications

Dozy notifies through two channels, in the configured `language`:

- **ntfy** — configure `[ntfy]` with `url` and `topic`. Keep the access token out of the
  TOML: use `token_env`, `token_file`, `env_file` + `env_key`, or `token_command` (see
  [Configuration](/configuration#secrets)).
- **Web Push** — installed devices receive push without ntfy. VAPID keys are generated once
  and stored in Dozy's database. On iPhone and iPad with iOS 16.4 or later, install Dozy
  from Safari with **Share → Add to Home Screen** first, then enable notifications in the
  app. A test push is available in Settings.

## What gets sent

- The **daily digest** at `digest_at` (07:30 by default): updates applied, waiting, held,
  failures, and new versions. Waiting lines carry the risk summary (level, score and main
  reason; unknown is said as unknown) and are ordered riskiest first. `dozy digest` shows
  it, `dozy digest --send` publishes it now.
- **Update and deploy results**: failures, incomplete backups, and deploy outcomes.
- **Verification verdicts**: a degraded post-update verification alerts with the reason
  and a rollback recommendation; a failed one rides the failure alert with the same
  recommendation. The click lands on the update, one more click rolls back. Healthy
  verifications do not alert — they are marked Verified in History.
- **Self-update notices** when [self-update checking](/self-update) is on: a newer Dozy
  exists — notification only, installing waits for your approval.

Set `public_url` so notifications link back to your Dozy page.

## Heartbeat

`heartbeat_url` is pinged after each successful observation cycle. Point it at an external
monitor (for example an Uptime Kuma push monitor) so you are alerted when Dozy itself stops
reporting.
