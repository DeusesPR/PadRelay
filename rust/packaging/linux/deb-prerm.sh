#!/bin/sh
# Stop socket activation before removing the executable. Upgrades can
# keep existing controller leases until the player stops Play.
set -e
if [ "${1:-}" = remove ] && [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
    systemctl disable --now padrelay-next-input.socket >/dev/null 2>&1 || true
fi
exit 0
