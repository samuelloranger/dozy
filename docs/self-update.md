# Self-update

Dozy applies its own "ask" lane to itself: it can check for a newer Dozy every day and
notify you, but it never installs anything without your approval.

Turn on **Check for a new Dozy every day** in Settings (or `self_update_check = true` in
`dozy.toml`). When a newer release exists, Dozy notifies you — ntfy, Web Push, and a banner
in the page showing current → latest with a link to the release notes — and waits.

Approving in the page, or running `dozy self-update`, downloads the new binary, verifies
its SHA-256 against the release `checksums.txt`, keeps the previous binary as `dozy.prev`,
restarts the service, and rolls the binary back if the new one does not answer `/healthz`.
The CLI checks from the same process after restarting the service itself. The page has
to exit for systemd to start the new binary, so before exiting it spawns a detached
verifier — a transient systemd user unit running `dozy.prev` — that waits for the old
process to go down, then for `/healthz` to answer, and rolls back and restarts the
service when it does not. If that verifier cannot be started, nothing is restarted: the
previous binary is put back and the page says so. Without systemd, the page installs the
binary and asks for a manual restart, which is unverified.

```sh
dozy self-update --check  # only report whether a newer version exists
dozy self-update          # download, verify, replace, restart
```

Re-running the installer also works:

```sh
curl -fsSL https://samlo.cloud/dozy/install.sh | sh
```

The checksum protects against a corrupted transfer; it is not a signature and does not
protect against a compromised release.
