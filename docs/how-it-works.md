# How it works

Dozy runs on the Docker host as a single binary (systemd user service, no container, no
mounted Docker socket — it drives the host's `docker` and `docker compose` CLI). It watches
Compose projects whose working directory is under `stacks_dir`, skipping one-off containers.
A service can opt out with the label `dozy.update=false` (Arcane's
`com.getarcaneapp.arcane.updater=false` is honored too).

## Observation

Every `interval` (30 seconds by default) Dozy records each watched service: Docker state,
healthcheck status, restart count, OOM kills, and — if a `probe` URL is configured for the
service — whether that HTTP endpoint answers. A hard failure is recognized immediately:
restart loop (3+ restarts), unhealthy healthcheck, OOM, exited on its own, never started, or
3 probe failures in a row. One-shot jobs that exit with code 0 are not failures.

## Finding updates

At `update_at` (unset = observation-only, nothing is pulled or applied), Dozy pulls new
images, records what changed, and gathers release notes — from the image's OCI labels, or
from the per-service `notes = "github:owner/repo"` override.

## Risk score

The notes are scored deterministically, summarizer or not: 0–100 with a level
(low / medium / high / **unknown**) and named reasons, each quoting the line that fired —
breaking changes, database migrations, configuration changes, removals, deprecations,
security fixes, new permissions, bugfix-only or feature releases (English and French notes;
"no breaking changes" does not fire). A bugfix-only patch is low; an image rebuild of the
same application version is low and says so; **no notes is unknown, never low**.

An optional [summarizer](/configuration#summarizer-optional) reads the same notes and can
only refine the score upward: its high-risk opinion or an exact breaking quote raises it,
a calm opinion never lowers the rules' verdict. It runs without tools and can only hold an
update back, never authorize one. The same image digest re-checked reuses the stored
analysis and summary instead of asking again. The update page explains the score; the home
page, update tables and daily digest carry a badge/summary (riskiest first, unknown named
as unknown).

## Lanes

Each service is in one lane (`default_lane`, overridable per service):

| Lane | Behavior |
| --- | --- |
| `auto` | Apply on schedule, then watch. |
| `ask` (default) | Record the update and wait for your approval in the page or CLI. |
| `never` | Never touch it. |

Even in the `auto` lane, an update is held for review when:

- it is a **major version** bump (`1.4.2 → 2.0.0`),
- the summarizer rates the release notes **high risk** (breaking changes),
- the notes **risk score** is at or above `risk_threshold` (60 by default, in Settings),
- the risk is **unknown** and `unknown_risk` says to wait (default: only for services
  with data; `ask` always waits, `never` never holds for this alone),
- the service is **stateful** (a `backup` prefix is declared) and no fresh dump exists,
- the service is stateful and the summarizer is configured but **did not answer**,
- the image is **immature**: seen for less than `min_age`.

Held updates can be applied directly from the page (the hold is cleared and journaled),
held aside, or re-proposed
(`dozy apply|hold|release <id>` on the CLI).

## Deferring on purpose: skip, snooze, pin

Three dated, reversible ways to say "not now", each journaled with an optional reason —
reversals included:

- **Skip this version** refuses that exact image permanently: it is never proposed again,
  while a newer version is proposed normally. Undo it any time from the update's page or the
  **Skipped** tab of Updates, which keeps skipped versions past the usual week.
- **Snooze** is the default defer action, replacing the indefinite hold on the page: 1, 7 or
  30 days, then the update reappears on its own (journaled as Dozy's decision). Checking
  meanwhile does not resurrect it early, a newer version is still proposed normally, and you
  can propose it again early from its page. The indefinite hold remains available through
  the API and CLI (`dozy hold|release <id>`).
- **Pin** holds a whole service at its current version until a date, from the service page
  next to its lane. The expiry is mandatory and at most **90 days** out, enforced by the
  server — a pin is not a disguised `never` lane, and expiring never changes the lane.
  While pinned, nothing is proposed or applied for the service: approvals, force, webhook
  deploys and manual tag bumps are refused. Rolling back and restarting stay possible. Pinned services carry a
  badge in Services, you are reminded within a week of expiry (notification, daily digest
  and the home page), and unpinning is one tap on the service page.

A skipped or snoozed update offers no apply until it is proposed again, so the hard stops
below keep their meaning. The summarizer has no part in any of this: it can still only hold
an update back.

Applying while a guard above is crossed is a **force apply**: the dialog names each guard
being overridden (major bump, breaking changes, risk score, unknown risk, missing summary, min-age remaining), takes
an optional reason, and asks you to type the service name when two or more guards are
crossed. The server recomputes the guards — the page never declares them — and the decision
is journaled with them. Two guards are never overridden: a stateful service still needs a
fresh backup first ("back up, then force apply"), and the `never` lane offers no apply at all.

## Backups before stateful updates

Declaring `backup = "prefix_"` for a service makes it stateful. With `backup_dir` set, Dozy
only applies when a dump matching the prefix is younger than `backup_max_age` (24 hours by
default). With `backup_command` configured, the page offers "back up, then apply". Have the
backup job give a dump its final name only once complete: a recent file counts even if the
command then fails.

## Smart planner

With several updates waiting, Home proposes a **batch**: the safe ones grouped as one
operation, ordered by Compose `depends_on` so a database runs before the app that uses
it. Major bumps, high or unknown risk, stateful services, pinned services, the `never`
lane, snoozed, kept-on-hold or already-scheduled updates and anything crossing another guard stay
out, each with its reason named; a service whose waiting dependency was left out waits
too. The plan shows the order, what restarts with each step, whether a backup is
needed, and the version each step can roll back to, before anything runs.

The **maintenance window** is suggested from when you actually apply updates, minus
the hours you snooze them away; a preferred window can be set in Settings → Updates,
and either way you can edit it on Home for each batch. Approving for the window
journals one decision per update; when the window arrives each step is revalidated
against a fresh plan and dropped (journaled) if it is no longer proposed — if every
step is dropped, that outcome is kept on Home and notified instead of vanishing.
Applying now starts the batch in the background: the page polls for progress and
the outcome, so closing or refreshing it cannot cancel the batch halfway. Applying
now or at the window runs the ordinary apply path step by step — same approvals,
same hard stops (auth, fresh backup, `never` lane, pin) — and a failed step stops
the batch, leaves the rest unrun, and offers rollback for what landed. The outcome
(success, failure, dropped steps) stays on Home until you dismiss it. The planner
is deterministic and works with no AI connected; the summarizer is never consulted
to admit or reorder a step. Turn it off, cap the batch size, or set the preferred
window in Settings → Updates.

## Post-update verification

Right after an apply, Dozy runs a short **verification window** (`verification_window`,
`10m` by default, in Settings → Updates — not in `.env`). The verdict is deterministic and
works with no AI connected; the summarizer cannot soften or hide it:

- **Healthy** — running at the end of the window, no restart, healthcheck/probe answering
  when configured, no error spike in the recent logs. Marked **Verified** in History.
- **Degraded** — a concrete signal: it restarted, the healthcheck is still starting, the
  probe never answered, or error lines in the recent logs reached
  `verification_log_errors` (10 by default).
- **Failed** — a hard failure inside the window (restart loop, unhealthy healthcheck, OOM,
  exited on its own, never started, probe failing). A crash-looping service is marked
  failed inside the window, with log evidence on the update page.

Which checks run (container health, restart count, HTTP probe, log errors) is set in
Settings; turning one off only removes its degraded signal — hard failures always fail.
The verdict, its reason, its evidence and the log-error count are stored on the update
and journaled in the decisions audit. Updates already under watch and more than ten
minutes old when Dozy is upgraded to this version are not judged after the fact.

On **degraded** or **failed**, rollback is recommended on the home page and in the
notification (ntfy / Web Push), with the reason; one click — after a confirmation naming
the service and the version restored, with an optional journaled reason — executes it
from the home card or the update page.

**Automatic rollback is opt-in per service** (Settings → Updates, off by default for
every service), under the global `auto_rollback` master switch. Only a hard failure, a
restart or a container that stopped by itself triggers it: a log-error spike, a slow
healthcheck or a missed probe only recommend, and a stop or pause you asked for never
triggers it. Even opted in, it only covers a stateless service, never the `never` lane
or an ignored service, only an update Dozy applied itself, and only inside the
verification window. Stateful services never roll back automatically. Auth, the
fresh-backup hard stop and the never lane are untouched by verification.

## Verdict and rollback

After applying, Dozy also watches the service through `checkpoints` — `10m`, `1h`, `6h`,
`23h` by default. A service still under watch is skipped by the daily run. The final
verdict is never "healthy" without proof:

- **Ok** — watched the whole window, and the healthcheck is healthy or the probe succeeded.
- **Untested** — nothing wrong was seen, but nothing proves it works either.
- **Failed** — a hard failure was observed.
- **Stopped** — the service is not running at the end.

The previous image is preserved for rollback. Manual rollback is available from the home
card, the update page, or `dozy rollback <id>`; for a tag bump it restores the previous
tag. The reason you give is written to the decisions audit.

## Decisions audit

Every decision is written to a `decisions` table: the update or service, the action, the actor
(you through the page — with your proxy-auth identity when present — the auto lane, the
summarizer when it holds an update back, Dozy's policy, the command line, or a deploy webhook),
the reason, the guards a human overrode, and the time. The trail shows on each update's page
and in the Decisions tab of Updates, filterable by action and text. Settings changes record
field names only, never values. Entries are kept for a year, then pruned. Backup freshness and
the never lane are hard stops: they can never appear as overridden guards.

## Tag bumps and deploys

The web app can bump a written image tag in a Compose file: Dozy edits only the `image:`
value (preserving style and comments), validates the project with `docker compose config`,
pulls, recreates, and watches through the same update flow. Image values coming from
variables are refused.

[Deployment webhooks](/configuration#deployment-webhooks) pull and start configured services
in order (one-shot migrations run), for CI-driven deploys.
