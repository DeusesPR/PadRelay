#!/usr/bin/env bash
# Materialize only the pinned SDL source on the Linux filesystem. A Windows
# checkout can have CRLF files that Git for Linux treats as edits. Never touch
# the original worktree, or its index, when preparing the Linux build.
set -euo pipefail
cd "$(dirname "$0")/.."
cache="$1"
if [[ -e deps/SDL/.git ]]; then
    pin="$(git -C deps/SDL rev-parse --verify HEAD)"
elif [[ -f SOURCE-REVISION.txt && -f deps/SDL/CMakeLists.txt ]]; then
    pin="$(sed -n 's/^SDL \([a-f0-9]\{40\}\)$/\1/p' SOURCE-REVISION.txt)"
    # Keep source releases separate from the cached Git checkout.
    cache="$cache/archive"
else
    echo "Initialize the pinned SDL submodule or use the PadRelay source archive." >&2
    exit 1
fi
script=linux/scripts/prepare-sdl.sh
if [[ ! "$pin" =~ ^[a-f0-9]{40}$ ]] || ! grep -Fxq "SDL_PIN=\"$pin\"" "$script"; then
    echo "The SDL revision does not match the one pinned for PadRelay." >&2
    exit 1
fi
patches=(installer/patches/triton-{guide,reconnect}.patch)
relay_patches=("$PWD"/rust/patches/{steam-slot,triton-linux-access}.patch)
key="$(sha256sum "$script" "${relay_patches[@]}" "${patches[@]}" | sha256sum | cut -c1-16)"
out="$cache/sdl-$key"
mkdir -p "$cache"
if [[ ! -d "$out" ]]; then
    tmp="$(mktemp -d "$cache/prepare.XXXXXXXX")"
    trap 'rm -rf -- "$tmp"' EXIT
    mkdir -p "$tmp/deps/SDL" "$tmp/installer/patches" "$tmp/linux/scripts"
    cp "$script" "$tmp/linux/scripts/"
    cp "${patches[@]}" "$tmp/installer/patches/"
    inputs=(CMakeLists.txt cmake src include LICENSE.txt build-scripts)
    if [[ -e deps/SDL/.git ]]; then
        git -C deps/SDL -c core.autocrlf=false archive "$pin" -- "${inputs[@]}" |
            tar -xf - -C "$tmp/deps/SDL"
    else
        tar -C deps/SDL -cf - "${inputs[@]}" | tar -xf - -C "$tmp/deps/SDL"
    fi
    bash "$tmp/$script" >&2
    GIT_CEILING_DIRECTORIES="$tmp/dist/linux" \
        git -C "$tmp/dist/linux/sdl-src" -c core.autocrlf=false apply --no-index --whitespace=error "${relay_patches[@]}"
    (
        cd "$tmp/dist/linux/sdl-src"
        find . -type f -print0 | sort -z | xargs -0 sha256sum
    ) > "$tmp/checksums"
    mv -- "$tmp/checksums" "$tmp/dist/linux/sdl-src/.checksums"
    mv -T -- "$tmp/dist/linux/sdl-src" "$out" || test -f "$out/.checksums"
fi
(cd "$out" && sha256sum --quiet --check .checksums >&2)
printf '%s\n' "$out"
