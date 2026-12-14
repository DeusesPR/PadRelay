#!/usr/bin/env bash
# Per-user installer for PadRelay for Linux (no root required).
# Installs the CLI and, when present in this archive, the desktop GUI, icons,
# and application menu entry into your user account without storing or running
# any root-elevated scripts from $HOME.
#
# Usage:
#   ./install.sh                  Install PadRelay for the current user
#   ./install.sh --with-service   Also install the user systemd relay service
#   ./install.sh --uninstall      Remove user-installed PadRelay files (keeps configs)
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
BIN_SRC="${SCRIPT_DIR}/bin/padrelay"
GUI_MAIN_SRC="${SCRIPT_DIR}/gui/main.py"
GUI_LAUNCHER_SRC="${SCRIPT_DIR}/padrelay-gui"
ART_SRC="${SCRIPT_DIR}/art"
DESKTOP_SRC="${SCRIPT_DIR}/packaging/padrelay.desktop"
ICONS_SRC="${SCRIPT_DIR}/packaging/icons"
SERVICE_SRC="${SCRIPT_DIR}/packaging/padrelay.service"

BIN_DIR="${HOME}/.local/bin"
DATA_HOME="${XDG_DATA_HOME:-${HOME}/.local/share}"
CONFIG_HOME="${XDG_CONFIG_HOME:-${HOME}/.config}"
APP_DIR="${DATA_HOME}/padrelay"
DESKTOP_DIR="${DATA_HOME}/applications"
ICON_BASE="${DATA_HOME}/icons/hicolor"
SERVICE_DIR="${CONFIG_HOME}/systemd/user"

WITH_SERVICE=0
UNINSTALL=0

for arg in "$@"; do
    case "${arg}" in
        --with-service)
            WITH_SERVICE=1
            ;;
        --uninstall)
            UNINSTALL=1
            ;;
        -h|--help)
            cat <<'EOF'
Usage: ./install.sh [--with-service | --uninstall]

Per-user PadRelay installer (runs without root):
  (default)        Install PadRelay CLI, desktop GUI, icons, and menu entry
  --with-service   Also install ~/.config/systemd/user/padrelay.service
  --uninstall      Remove user-installed PadRelay files (preserves personal configs)

For automatic system-wide install and udev rules, prefer the .deb or .rpm package.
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
    echo "Run install.sh as your regular user (not root)." >&2
    echo "For system-wide installation with automatic udev setup, install the .deb or .rpm package." >&2
    echo "For one-time manual device permissions from this archive, run:" >&2
    echo "  sudo ${SCRIPT_DIR}/packaging/setup-udev.sh" >&2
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

format_desktop_exec() {
    local exec_path="$1"
    # Quote per FreeDesktop Desktop Entry Specification if path contains spaces or reserved chars.
    if [[ "${exec_path}" =~ [[:space:]\"\'\\\`\$\<\>\~\|\&\;\*\?\#\(\)] ]]; then
        local escaped="${exec_path}"
        escaped="${escaped//\\/\\\\}"
        escaped="${escaped//\"/\\\"}"
        escaped="${escaped//\`/\\\`}"
        escaped="${escaped//\$/\\\$}"
        printf '"%s"' "${escaped}"
    else
        printf '%s' "${exec_path}"
    fi
}

if [[ "${UNINSTALL}" -eq 1 ]]; then
    rm -f "${BIN_DIR}/padrelay" "${BIN_DIR}/padrelay-gui"
    rm -f "${DESKTOP_DIR}/padrelay.desktop"
    for size in 16x16 24x24 32x32 48x48 64x64 128x128 256x256; do
        rm -f "${ICON_BASE}/${size}/apps/padrelay.png"
    done
    rm -f "${ICON_BASE}/scalable/apps/padrelay.svg"
    rm -rf "${APP_DIR}"
    refresh_user_caches
    echo "Removed user-installed PadRelay files."
    echo "Personal configuration under ${CONFIG_HOME}/padrelay was preserved."
    if [[ -f "${SERVICE_DIR}/padrelay.service" ]]; then
        echo "Note: user systemd unit ${SERVICE_DIR}/padrelay.service was kept."
        echo "To remove it: systemctl --user disable --now padrelay.service && rm -f \"${SERVICE_DIR}/padrelay.service\""
    fi
    exit 0
fi

if [[ ! -x "${BIN_SRC}" ]]; then
    echo "Could not find executable ${BIN_SRC}." >&2
    exit 1
fi

mkdir -p "${BIN_DIR}"

HAS_GUI=0
if [[ -f "${GUI_MAIN_SRC}" && -x "${GUI_LAUNCHER_SRC}" ]]; then
    HAS_GUI=1
fi

if [[ "${HAS_GUI}" -eq 1 ]]; then
    # Install a clean user-space application tree under XDG_DATA_HOME/padrelay.
    # Never copy root-only setup scripts (setup-udev.sh) into $HOME.
    rm -rf "${APP_DIR}"
    mkdir -p "${APP_DIR}/bin" "${APP_DIR}/gui" "${APP_DIR}/art"
    install -m 0755 "${BIN_SRC}" "${APP_DIR}/bin/padrelay"
    install -m 0755 "${GUI_LAUNCHER_SRC}" "${APP_DIR}/padrelay-gui"
    ln -sfn ../padrelay-gui "${APP_DIR}/bin/padrelay-gui"

    while IFS= read -r -d '' gui_file; do
        rel="${gui_file#${SCRIPT_DIR}/gui/}"
        install -D -m 0644 "${gui_file}" "${APP_DIR}/gui/${rel}"
    done < <(find "${SCRIPT_DIR}/gui" -type f ! -path '*/__pycache__/*' ! -name '*.pyc' ! -name '*.pyo' -print0)

    if [[ -d "${ART_SRC}" ]]; then
        for art_file in front.png rear.png icon.png; do
            if [[ -f "${ART_SRC}/${art_file}" ]]; then
                install -m 0644 "${ART_SRC}/${art_file}" "${APP_DIR}/art/${art_file}"
            fi
        done
    fi
    if [[ -f "${SCRIPT_DIR}/icon.png" ]]; then
        install -m 0644 "${SCRIPT_DIR}/icon.png" "${APP_DIR}/icon.png"
    elif [[ -f "${APP_DIR}/art/icon.png" ]]; then
        install -m 0644 "${APP_DIR}/art/icon.png" "${APP_DIR}/icon.png"
    fi

    for doc_file in README.md NOTICE-LINUX.md SOURCE-REVISION.txt; do
        if [[ -f "${SCRIPT_DIR}/${doc_file}" ]]; then
            install -m 0644 "${SCRIPT_DIR}/${doc_file}" "${APP_DIR}/${doc_file}"
        fi
    done
    if [[ -d "${SCRIPT_DIR}/licenses" ]]; then
        cp -R "${SCRIPT_DIR}/licenses" "${APP_DIR}/licenses"
    fi

    ln -sfn "${APP_DIR}/bin/padrelay" "${BIN_DIR}/padrelay"
    ln -sfn "${APP_DIR}/padrelay-gui" "${BIN_DIR}/padrelay-gui"

    # Install icons into user hicolor theme.
    if [[ -d "${ICONS_SRC}" ]]; then
        for size in 16 24 32 48 64 128 256; do
            if [[ -f "${ICONS_SRC}/padrelay-${size}.png" ]]; then
                install -D -m 0644 "${ICONS_SRC}/padrelay-${size}.png" \
                    "${ICON_BASE}/${size}x${size}/apps/padrelay.png"
            fi
        done
        if [[ -f "${ICONS_SRC}/padrelay.svg" ]]; then
            install -D -m 0644 "${ICONS_SRC}/padrelay.svg" \
                "${ICON_BASE}/scalable/apps/padrelay.svg"
        fi
    elif [[ -f "${APP_DIR}/art/icon.png" ]]; then
        install -D -m 0644 "${APP_DIR}/art/icon.png" \
            "${ICON_BASE}/256x256/apps/padrelay.png"
    fi

    # Install user application menu entry pointing to ~/.local/bin/padrelay-gui.
    mkdir -p "${DESKTOP_DIR}"
    EXEC_LINE="$(format_desktop_exec "${BIN_DIR}/padrelay-gui")"
    if [[ -f "${DESKTOP_SRC}" ]]; then
        awk -v exec_val="${EXEC_LINE}" '
            /^Exec=/ { print "Exec=" exec_val; next }
            { print }
        ' "${DESKTOP_SRC}" > "${DESKTOP_DIR}/padrelay.desktop"
        chmod 0644 "${DESKTOP_DIR}/padrelay.desktop"
    else
        cat > "${DESKTOP_DIR}/padrelay.desktop" <<EOF
[Desktop Entry]
Type=Application
Version=1.0
Name=PadRelay
GenericName=Steam Controller Gamepad Relay
Comment=Use your 2026 Steam Controller as an Xbox 360 gamepad
Exec=${EXEC_LINE}
Icon=padrelay
Terminal=false
Categories=Settings;HardwareSettings;
Keywords=controller;gamepad;steam;xbox;uinput;remap;joystick;
StartupNotify=true
StartupWMClass=io.github.deusespr.padrelay
EOF
        chmod 0644 "${DESKTOP_DIR}/padrelay.desktop"
    fi

    refresh_user_caches

    echo "Installed PadRelay desktop app to ${APP_DIR}"
    echo "Installed launchers:"
    echo "  ${BIN_DIR}/padrelay-gui"
    echo "  ${BIN_DIR}/padrelay"
    echo "  ${DESKTOP_DIR}/padrelay.desktop"
else
    install -m 0755 "${BIN_SRC}" "${BIN_DIR}/padrelay"
    echo "Installed ${BIN_DIR}/padrelay"
fi

if [[ "${WITH_SERVICE}" -eq 1 ]]; then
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
echo "  1. Device permissions (skip if already installed via .deb or .rpm):"
echo "       sudo ${SCRIPT_DIR}/packaging/setup-udev.sh"
echo "  2. Verify permissions without root:"
echo "       ${BIN_DIR}/padrelay doctor"
if [[ "${HAS_GUI}" -eq 1 ]]; then
    echo "  3. Launch the desktop app from your application menu or run:"
    echo "       ${BIN_DIR}/padrelay-gui"
else
    echo "  3. Start relaying (or configure remappings):"
    echo "       ${BIN_DIR}/padrelay run"
    echo "       ${BIN_DIR}/padrelay configure"
fi
