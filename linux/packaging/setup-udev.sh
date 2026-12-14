#!/usr/bin/env bash
# One-time setup script for PadRelay udev rules and uinput module loading.
# Run once with sudo so PadRelay itself never needs root at runtime.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
RULE_SRC="${SCRIPT_DIR}/60-padrelay.rules"
MOD_SRC="${SCRIPT_DIR}/padrelay-uinput.conf"
RULE_DST="/etc/udev/rules.d/60-padrelay.rules"
MOD_DST="/etc/modules-load.d/padrelay-uinput.conf"

if [[ "${EUID}" -ne 0 ]]; then
    echo "Please run this one-time setup with sudo:" >&2
    echo "  sudo $0 $*" >&2
    exit 1
fi

if [[ "${1:-}" == "--uninstall" ]]; then
    rm -f "${RULE_DST}" "${MOD_DST}"
    udevadm control --reload-rules
    udevadm trigger --subsystem-match=hidraw --subsystem-match=misc || true
    echo "Removed PadRelay udev rules and uinput module config."
    exit 0
fi

if [[ ! -f "${RULE_SRC}" || ! -f "${MOD_SRC}" ]]; then
    echo "Expected ${RULE_SRC} and ${MOD_SRC} alongside this script." >&2
    exit 1
fi

install -D -m 0644 "${RULE_SRC}" "${RULE_DST}"
install -D -m 0644 "${MOD_SRC}" "${MOD_DST}"

if command -v modprobe >/dev/null 2>&1; then
    modprobe uinput || true
fi

udevadm control --reload-rules
udevadm trigger --subsystem-match=hidraw --subsystem-match=misc || true

echo "Installed:"
echo "  ${RULE_DST}"
echo "  ${MOD_DST}"
echo ""
echo "Permissions are configured. You can now run 'padrelay' as your normal user (no root)."
echo "If your controller was already plugged in, unplug and reconnect it once, then run:"
echo "  padrelay doctor"
