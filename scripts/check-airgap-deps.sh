#!/usr/bin/env bash
# Fail if the airgap app depends on a crate that talks to a network or a bridge.
#
# Its dependency tree differs by system, so each one it is built for is read.
# dioxus brings a websocket and a TLS crate (dioxus-desktop and
# dioxus-devtools, for the page's own loopback socket and hot reload). Those
# may be there only because dioxus asks for them, never because of our code.
set -euo pipefail

cd "$(dirname "$0")/.."

TARGETS='x86_64-pc-windows-msvc x86_64-unknown-linux-gnu aarch64-apple-darwin'

# Whole crate names. No crate of these may be in the tree, whoever wants it.
FORBIDDEN='reqwest|ureq|curl|curl-sys|isahc|surf|attohttpc|minreq|hyper|hyper-util|h2|h3|quinn|quinn-proto'
FORBIDDEN="$FORBIDDEN|tokio-tungstenite|async-tungstenite|tokio-rustls|rustls|tokio-native-tls"
FORBIDDEN="$FORBIDDEN|hickory-resolver|trust-dns-resolver|socket2|libp2p|warp|axum|tiny_http"
FORBIDDEN="$FORBIDDEN|solana-client|solana-rpc-client|solana-pubsub-client"
FORBIDDEN="$FORBIDDEN|interprocess|wallet-rpc|tokens-api|bridge-host|app-online|app-requests"

# Only dioxus, or a crate of this list, may depend on these directly.
ONLY_DIOXUS='tungstenite native-tls openssl'

failed=0

for target in $TARGETS; do
  names="$(cargo tree --locked -p airlock-offline -e normal --target "$target" --prefix none --format '{p}' |
    cut -d' ' -f1 | sort -u)"
  # A tree that could not be read would hold nothing forbidden either.
  if ! grep -qx airlock-offline <<<"$names"; then
    echo "::error::No dependency tree for $target"
    exit 1
  fi

  if found="$(grep -xE "$FORBIDDEN" <<<"$names")"; then
    echo "::error::airlock-offline depends on a network or bridge crate on $target: $(tr '\n' ' ' <<<"$found")"
    failed=1
  fi

  for pkg in $ONLY_DIOXUS; do
    grep -qx "$pkg" <<<"$names" || continue
    # The first line is the package itself; the rest depend on it directly.
    parents="$(cargo tree --locked -p airlock-offline -e normal --target "$target" -i "$pkg" --depth 1 --prefix none --format '{p}' |
      tail -n +2 | cut -d' ' -f1 | sort -u)"
    if others="$(grep -vxE "dioxus(-[a-z-]+)?|${ONLY_DIOXUS// /|}" <<<"$parents")"; then
      echo "::error::$pkg is a dependency of more than dioxus on $target: $(tr '\n' ' ' <<<"$others")"
      failed=1
    fi
  done
done

# Hardware wallets are opened through hw-transport, which is no network code.
# Its scripted fake is for tests: a release must never turn it on.
features="$(cargo tree --locked -p airlock-offline -e features -i hw-transport)"
if grep -F 'hw-transport feature "fake"' <<<"$features"; then
  echo "::error::airlock-offline turns on hw-transport's fake device"
  failed=1
fi

[ "$failed" -eq 0 ] || exit 1
echo "airlock-offline has no network or bridge crate on: $TARGETS"
