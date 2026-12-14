#!/bin/sh
# Post-remove hook for PadRelay (.deb).
# Reloads udev after package-owned rules are removed and refreshes desktop/icon caches.
# Strictly preserves all personal user configurations (e.g. ~/.config/padrelay).
set -e

case "${1:-}" in
    remove|purge)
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
