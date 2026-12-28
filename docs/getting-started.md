# Getting started

Dozy is an update and deploy guardian for Docker Compose: it watches services, finds new
images, explains what changed, applies updates according to per-service lanes, and verifies
the result stayed healthy. It is not a general Docker dashboard — no stack management, no
interactive terminal, no multi-host.

Linux only (Dozy drives the host's Docker CLI), amd64 or arm64.

## Install

```sh
curl -fsSL https://samlo.cloud/dozy/install.sh | sh
mkdir -p ~/.config/dozy
curl -fsSL https://raw.githubusercontent.com/samuelloranger/dozy/main/examples/dozy.toml -o ~/.config/dozy/dozy.toml
curl -fsSL https://raw.githubusercontent.com/samuelloranger/dozy/main/examples/brain.toml -o ~/.config/dozy/brain.toml
# edit ~/.config/dozy/dozy.toml, set stacks_dir, then:
dozy install service
```

`install.sh` downloads the latest release, verifies its SHA-256 against `checksums.txt`, and
installs to `~/.local/bin` (`DOZY_INSTALL_DIR` to change, `DOZY_VERSION=v0.2.0` to pin).
`dozy install service` writes the systemd user unit itself (backing up a unit it did not
write), enables and restarts it, and health-checks `/healthz`. `dozy uninstall service`
removes only a unit Dozy wrote.

Then edit `~/.config/dozy/dozy.toml` and set `stacks_dir` to the directory containing the
Compose projects Dozy should watch. See [Configuration](/configuration).

## Build from source

With Rust, Bun, Docker Engine, and the Docker Compose plugin installed:

```sh
git clone https://github.com/samuelloranger/dozy.git
cd dozy
cargo build --release
install -Dm755 target/release/dozy ~/.local/bin/dozy
```

## First look

Open the web app (served on `127.0.0.1:7430` by default), or from the terminal:

```sh
dozy status          # watched services and their current state
dozy check           # one observation and summarization cycle
dozy update --check  # find updates and record them without applying
```

Dozy is observation-only until you set `update_at` — nothing is pulled or applied before
then.
