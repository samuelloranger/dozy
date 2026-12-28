#!/bin/sh
# Install Dozy from its GitHub releases:  curl -fsSL https://samlo.cloud/dozy/install.sh | sh
# DOZY_VERSION pins a release (v0.2.0), DOZY_INSTALL_DIR picks the directory,
# GITHUB_TOKEN is only needed while the repository is private.
set -eu

repo="samuelloranger/dozy"
install_dir="${DOZY_INSTALL_DIR:-$HOME/.local/bin}"

case "$(uname -s)" in
  Linux) ;;
  *) echo "dozy: Linux only (Dozy drives the host's Docker CLI)" >&2; exit 1 ;;
esac
case "$(uname -m)" in
  x86_64|amd64) arch="amd64" ;;
  aarch64|arm64) arch="arm64" ;;
  *) echo "dozy: unsupported architecture $(uname -m)" >&2; exit 1 ;;
esac

auth=""
[ -n "${GITHUB_TOKEN:-}" ] && auth="Authorization: Bearer $GITHUB_TOKEN"
api() { curl -fsSL ${auth:+-H "$auth"} -H "Accept: application/vnd.github+json" "$1"; }

tmp="$(mktemp -d)"
trap 'rm -rf "$tmp"' EXIT

# The release JSON, pinned or latest; asset ids are needed for private downloads.
if [ -n "${DOZY_VERSION:-}" ]; then
  api "https://api.github.com/repos/$repo/releases/tags/$DOZY_VERSION" > "$tmp/release.json"
else
  api "https://api.github.com/repos/$repo/releases/latest" > "$tmp/release.json"
fi
tag="$(sed -n 's/.*"tag_name": *"\([^"]*\)".*/\1/p' "$tmp/release.json" | head -n 1)"
[ -n "$tag" ] || { echo "dozy: no release found" >&2; exit 1; }

# Prints the asset id of $1 from the release JSON (id precedes name in each asset).
asset_id() {
  awk -v want="$1" '
    match($0, /"id": *[0-9]+/) { id = substr($0, RSTART, RLENGTH); sub(/[^0-9]*/, "", id) }
    /"name":/ { name = $0; sub(/.*"name": *"/, "", name); sub(/".*/, "", name);
                if (name == want) { print id; exit } }
  ' "$tmp/release.json"
}

download() { # $1 = asset name, $2 = destination
  if [ -n "${GITHUB_TOKEN:-}" ]; then
    id="$(asset_id "$1")"
    [ -n "$id" ] || { echo "dozy: release $tag has no $1" >&2; exit 1; }
    curl -fsSL -H "$auth" -H "Accept: application/octet-stream" \
      "https://api.github.com/repos/$repo/releases/assets/$id" -o "$2"
  else
    curl -fsSL "https://github.com/$repo/releases/download/$tag/$1" -o "$2"
  fi
}

tarball="dozy_linux_$arch.tar.gz"
echo "dozy: downloading $tag ($tarball)"
download "$tarball" "$tmp/$tarball"
download "checksums.txt" "$tmp/checksums.txt"

expected="$(awk -v f="$tarball" '$2 == f || $2 == "*" f { print $1 }' "$tmp/checksums.txt")"
if [ -z "$expected" ]; then
  echo "dozy: checksums.txt does not list $tarball; refusing" >&2; exit 1
fi
if command -v sha256sum >/dev/null 2>&1; then
  actual="$(sha256sum "$tmp/$tarball" | awk '{ print $1 }')"
else
  actual="$(shasum -a 256 "$tmp/$tarball" | awk '{ print $1 }')"
fi
[ "$actual" = "$expected" ] || { echo "dozy: checksum mismatch for $tarball; refusing" >&2; exit 1; }

tar -xzf "$tmp/$tarball" -C "$tmp"
mkdir -p "$install_dir"
install -m 0755 "$tmp/dozy" "$install_dir/dozy"
echo "dozy: installed $tag to $install_dir/dozy"

case ":$PATH:" in
  *":$install_dir:"*) ;;
  *) echo "dozy: $install_dir is not on your PATH; add it to your shell profile" ;;
esac

cat <<EOF

Next steps:
  mkdir -p ~/.config/dozy
  curl -fsSL https://raw.githubusercontent.com/samuelloranger/dozy/main/examples/dozy.toml -o ~/.config/dozy/dozy.toml
  curl -fsSL https://raw.githubusercontent.com/samuelloranger/dozy/main/examples/brain.toml -o ~/.config/dozy/brain.toml
  # edit ~/.config/dozy/dozy.toml, set stacks_dir, then:
  dozy install service
EOF
