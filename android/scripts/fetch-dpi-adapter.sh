#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
mkdir -p app/libs
dst=app/libs/hev-socks5-tunnel.aar
hash=1bbdf035cf1185bcff63a3c8396b4949cff8cf385023d3f4d16dff786902ad34
if [ -f "$dst" ] && printf '%s  %s\n' "$hash" "$dst" | sha256sum -c -; then exit 0; fi
tmp="$(mktemp app/libs/hev.XXXXXX)"
trap 'rm -f "$tmp"' EXIT
curl -fL --retry 3 'https://github.com/heiher/hev-socks5-tunnel/releases/download/2.21.0/hev-socks5-tunnel.aar' -o "$tmp"
printf '%s  %s\n' "$hash" "$tmp" | sha256sum -c -
mv "$tmp" "$dst"
