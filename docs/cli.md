# CLI reference

Global option: `--config /path/to/dozy.toml` (or the `DOZY_CONFIG` environment variable).
`brain.toml` is read from the same directory. Default location: `~/.config/dozy/`.
`install`, `uninstall`, `self-update`, and `version` work before any configuration exists.

| Command | What it does |
| --- | --- |
| `dozy serve` | Observe, summarize, notify, and serve the web page. This is what the systemd unit runs. |
| `dozy check` | Run one observation and summarization cycle. |
| `dozy update` | Fetch new images and apply what policy allows. |
| `dozy update --check` | Find updates and record them without applying. |
| `dozy update --dry-run` | Record and apply nothing; show what a run would do. |
| `dozy update <project/service>` | Limit the update run to one service. |
| `dozy apply <id>` | Apply an update that is waiting. |
| `dozy hold <id>` | Keep a waiting update aside. |
| `dozy release <id>` | Propose a held update again. |
| `dozy rollback <id>` | Put the previous image (or tag) back. |
| `dozy status` | Print what is being watched and its current state. |
| `dozy notes <repository> <from> <to>` | Show the release notes Dozy would read between two versions. |
| `dozy test-brain` | Send booby-trapped sample notes to the summarizer and show what comes back. |
| `dozy digest` | Show the daily message; `--send` publishes it. |
| `dozy install service` | Install Dozy as a systemd user service (see [Getting started](/getting-started)). |
| `dozy uninstall service` | Remove the systemd user service Dozy installed. |
| `dozy self-update --check` | Only report whether a newer Dozy release exists. |
| `dozy self-update` | The approval: download, verify, replace, restart, roll back if `/healthz` stays silent. |
| `dozy version` / `dozy --version` | Print the running version. |

Update ids come from `dozy status` and the web app's update history.
