#!/usr/bin/env bash
# One-time setup script for PadRelay udev rules and uinput module loading.
# Run once with sudo from an extracted portable archive so PadRelay itself never
# needs root at runtime. (The .deb and .rpm packages configure udev automatically.)
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
RULE_SRC="${SCRIPT_DIR}/60-padrelay.rules"
MOD_SRC="${SCRIPT_DIR}/padrelay-uinput.conf"
RULE_DST="/etc/udev/rules.d/60-padrelay.rules"
MOD_DST="/etc/modules-load.d/padrelay-uinput.conf"

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
    cat <<'EOF'
Usage: sudo ./setup-udev.sh [--uninstall]

Installs (or removes) PadRelay udev rules and uinput module-load configuration
so PadRelay can run as a regular non-root user.
EOF
    exit 0
fi

if [[ "${EUID}" -ne 0 ]]; then
    echo "Please run this one-time setup with sudo:" >&2
    echo "  sudo $0 $*" >&2
    exit 1
fi

reload_udev() {
    if command -v udevadm >/dev/null 2>&1; then
        udevadm control --reload-rules >/dev/null 2>&1 || true
        udevadm trigger --subsystem-match=misc --sysname-match=uinput >/dev/null 2>&1 || true
        udevadm trigger --subsystem-match=hidraw >/dev/null 2>&1 || true
    fi
}

if [[ "${1:-}" == "--uninstall" ]]; then
    rm -f "${RULE_DST}" "${MOD_DST}"
    reload_udev
    echo "Removed PadRelay udev rules and uinput module config."
    exit 0
fi

if [[ ! -f "${RULE_SRC}" || -L "${RULE_SRC}" || ! -f "${MOD_SRC}" || -L "${MOD_SRC}" ]]; then
    echo "Expected regular files ${RULE_SRC} and ${MOD_SRC} alongside this script." >&2
    exit 1
fi

install -D -o root -g root -m 0644 "${RULE_SRC}" "${RULE_DST}"
install -D -o root -g root -m 0644 "${MOD_SRC}" "${MOD_DST}"

if command -v modprobe >/dev/null 2>&1; then
    modprobe uinput >/dev/null 2>&1 || true
fi

reload_udev

echo "Installed:"
echo "  ${RULE_DST}"
echo "  ${MOD_DST}"
echo ""
echo "Permissions are configured. You can now run PadRelay as your normal user (no root)."
echo "If your controller was already plugged in, unplug and reconnect it once, then run:"
echo "  padrelay doctor"
