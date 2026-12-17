#!/usr/bin/env bash
# Run the compiled per-user installer, command-line app and uninstaller in
# a throwaway Wine prefix. Never attach Wine to the real desktop or home.
set -euo pipefail
cd "$(dirname "$0")/../.."
wine_root=${PADRELAY_WINE_ROOT:-/opt/wine-stable}
# A private WineHQ extraction is enough on WSL.
if [[ ! -x $wine_root/bin/wine && -z ${PADRELAY_WINE_ROOT:-} ]]; then
    wine_root="${XDG_CACHE_HOME:-$HOME/.cache}/PadRelay-Next/wine-11-jammy-1"
fi
setup=PadRelay-Next-Setup-x64.exe
packages=dist/rust-next-windows-packages
if [[ ! -x $wine_root/bin/wine || ! -x $wine_root/bin/wineserver ]]; then
    echo 'Set PADRELAY_WINE_ROOT to the Wine 11 directory containing bin/wine.' >&2
    exit 1
fi
bash rust/qa/private-installer.sh "$packages/$setup" "$wine_root" <<'CHECK'
set -euo pipefail
umask 077
mkdir -p "$HOME" /tmp/runtime
export XDG_RUNTIME_DIR=/tmp/runtime WINEPREFIX=/tmp/home/wine WINEARCH=wow64 WINEDEBUG=-all
export WINEDLLOVERRIDES='winemenubuilder.exe,mscoree,mshtml=d'
cd "$HOME"
wine --version
mkdir -m700 "$WINEPREFIX"
wineserver -p300
trap 'wineserver -k || true' EXIT
wineboot --init
winecfg -v win10
base=wine/drive_c/users/tester
app=$base/AppData/Local/PadRelay-Next
old=$base/AppData/Roaming/PadRelay
prefs=$base/AppData/Roaming/PadRelay-Next/preferences.json
menu="$base/AppData/Roaming/Microsoft/Windows/Start Menu/Programs"
panel="$menu/PadRelay/PadRelay.lnk"
icon="$base/Desktop/PadRelay (2.0).lnk"
prior_panel="$menu/PadRelay Next.lnk"
prior_icon="$base/Desktop/PadRelay Next.lnk"
preview_panel="$menu/PadRelay (Preview).lnk"
preview_icon="$base/Desktop/PadRelay (Preview).lnk"
key='HKCU\Software\Microsoft\Windows\CurrentVersion\Run'
driver='HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\{199505b0-b93d-4521-a8c7-897818e0205a}_is1'
owned='"C:\users\tester\AppData\Local\PadRelay-Next\PadRelay-Next.exe" --play'
other='"C:\Portable\PadRelay-Next.exe" --play'
mkdir -p "$old" "$menu" "$base/Desktop"
printf 'legacy shortcut\n' > "$menu/PadRelay.lnk"
printf 'desktop shortcut\n' > "$base/Desktop/PadRelay.lnk"
sha256sum "$menu/PadRelay.lnk" "$base/Desktop/PadRelay.lnk" >legacy.sha
printf 'legacy\n' > "$old/standalone-profiles.json"
wine reg add "$key" /v PadRelay /d legacy /f
install_app() {
    timeout 40 wine 'Z:\test\setup.exe' /VERYSILENT /NORESTART /SUPPRESSMSGBOXES '/LOG=C:\setup.log' "$@" || { tail -20 wine/drive_c/setup.log; exit 1; }
    grep -F 'Driver action: skip-silent' wine/drive_c/setup.log
    test -f "$panel" || { find "$base" -iname '*.lnk'; exit 1; }
    for p in PadRelay-Next.exe PadRelay-Next-CLI.exe SDL3.dll licenses/Rust/INDEX.json; do test -s "$app/$p" || { echo "missing $p"; ls "$app/licenses"; exit 1; }; done
    test ! -e "$app/PadRelayBridge.dll"
    wine "$app/PadRelay-Next-CLI.exe" version
}
check_user() {
    sha256sum -c saved.sha
    sha256sum -c legacy.sha
    wine reg query "$key" /v PadRelay | grep -F legacy
    wine reg query "$driver" /v DisplayVersion /reg:64 | grep 0.9.7
}
remove_app() {
    timeout 40 wine "$app/unins000.exe" /VERYSILENT /NORESTART /SUPPRESSMSGBOXES '/LOG=C:\uninstall.log' || { tail -20 wine/drive_c/uninstall.log; exit 1; }
    for _ in $(seq 1 40); do [ -e "$app" ] || break; sleep 0.25; done
    if [ -e "$app" ] || [ -e "$panel" ] || [ -e "$icon" ]; then
        echo 'Left behind'; ls -la "$app" || :; tail -18 wine/drive_c/uninstall.log; exit 1
    fi
    check_user
}
trap 'echo "Failed on line $LINENO $BASH_COMMAND" >&2' ERR
install_app
test ! -e "$icon"
echo "Default shortcuts OK"
wine "$app/PadRelay-Next-CLI.exe" map l4 x >/dev/null
wine "$app/PadRelay-Next-CLI.exe" export 'C:\test-layout.json'
wine "$app/PadRelay-Next-CLI.exe" validate 'C:\test-layout.json' >/dev/null
sha256sum "$old/standalone-profiles.json" "$prefs" wine/drive_c/test-layout.json >saved.sha
wine reg add "$driver" /v DisplayVersion /d 0.9.7 /f /reg:64
wine reg add "$key" /v 'PadRelay Next' /d "$owned" /f
wine reg query "$key" /v 'PadRelay Next' | grep -F -- "$owned"
install_app /TASKS=desktopicon
test -e "$icon"
check_user
# Simulate upgrading the previous shortcuts with both locations enabled.
mv -- "$panel" "$prior_panel"
mv -- "$icon" "$prior_icon"
install_app
test -f "$icon"
test ! -e "$prior_panel"
test ! -e "$prior_icon"
check_user
mv -- "$panel" "$preview_panel"
mv -- "$icon" "$preview_icon"
install_app
test -f "$icon"
test ! -e "$preview_panel"
test ! -e "$preview_icon"
check_user
remove_app
if wine reg query "$key" /v 'PadRelay Next' >/dev/null 2>&1; then echo 'Left stale sign-in command'; exit 1; fi
wine reg add "$key" /v 'PadRelay Next' /d "$other" /f
printf 'unrelated shortcut\n' > "$prior_panel"
install_app
remove_app
grep -Fx 'unrelated shortcut' "$prior_panel"
wine reg query "$key" /v 'PadRelay Next' |grep -F -- "$other"
# With the simulated Legacy desktop shortcut out of the way, the app has
# its normal name on the desktop as well as in the Start menu.
mv -- "$base/Desktop/PadRelay.lnk" "$base/Desktop/Legacy.lnk"
sha256sum "$menu/PadRelay.lnk" "$base/Desktop/Legacy.lnk" >legacy.sha
icon="$base/Desktop/PadRelay.lnk"
install_app /TASKS=desktopicon
test -f "$icon"
test ! -f "$base/Desktop/PadRelay (2.0).lnk"
remove_app
echo 'Windows package lifecycle passed in Wine'
CHECK
