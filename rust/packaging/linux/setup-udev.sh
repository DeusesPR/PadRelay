#!/usr/bin/env bash
# One-time udev setup for the PadRelay Next preview.
# Writes only PadRelay Next's rule and module-load files.
# Run as root for a real install. Use --prefix for an isolated staging directory.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
RULE_NAME="60-padrelay-next.rules"
MOD_NAME="padrelay-next-uinput.conf"
RULE_SRC="${SCRIPT_DIR}/${RULE_NAME}"
MOD_SRC="${SCRIPT_DIR}/${MOD_NAME}"

PREFIX=""
ACTION="install"

usage() {
    cat <<'EOF'
Usage: setup-udev.sh [--prefix DIR] [--uninstall]

Installs or removes PadRelay Next udev rules and the uinput module-load file.
A real install needs root and writes:
  /etc/udev/rules.d/60-padrelay-next.rules
  /etc/modules-load.d/padrelay-next-uinput.conf

--prefix DIR  Write under DIR/etc instead, and skip module and udev reloads.
              DIR must be an absolute path other than / or /etc.
--uninstall   Remove those PadRelay Next files.
EOF
}

while [[ $# -gt 0 ]]; do
    case "$1" in
        -h|--help)
            usage
            exit 0
            ;;
        --uninstall)
            ACTION="uninstall"
            ;;
        --prefix)
            shift
            PREFIX="${1:-}"
            if [[ -z "${PREFIX}" ]]; then
                echo "Missing directory after --prefix." >&2
                exit 1
            fi
            ;;
        *)
            echo "Unknown option: $1" >&2
            usage >&2
            exit 1
            ;;
    esac
    shift
done

if [[ "${RULE_NAME}" != "60-padrelay-next.rules" || "${MOD_NAME}" != "padrelay-next-uinput.conf" ]]; then
    echo "Refusing to use an unexpected PadRelay Next filename." >&2
    exit 1
fi

if [[ -n "${PREFIX}" ]]; then
    case "${PREFIX}" in
        /*) ;;
        *)
            echo "Prefix must be an absolute path." >&2
            exit 1
            ;;
    esac
    PREFIX="$(realpath -m -- "$PREFIX")"
    if [[ "${PREFIX}" == "/" || "${PREFIX}" == "/etc" || "${PREFIX}" == "/usr" ]]; then
        echo "Refusing prefix ${PREFIX}." >&2
        exit 1
    fi
    RULE_DST="${PREFIX}/etc/udev/rules.d/${RULE_NAME}"
    MOD_DST="${PREFIX}/etc/modules-load.d/${MOD_NAME}"
else
    if [[ "${EUID}" -ne 0 ]]; then
        echo "Run this setup as root." >&2
        echo "  ${SCRIPT_DIR}/setup-udev.sh" >&2
        exit 1
    fi
    RULE_DST="/etc/udev/rules.d/${RULE_NAME}"
    MOD_DST="/etc/modules-load.d/${MOD_NAME}"
fi

if [[ ! -f "${RULE_SRC}" || -L "${RULE_SRC}" || ! -f "${MOD_SRC}" || -L "${MOD_SRC}" ]]; then
    echo "Expected regular files ${RULE_SRC} and ${MOD_SRC} beside this script." >&2
    exit 1
fi

# A staged root must never redirect writes into the host. Preserve any
# locally edited rules until their owner has reviewed them.
verify_destination() {
    local source="$1" target="$2"
    if [[ "$(realpath -m -- "$target")" != "$target" || -L "$target" ]] ||
        { [[ -e "$target" ]] && { [[ ! -f "$target" ]] || ! cmp -s "$source" "$target"; }; }; then
        echo "Leaving $target unchanged. Check the file before running setup again." >&2
        exit 1
    fi
}
verify_destination "$RULE_SRC" "$RULE_DST"
verify_destination "$MOD_SRC" "$MOD_DST"

reload_udev() {
    if [[ -n "${PREFIX}" ]]; then
        return 0
    fi
    if [[ "$ACTION" == install ]] && command -v modprobe >/dev/null 2>&1; then
        modprobe uinput >/dev/null 2>&1 || true
    fi
    if command -v udevadm >/dev/null 2>&1; then
        udevadm control --reload-rules >/dev/null 2>&1 || true
        udevadm trigger --subsystem-match=misc --sysname-match=uinput >/dev/null 2>&1 || true
        udevadm trigger --subsystem-match=hidraw >/dev/null 2>&1 || true
    fi
}

if [[ "${ACTION}" == "uninstall" ]]; then
    rm -f -- "${RULE_DST}" "${MOD_DST}"
    reload_udev
    echo "Removed ${RULE_DST} and ${MOD_DST}."
    exit 0
fi

install -D -m 0644 "${RULE_SRC}" "${RULE_DST}"
install -D -m 0644 "${MOD_SRC}" "${MOD_DST}"
if [[ -z "${PREFIX}" ]]; then
    chown root:root "${RULE_DST}" "${MOD_DST}" 2>/dev/null || true
fi
reload_udev

echo "Installed:"
echo "  ${RULE_DST}"
echo "  ${MOD_DST}"
echo "PadRelay Next can run as your desktop user. Reconnect a controller that was already plugged in."
