#!/usr/bin/env bash
# PadRelay Next desktop launcher.
# Starts the preview binary only when libSDL3.so.0 sits in the same directory.
# Does not elevate and does not change udev rules or user settings.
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
        fi
    fi
}

# Resolve the installer's per-user symlink once. A broken archive must not
# silently start another (possibly older) copy from the application menu.
self="$(readlink -f -- "${BASH_SOURCE[0]}")"
directory="${self%/*}"
bundle="$directory/lib"
if [[ -n "${PADRELAY_NEXT_ROOT:-}" ]]; then
    bundle=$PADRELAY_NEXT_ROOT
elif [[ "$directory" == */bin && ! -d "$bundle" ]]; then
    # The system packages put the program in /usr/lib/padrelay-next.
    bundle="${directory%/*}/lib/padrelay-next"
fi
program="$bundle/padrelay-next"
library="$bundle/libSDL3.so.0"
if [[ ! -f "$library" || -L "$library" || ! -f "$program" ||
      ! -x "$program" || -L "$program" || "$self" -ef "$program" ]]; then
    show_error "PadRelay Next" \
"Could not find the PadRelay Next program and libSDL3.so.0 in the same directory.

This preview loads that library from beside its executable. Extract the portable archive and run its padrelay-next launcher, or reinstall the padrelay-next package."
    exit 1
fi

exec "$program" "$@"
