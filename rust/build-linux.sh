#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
default_target="$PWD/rust/target/package"
mounted=false
if [[ "$PWD" == /mnt/[a-z]/* && "$(uname -r)" == *[mM]icrosoft* ]]; then
    default_target="${XDG_CACHE_HOME:-$HOME/.cache}/PadRelay-Next/packages"
    mounted=true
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
out="$PWD/dist/rust-next-linux"
mkdir -p "$out"
if $mounted; then
    src="$(bash rust/prepare-mounted-sdl.sh "$CARGO_TARGET_DIR/sources")"
    build="$src-build"
else
    bash linux/scripts/prepare-sdl.sh
    src=dist/linux/sdl-src
    build="$CARGO_TARGET_DIR/sdl"
fi
cmake -S "$src" -B "$build" -G Ninja \
    -DCMAKE_PROJECT_INCLUDE="$PWD/rust/remap-sdl.cmake" \
    -DCMAKE_BUILD_TYPE=Release -DSDL_SHARED=ON -DSDL_STATIC=OFF \
    -DSDL_UNIX_CONSOLE_BUILD=ON -DSDL_X11=OFF -DSDL_WAYLAND=OFF \
    -DSDL_TEST_LIBRARY=OFF -DSDL_HIDAPI=ON -DSDL_HIDAPI_JOYSTICK=ON -DSDL_HIDAPI_LIBUSB=OFF
cmake --build "$build" --target SDL3-shared --parallel "${CMAKE_BUILD_PARALLEL_LEVEL:-4}"
cp -L "$build/libSDL3.so.0" "$out/"
export PADRELAY_CHECK_SDL3_PATH="$out/libSDL3.so.0"
cargo test --manifest-path rust/Cargo.toml --locked --release
cargo build --manifest-path rust/Cargo.toml --locked --release
cp "$CARGO_TARGET_DIR/release/padrelay" "$out/padrelay-next"
cp LICENSE.txt NOTICE.md "$out/"
echo "Ready at $out/padrelay-next"
