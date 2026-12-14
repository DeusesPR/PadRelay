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

physical_dir() {
    local dir="$1"
    (CDPATH= cd -- "${dir}" 2>/dev/null && pwd -P)
}

is_bundle() {
    local dir="$1"
    local self="$2"
    local bin_path self_path
    [[ -n "${dir}" && -d "${dir}" ]] || return 1
    [[ -f "${dir}/libSDL3.so.0" && ! -L "${dir}/libSDL3.so.0" ]] || return 1
    [[ -x "${dir}/padrelay-next" && ! -L "${dir}/padrelay-next" ]] || return 1
    bin_path="$(readlink -f -- "${dir}/padrelay-next" 2>/dev/null || printf '%s\n' "${dir}/padrelay-next")"
    self_path="$(readlink -f -- "${self}" 2>/dev/null || printf '%s\n' "${self}")"
    [[ "${bin_path}" != "${self_path}" ]]
}

find_bundle() {
    local self="$1"
    local self_dir candidate resolved
    self_dir="$(dirname -- "${self}")"
    local -a candidates=()
    if [[ -n "${PADRELAY_NEXT_ROOT:-}" ]]; then
        candidates+=("${PADRELAY_NEXT_ROOT}")
    fi
    candidates+=("${self_dir}/lib")
    if resolved="$(physical_dir "${self_dir}/../lib/padrelay-next")"; then
        candidates+=("${resolved}")
    fi
    if [[ -n "${XDG_DATA_HOME:-}" || -n "${HOME:-}" ]]; then
        local xdg="${XDG_DATA_HOME:-${HOME}/.local/share}"
        candidates+=("${xdg}/padrelay-next/lib")
    fi
    for candidate in "${candidates[@]}"; do
        if is_bundle "${candidate}" "${self}"; then
            physical_dir "${candidate}"
            return 0
        fi
    done
    return 1
}

SELF="$(resolve_self)"
BUNDLE="$(find_bundle "${SELF}")" || {
    show_error "PadRelay Next" \
"Could not find the PadRelay Next program and libSDL3.so.0 in the same directory.

This preview loads that library from beside its executable. Extract the portable archive and run its padrelay-next launcher, or reinstall the padrelay-next package."
    exit 1
}

exec "${BUNDLE}/padrelay-next" "$@"
