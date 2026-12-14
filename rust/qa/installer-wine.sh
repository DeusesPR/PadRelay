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
for program in bwrap xvfb-run xauth mawk; do
    command -v "$program" >/dev/null || { echo "Missing test dependency: $program" >&2; exit 1; }
done
(cd "$packages"; sha256sum --check --strict "$setup.sha256")
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work"/etc/{fonts,alternatives}
ln -s /usr/bin/mawk "$work/etc/alternatives/awk"
printf 'tester:x:1100:1100:Test user:/tmp/home:/bin/bash\nroot:x:0:0:root:/root:/bin/bash\n' > "$work/etc/passwd"
printf 'tester:x:1100:\nroot:x:0:\n' > "$work/etc/group"
cp /etc/ld.so.cache "$work/etc/"
cat >"$work/check.sh" <<'CHECK'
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
panel="$base/AppData/Roaming/Microsoft/Windows/Start Menu/Programs/PadRelay Next.lnk"
icon="$base/Desktop/PadRelay Next.lnk"
key='HKCU\Software\Microsoft\Windows\CurrentVersion\Run'
driver='HKLM\Software\Microsoft\Windows\CurrentVersion\Uninstall\{199505b0-b93d-4521-a8c7-897818e0205a}_is1'
owned='"C:\users\tester\AppData\Local\PadRelay-Next\PadRelay-Next.exe" --play'
other='"C:\Portable\PadRelay-Next.exe" --play'
mkdir -p "$old"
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
remove_app
if wine reg query "$key" /v 'PadRelay Next' >/dev/null 2>&1; then echo 'Left stale sign-in command'; exit 1; fi
wine reg add "$key" /v 'PadRelay Next' /d "$other" /f
install_app
remove_app
wine reg query "$key" /v 'PadRelay Next' |grep -F -- "$other"
echo 'Windows package lifecycle passed in Wine'
CHECK

# No network, host display socket, controller devices, program registry,
# or writable host files. Everything the installer creates lives in tmpfs.
timeout -k 5 180 bwrap --unshare-user --unshare-all --uid 1100 --gid 1100 \
    --die-with-parent --new-session --clearenv \
    --ro-bind /usr /usr --symlink usr/bin /bin --symlink usr/sbin /sbin \
    --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
    --ro-bind "$work/etc" /etc --ro-bind /etc/fonts /etc/fonts \
    --ro-bind "$wine_root" /opt/wine-stable \
    --ro-bind "$packages/$setup" /test/setup.exe --ro-bind "$work/check.sh" /test/check.sh \
    --dev /dev --proc /proc --tmpfs /tmp --chmod 1777 /tmp --dir /var --symlink /tmp /var/tmp --dir /run \
    --setenv HOME /tmp/home --setenv USER tester --setenv LOGNAME tester --setenv LC_ALL C.UTF-8 \
    --setenv PATH /opt/wine-stable/bin:/usr/bin:/usr/sbin:/bin --chdir /tmp \
    /usr/bin/xvfb-run -a -s '-screen 0 1600x1000x24' bash /test/check.sh
