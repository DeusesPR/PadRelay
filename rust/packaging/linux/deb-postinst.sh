#!/bin/sh
# Post-install hook for the PadRelay preview (.deb).
# Reloads udev and desktop caches. Does not change home directories,
# PadRelay settings, or the PadRelay Legacy configuration.
set -e

case "${1:-}" in
    configure)
        if [ -d /run/systemd/system ] && command -v systemctl >/dev/null 2>&1; then
            systemctl daemon-reload >/dev/null 2>&1 || true
            systemctl enable --now padrelay-next-input.socket >/dev/null 2>&1 || true
        fi
        if command -v modprobe >/dev/null 2>&1; then
            modprobe uinput >/dev/null 2>&1 || true
        fi

        if command -v udevadm >/dev/null 2>&1; then
            udevadm control --reload-rules >/dev/null 2>&1 || true
            udevadm trigger --subsystem-match=misc --sysname-match=uinput >/dev/null 2>&1 || true
            udevadm trigger --subsystem-match=hidraw >/dev/null 2>&1 || true
        fi

        if command -v update-desktop-database >/dev/null 2>&1; then
            update-desktop-database -q /usr/share/applications >/dev/null 2>&1 || true
        fi

        if command -v gtk-update-icon-cache >/dev/null 2>&1; then
            gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor >/dev/null 2>&1 || true
        fi
        ;;
esac

exit 0
