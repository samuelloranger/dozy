# FAQ and troubleshooting

## Dozy does nothing / never applies updates

Dozy is observation-only until `update_at` is set. Add a daily time in `dozy.toml` or in
Settings, and check the service's lane: `ask` waits for approval, `never` is never touched.
An `auto` update can still be held — major version, high-risk notes, a risk score at or
above your threshold, unknown risk (no notes) on a service with data, missing fresh
backup, missing summary for a stateful service, or an image younger than `min_age`. The
update's page in the web app says which reason applies and explains the score. See
[How it works](/how-it-works#lanes).

## A service is not watched

Only Compose projects whose working directory is under `stacks_dir` are watched, one-off
containers are skipped, and a service with `dozy.update=false` (or Arcane's opt-out label)
is excluded. `ignore = true` in `[services."project/service"]` also excludes it.
`dozy status` prints what is being watched.

## Dozy refuses to start on `0.0.0.0:7430`

That is the fail-closed listener rule: a non-loopback `listen` requires both `auth_header`
and `proxy_secret`. See [Security model](/security#authentication-is-delegated-and-fail-closed).

## The page loads but actions fail behind my reverse proxy

Mutating calls need the CSRF token the page was served with, and API routes must stay behind
the proxy's authentication while the PWA install endpoints pass through without a login
redirect. Check that the proxy forwards `X-Dozy-Proxy` with the configured secret and does
not strip the login header. See [Configuration](/configuration#web-app-and-access).

## Web Push does not arrive on iPhone

iOS requires the PWA to be installed first: Safari → **Share → Add to Home Screen**
(iOS 16.4+), then enable notifications inside the installed app. Use the test push in
Settings to verify. ntfy works without any of this.

## A webhook returns 404 or 429

`404` is the generic answer for a wrong or missing token — send it in the `X-Dozy-Token`
header, not in the URL. `429` means the rate limit (10 requests per minute per source
address) is active; wait a minute.

## An update verdict says "Untested"

Nothing went wrong, but nothing proved the service works either: no healthy healthcheck and
no successful probe over the whole watch window. Add a Docker healthcheck or a per-service
`probe` URL to get real verdicts.

## How do I roll back?

From the failed or degraded card on the home page, from the update's page, or
`dozy rollback <id>`. The confirmation names the service and the version restored, and
the optional reason is journaled. The previous image is preserved; for a tag bump the
previous tag is restored.

## What is post-update verification?

For `verification_window` (10 minutes by default, Settings → Updates) after an apply,
Dozy checks container health, restart count, the HTTP probe when configured, and error
lines in the recent logs, then records **healthy**, **degraded** or **failed** with the
evidence on the update page. Degraded or failed recommends a rollback on Home and in
the notification. It is deterministic and works with no AI; the summarizer cannot hide
a failed verification.

A log-error spike, a slow-starting healthcheck or a missed probe only recommends.
Automatic rollback needs the service's explicit opt-in in Settings → Updates (off by
default), the global master switch, a stateless service, and a recommendation inside the
window. Stateful services are always yours to roll back deliberately, with your backup.

## What is the proposed batch on Home?

The smart planner groups the waiting updates that are safe to run together, ordered
by Compose dependencies, and names why the rest were left out (major, risky,
stateful, pinned, `never` lane…). It suggests a maintenance window from when you
usually apply updates. Nothing runs without your approval: apply the batch now
(it runs in the background; Home follows it to the outcome), or approve it for the
window and each step is rechecked before it runs. Updates you kept on hold are
never swept into a batch. A failed step stops the batch and offers rollback; the
outcome stays on Home until you dismiss it. Settings → Updates turns it off, caps its
size, or pins the preferred window.

## Does Dozy need AI?

No. `backend = "none"` is the default and everything works, including the deterministic
risk score from the release notes. The summarizer only adds a written summary and can
raise the score; it can only hold updates back, never authorize them. See
[Configuration](/configuration#summarizer-optional).

## Where is state stored?

In `data_dir` (`~/.local/share/dozy` by default): the update history, verdicts, push
subscriptions, and VAPID keys. Settings changed in the web app are stored in the same
database; only bootstrap (listen address, data directory, proxy auth, backup command)
stays in `dozy.toml`/`brain.toml`.

## How do I uninstall?

`dozy uninstall service` removes the systemd unit Dozy wrote. Then delete the binary
(`~/.local/bin/dozy` by default), `~/.config/dozy/`, and the data directory if you want the
history gone too.
