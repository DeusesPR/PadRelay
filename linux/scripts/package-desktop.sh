#!/usr/bin/env bash
# Assemble the PadRelay Linux x86_64 desktop packages after build-package.sh.
#
# Usage:
#   bash linux/scripts/package-desktop.sh dist/linux/PadRelay-linux-x86_64
#
# Inputs:
#   - Stage directory from build-package.sh (contains bin/padrelay, licenses/, packaging/, install.sh)
#   - linux/gui/*.py (entry: main.py)
#   - standalone/art/{front.png,rear.png}
#   - assets/logo/padrelay-256.png (and multi-size hicolor icons if present)
#
# Outputs (alongside the stage directory, e.g. dist/linux/):
#   - PadRelay-linux-x86_64.tar.gz       (repacked with GUI, artwork, and launchers)
#   - PadRelay-linux-x86_64.tar.gz.sha256
#   - PadRelay-linux-x86_64.deb          (Debian/Ubuntu x86_64 double-click package)
#   - PadRelay-linux-x86_64.deb.sha256
#   - PadRelay-linux-x86_64.rpm          (Fedora/RHEL/openSUSE x86_64 double-click package)
#   - PadRelay-linux-x86_64.rpm.sha256
set -euo pipefail
umask 022

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../.." && pwd)"
LINUX_DIR="${REPO_ROOT}/linux"
PACKAGING_DIR="${LINUX_DIR}/packaging"

STAGE_ARG="${1:-${REPO_ROOT}/dist/linux/PadRelay-linux-x86_64}"
if [[ ! -d "${STAGE_ARG}" ]]; then
    echo "Stage directory does not exist: ${STAGE_ARG}" >&2
    echo "Usage: bash linux/scripts/package-desktop.sh dist/linux/PadRelay-linux-x86_64" >&2
    exit 1
fi
STAGE_DIR="$(cd -- "${STAGE_ARG}" && pwd)"
DIST_ROOT="$(dirname -- "${STAGE_DIR}")"
ARCHIVE_NAME="$(basename -- "${STAGE_DIR}")"

GUI_SRC_DIR="${PADRELAY_GUI_DIR:-${LINUX_DIR}/gui}"
ART_SRC_DIR="${PADRELAY_ART_DIR:-${REPO_ROOT}/standalone/art}"
LOGO_SRC_DIR="${PADRELAY_LOGO_DIR:-${REPO_ROOT}/assets/logo}"

VERSION="${PADRELAY_LINUX_VERSION:-0.3.1}"
RPM_RELEASE_BASE="${PADRELAY_RPM_RELEASE:-1}"

# Derive Debian- and RPM-safe version strings while keeping 0.3.0 clean.
if [[ "${VERSION}" == *-* ]]; then
    BASE_VER="${VERSION%%-*}"
    SUFFIX_VER="${VERSION#*-}"
    SAFE_SUFFIX="$(printf '%s' "${SUFFIX_VER}" | tr -c 'A-Za-z0-9.+~' '.')"
    DEB_VERSION="${BASE_VER}~${SAFE_SUFFIX}"
    RPM_VERSION="${BASE_VER}"
    RPM_RELEASE="${RPM_RELEASE_BASE}.${SAFE_SUFFIX}"
else
    DEB_VERSION="${VERSION}"
    RPM_VERSION="${VERSION}"
    RPM_RELEASE="${RPM_RELEASE_BASE}"
fi

ARCHIVE_PATH="${DIST_ROOT}/${ARCHIVE_NAME}.tar.gz"
DEB_PATH="${DIST_ROOT}/${ARCHIVE_NAME}.deb"
RPM_PATH="${DIST_ROOT}/${ARCHIVE_NAME}.rpm"

require_cmd() {
    local cmd="$1"
    local hint="$2"
    if ! command -v "${cmd}" >/dev/null 2>&1; then
        echo "Missing required packaging tool '${cmd}'. Install via: ${hint}" >&2
        exit 1
    fi
}

echo "==> [1/5] Checking required tools, inputs, and desktop metadata"
require_cmd dpkg-deb "dpkg (Debian/Ubuntu built-in)"
require_cmd rpmbuild "sudo apt-get install -y rpm"
require_cmd desktop-file-validate "sudo apt-get install -y desktop-file-utils"
require_cmd tar "tar"
require_cmd sha256sum "coreutils"
require_cmd md5sum "coreutils"

if [[ ! -x "${STAGE_DIR}/bin/padrelay" ]]; then
    echo "Missing executable CLI binary in stage directory: ${STAGE_DIR}/bin/padrelay" >&2
    echo "Run bash linux/scripts/build-package.sh first." >&2
    exit 1
fi
if [[ ! -f "${GUI_SRC_DIR}/main.py" ]]; then
    echo "Missing GUI entry point: ${GUI_SRC_DIR}/main.py" >&2
    exit 1
fi
for required_art in "${ART_SRC_DIR}/front.png" "${ART_SRC_DIR}/rear.png" "${LOGO_SRC_DIR}/padrelay-256.png"; do
    if [[ ! -f "${required_art}" ]]; then
        echo "Missing required artwork asset: ${required_art}" >&2
        exit 1
    fi
done

desktop-file-validate "${PACKAGING_DIR}/padrelay.desktop"
sh -n "${PACKAGING_DIR}/deb-postinst.sh"
sh -n "${PACKAGING_DIR}/deb-postrm.sh"

echo "==> [2/5] Staging GUI, artwork, and launchers into ${STAGE_DIR}"
rm -rf "${STAGE_DIR}/gui" "${STAGE_DIR}/art" "${STAGE_DIR}/packaging/icons"
mkdir -p \
    "${STAGE_DIR}/gui" \
    "${STAGE_DIR}/art" \
    "${STAGE_DIR}/packaging" \
    "${STAGE_DIR}/packaging/icons"

GUI_FILE_COUNT=0
while IFS= read -r -d '' gui_file; do
    rel="${gui_file#${GUI_SRC_DIR}/}"
    mode="0644"
    if [[ "${rel}" == "main.py" ]] && head -n 1 "${gui_file}" | grep -q '^#!'; then
        mode="0755"
    fi
    install -D -m "${mode}" "${gui_file}" "${STAGE_DIR}/gui/${rel}"
    GUI_FILE_COUNT=$((GUI_FILE_COUNT + 1))
done < <(find "${GUI_SRC_DIR}" -type f ! -path '*/__pycache__/*' ! -name '*.pyc' ! -name '*.pyo' ! -name '.DS_Store' -print0)

if [[ "${GUI_FILE_COUNT}" -eq 0 || ! -f "${STAGE_DIR}/gui/main.py" ]]; then
    echo "No GUI files copied from ${GUI_SRC_DIR}" >&2
    exit 1
fi

install -m 0644 "${ART_SRC_DIR}/front.png" "${STAGE_DIR}/art/front.png"
install -m 0644 "${ART_SRC_DIR}/rear.png" "${STAGE_DIR}/art/rear.png"
install -m 0644 "${LOGO_SRC_DIR}/padrelay-256.png" "${STAGE_DIR}/art/icon.png"
install -m 0644 "${LOGO_SRC_DIR}/padrelay-256.png" "${STAGE_DIR}/icon.png"

install -m 0755 "${PACKAGING_DIR}/padrelay-gui.sh" "${STAGE_DIR}/padrelay-gui"
ln -sfn ../padrelay-gui "${STAGE_DIR}/bin/padrelay-gui"
install -m 0755 "${PACKAGING_DIR}/install.sh" "${STAGE_DIR}/install.sh"
install -m 0644 "${PACKAGING_DIR}/NOTICE-LINUX.md" "${STAGE_DIR}/NOTICE-LINUX.md"
install -m 0644 "${PACKAGING_DIR}/60-padrelay.rules" "${STAGE_DIR}/packaging/60-padrelay.rules"
install -m 0644 "${PACKAGING_DIR}/padrelay-uinput.conf" "${STAGE_DIR}/packaging/padrelay-uinput.conf"
install -m 0755 "${PACKAGING_DIR}/setup-udev.sh" "${STAGE_DIR}/packaging/setup-udev.sh"
install -m 0644 "${PACKAGING_DIR}/padrelay.service" "${STAGE_DIR}/packaging/padrelay.service"
install -m 0644 "${PACKAGING_DIR}/padrelay.desktop" "${STAGE_DIR}/packaging/padrelay.desktop"

for size in 16 24 32 48 64 128 256; do
    if [[ -f "${LOGO_SRC_DIR}/padrelay-${size}.png" ]]; then
        install -m 0644 "${LOGO_SRC_DIR}/padrelay-${size}.png" "${STAGE_DIR}/packaging/icons/padrelay-${size}.png"
    fi
done
if [[ -f "${LOGO_SRC_DIR}/padrelay.svg" ]]; then
    install -m 0644 "${LOGO_SRC_DIR}/padrelay.svg" "${STAGE_DIR}/packaging/icons/padrelay.svg"
fi

if [[ -f "${STAGE_DIR}/SOURCE-REVISION.txt" ]]; then
    awk -v ver="${VERSION}" '
        /^PadRelay-Linux / { print "PadRelay-Linux " ver; found=1; next }
        { print }
        END { if (!found) print "PadRelay-Linux " ver }
    ' "${STAGE_DIR}/SOURCE-REVISION.txt" > "${STAGE_DIR}/SOURCE-REVISION.txt.tmp"
    mv "${STAGE_DIR}/SOURCE-REVISION.txt.tmp" "${STAGE_DIR}/SOURCE-REVISION.txt"
else
    cat > "${STAGE_DIR}/SOURCE-REVISION.txt" <<EOF
PadRelay-Linux ${VERSION}
EOF
fi

echo "==> [3/5] Repacking portable tarball and checksum"
rm -f "${ARCHIVE_PATH}" "${ARCHIVE_PATH}.sha256"
tar --sort=name --owner=0 --group=0 --numeric-owner -czf "${ARCHIVE_PATH}" -C "${DIST_ROOT}" "${ARCHIVE_NAME}"
(cd -- "${DIST_ROOT}" && sha256sum "${ARCHIVE_NAME}.tar.gz" > "${ARCHIVE_NAME}.tar.gz.sha256")

# Build a clean shared FHS payload root for both .deb and .rpm.
WORK_DIR="$(mktemp -d)"
trap 'rm -rf -- "${WORK_DIR}"' EXIT

PAYLOAD_ROOT="${WORK_DIR}/payload"
mkdir -p \
    "${PAYLOAD_ROOT}/usr/lib/padrelay/bin" \
    "${PAYLOAD_ROOT}/usr/lib/padrelay/gui" \
    "${PAYLOAD_ROOT}/usr/lib/padrelay/art" \
    "${PAYLOAD_ROOT}/usr/bin" \
    "${PAYLOAD_ROOT}/usr/share/applications" \
    "${PAYLOAD_ROOT}/usr/share/metainfo" \
    "${PAYLOAD_ROOT}/usr/share/doc/padrelay" \
    "${PAYLOAD_ROOT}/usr/lib/udev/rules.d" \
    "${PAYLOAD_ROOT}/usr/lib/modules-load.d" \
    "${PAYLOAD_ROOT}/usr/lib/systemd/user"

install -m 0755 "${STAGE_DIR}/bin/padrelay" "${PAYLOAD_ROOT}/usr/lib/padrelay/bin/padrelay"
while IFS= read -r -d '' gui_file; do
    rel="${gui_file#${STAGE_DIR}/gui/}"
    mode="0644"
    [[ -x "${gui_file}" ]] && mode="0755"
    install -D -m "${mode}" "${gui_file}" "${PAYLOAD_ROOT}/usr/lib/padrelay/gui/${rel}"
done < <(find "${STAGE_DIR}/gui" -type f -print0)

install -m 0644 "${STAGE_DIR}/art/front.png" "${PAYLOAD_ROOT}/usr/lib/padrelay/art/front.png"
install -m 0644 "${STAGE_DIR}/art/rear.png" "${PAYLOAD_ROOT}/usr/lib/padrelay/art/rear.png"
install -m 0644 "${STAGE_DIR}/art/icon.png" "${PAYLOAD_ROOT}/usr/lib/padrelay/art/icon.png"
install -m 0644 "${STAGE_DIR}/icon.png" "${PAYLOAD_ROOT}/usr/lib/padrelay/icon.png"

if [[ -d "${STAGE_DIR}/licenses" ]]; then
    cp -R "${STAGE_DIR}/licenses" "${PAYLOAD_ROOT}/usr/lib/padrelay/licenses"
    find "${PAYLOAD_ROOT}/usr/lib/padrelay/licenses" -type d -exec chmod 0755 {} +
    find "${PAYLOAD_ROOT}/usr/lib/padrelay/licenses" -type f -exec chmod 0644 {} +
fi

ln -sfn ../lib/padrelay/bin/padrelay "${PAYLOAD_ROOT}/usr/bin/padrelay"
install -m 0755 "${PACKAGING_DIR}/padrelay-gui.sh" "${PAYLOAD_ROOT}/usr/bin/padrelay-gui"

install -m 0644 "${PACKAGING_DIR}/padrelay.desktop" "${PAYLOAD_ROOT}/usr/share/applications/padrelay.desktop"
install -m 0644 "${PACKAGING_DIR}/io.github.deusespr.padrelay.metainfo.xml" \
    "${PAYLOAD_ROOT}/usr/share/metainfo/io.github.deusespr.padrelay.metainfo.xml"

install -m 0644 "${PACKAGING_DIR}/60-padrelay.rules" "${PAYLOAD_ROOT}/usr/lib/udev/rules.d/60-padrelay.rules"
install -m 0644 "${PACKAGING_DIR}/padrelay-uinput.conf" "${PAYLOAD_ROOT}/usr/lib/modules-load.d/padrelay-uinput.conf"
install -m 0644 "${PACKAGING_DIR}/padrelay-system-user.service" "${PAYLOAD_ROOT}/usr/lib/systemd/user/padrelay.service"

ICON_FILES_LIST=()
for size in 16 24 32 48 64 128 256; do
    if [[ -f "${LOGO_SRC_DIR}/padrelay-${size}.png" ]]; then
        rel_icon="/usr/share/icons/hicolor/${size}x${size}/apps/padrelay.png"
        install -D -m 0644 "${LOGO_SRC_DIR}/padrelay-${size}.png" "${PAYLOAD_ROOT}${rel_icon}"
        ICON_FILES_LIST+=("${rel_icon}")
    fi
done
if [[ -f "${LOGO_SRC_DIR}/padrelay.svg" ]]; then
    rel_svg="/usr/share/icons/hicolor/scalable/apps/padrelay.svg"
    install -D -m 0644 "${LOGO_SRC_DIR}/padrelay.svg" "${PAYLOAD_ROOT}${rel_svg}"
    ICON_FILES_LIST+=("${rel_svg}")
fi
if [[ "${#ICON_FILES_LIST[@]}" -eq 0 ]]; then
    rel_fallback="/usr/share/icons/hicolor/256x256/apps/padrelay.png"
    install -D -m 0644 "${STAGE_DIR}/art/icon.png" "${PAYLOAD_ROOT}${rel_fallback}"
    ICON_FILES_LIST+=("${rel_fallback}")
fi

for doc_file in README.md NOTICE-LINUX.md SOURCE-REVISION.txt; do
    if [[ -f "${STAGE_DIR}/${doc_file}" ]]; then
        install -m 0644 "${STAGE_DIR}/${doc_file}" "${PAYLOAD_ROOT}/usr/share/doc/padrelay/${doc_file}"
    fi
done
cat > "${PAYLOAD_ROOT}/usr/share/doc/padrelay/copyright" <<'EOF'
Format: https://www.debian.org/doc/packaging-manuals/copyright-format/1.0/
Upstream-Name: PadRelay
Source: https://github.com/DeusesPR/PadRelay

Files: *
Copyright: 2025-2026 Peter Repukat (Alia5)
           2026 PadRelay contributors
License: GPL-3.0-or-later
 On Debian systems, the complete text of the GNU General Public License
 version 3 can be found in /usr/share/common-licenses/GPL-3, and bundled
 project & SDL3 third-party notices are installed under /usr/lib/padrelay/licenses/.
EOF
chmod 0644 "${PAYLOAD_ROOT}/usr/share/doc/padrelay/copyright"

echo "==> [4/5] Building Debian/Ubuntu x86_64 package (.deb)"
DEB_ROOT="${WORK_DIR}/deb-root"
mkdir -p "${DEB_ROOT}/DEBIAN"
cp -a "${PAYLOAD_ROOT}/." "${DEB_ROOT}/"

INSTALLED_SIZE="$(du -sk "${PAYLOAD_ROOT}" | awk '{print $1}')"
cat > "${DEB_ROOT}/DEBIAN/control" <<EOF
Package: padrelay
Version: ${DEB_VERSION}
Section: utils
Priority: optional
Architecture: amd64
Maintainer: PadRelay Contributors <padrelay@users.noreply.github.com>
Homepage: https://github.com/DeusesPR/PadRelay
Installed-Size: ${INSTALLED_SIZE}
Depends: python3 (>= 3.10), python3-gi, python3-gi-cairo, python3-cairo, gir1.2-gtk-3.0, libc6 (>= 2.35), libstdc++6
Recommends: hicolor-icon-theme, udev, python3-xlib, pulseaudio-utils
Description: Use your 2026 Steam Controller as an Xbox 360 gamepad
 PadRelay relays the 2026 Steam Controller (USB-C, Wireless Puck, or
 Bluetooth LE) as a standard Xbox 360 virtual controller on Linux without
 requiring Steam.
 .
 Includes both the desktop graphical interface (padrelay-gui) and the
 command-line relay/configuration tool (padrelay), with automatic safe
 udev/uinput setup on install and clean removal on uninstall while
 preserving personal configuration profiles.
EOF
chmod 0644 "${DEB_ROOT}/DEBIAN/control"

install -m 0755 "${PACKAGING_DIR}/deb-postinst.sh" "${DEB_ROOT}/DEBIAN/postinst"
install -m 0755 "${PACKAGING_DIR}/deb-postrm.sh" "${DEB_ROOT}/DEBIAN/postrm"

(
    cd -- "${DEB_ROOT}"
    find usr -type f -print0 | LC_ALL=C sort -z | xargs -0 md5sum > DEBIAN/md5sums
)
chmod 0644 "${DEB_ROOT}/DEBIAN/md5sums"

rm -f "${DEB_PATH}" "${DEB_PATH}.sha256"
dpkg-deb --root-owner-group --build "${DEB_ROOT}" "${DEB_PATH}" >/dev/null
(cd -- "${DIST_ROOT}" && sha256sum "${ARCHIVE_NAME}.deb" > "${ARCHIVE_NAME}.deb.sha256")

echo "==> [5/5] Building Fedora/RHEL/openSUSE x86_64 package (.rpm)"
RPM_TOPDIR="${WORK_DIR}/rpmbuild"
mkdir -p \
    "${RPM_TOPDIR}/BUILD" \
    "${RPM_TOPDIR}/BUILDROOT" \
    "${RPM_TOPDIR}/RPMS" \
    "${RPM_TOPDIR}/SOURCES" \
    "${RPM_TOPDIR}/SPECS" \
    "${RPM_TOPDIR}/SRPMS"

ICON_FILES_BLOCK="$(printf '%s\n' "${ICON_FILES_LIST[@]}")"
SPEC_FILE="${RPM_TOPDIR}/SPECS/padrelay.spec"

python3 - "${PACKAGING_DIR}/padrelay.spec.in" "${SPEC_FILE}" "${RPM_VERSION}" "${RPM_RELEASE}" "${PAYLOAD_ROOT}" "${ICON_FILES_BLOCK}" <<'PYEOF'
import pathlib, sys
src, dst, ver, rel, payload, icons = sys.argv[1:7]
text = pathlib.Path(src).read_text(encoding="utf-8")
text = text.replace("@VERSION@", ver)
text = text.replace("@RELEASE@", rel)
text = text.replace("@PAYLOAD_DIR@", payload)
text = text.replace("@ICON_FILES@", icons.strip())
pathlib.Path(dst).write_text(text, encoding="utf-8")
PYEOF

rpmbuild \
    --quiet \
    --define "_topdir ${RPM_TOPDIR}" \
    --target x86_64 \
    -bb "${SPEC_FILE}"

BUILT_RPM="$(find "${RPM_TOPDIR}/RPMS" -type f -name 'padrelay-*.rpm' | head -n 1)"
if [[ -z "${BUILT_RPM}" || ! -f "${BUILT_RPM}" ]]; then
    echo "rpmbuild succeeded but no output RPM was found under ${RPM_TOPDIR}/RPMS" >&2
    exit 1
fi

rm -f "${RPM_PATH}" "${RPM_PATH}.sha256"
install -m 0644 "${BUILT_RPM}" "${RPM_PATH}"
(cd -- "${DIST_ROOT}" && sha256sum "${ARCHIVE_NAME}.rpm" > "${ARCHIVE_NAME}.rpm.sha256")

echo ""
echo "Built PadRelay Linux x86_64 desktop artifacts (version ${VERSION}):"
echo "  ${ARCHIVE_PATH}"
echo "  ${ARCHIVE_PATH}.sha256"
echo "  ${DEB_PATH}"
echo "  ${DEB_PATH}.sha256"
echo "  ${RPM_PATH}"
echo "  ${RPM_PATH}.sha256"
cat "${ARCHIVE_PATH}.sha256" "${DEB_PATH}.sha256" "${RPM_PATH}.sha256"
