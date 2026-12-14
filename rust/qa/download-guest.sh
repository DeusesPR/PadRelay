#!/usr/bin/env bash
# apt's _apt sandbox cannot traverse /root to write a private WSL cache.
# Let the sandbox keep the download step, then stage the verified .debs.
set -euo pipefail
if (( EUID != 0 )); then
    exec apt-get download "$@"
fi
staging=$(mktemp -d /tmp/padrelay-guest.XXXXXXXX)
trap 'rm -rf -- "$staging"' EXIT
chown _apt "$staging"
(cd "$staging" && apt-get download "$@")
for deb in "$staging"/*.deb; do
    [[ -f $deb && ! -L $deb ]]
    cp -- "$deb" .
done
