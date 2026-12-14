#!/usr/bin/env bash
# Build, test, verify, and package the self-contained PadRelay Linux x86_64 archive.
# Outputs:
#   dist/linux/PadRelay-linux-x86_64.tar.gz
#   dist/linux/PadRelay-linux-x86_64.tar.gz.sha256
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../.." && pwd)"
LINUX_DIR="${REPO_ROOT}/linux"

DIST_ROOT="${REPO_ROOT}/dist/linux"
SDL_SRC_DIR="${DIST_ROOT}/sdl-src"
BUILD_DIR="${DIST_ROOT}/build"
ARCHIVE_NAME="PadRelay-linux-x86_64"
STAGE_DIR="${DIST_ROOT}/${ARCHIVE_NAME}"
ARCHIVE_PATH="${DIST_ROOT}/${ARCHIVE_NAME}.tar.gz"

SDL_PIN="ea3042350d3aac4b83ae83047185ba703d8f0a5c"
VERSION="${PADRELAY_LINUX_VERSION:-0.2.0}"
GIT_COMMIT="${PADRELAY_GIT_COMMIT:-$(git -C "${REPO_ROOT}" rev-parse --short=7 HEAD 2>/dev/null || echo unknown)}"
JOBS="${CMAKE_BUILD_PARALLEL_LEVEL:-$(nproc 2>/dev/null || echo 4)}"

echo "==> [1/6] Preparing pinned SDL3 source with PadRelay receiver patches"
bash "${SCRIPT_DIR}/prepare-sdl.sh"

echo "==> [2/6] Configuring CMake (Release, Ninja)"
cmake -S "${LINUX_DIR}" -B "${BUILD_DIR}" -G Ninja \
    -DCMAKE_BUILD_TYPE=Release \
    -DPADRELAY_SDL_SOURCE_DIR="${SDL_SRC_DIR}" \
    -DPADRELAY_REPO_ROOT="${REPO_ROOT}" \
    -DPADRELAY_LINUX_VERSION="${VERSION}" \
    -DPADRELAY_GIT_COMMIT="${GIT_COMMIT}" \
    -DPADRELAY_SDL_PIN="${SDL_PIN}"

echo "==> [3/6] Compiling padrelay and test binaries"
cmake --build "${BUILD_DIR}" --parallel "${JOBS}"

echo "==> [4/6] Running unit tests, Triton patch tests, and simulated mapping tests"
ctest --test-dir "${BUILD_DIR}" --output-on-failure
bash "${LINUX_DIR}/tests/run_sim_tests.sh" "${BUILD_DIR}/padrelay"

echo "==> [5/6] Verifying binary runtime dependencies"
PADRELAY_BIN="${BUILD_DIR}/padrelay"
strip --strip-unneeded "${PADRELAY_BIN}" || true
LDD_OUT="$(ldd "${PADRELAY_BIN}")"
echo "${LDD_OUT}"
# Reject unexpected non-system shared libraries (SDL3 must be statically linked; libudev is dlopened)
if echo "${LDD_OUT}" | grep -E 'libSDL3|libusb|libgtk|libQt|libX11|libwayland|libncurses' >/dev/null; then
    echo "Unexpected shared library dependency found in padrelay binary!" >&2
    exit 1
fi
if echo "${LDD_OUT}" | grep -F 'not found' >/dev/null; then
    echo "Unresolved shared library dependency in padrelay binary!" >&2
    exit 1
fi

echo "==> [6/6] Staging self-contained archive with licenses and notices"
rm -rf "${STAGE_DIR}" "${ARCHIVE_PATH}" "${ARCHIVE_PATH}.sha256"
mkdir -p \
    "${STAGE_DIR}/bin" \
    "${STAGE_DIR}/packaging" \
    "${STAGE_DIR}/licenses/PadRelay" \
    "${STAGE_DIR}/licenses/SDL3/hidapi"

install -m 0755 "${PADRELAY_BIN}" "${STAGE_DIR}/bin/padrelay"
install -m 0755 "${LINUX_DIR}/packaging/install.sh" "${STAGE_DIR}/install.sh"
install -m 0644 "${LINUX_DIR}/README.md" "${STAGE_DIR}/README.md"
install -m 0644 "${LINUX_DIR}/packaging/NOTICE-LINUX.md" "${STAGE_DIR}/NOTICE-LINUX.md"

install -m 0644 "${LINUX_DIR}/packaging/60-padrelay.rules" "${STAGE_DIR}/packaging/60-padrelay.rules"
install -m 0644 "${LINUX_DIR}/packaging/padrelay-uinput.conf" "${STAGE_DIR}/packaging/padrelay-uinput.conf"
install -m 0755 "${LINUX_DIR}/packaging/setup-udev.sh" "${STAGE_DIR}/packaging/setup-udev.sh"
install -m 0644 "${LINUX_DIR}/packaging/padrelay.service" "${STAGE_DIR}/packaging/padrelay.service"

# Bundle GPL-3.0-or-later, PadRelay NOTICE, and pinned SDL3 / HIDAPI / fdlibm notices
install -m 0644 "${REPO_ROOT}/LICENSE.txt" "${STAGE_DIR}/licenses/PadRelay/LICENSE.txt"
install -m 0644 "${REPO_ROOT}/NOTICE.md" "${STAGE_DIR}/licenses/PadRelay/NOTICE.md"
install -m 0644 "${SDL_SRC_DIR}/LICENSE.txt" "${STAGE_DIR}/licenses/SDL3/LICENSE.txt"
for f in LICENSE.txt LICENSE-bsd.txt LICENSE-gpl3.txt LICENSE-orig.txt; do
    if [[ -f "${SDL_SRC_DIR}/src/hidapi/${f}" ]]; then
        install -m 0644 "${SDL_SRC_DIR}/src/hidapi/${f}" "${STAGE_DIR}/licenses/SDL3/hidapi/${f}"
    fi
done
sed -n '2,11p' "${SDL_SRC_DIR}/src/libm/s_atan.c" > "${STAGE_DIR}/licenses/SDL3/fdlibm.txt"

cat > "${STAGE_DIR}/SOURCE-REVISION.txt" <<EOF
PadRelay-Linux ${VERSION}
PadRelay-Commit ${GIT_COMMIT}
SDL ${SDL_PIN}
EOF

tar --sort=name --owner=0 --group=0 --numeric-owner -czf "${ARCHIVE_PATH}" -C "${DIST_ROOT}" "${ARCHIVE_NAME}"
(cd -- "${DIST_ROOT}" && sha256sum "${ARCHIVE_NAME}.tar.gz" > "${ARCHIVE_NAME}.tar.gz.sha256")

echo ""
echo "Built self-contained archive:"
echo "  ${ARCHIVE_PATH}"
echo "  ${ARCHIVE_PATH}.sha256"
cat "${ARCHIVE_PATH}.sha256"

# Test the distributed executable from an isolated extraction.
SMOKE="$(mktemp -d)"
trap 'rm -rf "$SMOKE"' EXIT
tar -xzf "$ARCHIVE_PATH" -C "$SMOKE"
export HOME="$SMOKE/home"
mkdir -p "$HOME"
EXTRACTED="$SMOKE/$ARCHIVE_NAME"
"$EXTRACTED/bin/padrelay" version
"$EXTRACTED/bin/padrelay" devices
bash "$LINUX_DIR/tests/run_sim_tests.sh" "$EXTRACTED/bin/padrelay"
