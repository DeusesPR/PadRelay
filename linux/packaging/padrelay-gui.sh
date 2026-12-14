#!/usr/bin/env bash
# Desktop graphical launcher for PadRelay (works from .deb/.rpm, user install, or portable archive).
# Never elevates privileges or runs root scripts.
set -euo pipefail

show_error() {
    local title="$1"
    local msg="$2"
    printf '%s: %s\n' "${title}" "${msg}" >&2
    if [[ -n "${DISPLAY:-}" || -n "${WAYLAND_DISPLAY:-}" ]]; then
        if command -v zenity >/dev/null 2>&1; then
            zenity --error --no-wrap --title="${title}" --text="${msg}" >/dev/null 2>&1 || true
        elif command -v kdialog >/dev/null 2>&1; then
            kdialog --error "${msg}" --title "${title}" >/dev/null 2>&1 || true
        elif command -v xmessage >/dev/null 2>&1; then
            xmessage -center "${title}: ${msg}" >/dev/null 2>&1 || true
        fi
    fi
}

resolve_self() {
    local target="${BASH_SOURCE[0]}"
    if command -v readlink >/dev/null 2>&1; then
        local resolved
        if resolved="$(readlink -f -- "${target}" 2>/dev/null)"; then
            printf '%s\n' "${resolved}"
            return 0
        fi
    fi
    local dir
    while [[ -L "${target}" ]]; do
        dir="$(cd -- "$(dirname -- "${target}")" && pwd -P)"
        target="$(readlink -- "${target}")"
        [[ "${target}" != /* ]] && target="${dir}/${target}"
    done
    dir="$(cd -- "$(dirname -- "${target}")" && pwd -P)"
    printf '%s/%s\n' "${dir}" "$(basename -- "${target}")"
}

find_app_root() {
    local self_path self_dir parent_dir xdg_data candidate
    self_path="$(resolve_self)"
    self_dir="$(dirname -- "${self_path}")"
    parent_dir="$(cd -- "${self_dir}/.." 2>/dev/null && pwd -P || true)"
    xdg_data="${XDG_DATA_HOME:-${HOME:-}/.local/share}"

    for candidate in \
        "${PADRELAY_ROOT:-}" \
        "${self_dir}" \
        "${parent_dir}" \
        "/usr/lib/padrelay" \
        "${xdg_data}/padrelay"; do
        if [[ -n "${candidate}" && -f "${candidate}/gui/main.py" ]]; then
            printf '%s\n' "${candidate}"
            return 0
        fi
    done
    return 1
}

APP_ROOT="$(find_app_root)" || {
    show_error "PadRelay" "Could not locate PadRelay GUI files (gui/main.py). Reinstall PadRelay or run padrelay-gui from the extracted PadRelay folder."
    exit 1
}

PYTHON_BIN="${PADRELAY_PYTHON:-/usr/bin/python3}"
if ! command -v "${PYTHON_BIN}" >/dev/null 2>&1; then
    show_error "PadRelay — Missing Python 3" \
"Python 3 is required to run the PadRelay desktop app.

Install Python 3 and GTK3 bindings for your distribution:
  Ubuntu / Debian:  sudo apt install python3 python3-gi python3-gi-cairo gir1.2-gtk-3.0
  Fedora / RHEL:    sudo dnf install python3 python3-gobject python3-cairo gtk3
  openSUSE:         sudo zypper install python3 python3-gobject python3-gobject-cairo python3-cairo typelib-1_0-Gtk-3_0"
    exit 1
fi

if ! "${PYTHON_BIN}" -c "import sys; assert sys.version_info >= (3, 10); import gi; gi.require_version('Gtk', '3.0'); gi.require_foreign('cairo'); import cairo; from gi.repository import Gtk" >/dev/null 2>&1; then
    show_error "PadRelay — Missing GTK3 / PyGObject / Cairo" \
"PadRelay's desktop interface requires Python 3.10 or newer, GTK 3, PyGObject (GI), and Cairo.

Install the required system packages:
  Ubuntu / Debian:  sudo apt install python3-gi python3-gi-cairo python3-cairo gir1.2-gtk-3.0
  Fedora / RHEL:    sudo dnf install python3-gobject python3-cairo gtk3
  openSUSE:         sudo zypper install python3-gobject python3-gobject-cairo python3-cairo typelib-1_0-Gtk-3_0
  Arch Linux:       sudo pacman -S python-gobject python-cairo gtk3"
    exit 1
fi

export PADRELAY_ROOT="${APP_ROOT}"
exec "${PYTHON_BIN}" "${APP_ROOT}/gui/main.py" "$@"
