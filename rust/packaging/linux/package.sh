#!/usr/bin/env bash
# Package the PadRelay Linux x86_64 preview.
#
# Usage:
#   bash rust/packaging/linux/package.sh [input directory] [output directory]
#
# The input directory is the dist/rust-next-linux tree produced by
# rust/build-linux.sh. It must contain padrelay-next, padrelay-access and
# libSDL3.so.0 side by side. The output directory receives:
#   PadRelay-Next-linux-x86_64.tar.gz and .sha256
#   PadRelay-Next-linux-x86_64.deb and .sha256
#   PadRelay-Next-linux-x86_64.rpm and .sha256
#
# A tilde sorts the release candidate before the final Debian and RPM version.
# The script does not install packages, reload host udev, or modify the input.
set -euo pipefail
umask 022

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../../.." && pwd)"

VERSION="$(sed -n 's/^version = "\([0-9A-Za-z.-]*\)"$/\1/p' "$REPO_ROOT/rust/Cargo.toml")"
[[ "$VERSION" =~ ^[0-9]+\.[0-9]+\.[0-9]+(-[0-9A-Za-z.]+)?$ ]] || {
    echo "Could not read the PadRelay version from Cargo.toml." >&2
    exit 1
}
DEB_VERSION="${VERSION/-/\~}"
RPM_VERSION="$DEB_VERSION"
RPM_RELEASE="1"
ARCHIVE_NAME="PadRelay-Next-linux-x86_64"

die() {
    echo "$*" >&2
    exit 1
}

usage() {
    cat <<EOF
Usage: bash rust/packaging/linux/package.sh [input directory] [output directory]

  input directory   dist/rust-next-linux from rust/build-linux.sh
                    (padrelay-next, padrelay-access and libSDL3.so.0)
  output directory  receives the .tar.gz, .deb, .rpm, and sha256 files

Packages are version ${VERSION} (package version ${DEB_VERSION}).
EOF
}

require_cmd() {
    local cmd="$1"
    local hint="$2"
    command -v "${cmd}" >/dev/null 2>&1 || die "Missing '${cmd}'. ${hint}"
}

install_regular() {
    local src="$1"
    local dest="$2"
    local mode="$3"
    [[ -f "${src}" ]] || die "Missing file: ${src}"
    install -D -m "${mode}" "${src}" "${dest}"
    if [[ -L "${dest}" || ! -f "${dest}" ]]; then
        die "Refusing to stage a symlink at ${dest}"
    fi
}

if [[ "${1:-}" == "-h" || "${1:-}" == "--help" ]]; then
    usage
    exit 0
fi
if [[ $# -ne 2 ]]; then
    usage >&2
    exit 1
fi

require_cmd dpkg-deb "Install dpkg (Debian/Ubuntu)."
require_cmd rpmbuild "Install the rpm package."
require_cmd rpm "Install the rpm package."
require_cmd desktop-file-validate "Install desktop-file-utils."
require_cmd tar "Install tar."
require_cmd sha256sum "Install coreutils."
require_cmd md5sum "Install coreutils."
require_cmd python3 "Install Python 3."
require_cmd install "Install coreutils."

INPUT="$(cd -- "$1" && pwd -P)" || die "Input directory does not exist: $1"
mkdir -p -- "$2"
OUTPUT="$(cd -- "$2" && pwd -P)" || die "Could not create output directory: $2"
if [[ "${OUTPUT}" == "${INPUT}" || "${OUTPUT}" == "${INPUT}"/* || "${INPUT}" == "${OUTPUT}"/* ]]; then
    die "Input and output directories must be separate."
fi

[[ -x "${INPUT}/padrelay-next" ]] || die "Input is missing an executable padrelay-next: ${INPUT}/padrelay-next"
[[ -x "${INPUT}/padrelay-access" ]] || die "Rebuild the Linux controller access helper with rust/build-linux.sh."
[[ -f "${INPUT}/libSDL3.so.0" ]] || die "Input is missing libSDL3.so.0 beside padrelay-next: ${INPUT}/libSDL3.so.0"
if cmp -s "${SCRIPT_DIR}/padrelay-next.sh" "${INPUT}/padrelay-next"; then
    die "Input padrelay-next is the launcher script. Pass the directory that contains the application binary and libSDL3.so.0."
fi

for repo_file in LICENSE.txt NOTICE.md; do
    [[ -f "${REPO_ROOT}/${repo_file}" && ! -L "${REPO_ROOT}/${repo_file}" ]] || die "Missing repository ${repo_file}"
    if [[ -f "${INPUT}/${repo_file}" ]] && ! cmp -s "${INPUT}/${repo_file}" "${REPO_ROOT}/${repo_file}"; then
        die "Input ${repo_file} does not match the repository copy."
    fi
done

SDL_SRC="${REPO_ROOT}/deps/SDL"
[[ -f "${SDL_SRC}/LICENSE.txt" ]] || die "Missing ${SDL_SRC}/LICENSE.txt. Initialize the SDL submodule before packaging."
[[ -f "${SDL_SRC}/src/libm/s_atan.c" ]] || die "Missing SDL fdlibm source used for the license notice."

SDL_PIN="$(sed -n 's/^SDL_PIN="\([0-9a-f]\{40\}\)".*/\1/p' "${REPO_ROOT}/linux/scripts/prepare-sdl.sh" | head -n 1)"
[[ "${SDL_PIN}" =~ ^[0-9a-f]{40}$ ]] || die "Could not read the pinned SDL revision."

LOGO_DIR="${REPO_ROOT}/assets/logo"
[[ -f "${LOGO_DIR}/padrelay-256.png" ]] || die "Missing ${LOGO_DIR}/padrelay-256.png"
[[ -f "${REPO_ROOT}/rust/Cargo.lock" ]] || die "Missing rust/Cargo.lock"

desktop-file-validate "${SCRIPT_DIR}/padrelay-next.desktop"
sh -n "${SCRIPT_DIR}/deb-postinst.sh"
sh -n "${SCRIPT_DIR}/deb-prerm.sh"
sh -n "${SCRIPT_DIR}/deb-postrm.sh"
bash -n "${SCRIPT_DIR}/padrelay-next.sh"
bash -n "${SCRIPT_DIR}/install.sh"
bash -n "${SCRIPT_DIR}/setup-udev.sh"

WORK_DIR="$(mktemp -d /tmp/padrelay-next-pkg.XXXXXXXX)"
trap 'rm -rf -- "${WORK_DIR}"' EXIT
# Keep Cargo and rustup on the same offline cache as the editor build.
export RUSTUP_HOME="${RUSTUP_HOME:-$HOME/.rustup}"
export CARGO_HOME="${CARGO_HOME:-$HOME/.cargo}"
export PATH="$CARGO_HOME/bin:$PATH"
export HOME="${WORK_DIR}/home"
mkdir -p "${HOME}"
unset XDG_CONFIG_HOME XDG_DATA_HOME XDG_CACHE_HOME || true

if GIT_COMMIT="$(git -C "${REPO_ROOT}" rev-parse HEAD 2>/dev/null)" && [[ "${GIT_COMMIT}" =~ ^[0-9a-f]{40}$ ]]; then
    :
else
    GIT_COMMIT="unknown"
fi

HOLD="${WORK_DIR}/hold"
mkdir -p "${HOLD}"
install_regular "${INPUT}/padrelay-next" "${HOLD}/padrelay-next" 0755
install_regular "${INPUT}/padrelay-access" "${HOLD}/padrelay-access" 0755
install_regular "${INPUT}/libSDL3.so.0" "${HOLD}/libSDL3.so.0" 0644
BIN_SHA="$(sha256sum "${HOLD}/padrelay-next" | awk '{print $1}')"
ACCESS_SHA="$(sha256sum "${HOLD}/padrelay-access" | awk '{print $1}')"
SO_SHA="$(sha256sum "${HOLD}/libSDL3.so.0" | awk '{print $1}')"

LICENSES="${HOLD}/licenses"
mkdir -p \
    "${LICENSES}/PadRelay" \
    "${LICENSES}/SDL3/hidapi" \
    "${LICENSES}/Rust"
install_regular "${REPO_ROOT}/LICENSE.txt" "${LICENSES}/PadRelay/LICENSE.txt" 0644
install_regular "${REPO_ROOT}/NOTICE.md" "${LICENSES}/PadRelay/NOTICE.md" 0644
install_regular "${SDL_SRC}/LICENSE.txt" "${LICENSES}/SDL3/LICENSE.txt" 0644
for hid in LICENSE.txt LICENSE-bsd.txt LICENSE-gpl3.txt LICENSE-orig.txt; do
    if [[ -f "${SDL_SRC}/src/hidapi/${hid}" ]]; then
        install_regular "${SDL_SRC}/src/hidapi/${hid}" "${LICENSES}/SDL3/hidapi/${hid}" 0644
    fi
done
sed -n '2,11p' "${SDL_SRC}/src/libm/s_atan.c" > "${LICENSES}/SDL3/fdlibm.txt"
[[ -s "${LICENSES}/SDL3/fdlibm.txt" ]] || die "SDL fdlibm notice was empty."
chmod 0644 "${LICENSES}/SDL3/fdlibm.txt"
python3 -B "${REPO_ROOT}/rust/packaging/check_paths.py" "${HOLD}/padrelay-next" "${HOLD}/padrelay-access" "${HOLD}/libSDL3.so.0"
NOTICES="${REPO_ROOT}/rust/packaging/notices"
python3 -B "${NOTICES}/stage_rust_notices.py" --output "${LICENSES}/Rust" \
    --target x86_64-unknown-linux-gnu --desktop --strict-missing
python3 -B "${NOTICES}/check_bundle.py" "${LICENSES}/Rust"
install_regular "${SCRIPT_DIR}/NOTICE-LINUX.md" "${LICENSES}/NOTICE-LINUX.md" 0644

cat > "${HOLD}/SOURCE-REVISION.txt" <<EOF
PadRelay-Next ${VERSION}
Package-Version ${DEB_VERSION}
PadRelay-Commit ${GIT_COMMIT}
SDL ${SDL_PIN}
Binary-SHA256 ${BIN_SHA}
Access-SHA256 ${ACCESS_SHA}
SDL-Library-SHA256 ${SO_SHA}
EOF
chmod 0644 "${HOLD}/SOURCE-REVISION.txt"

{
    echo "PadRelay runtime notes"
    echo "The executable loads libSDL3.so.0 by path from its own directory."
    if command -v readelf >/dev/null 2>&1 && readelf -h "${HOLD}/padrelay-next" >/dev/null 2>&1; then
        echo
        echo "Executable NEEDED:"
        readelf -d "${HOLD}/padrelay-next" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p'
        echo
        echo "libSDL3.so.0 NEEDED:"
        readelf -d "${HOLD}/libSDL3.so.0" | sed -n 's/.*Shared library: \[\(.*\)\]/\1/p'
    else
        echo "readelf did not inspect this executable."
    fi
} > "${HOLD}/RUNTIME-NOTES.txt"
chmod 0644 "${HOLD}/RUNTIME-NOTES.txt"

install_icons() {
    local dest_root="$1"
    local list_file="$2"
    : > "${list_file}"
    local size rel
    for size in 16 24 32 48 64 128 256; do
        if [[ -f "${LOGO_DIR}/padrelay-${size}.png" ]]; then
            rel="/usr/share/icons/hicolor/${size}x${size}/apps/padrelay-next.png"
            install_regular "${LOGO_DIR}/padrelay-${size}.png" "${dest_root}${rel}" 0644
            printf '%s\n' "${rel}" >> "${list_file}"
            install_regular "${LOGO_DIR}/padrelay-${size}.png" \
                "${PORTABLE}/packaging/icons/padrelay-next-${size}.png" 0644
        fi
    done
    if [[ -f "${LOGO_DIR}/padrelay.svg" ]]; then
        rel="/usr/share/icons/hicolor/scalable/apps/padrelay-next.svg"
        install_regular "${LOGO_DIR}/padrelay.svg" "${dest_root}${rel}" 0644
        printf '%s\n' "${rel}" >> "${list_file}"
        install_regular "${LOGO_DIR}/padrelay.svg" \
            "${PORTABLE}/packaging/icons/padrelay-next.svg" 0644
    fi
    [[ -s "${list_file}" ]] || die "No logo icons were staged."
}

copy_shared_docs() {
    local dest="$1"
    mkdir -p "${dest}"
    install_regular "${SCRIPT_DIR}/PREVIEW.md" "${dest}/PREVIEW.md" 0644
    install_regular "${SCRIPT_DIR}/PREVIEW.md" "${dest}/README.md" 0644
    install_regular "${SCRIPT_DIR}/NOTICE-LINUX.md" "${dest}/NOTICE-LINUX.md" 0644
    install_regular "${HOLD}/SOURCE-REVISION.txt" "${dest}/SOURCE-REVISION.txt" 0644
    install_regular "${HOLD}/RUNTIME-NOTES.txt" "${dest}/RUNTIME-NOTES.txt" 0644
    mkdir -p "${dest}/licenses"
    cp -a "${LICENSES}/." "${dest}/licenses/"
    find "${dest}/licenses" -type d -exec chmod 0755 {} +
    find "${dest}/licenses" -type f -exec chmod 0644 {} +
}

echo "==> Staging portable archive"
PORTABLE="${WORK_DIR}/${ARCHIVE_NAME}"
mkdir -p "${PORTABLE}/lib" "${PORTABLE}/packaging/icons"
install_regular "${SCRIPT_DIR}/padrelay-next.sh" "${PORTABLE}/padrelay-next" 0755
install_regular "${SCRIPT_DIR}/install.sh" "${PORTABLE}/install.sh" 0755
install_regular "${HOLD}/padrelay-next" "${PORTABLE}/lib/padrelay-next" 0755
install_regular "${HOLD}/libSDL3.so.0" "${PORTABLE}/lib/libSDL3.so.0" 0644
install_regular "${SCRIPT_DIR}/setup-udev.sh" "${PORTABLE}/packaging/setup-udev.sh" 0755
install_regular "${HOLD}/padrelay-access" "${PORTABLE}/packaging/padrelay-access" 0755
for unit in padrelay-next-input.socket padrelay-next-input@.service; do
    install_regular "${SCRIPT_DIR}/$unit" "${PORTABLE}/packaging/$unit" 0644
done
(
    cd "${PORTABLE}/packaging"
    sed -i 's|^ExecStart=/usr/lib/|ExecStart=/usr/local/lib/|' padrelay-next-input@.service
    sed 's|/usr/lib/padrelay-next/padrelay-access|/usr/local/lib/padrelay-next/padrelay-access|g' \
        "${SCRIPT_DIR}/99-padrelay-next-access.rules" > 99-padrelay-next-access.rules
    chmod 0644 99-padrelay-next-access.rules
    access_sha=$(sha256sum padrelay-access padrelay-next-input.socket padrelay-next-input@.service 99-padrelay-next-access.rules | sha256sum | cut -d' ' -f1)
    sed -i "s/^ACCESS_SHA=.*/ACCESS_SHA=$access_sha/" setup-udev.sh
)
install_regular "${SCRIPT_DIR}/60-padrelay-next.rules" "${PORTABLE}/packaging/60-padrelay-next.rules" 0644
install_regular "${SCRIPT_DIR}/padrelay-next-uinput.conf" "${PORTABLE}/packaging/padrelay-next-uinput.conf" 0644
install_regular "${SCRIPT_DIR}/padrelay-next.desktop" "${PORTABLE}/packaging/padrelay-next.desktop" 0644
install_regular "${LOGO_DIR}/padrelay-256.png" "${PORTABLE}/icon.png" 0644
copy_shared_docs "${PORTABLE}"

echo "==> Building shared payload"
PAYLOAD="${WORK_DIR}/payload"
mkdir -p \
    "${PAYLOAD}/usr/lib/padrelay-next" \
    "${PAYLOAD}/usr/bin" \
    "${PAYLOAD}/usr/share/applications" \
    "${PAYLOAD}/usr/share/metainfo" \
    "${PAYLOAD}/usr/share/doc/padrelay-next" \
    "${PAYLOAD}/usr/lib/udev/rules.d" \
    "${PAYLOAD}/usr/lib/modules-load.d"
install_regular "${HOLD}/padrelay-next" "${PAYLOAD}/usr/lib/padrelay-next/padrelay-next" 0755
install_regular "${HOLD}/padrelay-access" "${PAYLOAD}/usr/lib/padrelay-next/padrelay-access" 0755
for unit in padrelay-next-input.socket padrelay-next-input@.service; do
    install_regular "${SCRIPT_DIR}/$unit" "${PAYLOAD}/usr/lib/systemd/system/$unit" 0644
done
install_regular "${HOLD}/libSDL3.so.0" "${PAYLOAD}/usr/lib/padrelay-next/libSDL3.so.0" 0644
install_regular "${SCRIPT_DIR}/padrelay-next.sh" "${PAYLOAD}/usr/bin/padrelay-next" 0755
install_regular "${LOGO_DIR}/padrelay-256.png" "${PAYLOAD}/usr/lib/padrelay-next/icon.png" 0644
install_regular "${HOLD}/SOURCE-REVISION.txt" "${PAYLOAD}/usr/lib/padrelay-next/SOURCE-REVISION.txt" 0644
install_regular "${SCRIPT_DIR}/padrelay-next.desktop" \
    "${PAYLOAD}/usr/share/applications/padrelay-next.desktop" 0644
install_regular "${SCRIPT_DIR}/io.github.deusespr.padrelay-next.metainfo.xml" \
    "${PAYLOAD}/usr/share/metainfo/io.github.deusespr.padrelay-next.metainfo.xml" 0644
install_regular "${SCRIPT_DIR}/60-padrelay-next.rules" \
    "${PAYLOAD}/usr/lib/udev/rules.d/60-padrelay-next.rules" 0644
install_regular "${SCRIPT_DIR}/99-padrelay-next-access.rules" \
    "${PAYLOAD}/usr/lib/udev/rules.d/99-padrelay-next-access.rules" 0644
install_regular "${SCRIPT_DIR}/padrelay-next-uinput.conf" \
    "${PAYLOAD}/usr/lib/modules-load.d/padrelay-next-uinput.conf" 0644
copy_shared_docs "${PAYLOAD}/usr/share/doc/padrelay-next"
cat > "${PAYLOAD}/usr/share/doc/padrelay-next/copyright" <<'EOF'
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: PadRelay
Source: https://github.com/DeusesPR/PadRelay

Files: *
Copyright: 2025-2026 Peter Repukat (Alia5)
           2026 PadRelay contributors
License: GPL-3.0-only
 PadRelay project source is GPL-3.0-or-later. This preview binary is
 distributed under GPL-3.0-only because it links Slint under GPL-3.0-only.
 The GPL text is in /usr/share/common-licenses/GPL-3 and under
 /usr/share/doc/padrelay-next/licenses/PadRelay/LICENSE.txt.
 Third-party notices are under /usr/share/doc/padrelay-next/licenses/.
EOF
chmod 0644 "${PAYLOAD}/usr/share/doc/padrelay-next/copyright"

ICON_LIST="${WORK_DIR}/icons.list"
install_icons "${PAYLOAD}" "${ICON_LIST}"
desktop-file-validate "${PAYLOAD}/usr/share/applications/padrelay-next.desktop"

rm -f \
    "${OUTPUT}/${ARCHIVE_NAME}.tar.gz" \
    "${OUTPUT}/${ARCHIVE_NAME}.tar.gz.sha256" \
    "${OUTPUT}/${ARCHIVE_NAME}.deb" \
    "${OUTPUT}/${ARCHIVE_NAME}.deb.sha256" \
    "${OUTPUT}/${ARCHIVE_NAME}.rpm" \
    "${OUTPUT}/${ARCHIVE_NAME}.rpm.sha256"

echo "==> Writing portable tarball"
tar --sort=name --owner=0 --group=0 --numeric-owner -czf \
    "${OUTPUT}/${ARCHIVE_NAME}.tar.gz" -C "${WORK_DIR}" "${ARCHIVE_NAME}"
(
    cd -- "${OUTPUT}"
    sha256sum "${ARCHIVE_NAME}.tar.gz" > "${ARCHIVE_NAME}.tar.gz.sha256"
)

echo "==> Building ${DEB_VERSION} Debian package"
DEB_ROOT="${WORK_DIR}/deb-root"
mkdir -p "${DEB_ROOT}/DEBIAN"
cp -a "${PAYLOAD}/." "${DEB_ROOT}/"
INSTALLED_SIZE="$(du -sk "${PAYLOAD}" | awk '{print $1}')"
cat > "${DEB_ROOT}/DEBIAN/control" <<EOF
Package: padrelay-next
Version: ${DEB_VERSION}
Section: utils
Priority: optional
Architecture: amd64
Maintainer: PadRelay Contributors <padrelay@users.noreply.github.com>
Homepage: https://github.com/DeusesPR/PadRelay
Installed-Size: ${INSTALLED_SIZE}
Depends: libc6 (>= 2.35), libgcc-s1, libfontconfig1, libx11-6, libx11-xcb1, libxi6, libxcursor1, libdbus-1-3, libwayland-client0, libxkbcommon0, libxkbcommon-x11-0, libudev1, udev, curl, xdg-utils, xdg-desktop-portal
Recommends: hicolor-icon-theme, libpipewire-0.3-0t64 | libpipewire-0.3-0 | libpulse0 | libasound2t64 | libasound2
Description: Preview editor for the 2026 Steam Controller
 PadRelay is a native Linux preview of the Rust and Slint
 editor. It is a separate package from the PadRelay Legacy desktop build
 and leaves that package, its menu entry, and its udev rules in place.
 .
 The editor runs as your desktop user and loads libSDL3.so.0 from the same
 directory as its executable. Settings are stored under PadRelay-Next in
 XDG_CONFIG_HOME, separate from the PadRelay Legacy profile directory.
 A session udev rule can allow access to /dev/uinput and the 2026 Steam
 Controller hidraw devices.
 .
 Try controls offline, import a Steam layout or share controls with
 Windows users. Physical controller play, wireless reconnection and
 rumble still need end-to-end checks on hardware.
EOF
chmod 0644 "${DEB_ROOT}/DEBIAN/control"
install -m 0755 "${SCRIPT_DIR}/deb-postinst.sh" "${DEB_ROOT}/DEBIAN/postinst"
install -m 0755 "${SCRIPT_DIR}/deb-prerm.sh" "${DEB_ROOT}/DEBIAN/prerm"
install -m 0755 "${SCRIPT_DIR}/deb-postrm.sh" "${DEB_ROOT}/DEBIAN/postrm"
(
    cd -- "${DEB_ROOT}"
    find usr -type f -print0 | LC_ALL=C sort -z | xargs -0 md5sum > DEBIAN/md5sums
)
chmod 0644 "${DEB_ROOT}/DEBIAN/md5sums"
dpkg-deb --root-owner-group --build "${DEB_ROOT}" "${OUTPUT}/${ARCHIVE_NAME}.deb" >/dev/null
(
    cd -- "${OUTPUT}"
    sha256sum "${ARCHIVE_NAME}.deb" > "${ARCHIVE_NAME}.deb.sha256"
)

echo "==> Building ${RPM_VERSION} RPM"
RPM_TOP="${WORK_DIR}/rpmbuild"
mkdir -p "${RPM_TOP}/BUILD" "${RPM_TOP}/BUILDROOT" "${RPM_TOP}/RPMS" \
    "${RPM_TOP}/SOURCES" "${RPM_TOP}/SPECS" "${RPM_TOP}/SRPMS" "${WORK_DIR}/rpm-home"
ICON_BLOCK="$(cat "${ICON_LIST}")"
python3 - "${SCRIPT_DIR}/padrelay-next.spec.in" "${RPM_TOP}/SPECS/padrelay-next.spec" \
    "${RPM_VERSION}" "${RPM_RELEASE}" "${PAYLOAD}" "${ICON_BLOCK}" <<'PY'
import pathlib, sys
src, dst, version, release, payload, icons = sys.argv[1:7]
text = pathlib.Path(src).read_text(encoding="utf-8")
text = text.replace("@VERSION@", version)
text = text.replace("@RELEASE@", release)
text = text.replace("@PAYLOAD_DIR@", payload)
text = text.replace("@ICON_FILES@", icons.strip())
pathlib.Path(dst).write_text(text, encoding="utf-8", newline="\n")
PY
env HOME="${WORK_DIR}/rpm-home" rpmbuild \
    --quiet \
    --define "_topdir ${RPM_TOP}" \
    --target x86_64 \
    -bb "${RPM_TOP}/SPECS/padrelay-next.spec"
BUILT_RPM="$(find "${RPM_TOP}/RPMS" -type f -name 'padrelay-next-*.rpm' -print -quit)"
[[ -n "${BUILT_RPM}" && -f "${BUILT_RPM}" ]] || die "rpmbuild did not produce an RPM."
install -m 0644 "${BUILT_RPM}" "${OUTPUT}/${ARCHIVE_NAME}.rpm"
(
    cd -- "${OUTPUT}"
    sha256sum "${ARCHIVE_NAME}.rpm" > "${ARCHIVE_NAME}.rpm.sha256"
)

echo
echo "PadRelay ${VERSION} Linux x86_64 packages (${DEB_VERSION}):"
echo "  ${OUTPUT}/${ARCHIVE_NAME}.tar.gz"
echo "  ${OUTPUT}/${ARCHIVE_NAME}.deb"
echo "  ${OUTPUT}/${ARCHIVE_NAME}.rpm"
cat "${OUTPUT}/${ARCHIVE_NAME}.tar.gz.sha256" \
    "${OUTPUT}/${ARCHIVE_NAME}.deb.sha256" \
    "${OUTPUT}/${ARCHIVE_NAME}.rpm.sha256"
