#!/usr/bin/env bash
# Installs the Dioxus CLI (dx) releases are built with into ~/.cargo/bin.
#
# dx runs every build that ends in a release, so the binary is pinned by hash:
# a release asset replaced later, or one from elsewhere, is refused.
#
# To raise it: set VERSION to the dioxus version in Cargo.lock, and take each
# hash from the release's assets, checked against a download of your own:
#   gh api repos/DioxusLabs/dioxus/releases/tags/v<version> \
#     --jq '.assets[] | select(.name | startswith("dx-")) | [.digest, .name] | @tsv'
# linux-bundle.yml builds the same version from source: raise DX_VERSION there.
set -euo pipefail

VERSION=0.7.10

case "$(uname -s)-$(uname -m)" in
  Linux-x86_64)
    asset=dx-x86_64-unknown-linux-gnu.tar.gz
    hash=4363e4ed2a3f1eb7f4d38d2d59aed59ce43271c44c16b425e92c89a64761fbe7
    ;;
  Darwin-arm64)
    asset=dx-aarch64-apple-darwin.tar.gz
    hash=342c92bc33dca60dadd725ed5e249923f049ae2e1e50b7477f4968d56695b425
    ;;
  MINGW*-x86_64 | MSYS*-x86_64)
    asset=dx-x86_64-pc-windows-msvc.zip
    hash=45eb4f87b7f86fdba8508ee7e0ef1f9e13cf8f2ffcc6a2d5858d0e8ea7dd1531
    ;;
  *)
    echo "::error::No dx is pinned for $(uname -s) $(uname -m)." >&2
    exit 1
    ;;
esac

work="$(mktemp -d)"
trap 'rm -rf "$work"' EXIT
curl --fail --silent --show-error --location --retry 3 \
  --output "$work/$asset" \
  "https://github.com/DioxusLabs/dioxus/releases/download/v$VERSION/$asset"

# macOS has shasum, and sha256sum only in later versions.
if command -v sha256sum >/dev/null 2>&1; then
  got="$(sha256sum "$work/$asset" | cut -d' ' -f1)"
else
  got="$(shasum -a 256 "$work/$asset" | cut -d' ' -f1)"
fi
if [ "$got" != "$hash" ]; then
  echo "::error::$asset has SHA-256 $got, not the pinned $hash." >&2
  exit 1
fi

bin="${CARGO_HOME:-$HOME/.cargo}/bin"
mkdir -p "$bin"
case "$asset" in
  # The runner's Git Bash has no unzip. Windows' own tar reads a zip.
  *.zip) "$(cygpath "$SYSTEMROOT")/System32/tar.exe" -xf "$(cygpath -w "$work/$asset")" -C "$(cygpath -w "$bin")" dx.exe ;;
  *) tar -xzf "$work/$asset" -C "$bin" dx ;;
esac
"$bin/dx" --version
