#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/../.."
export PATH="$HOME/.cargo/bin:$PATH"
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-${XDG_CACHE_HOME:-$HOME/.cache}/PadRelay-Next/target}"
scale="${1:-1}"
case "$scale" in --login|1|1.25|1.5|2) ;; *) echo 'Use --login or choose 1, 1.25, 1.5 or 2 as the scale.' >&2; exit 1;; esac

if [[ ${2:-} == --packaged ]]; then
    exe=dist/rust-next-linux/padrelay-next
else
    cargo build --manifest-path rust/Cargo.toml --release --locked
    exe="$CARGO_TARGET_DIR/release/padrelay"
fi
if ! command -v Xvfb >/dev/null || ! python3 -c 'import Xlib, ctypes; ctypes.CDLL("libxkbcommon-x11.so.0")'; then
    echo 'Install Xvfb, python3-xlib and libxkbcommon-x11-0 to run the desktop checks.' >&2
    exit 1
fi

if [[ $scale == --login ]]; then
    if ! command -v dbus-daemon >/dev/null || ! command -v desktop-file-validate >/dev/null ||
            ! python3 -c 'import dbus; from gi.repository import Gio, GLib'; then
        echo 'Install dbus-daemon, desktop-file-utils, python3-dbus and python3-gi to run the sign-in checks.' >&2
        exit 1
    fi
    exec python3 -B rust/qa/login_session.py "$exe"
fi

args=()
if [[ ${3:-} == --compare ]]; then
    args+=(--compare "dist/editor-qa/windows-$scale/frames.json")
fi
python3 -B rust/qa/editor_ui.py "$exe" --scale "$scale" --output "dist/editor-qa/linux-$scale" "${args[@]}"
python3 -B rust/qa/photo.py "$exe" --scale "$scale"
