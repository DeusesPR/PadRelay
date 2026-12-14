#!/usr/bin/env bash
# Per-user installer for PadRelay for Linux (no root required for this step).
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
BIN_SRC="${SCRIPT_DIR}/bin/padrelay"
BIN_DIR="${HOME}/.local/bin"
SERVICE_SRC="${SCRIPT_DIR}/packaging/padrelay.service"
SERVICE_DIR="${HOME}/.config/systemd/user"

if [[ "${EUID}" -eq 0 ]]; then
    echo "Run install.sh as your regular user (not root)." >&2
    echo "For one-time device permissions, run: sudo ${SCRIPT_DIR}/packaging/setup-udev.sh" >&2
    exit 1
fi

if [[ ! -x "${BIN_SRC}" ]]; then
    echo "Could not find executable ${BIN_SRC}." >&2
    exit 1
fi

mkdir -p "${BIN_DIR}"
install -m 0755 "${BIN_SRC}" "${BIN_DIR}/padrelay"
echo "Installed ${BIN_DIR}/padrelay"

if [[ "${1:-}" == "--with-service" ]]; then
    if [[ ! -f "${SERVICE_SRC}" ]]; then
        echo "Missing ${SERVICE_SRC}" >&2
        exit 1
    fi
    mkdir -p "${SERVICE_DIR}"
    install -m 0644 "${SERVICE_SRC}" "${SERVICE_DIR}/padrelay.service"
    echo "Installed user service ${SERVICE_DIR}/padrelay.service"
    echo "Enable it with:"
    echo "  systemctl --user daemon-reload"
    echo "  systemctl --user enable --now padrelay.service"
fi

echo ""
echo "Next steps:"
echo "  1. One-time device permissions (requires sudo once):"
echo "       sudo ${SCRIPT_DIR}/packaging/setup-udev.sh"
echo "  2. Verify permissions without root:"
echo "       ${BIN_DIR}/padrelay doctor"
echo "  3. Start relaying (or configure remappings):"
echo "       ${BIN_DIR}/padrelay run"
echo "       ${BIN_DIR}/padrelay configure"
