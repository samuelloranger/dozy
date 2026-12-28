# Releasing Dozy

`install.sh` and `dozy self-update` expect each GitHub release to carry, for
`amd64` and `arm64`:

- `dozy_linux_<arch>.tar.gz` containing a single `dozy` binary (what `install.sh` unpacks),
- `dozy_linux_<arch>` — the same binary, raw (what `dozy self-update` downloads; no archive
  unpacking in the binary, so no extra dependency),
- `checksums.txt` with the SHA-256 of every asset above.

The binary must report the tag: the workflow injects `DOZY_VERSION` (tag without `v`) at
build time, and self-update refuses a staged binary whose `--version` disagrees.

The docs site is served under `samlo.cloud/dozy/`, so `docs/.vitepress/config.mts`
defaults its base to `/dozy/`; production needs no `DOCS_BASE`. Set `DOCS_BASE=/` only
to preview the site at a domain root.

## Release workflow

Copy this to `.github/workflows/release.yml` (it lives here because the Muse GitHub App
cannot push workflow files). Tagging `vX.Y.Z` publishes the release.

```yaml
name: release

on:
  push:
    tags: ["v*"]

permissions:
  contents: write

jobs:
  build:
    strategy:
      matrix:
        include:
          - arch: amd64
            target: x86_64-unknown-linux-musl
            runner: ubuntu-latest
          - arch: arm64
            target: aarch64-unknown-linux-musl
            runner: ubuntu-24.04-arm
    runs-on: ${{ matrix.runner }}
    steps:
      - uses: actions/checkout@v4
      - uses: dtolnay/rust-toolchain@stable
        with:
          targets: ${{ matrix.target }}
      - uses: oven-sh/setup-bun@v2
        with:
          bun-version: 1.4.5
      - name: Install musl tools
        run: sudo apt-get update && sudo apt-get install -y musl-tools
      - name: Build
        env:
          DOZY_VERSION: ${{ github.ref_name }}
        run: |
          export DOZY_VERSION="${DOZY_VERSION#v}"
          cargo build --release --locked --target ${{ matrix.target }}
      - name: Package
        run: |
          bin="target/${{ matrix.target }}/release/dozy"
          "$bin" --version
          cp "$bin" "dozy_linux_${{ matrix.arch }}"
          tar -czf "dozy_linux_${{ matrix.arch }}.tar.gz" -C "$(dirname "$bin")" dozy
          sha256sum "dozy_linux_${{ matrix.arch }}" "dozy_linux_${{ matrix.arch }}.tar.gz" \
            > "checksums-${{ matrix.arch }}.txt"
      - uses: actions/upload-artifact@v4
        with:
          name: dozy-${{ matrix.arch }}
          path: |
            dozy_linux_${{ matrix.arch }}
            dozy_linux_${{ matrix.arch }}.tar.gz
            checksums-${{ matrix.arch }}.txt

  publish:
    needs: build
    runs-on: ubuntu-latest
    steps:
      - uses: actions/download-artifact@v4
        with:
          merge-multiple: true
      - name: Merge checksums
        run: cat checksums-amd64.txt checksums-arm64.txt > checksums.txt
      - uses: softprops/action-gh-release@v2
        with:
          files: |
            dozy_linux_amd64
            dozy_linux_amd64.tar.gz
            dozy_linux_arm64
            dozy_linux_arm64.tar.gz
            checksums.txt
          generate_release_notes: true
```

Notes:

- musl targets keep the binary static (rusqlite is bundled, reqwest uses rustls): no glibc
  version floor on the host. If the arm64 runner is unavailable, cross-compile with
  `cargo-zigbuild` on `ubuntu-latest` instead.
- `build.rs` runs Bun for the Svelte front end, hence the Bun step before `cargo build`.
- Checksums protect against a corrupted download, not a compromised release; there is no
  signing yet, same posture as Glim.
- First release after this lands: tag `v0.2.0` (i18n + install/self-update since `0.1.0`).
  While the repository is private, `install.sh` needs `GITHUB_TOKEN` and self-update uses
  the configured `[github]` token or `GITHUB_TOKEN`.
