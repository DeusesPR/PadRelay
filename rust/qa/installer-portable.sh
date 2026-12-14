#!/usr/bin/env bash
# Launch the installed editor from its desktop entry as a regular user.
set -euo pipefail
cd "$(dirname "$0")/../.."
archive="dist/rust-next-linux-packages/PadRelay-Next-linux-x86_64.tar.gz"
bash rust/qa/private-installer.sh "$archive" <<'CHECK'
set -euo pipefail
umask 077
trap 'echo "Failed on line $LINENO $BASH_COMMAND" >&2' ERR
# A literal dollar, percent and spaces must reach the installer as data.
export HOME="/tmp/Player 100% \$HOME"
export XDG_RUNTIME_DIR=/tmp/runtime XDG_CONFIG_HOME="$HOME/.config"
export XDG_CACHE_HOME="$HOME/Cache" XDG_DATA_HOME="$HOME/Library Files"
export DBUS_SESSION_BUS_ADDRESS=unix:path=/tmp/no-session SLINT_BACKEND=winit-software
mkdir -p "$HOME" "$XDG_RUNTIME_DIR" "$XDG_CONFIG_HOME/padrelay" "$HOME/Download"
cd "$HOME/Download"
tar -xzf /test/next.tar.gz
cd PadRelay-Next-linux-x86_64
printf 'original\n' >"$XDG_CONFIG_HOME/padrelay/profile.conf"
app="$XDG_DATA_HOME/padrelay-next"
link="$HOME/.local/bin/padrelay-next"
entry="$XDG_DATA_HOME/applications/padrelay-next.desktop"
prefs="$XDG_CONFIG_HOME/PadRelay-Next/preferences.json"
./padrelay-next version
./install.sh
"$link" map l4 x >/dev/null
"$link" export "$HOME/control.json" >/dev/null
"$link" validate "$HOME/control.json" >/dev/null
sha256sum "$prefs" "$HOME/control.json" "$XDG_CONFIG_HOME/padrelay/profile.conf" >/tmp/saved
desktop-file-validate "$entry"
echo 'Starting the menu shortcut'
gio launch "$entry"
python3 -B - <<'PY'
import os, time
from pathlib import Path
from Xlib import display, X
from Xlib.protocol.event import ClientMessage
d=display.Display()
root=d.screen().root
for _ in range(400):
    for w in root.query_tree().children:
        if w.get_wm_name()!="PadRelay Next" or w.get_attributes().map_state!=X.IsViewable:
            continue
        pid=w.get_full_property(d.intern_atom("_NET_WM_PID"),X.AnyPropertyType).value[0]
        binary=Path(f"/proc/{pid}/exe").resolve(strict=True)
        if binary != Path(os.environ["XDG_DATA_HOME"]) / "padrelay-next/lib/padrelay-next":
            raise SystemExit(f"Unexpected menu target {binary}")
        print("Launched the installed executable")
        w.send_event(ClientMessage(window=w,client_type=d.intern_atom('WM_PROTOCOLS'),data=(32,[d.intern_atom('WM_DELETE_WINDOW'),0,0,0,0])))
        d.sync()
        for _ in range(200):
            time.sleep(.02)
            if not Path(f"/proc/{pid}/exe").exists():
                print("Editor closed")
                raise SystemExit()
        raise SystemExit("Editor still running")
    time.sleep(.025)
raise SystemExit("No editor was launched")
PY
./install.sh
sha256sum -c /tmp/saved
mv lib/libSDL3.so.0 lib/hold
if env -u DISPLAY ./padrelay-next version >/tmp/other.log 2>&1; then
    echo 'Broken archive silently launched a different copy' >&2
    exit 1
else
    grep -q 'libSDL3.so.0' /tmp/other.log
fi
mv lib/hold lib/libSDL3.so.0
./install.sh --uninstall
test ! -e "$app"
test ! -e "$entry"
test ! -L "$link"
sha256sum -c /tmp/saved
echo 'Portable lifecycle checks completed'
CHECK
