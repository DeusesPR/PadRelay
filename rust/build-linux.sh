#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
default_target="$PWD/rust/target/package"
if [[ "$PWD" == /mnt/[a-z]/* && "$(uname -r)" == *[mM]icrosoft* ]]; then
    default_target="${XDG_CACHE_HOME:-$HOME/.cache}/PadRelay-Next/packages"
fi
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$default_target}"
# Keep local build paths out of panic messages. Cargo's encoded flag form
# treats an argument containing spaces as a single flag.
if [[ -z "${CARGO_ENCODED_RUSTFLAGS:-}" && -n "${RUSTFLAGS:-}" ]]; then
    read -r -a existing_flags <<<"$RUSTFLAGS"
    CARGO_ENCODED_RUSTFLAGS="$(IFS=$'\x1f'; echo "${existing_flags[*]}")"
fi
for arg in "$HOME=home" "${CARGO_HOME:-$HOME/.cargo}=cargo" "$PWD=padrelay" "$CARGO_TARGET_DIR=build"; do
    if [[ -n "${CARGO_ENCODED_RUSTFLAGS:-}" ]]; then CARGO_ENCODED_RUSTFLAGS+=$'\x1f'; fi
    CARGO_ENCODED_RUSTFLAGS+="--remap-path-prefix=$arg"
done
export CARGO_ENCODED_RUSTFLAGS
unset PADRELAY_BUILD_REVISION
if [[ -e .git ]] && revision=$(git rev-parse --verify HEAD 2>/dev/null); then
    export PADRELAY_BUILD_REVISION="$revision"
fi
out="$PWD/dist/rust-next-linux"
if (( $# )); then
    [[ $# -eq 2 && $1 == --sdl-only && $2 = /* ]] || { echo 'Expected --sdl-only /absolute/output/path' >&2; exit 1; }
    out="$2"
fi
# A controller-only developer build can still use --sdl-only. For desktop
# packages ensure SDL cannot silently fall back to dummy/disk audio.
if (( ! $# )); then
    if ! pkg-config --exists libudev alsa libpulse 'libpipewire-0.3 >= 0.3.44'; then
        echo 'Desktop builds require pkg-config, libudev-dev, libasound2-dev, libpulse-dev and libpipewire-0.3-dev.' >&2
        exit 1
    fi
fi
mkdir -p "$out"
src="$(bash rust/prepare-linux-sdl.sh "$CARGO_TARGET_DIR/sources")"
build="$src-build"
cmake -S "$src" -B "$build" -G Ninja \
    -DCMAKE_PROJECT_INCLUDE="$PWD/rust/remap-sdl.cmake" \
    -DCMAKE_BUILD_TYPE=Release -DSDL_SHARED=ON -DSDL_STATIC=OFF \
    -DSDL_UNIX_CONSOLE_BUILD=ON -DSDL_X11=OFF -DSDL_WAYLAND=OFF \
    -DSDL_TEST_LIBRARY=OFF -DSDL_HIDAPI=ON -DSDL_HIDAPI_JOYSTICK=ON -DSDL_HIDAPI_LIBUSB=OFF
cmake --build "$build" --target SDL3-shared --parallel "${CMAKE_BUILD_PARALLEL_LEVEL:-4}"
cp -L "$build/libSDL3.so.0" "$out/"
if (( $# )); then exit 0; fi
export PADRELAY_CHECK_SDL3_PATH="$out/libSDL3.so.0"
cargo test --manifest-path rust/Cargo.toml --locked --release
cargo build --manifest-path rust/Cargo.toml --locked --release --bin padrelay --bin padrelay-access
cp "$CARGO_TARGET_DIR/release/padrelay" "$out/padrelay-next"
cp "$CARGO_TARGET_DIR/release/padrelay-access" "$out/padrelay-access"
cp LICENSE.txt NOTICE.md "$out/"
echo "Ready at $out/padrelay-next"
