#!/usr/bin/env bash
# One-time udev setup for the PadRelay preview.
# Writes only PadRelay's rule and module-load files.
# Run as root for a real install. Use --prefix for an isolated staging directory.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
RULE_NAME="60-padrelay-next.rules"
MOD_NAME="padrelay-next-uinput.conf"
RULE_SRC="${SCRIPT_DIR}/${RULE_NAME}"
MOD_SRC="${SCRIPT_DIR}/${MOD_NAME}"
# Filled by package.sh for a portable archive. The source-tree script
# still works for people who only need udev rules.
ACCESS_SHA=

PREFIX=""
ACTION="install"

usage() {
    cat <<'EOF'
Usage: setup-udev.sh [--prefix DIR] [--uninstall]

Installs or removes PadRelay udev rules and the uinput module-load file.
A real install needs root and writes:
  /etc/udev/rules.d/60-padrelay-next.rules
  /etc/udev/rules.d/99-padrelay-next-access.rules
  /etc/modules-load.d/padrelay-next-uinput.conf

The portable archive also supplies the temporary controller access helper
under /usr/local/lib and its systemd units under /usr/local/lib/systemd/system.
Installed .deb and .rpm packages already include this helper.

--prefix DIR  Stage under DIR instead, without changing running services.
              DIR must be an absolute path other than / or /etc.
--uninstall   Remove those PadRelay files.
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
    echo "Refusing to use an unexpected PadRelay filename." >&2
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

access_dir="${PREFIX}/usr/local/lib/padrelay-next"
units="${PREFIX}/usr/local/lib/systemd/system"
socket=padrelay-next-input.socket
service=padrelay-next-input@.service
access_rule=99-padrelay-next-access.rules
access_rule_dst="${PREFIX}/etc/udev/rules.d/$access_rule"
packaged="${PREFIX}/usr/lib/padrelay-next/padrelay-access"
stage=""
if [[ -n "$ACCESS_SHA" && ( ! -e "$packaged" || -e "$access_dir/padrelay-access" ||
    -e "$units/$socket" || -e "$units/$service" || -e "$access_rule_dst" ) ]]; then
    # Use the verified, private copies for installation. Never start a
    # privileged service from a user's downloads or unpacked game folder.
    stage=$(mktemp -d /tmp/padrelay-next-access.XXXXXXXX)
    trap 'rm -f -- "$stage/padrelay-access" "$stage/$socket" "$stage/$service" "$stage/$access_rule"; rmdir -- "$stage"' EXIT
    for name in padrelay-access "$socket" "$service" "$access_rule"; do
        source_file="$SCRIPT_DIR/$name"
        [[ -f "$source_file" && ! -L "$source_file" ]] || { echo "Missing $name." >&2; exit 1; }
        install -m 0600 "$source_file" "$stage/$name"
    done
    digest=$(cd "$stage" && sha256sum padrelay-access "$socket" "$service" "$access_rule" | sha256sum | cut -d' ' -f1)
    [[ "$digest" == "$ACCESS_SHA" ]] || { echo "Controller access files failed verification." >&2; exit 1; }
    verify_destination "$stage/padrelay-access" "$access_dir/padrelay-access"
    verify_destination "$stage/$socket" "$units/$socket"
    verify_destination "$stage/$service" "$units/$service"
    verify_destination "$stage/$access_rule" "$access_rule_dst"
fi

has_systemd() {
    [[ -z "$PREFIX" && -d /run/systemd/system ]] && command -v systemctl >/dev/null 2>&1
}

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
    if [[ -n "$stage" ]]; then
        # An interrupted installation can leave just the helper or its rule.
        # Only stop a socket that belongs to this portable installation.
        if [[ -f "$units/$socket" ]] && has_systemd; then systemctl disable --now "$socket" || true; fi
        rm -f -- "$units/$socket" "$units/$service" "$access_dir/padrelay-access" "$access_rule_dst"
        rmdir -- "$access_dir" 2>/dev/null || true
        if has_systemd; then
            systemctl daemon-reload || true
            if [[ -e "$packaged" ]]; then systemctl enable --now "$socket" || true; fi
        fi
    fi
    rm -f -- "${RULE_DST}" "${MOD_DST}"
    reload_udev
    echo "Removed ${RULE_DST} and ${MOD_DST}."
    exit 0
fi

install -D -m 0644 "${RULE_SRC}" "${RULE_DST}"
install -D -m 0644 "${MOD_SRC}" "${MOD_DST}"
if [[ -n "$stage" ]]; then
    install -D -m 0755 "$stage/padrelay-access" "$access_dir/padrelay-access"
    install -D -m 0644 "$stage/$service" "$units/$service"
    install -D -m 0644 "$stage/$socket" "$units/$socket"
    install -D -m 0644 "$stage/$access_rule" "$access_rule_dst"
    if has_systemd; then
        systemctl daemon-reload && systemctl enable --now "$socket" ||
            echo "Automatic controller access unavailable. The game launch option is still available." >&2
    fi
fi
if [[ -z "${PREFIX}" ]]; then
    chown root:root "${RULE_DST}" "${MOD_DST}" 2>/dev/null || true
fi
reload_udev

echo "Installed:"
echo "  ${RULE_DST}"
echo "  ${MOD_DST}"
echo "PadRelay can run as your desktop user. Reconnect a controller that was already plugged in."
