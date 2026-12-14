#!/usr/bin/env bash
set -euo pipefail
cd "$(dirname "$0")/.."
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$PWD/rust/target}"
out="$PWD/dist/rust-next-linux"
mkdir -p "$out"
bash linux/scripts/prepare-sdl.sh
cmake -S dist/linux/sdl-src -B "$CARGO_TARGET_DIR/sdl" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release -DSDL_SHARED=ON -DSDL_STATIC=OFF \
    -DSDL_UNIX_CONSOLE_BUILD=ON -DSDL_X11=OFF -DSDL_WAYLAND=OFF \
    -DSDL_TEST_LIBRARY=OFF -DSDL_HIDAPI=ON -DSDL_HIDAPI_JOYSTICK=ON -DSDL_HIDAPI_LIBUSB=OFF
cmake --build "$CARGO_TARGET_DIR/sdl" --target SDL3-shared --parallel "${CMAKE_BUILD_PARALLEL_LEVEL:-4}"
cp -L "$CARGO_TARGET_DIR/sdl/libSDL3.so.0" "$out/"
export PADRELAY_CHECK_SDL3_PATH="$out/libSDL3.so.0"
cargo test --manifest-path rust/Cargo.toml --locked --release
cargo build --manifest-path rust/Cargo.toml --locked --release
cp "$CARGO_TARGET_DIR/release/padrelay" "$out/padrelay-next"
cp LICENSE.txt NOTICE.md "$out/"
echo "Ready at $out/padrelay-next"
