#!/usr/bin/env bash
# Extracts a pristine copy of the pinned deps/SDL submodule and applies
# PadRelay's Steam Controller (Triton) patches without modifying deps/SDL.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../.." && pwd)"
SDL_SUBMODULE="${REPO_ROOT}/deps/SDL"
SDL_PIN="ea3042350d3aac4b83ae83047185ba703d8f0a5c"
PATCH_RECONNECT="${REPO_ROOT}/installer/patches/triton-reconnect.patch"
PATCH_GUIDE="${REPO_ROOT}/installer/patches/triton-guide.patch"

EXPECTED_GAMEPAD_SHA256="c7157ee57e185542641e48b3199295628fe302963d73c2743a1b30ace9a5d4bc"
EXPECTED_TRITON_SHA256="e034347891625678af821da5475e6917a583cd167cd891123d63fbebd4ff43a0"

OUT_DIR="${REPO_ROOT}/dist/linux/sdl-src"

if [[ ! -f "${PATCH_RECONNECT}" || ! -f "${PATCH_GUIDE}" ]]; then
    echo "Missing PadRelay SDL patches under installer/patches/." >&2
    exit 1
fi

if [[ -e "${SDL_SUBMODULE}/.git" ]]; then
    ACTUAL_PIN="$(git -C "${SDL_SUBMODULE}" rev-parse HEAD)"
    if [[ "${ACTUAL_PIN}" != "${SDL_PIN}" ]]; then
        echo "deps/SDL is at ${ACTUAL_PIN}, expected pinned commit ${SDL_PIN}." >&2
        exit 1
    fi
    if [[ -n "$(git -C "${SDL_SUBMODULE}" status --porcelain -uno)" ]]; then
        echo "deps/SDL has uncommitted modifications; restore the clean pinned submodule first." >&2
        exit 1
    fi
elif [[ ! -f "${SDL_SUBMODULE}/CMakeLists.txt" ]]; then
    echo "deps/SDL is not initialized. Run: git submodule update --init --depth 1 deps/SDL" >&2
    exit 1
fi

rm -rf "${OUT_DIR}"
mkdir -p "${OUT_DIR}"

TMP_TAR="$(mktemp)"
trap 'rm -f "${TMP_TAR}"' EXIT

INPUTS=(CMakeLists.txt cmake src include LICENSE.txt build-scripts)

if [[ -e "${SDL_SUBMODULE}/.git" ]]; then
    git -C "${SDL_SUBMODULE}" -c core.autocrlf=false archive --format=tar --output="${TMP_TAR}" "${SDL_PIN}" -- "${INPUTS[@]}"
else
    tar -cf "${TMP_TAR}" -C "${SDL_SUBMODULE}" "${INPUTS[@]}"
fi

tar -xf "${TMP_TAR}" -C "${OUT_DIR}"

# Prevent git apply from walking upward into the parent repository
GIT_CEILING_DIRECTORIES="$(dirname -- "${OUT_DIR}")" \
    git -C "${OUT_DIR}" -c core.autocrlf=false apply --no-index --whitespace=error \
        "${PATCH_RECONNECT}" "${PATCH_GUIDE}"

ACTUAL_GAMEPAD_SHA256="$(sha256sum "${OUT_DIR}/src/joystick/SDL_gamepad.c" | awk '{print $1}')"
ACTUAL_TRITON_SHA256="$(sha256sum "${OUT_DIR}/src/joystick/hidapi/SDL_hidapi_steam_triton.c" | awk '{print $1}')"

if [[ "${ACTUAL_GAMEPAD_SHA256}" != "${EXPECTED_GAMEPAD_SHA256}" ]]; then
    echo "Patched SDL_gamepad.c SHA-256 mismatch: got ${ACTUAL_GAMEPAD_SHA256}" >&2
    exit 1
fi
if [[ "${ACTUAL_TRITON_SHA256}" != "${EXPECTED_TRITON_SHA256}" ]]; then
    echo "Patched SDL_hidapi_steam_triton.c SHA-256 mismatch: got ${ACTUAL_TRITON_SHA256}" >&2
    exit 1
fi

echo "Prepared and verified patched SDL3 source in ${OUT_DIR}"
