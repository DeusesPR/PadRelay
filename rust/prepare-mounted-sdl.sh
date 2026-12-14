#!/usr/bin/env bash
# Materialize only the pinned SDL source on the Linux filesystem. A Windows
# checkout can have CRLF files that Git for Linux treats as edits. Never touch
# the original worktree, or its index, when preparing the Linux build.
set -euo pipefail
cd "$(dirname "$0")/.."
cache="$1"
pin="$(git -C deps/SDL rev-parse --verify HEAD)"
script=linux/scripts/prepare-sdl.sh
grep -Fxq "SDL_PIN=\"$pin\"" "$script" || { echo "Initialize the pinned SDL submodule." >&2; exit 1; }
patches=(installer/patches/triton-{guide,reconnect}.patch)
key="$(sha256sum "$script" "${patches[@]}" | sha256sum | cut -c1-16)"
out="$cache/sdl-$key"
mkdir -p "$cache"
if [[ ! -d "$out" ]]; then
    tmp="$(mktemp -d "$cache/prepare.XXXXXXXX")"
    trap 'rm -rf -- "$tmp"' EXIT
    mkdir -p "$tmp/deps/SDL" "$tmp/installer/patches" "$tmp/linux/scripts"
    cp "$script" "$tmp/linux/scripts/"
    cp "${patches[@]}" "$tmp/installer/patches/"
    git -C deps/SDL -c core.autocrlf=false archive "$pin" -- CMakeLists.txt cmake src include LICENSE.txt build-scripts |
        tar -xf - -C "$tmp/deps/SDL"
    bash "$tmp/$script" >&2
    (
        cd "$tmp/dist/linux/sdl-src"
        find . -type f -print0 | sort -z | xargs -0 sha256sum
    ) > "$tmp/checksums"
    mv -- "$tmp/checksums" "$tmp/dist/linux/sdl-src/.checksums"
    mv -T -- "$tmp/dist/linux/sdl-src" "$out"
fi
(cd "$out" && sha256sum --quiet --check .checksums >&2)
printf '%s\n' "$out"
