#!/usr/bin/env bash
# Per-user installer for the PadRelay Next Linux preview.
# Copies the editor into the user account. Does not request root, install a
# systemd unit, or copy the udev setup script into the home directory.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
LAUNCHER_SRC="${SCRIPT_DIR}/padrelay-next"
BIN_SRC="${SCRIPT_DIR}/lib/padrelay-next"
SO_SRC="${SCRIPT_DIR}/lib/libSDL3.so.0"
DESKTOP_SRC="${SCRIPT_DIR}/packaging/padrelay-next.desktop"
ICONS_SRC="${SCRIPT_DIR}/packaging/icons"

if [[ -z "${HOME:-}" || "${HOME}" != /* ]]; then
    echo "HOME must be set to an absolute path." >&2
    exit 1
fi

if [[ -n "${XDG_DATA_HOME:-}" && "${XDG_DATA_HOME}" == /* ]]; then
    DATA_HOME="${XDG_DATA_HOME}"
else
    DATA_HOME="${HOME}/.local/share"
fi
if [[ -n "${XDG_CONFIG_HOME:-}" && "${XDG_CONFIG_HOME}" == /* ]]; then
    CONFIG_HOME="${XDG_CONFIG_HOME}"
else
    CONFIG_HOME="${HOME}/.config"
fi

BIN_DIR="${HOME}/.local/bin"
APP_DIR="${DATA_HOME}/padrelay-next"
DESKTOP_DIR="${DATA_HOME}/applications"
ICON_BASE="${DATA_HOME}/icons/hicolor"

UNINSTALL=0
for arg in "$@"; do
    case "${arg}" in
        --uninstall)
            UNINSTALL=1
            ;;
        --with-service)
            echo "PadRelay Next does not install a systemd user service." >&2
            echo "The stable padrelay user service is left in place." >&2
            echo "Sign-in startup is optional inside the PadRelay Next editor." >&2
            exit 1
            ;;
        -h|--help)
            cat <<'EOF'
Usage: ./install.sh [--uninstall]

Installs PadRelay Next for the current user, without root:
  launcher, executable, and libSDL3.so.0 kept in the same library directory
  application menu entry and icons named padrelay-next

--uninstall  Remove those user files. Settings under PadRelay-Next are kept.
EOF
            exit 0
            ;;
        *)
            echo "Unknown option: ${arg}" >&2
            echo "Run './install.sh --help' for usage." >&2
            exit 1
            ;;
    esac
done

if [[ "${EUID}" -eq 0 ]]; then
    echo "Run install.sh as your desktop user." >&2
    echo "For a system-wide install, use the padrelay-next .deb or .rpm package." >&2
    exit 1
fi

if [[ "$(basename -- "${APP_DIR}")" != "padrelay-next" ]]; then
    echo "Refusing unexpected application directory ${APP_DIR}." >&2
    exit 1
fi

refresh_user_caches() {
    if command -v update-desktop-database >/dev/null 2>&1 && [[ -d "${DESKTOP_DIR}" ]]; then
        update-desktop-database -q "${DESKTOP_DIR}" >/dev/null 2>&1 || true
    fi
    if command -v gtk-update-icon-cache >/dev/null 2>&1 && [[ -d "${ICON_BASE}" ]]; then
        gtk-update-icon-cache -q -t -f "${ICON_BASE}" >/dev/null 2>&1 || true
    fi
}

# Match the desktop-entry escaping used for the Rust sign-in command.
desktop_exec() {
    local arg="$1" char out="" index
    if [[ "$arg" == *$'\n'* || "$arg" == *$'\r'* ]]; then
        echo "The install path must fit on one line." >&2
        return 1
    fi
    # Some desktops validate argv[0] before expanding %% field codes.
    if [[ "$arg" == *%* ]]; then
        if [[ "$arg" == *=* ]]; then
            echo "Choose an install path without a combination of % and =." >&2
            return 1
        fi
        printf '%s' '/usr/bin/env -- '
    fi
    if [[ ! "$arg" =~ [[:space:]\"\'\\\`\$\<\>\~\|\&\;\*\?\#\(\)] ]]; then
        printf '%s' "${arg//%/%%}"
        return
    fi
    for ((index=0; index<${#arg}; index++)); do
        char="${arg:index:1}"
        case "$char" in
            '%') out+='%%' ;;
            \\) out+="\\\\\\\\" ;;
            '"'|'`'|'$') out+="\\\\$char" ;;
            *) out+="$char" ;;
        esac
    done
    printf '"%s"' "$out"
}

# Only replace a folder created by this installer. Unknown files, symlinks
# and altered contents must survive upgrades and removal.
fingerprint() (
    cd -- "$1"
    [[ -z "$(find . ! -type f ! -type d -print -quit)" ]] || return 1
    {
        find . -type d -print0 | LC_ALL=C sort -z
        find . -type f ! -path './.padrelay-install' -print0 |
            LC_ALL=C sort -z | xargs -0 -r sha256sum --
    } | sha256sum | cut -c1-64
)

fail() { echo "$*" >&2; exit 1; }

LINK="$BIN_DIR/padrelay-next"
DESKTOP="$DESKTOP_DIR/padrelay-next.desktop"
AUTOSTART="$CONFIG_HOME/autostart/padrelay-next.desktop"
EXEC_LINE="$(desktop_exec "$LINK")"
OLD=false
if [[ -e "$APP_DIR" || -L "$APP_DIR" ]]; then
    [[ -d "$APP_DIR" && ! -L "$APP_DIR" && -f "$APP_DIR/.padrelay-install" && ! -L "$APP_DIR/.padrelay-install" ]] ||
        fail "No PadRelay Next installation record at $APP_DIR. Nothing was removed."
    actual="$(fingerprint "$APP_DIR")" || fail "Unexpected files in $APP_DIR. Nothing was removed."
    [[ "$actual" == "$(cat "$APP_DIR/.padrelay-install")" ]] ||
        fail "Files in $APP_DIR have changed. Move your files to safety before replacing this folder."
    OLD=true
fi

# Also recognize entries from the first preview, without the env prefix.
matches_exec() {
    local command="$1"
    grep -Fxq -e "Exec=$command" -e "Exec=${command#/usr/bin/env -- }" "$2"
}

owned_desktop() {
    [[ -f "$DESKTOP" && ! -L "$DESKTOP" ]] &&
        grep -Fxq 'X-PadRelay-Next-Preview=true' "$DESKTOP" &&
        matches_exec "$EXEC_LINE" "$DESKTOP"
}

owned_link() {
    [[ -L "$LINK" && "$(readlink -- "$LINK")" == "$APP_DIR/padrelay-next" ]]
}

icon_sizes=(16 24 32 48 64 128 256)
icon_path() { printf '%s/%sx%s/apps/padrelay-next.png' "$ICON_BASE" "$1" "$1"; }
owned_icon() {
    [[ -f "$2" && ! -L "$2" ]] && cmp -s "$APP_DIR/icons/$1.png" "$2"
}

if ((UNINSTALL)); then
    $OLD || { echo "No per-user installation found."; exit 0; }
    if owned_link; then rm -f -- "$LINK"; fi
    if owned_desktop; then rm -f -- "$DESKTOP"; fi
    if [[ -f "$AUTOSTART" && ! -L "$AUTOSTART" ]] &&
        grep -Fxq 'X-PadRelay-Next=true' "$AUTOSTART" &&
        matches_exec "$(desktop_exec "$APP_DIR/lib/padrelay-next") --play" "$AUTOSTART"; then
        rm -f -- "$AUTOSTART"
    fi
    for size in "${icon_sizes[@]}"; do
        icon="$(icon_path "$size")"
        if owned_icon "$size" "$icon"; then rm -f -- "$icon"; fi
    done
    rm -rf -- "$APP_DIR"
    refresh_user_caches
    echo "Removed PadRelay Next. Settings in $CONFIG_HOME/PadRelay-Next were kept."
    exit 0
fi

for file in "$LAUNCHER_SRC" "$BIN_SRC" "$SO_SRC" "$DESKTOP_SRC"; do
    [[ -f "$file" && ! -L "$file" ]] || fail "Missing file in the extracted archive. Extract it again."
done
if [[ -e "$LINK" || -L "$LINK" ]]; then
    owned_link || fail "A different launcher already exists at $LINK."
fi
if [[ -e "$DESKTOP" || -L "$DESKTOP" ]]; then
    owned_desktop || fail "A different desktop entry already exists at $DESKTOP."
fi
for size in "${icon_sizes[@]}"; do
    icon="$(icon_path "$size")"
    if [[ -e "$icon" || -L "$icon" ]]; then
        owned_icon "$size" "$icon" || fail "A different icon already exists at $icon."
    fi
done

# Finish staging the whole payload before touching the running installation.
mkdir -p "$DATA_HOME" "$BIN_DIR" "$DESKTOP_DIR"
stage="$(mktemp -d "$DATA_HOME/.padrelay-next.XXXXXXXX")"
cleanup_stage() {
    if [[ -d "$stage/previous" && ! -e "$APP_DIR" ]]; then
        mv -T -- "$stage/previous" "$APP_DIR" || return 1
    fi
    rm -rf -- "$stage"
}
trap cleanup_stage EXIT
next="$stage/payload"
mkdir -p "$next/lib" "$next/icons"
install -m 0755 "$LAUNCHER_SRC" "$next/padrelay-next"
install -m 0755 "$BIN_SRC" "$next/lib/padrelay-next"
install -m 0644 "$SO_SRC" "$next/lib/libSDL3.so.0"
for doc in README.md NOTICE-LINUX.md SOURCE-REVISION.txt PREVIEW.md RUNTIME-NOTES.txt; do
    install -m 0644 "$SCRIPT_DIR/$doc" "$next/$doc"
done
cp -R -- "$SCRIPT_DIR/licenses" "$next/licenses"
for size in "${icon_sizes[@]}"; do
    install -m 0644 "$ICONS_SRC/padrelay-next-$size.png" "$next/icons/$size.png"
done
while IFS= read -r line || [[ -n "$line" ]]; do
    if [[ "$line" == Exec=* ]]; then line="Exec=$EXEC_LINE"; fi
    printf '%s\n' "$line"
done < "$DESKTOP_SRC" > "$stage/desktop"
fingerprint "$next" > "$next/.padrelay-install"
if $OLD; then mv -T -- "$APP_DIR" "$stage/previous"; fi
mv -T -- "$next" "$APP_DIR"
if ! owned_link; then ln -sT -- "$APP_DIR/padrelay-next" "$LINK"; fi
for size in "${icon_sizes[@]}"; do
    install -D -m 0644 "$APP_DIR/icons/$size.png" "$(icon_path "$size")"
done
install -m 0644 "$stage/desktop" "$DESKTOP"
refresh_user_caches
echo "Installed PadRelay Next under $APP_DIR"
echo "Open PadRelay Next from the application menu, or run $LINK."
