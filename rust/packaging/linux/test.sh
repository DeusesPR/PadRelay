#!/usr/bin/env bash
# Isolated checks for the PadRelay Linux packager.
# Builds fixture packages under /tmp, extracts them, and does not install
# them or touch host udev, devices, or private profiles.
set -euo pipefail
umask 022

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../../.." && pwd)"
PACKAGE_SCRIPT="${SCRIPT_DIR}/package.sh"

SCRATCH="$(mktemp -d /tmp/padrelay-next-test.XXXXXXXX)"
chmod 0755 "${SCRATCH}"
trap 'rm -rf -- "${SCRATCH}"' EXIT

fail() {
    echo "FAIL: $*" >&2
    exit 1
}

assert_file() {
    [[ -f "$1" ]] || fail "Expected file to exist: $1"
}

assert_exec() {
    [[ -x "$1" ]] || fail "Expected executable file: $1"
}

assert_not_exists() {
    [[ ! -e "$1" && ! -L "$1" ]] || fail "Expected path not to exist: $1"
}

assert_contains() {
    local haystack="$1"
    local needle="$2"
    local label="${3:-output}"
    grep -Fq -- "${needle}" <<<"${haystack}" \
        || fail "Expected ${label} to contain '${needle}'"
}

assert_not_contains() {
    local haystack="$1"
    local needle="$2"
    local label="${3:-output}"
    if grep -Fq -- "${needle}" <<<"${haystack}"; then
        fail "Expected ${label} to omit '${needle}'"
    fi
}

run_as_user() {
    local target_home="$1"
    shift
    if [[ "${EUID}" -eq 0 ]]; then
        chown -R nobody:nogroup "${target_home}"
        if command -v runuser >/dev/null 2>&1; then
            runuser -u nobody -- env \
                HOME="${target_home}" \
                XDG_DATA_HOME="${target_home}/.local/share" \
                XDG_CONFIG_HOME="${target_home}/.config" \
                "$@"
        else
            su -s /bin/bash nobody -c '
                export HOME="$1"
                export XDG_DATA_HOME="$1/.local/share"
                export XDG_CONFIG_HOME="$1/.config"
                shift
                "$@"
            ' -- _ "${target_home}" "$@"
        fi
    else
        env HOME="${target_home}" \
            XDG_DATA_HOME="${target_home}/.local/share" \
            XDG_CONFIG_HOME="${target_home}/.config" \
            "$@"
    fi
}

snapshot_host() {
    local path
    for path in \
        /etc/udev/rules.d/60-padrelay-next.rules \
        /etc/udev/rules.d/60-padrelay.rules \
        /etc/modules-load.d/padrelay-next-uinput.conf \
        /etc/modules-load.d/padrelay-uinput.conf
    do
        if [[ -e "${path}" ]]; then
            stat -c '%n %F %s %Y' "${path}"
        else
            printf 'ABSENT %s\n' "${path}"
        fi
    done
}

HOST_BEFORE="$(snapshot_host)"

echo "==> [1/10] Checking script syntax, line endings, and desktop metadata"
for sh_file in \
    "${PACKAGE_SCRIPT}" \
    "${SCRIPT_DIR}/padrelay-next.sh" \
    "${SCRIPT_DIR}/install.sh" \
    "${SCRIPT_DIR}/setup-udev.sh" \
    "${SCRIPT_DIR}/test.sh"
do
    bash -n "${sh_file}"
    if grep -q $'\r' "${sh_file}"; then
        fail "CRLF line ending detected in ${sh_file}"
    fi
done
for sh_file in "${SCRIPT_DIR}/deb-postinst.sh" "${SCRIPT_DIR}/deb-prerm.sh" "${SCRIPT_DIR}/deb-postrm.sh"; do
    sh -n "${sh_file}"
    if grep -q $'\r' "${sh_file}"; then
        fail "CRLF line ending detected in ${sh_file}"
    fi
done
desktop-file-validate "${SCRIPT_DIR}/padrelay-next.desktop"
grep -Fxq 'Name=PadRelay' "${SCRIPT_DIR}/padrelay-next.desktop" || fail "Launcher name must be PadRelay"
grep -Fq '<name>PadRelay</name>' "${SCRIPT_DIR}/io.github.deusespr.padrelay-next.metainfo.xml" || fail "Unexpected product name"
if grep -R -n -E 'pkexec|(^|[[:space:];|&])sudo[[:space:]]' \
    "${SCRIPT_DIR}" --exclude 'test.sh' >/dev/null; then
    grep -R -n -E 'pkexec|(^|[[:space:];|&])sudo[[:space:]]' "${SCRIPT_DIR}" --exclude 'test.sh' >&2 || true
    fail "Packaging files must not invoke sudo or pkexec"
fi

echo "==> [2/10] Preparing a synthetic dist/rust-next-linux fixture"
INPUT="${SCRATCH}/input"
mkdir -p "${INPUT}"
cat > "${INPUT}/padrelay-next" <<'EOF'
#!/bin/sh
set -eu
dir=$(CDPATH= cd -- "$(dirname -- "$0")" && pwd)
if [ ! -f "$dir/libSDL3.so.0" ]; then
    echo "missing library beside binary" >&2
    exit 1
fi
printf 'BIN_OK dir=%s args=%s\n' "$dir" "$*"
EOF
chmod 0755 "${INPUT}/padrelay-next"
printf '#!/bin/sh\nexit 1\n' > "${INPUT}/padrelay-access"
chmod 0755 "${INPUT}/padrelay-access"
printf 'sdl-fixture\n' > "${INPUT}/libSDL3.so.0"
install -m 0644 "${REPO_ROOT}/LICENSE.txt" "${INPUT}/LICENSE.txt"
install -m 0644 "${REPO_ROOT}/NOTICE.md" "${INPUT}/NOTICE.md"
INPUT_SHA="$(sha256sum "${INPUT}/padrelay-next" "${INPUT}/libSDL3.so.0" "${INPUT}/LICENSE.txt")"

echo "==> [3/10] Packaging the fixture"
OUTPUT="${SCRATCH}/output"
mkdir -p "${OUTPUT}"
bash "${PACKAGE_SCRIPT}" "${INPUT}" "${OUTPUT}"
AFTER_SHA="$(sha256sum "${INPUT}/padrelay-next" "${INPUT}/libSDL3.so.0" "${INPUT}/LICENSE.txt")"
[[ "${INPUT_SHA}" == "${AFTER_SHA}" ]] || fail "package.sh modified the input directory"

TAR_PATH="${OUTPUT}/PadRelay-Next-linux-x86_64.tar.gz"
DEB_PATH="${OUTPUT}/PadRelay-Next-linux-x86_64.deb"
RPM_PATH="${OUTPUT}/PadRelay-Next-linux-x86_64.rpm"
assert_file "${TAR_PATH}"
assert_file "${TAR_PATH}.sha256"
assert_file "${DEB_PATH}"
assert_file "${DEB_PATH}.sha256"
assert_file "${RPM_PATH}"
assert_file "${RPM_PATH}.sha256"
(
    cd -- "${OUTPUT}"
    sha256sum -c PadRelay-Next-linux-x86_64.tar.gz.sha256
    sha256sum -c PadRelay-Next-linux-x86_64.deb.sha256
    sha256sum -c PadRelay-Next-linux-x86_64.rpm.sha256
)

if bash "${PACKAGE_SCRIPT}" >/dev/null 2>"${SCRATCH}/usage.err"; then
    fail "package.sh should reject a missing invocation"
fi
assert_contains "$(cat "${SCRATCH}/usage.err")" "Usage:" "usage"
if bash "${PACKAGE_SCRIPT}" "${INPUT}" "${INPUT}" >/dev/null 2>"${SCRATCH}/same.err"; then
    fail "package.sh should reject identical input and output directories"
fi

echo "==> [4/10] Checking the portable archive, launcher, notices, and udev files"
TAR_EXTRACT="${SCRATCH}/tar"
mkdir -p "${TAR_EXTRACT}"
tar -xzf "${TAR_PATH}" -C "${TAR_EXTRACT}"
PORTABLE="${TAR_EXTRACT}/PadRelay-Next-linux-x86_64"
assert_exec "${PORTABLE}/padrelay-next"
assert_exec "${PORTABLE}/lib/padrelay-next"
assert_file "${PORTABLE}/lib/libSDL3.so.0"
assert_exec "${PORTABLE}/install.sh"
assert_exec "${PORTABLE}/packaging/setup-udev.sh"
assert_exec "${PORTABLE}/packaging/padrelay-access"
assert_file "${PORTABLE}/packaging/padrelay-next-input.socket"
assert_file "${PORTABLE}/packaging/padrelay-next-input@.service"
assert_file "${PORTABLE}/packaging/60-padrelay-next.rules"
assert_contains "$(cat "${PORTABLE}/packaging/99-padrelay-next-access.rules")" '/usr/local/lib/padrelay-next/padrelay-access --settle' "portable udev hook"
assert_file "${PORTABLE}/packaging/padrelay-next-uinput.conf"
assert_file "${PORTABLE}/packaging/padrelay-next.desktop"
assert_file "${PORTABLE}/packaging/icons/padrelay-next-256.png"
assert_file "${PORTABLE}/packaging/icons/padrelay-next.svg"
assert_file "${PORTABLE}/README.md"
assert_file "${PORTABLE}/NOTICE-LINUX.md"
assert_file "${PORTABLE}/SOURCE-REVISION.txt"
assert_file "${PORTABLE}/licenses/PadRelay/LICENSE.txt"
assert_file "${PORTABLE}/licenses/PadRelay/NOTICE.md"
assert_file "${PORTABLE}/licenses/SDL3/LICENSE.txt"
assert_file "${PORTABLE}/licenses/SDL3/fdlibm.txt"
assert_file "${PORTABLE}/licenses/SDL3/hidapi/LICENSE.txt"
assert_file "${PORTABLE}/licenses/Rust/VERSIONS.txt"
assert_file "${PORTABLE}/licenses/Rust/Inter/OFL.txt"
assert_file "${PORTABLE}/licenses/Rust/std/COPYRIGHT-library.html"
python3 -B "${REPO_ROOT}/rust/packaging/notices/check_bundle.py" "${PORTABLE}/licenses/Rust"
cmp -s "${INPUT}/padrelay-next" "${PORTABLE}/lib/padrelay-next"
cmp -s "${INPUT}/libSDL3.so.0" "${PORTABLE}/lib/libSDL3.so.0"
if cmp -s "${PORTABLE}/padrelay-next" "${PORTABLE}/lib/padrelay-next"; then
    fail "The launcher and the application binary must be different files"
fi
LIB_DIR="$(dirname -- "${PORTABLE}/lib/padrelay-next")"
[[ -f "${LIB_DIR}/libSDL3.so.0" ]] || fail "libSDL3.so.0 is not beside the application binary"

REVISION="$(cat "${PORTABLE}/SOURCE-REVISION.txt")"
assert_contains "${REVISION}" "PadRelay-Next 2.3.2" "SOURCE-REVISION"
assert_contains "${REVISION}" "Package-Version 2.3.2" "SOURCE-REVISION"
assert_contains "${REVISION}" "SDL ea3042350d3aac4b83ae83047185ba703d8f0a5c" "SOURCE-REVISION"
GIT_HEAD="$(git -C "${REPO_ROOT}" rev-parse HEAD)"
assert_contains "${REVISION}" "PadRelay-Commit ${GIT_HEAD}" "SOURCE-REVISION"
assert_contains "$(cat "${PORTABLE}/NOTICE-LINUX.md")" "Peter Repukat" "NOTICE"
assert_contains "$(cat "${PORTABLE}/NOTICE-LINUX.md")" "Alia5" "NOTICE"
assert_contains "$(cat "${PORTABLE}/NOTICE-LINUX.md")" "Sam Lantinga" "NOTICE"
assert_contains "$(cat "${PORTABLE}/NOTICE-LINUX.md")" "GPL-3.0-only" "NOTICE"
assert_contains "$(cat "${PORTABLE}/NOTICE-LINUX.md")" "GPL-3.0-or-later" "NOTICE"
assert_contains "$(cat "${PORTABLE}/NOTICE-LINUX.md")" "Slint 1.19.1" "NOTICE"
assert_contains "$(cat "${PORTABLE}/NOTICE-LINUX.md")" "winit 0.30.13" "NOTICE"
assert_contains "$(cat "${PORTABLE}/NOTICE-LINUX.md")" "Excluded from the Linux package" "NOTICE"
assert_contains "$(cat "${PORTABLE}/NOTICE-LINUX.md")" "VIIPER" "NOTICE"
assert_contains "$(cat "${PORTABLE}/licenses/SDL3/LICENSE.txt")" "Sam Lantinga" "SDL license"
assert_contains "$(cat "${PORTABLE}/licenses/Rust/VERSIONS.txt")" "slint 1.19.1" "VERSIONS"
assert_contains "$(cat "${PORTABLE}/licenses/Rust/VERSIONS.txt")" "libloading 0.8.9" "VERSIONS"
assert_contains "$(cat "${PORTABLE}/README.md")" "2.3.2" "README"
assert_contains "$(cat "${PORTABLE}/README.md")" "PadRelay-Next" "README"
assert_contains "$(cat "${PORTABLE}/README.md")" "libSDL3.so.0" "README"
assert_contains "$(cat "${PORTABLE}/README.md")" "end-to-end" "README"
assert_contains "$(cat "${PORTABLE}/packaging/60-padrelay-next.rules")" 'TAG+="uaccess"' "udev rules"
assert_contains "$(cat "${PORTABLE}/packaging/60-padrelay-next.rules")" "28de:1302" "udev rules"
assert_contains "$(cat "${PORTABLE}/packaging/60-padrelay-next.rules")" "28de:1303" "udev rules"
assert_contains "$(cat "${PORTABLE}/packaging/60-padrelay-next.rules")" "28de:1304" "udev rules"
assert_contains "$(cat "${PORTABLE}/packaging/60-padrelay-next.rules")" "28de:1305" "udev rules"
assert_contains "$(cat "${PORTABLE}/packaging/padrelay-next-uinput.conf")" "uinput" "module load"
assert_not_exists "${PORTABLE}/packaging/60-padrelay.rules"
assert_not_exists "${PORTABLE}/packaging/padrelay.desktop"
assert_not_exists "${PORTABLE}/packaging/padrelay-uinput.conf"

LAUNCH="$(env -u DISPLAY -u WAYLAND_DISPLAY "${PORTABLE}/padrelay-next" --offline extra)"
assert_contains "${LAUNCH}" "BIN_OK dir=${PORTABLE}/lib" "portable launcher"
assert_contains "${LAUNCH}" "args=--offline extra" "portable launcher args"

BROKEN="${SCRATCH}/broken"
mkdir -p "${BROKEN}"
cp -a "${PORTABLE}/." "${BROKEN}/"
rm -f "${BROKEN}/lib/libSDL3.so.0"
if MISSING="$(env -u DISPLAY -u WAYLAND_DISPLAY "${BROKEN}/padrelay-next" 2>&1)"; then
    fail "Launcher should fail when libSDL3.so.0 is missing"
fi
assert_contains "${MISSING}" "libSDL3.so.0" "missing library error"

echo "==> [5/10] Checking .deb metadata, layout, and maintainer scripts"
DEB_INFO="$(dpkg-deb --info "${DEB_PATH}")"
assert_contains "${DEB_INFO}" "Package: padrelay-next" ".deb control"
assert_contains "${DEB_INFO}" "Version: 2.3.2" ".deb control"
assert_contains "${DEB_INFO}" "Architecture: amd64" ".deb control"
assert_contains "${DEB_INFO}" "libfontconfig1" ".deb Depends"
assert_contains "${DEB_INFO}" "libxkbcommon0" ".deb Depends"
assert_contains "${DEB_INFO}" "libxkbcommon-x11-0" ".deb Depends"
assert_contains "${DEB_INFO}" "libwayland-client0" ".deb Depends"
assert_contains "${DEB_INFO}" "libudev1" ".deb Depends"
assert_not_contains "${DEB_INFO}" "python3-gi" ".deb Depends"
if grep -Eq '^ Conflicts:|^ Replaces:|^ Provides:' <<<"${DEB_INFO}"; then
    fail ".deb must not Conflicts, Replaces, or Provides another package"
fi

DEB_CONTENTS="$(dpkg-deb --contents "${DEB_PATH}")"
DEB_PATHS="$(printf '%s\n' "${DEB_CONTENTS}" | awk '{print $NF}')"
for expected in \
    ./usr/lib/padrelay-next/padrelay-next \
    ./usr/lib/padrelay-next/padrelay-access \
    ./usr/lib/systemd/system/padrelay-next-input.socket \
    ./usr/lib/systemd/system/padrelay-next-input@.service \
    ./usr/lib/padrelay-next/libSDL3.so.0 \
    ./usr/bin/padrelay-next \
    ./usr/share/applications/padrelay-next.desktop \
    ./usr/share/metainfo/io.github.deusespr.padrelay-next.metainfo.xml \
    ./usr/share/icons/hicolor/256x256/apps/padrelay-next.png \
    ./usr/share/icons/hicolor/scalable/apps/padrelay-next.svg \
    ./usr/lib/udev/rules.d/60-padrelay-next.rules \
    ./usr/lib/udev/rules.d/99-padrelay-next-access.rules \
    ./usr/lib/modules-load.d/padrelay-next-uinput.conf \
    ./usr/share/doc/padrelay-next/licenses/Rust/INDEX.json \
    ./usr/share/doc/padrelay-next/copyright \
    ./usr/lib/padrelay-next/SOURCE-REVISION.txt
do
    grep -Fxq -- "${expected}" <<<"${DEB_PATHS}" || fail ".deb missing ${expected}"
done
for forbidden in \
    ./usr/bin/padrelay \
    ./usr/bin/padrelay-gui \
    ./usr/share/applications/padrelay.desktop \
    ./usr/lib/udev/rules.d/60-padrelay.rules \
    ./usr/lib/modules-load.d/padrelay-uinput.conf \
    ./usr/lib/systemd/user/padrelay.service \
    ./usr/lib/padrelay
do
    if grep -Fxq -- "${forbidden}" <<<"${DEB_PATHS}"; then
        fail ".deb contains stable path ${forbidden}"
    fi
done
if printf '%s\n' "${DEB_PATHS}" | grep -F 'setup-udev.sh' >/dev/null; then
    fail ".deb must not ship setup-udev.sh"
fi
if printf '%s\n' "${DEB_PATHS}" | grep -F '/etc/udev/' >/dev/null; then
    fail ".deb must not ship /etc/udev files"
fi
if printf '%s\n' "${DEB_CONTENTS}" | awk '$2 != "root/root" { found=1 } END { exit !found }'; then
    fail ".deb contains a file that is not owned by root/root"
fi
if printf '%s\n' "${DEB_CONTENTS}" | awk '{print $1}' | grep 's' >/dev/null; then
    fail ".deb contains a setuid or setgid file"
fi

DEB_EXTRACT="${SCRATCH}/deb"
DEB_CTRL="${SCRATCH}/deb-ctrl"
mkdir -p "${DEB_EXTRACT}" "${DEB_CTRL}"
dpkg-deb -x "${DEB_PATH}" "${DEB_EXTRACT}"
dpkg-deb -e "${DEB_PATH}" "${DEB_CTRL}"
desktop-file-validate "${DEB_EXTRACT}/usr/share/applications/padrelay-next.desktop"
assert_exec "${DEB_CTRL}/postinst"
assert_exec "${DEB_CTRL}/prerm"
assert_exec "${DEB_EXTRACT}/usr/lib/padrelay-next/padrelay-access"
assert_contains "$(cat "${DEB_EXTRACT}/usr/lib/systemd/system/padrelay-next-input@.service")" 'ExecStart=/usr/lib/padrelay-next/padrelay-access'
assert_exec "${DEB_CTRL}/postrm"
assert_file "${DEB_CTRL}/md5sums"
(cd -- "${DEB_EXTRACT}" && md5sum -c "${DEB_CTRL}/md5sums" >/dev/null)
assert_contains "$(cat "${DEB_EXTRACT}/usr/bin/padrelay-next")" "libSDL3.so.0" "deb launcher"
cmp -s "${INPUT}/padrelay-next" "${DEB_EXTRACT}/usr/lib/padrelay-next/padrelay-next"
SO_DIR="$(dirname -- "${DEB_EXTRACT}/usr/lib/padrelay-next/padrelay-next")"
[[ -f "${SO_DIR}/libSDL3.so.0" ]] || fail ".deb binary is not beside libSDL3.so.0"
DEB_LAUNCH="$(env -u DISPLAY -u WAYLAND_DISPLAY "${DEB_EXTRACT}/usr/bin/padrelay-next" --offline)"
assert_contains "${DEB_LAUNCH}" "BIN_OK dir=${DEB_EXTRACT}/usr/lib/padrelay-next" "deb launcher"

MOCK_BIN="${SCRATCH}/mock-bin"
MOCK_LOG="${SCRATCH}/mock-calls.log"
mkdir -p "${MOCK_BIN}"
for tool in systemctl modprobe udevadm update-desktop-database gtk-update-icon-cache; do
    cat > "${MOCK_BIN}/${tool}" <<EOF
#!/bin/sh
printf '%s %s\n' "${tool}" "\$*" >> "${MOCK_LOG}"
exit 0
EOF
    chmod 0755 "${MOCK_BIN}/${tool}"
done
KEEP_HOME="${SCRATCH}/keep-home"
mkdir -p "${KEEP_HOME}/.config/padrelay" "${KEEP_HOME}/.config/PadRelay-Next"
printf 'stable-profile\n' > "${KEEP_HOME}/.config/padrelay/profile.conf"
printf 'next-preferences\n' > "${KEEP_HOME}/.config/PadRelay-Next/preferences.json"
env PATH="${MOCK_BIN}:/usr/bin:/bin" HOME="${KEEP_HOME}" sh "${DEB_CTRL}/postinst" configure
POSTINST_LOG="$(cat "${MOCK_LOG}")"
assert_contains "${POSTINST_LOG}" "modprobe uinput" "postinst"
assert_contains "${POSTINST_LOG}" "udevadm control --reload-rules" "postinst"
assert_contains "${POSTINST_LOG}" "udevadm trigger --subsystem-match=misc --sysname-match=uinput" "postinst"
assert_contains "${POSTINST_LOG}" "udevadm trigger --subsystem-match=hidraw" "postinst"
assert_contains "$(cat "${KEEP_HOME}/.config/padrelay/profile.conf")" "stable-profile" "postinst config"
assert_contains "$(cat "${KEEP_HOME}/.config/PadRelay-Next/preferences.json")" "next-preferences" "postinst config"
: > "${MOCK_LOG}"
env PATH="${MOCK_BIN}:/usr/bin:/bin" HOME="${KEEP_HOME}" sh "${DEB_CTRL}/prerm" remove
env PATH="${MOCK_BIN}:/usr/bin:/bin" HOME="${KEEP_HOME}" sh "${DEB_CTRL}/postrm" remove
assert_contains "$(cat "${MOCK_LOG}")" "udevadm control --reload-rules" "postrm"
env PATH="${MOCK_BIN}:/usr/bin:/bin" HOME="${KEEP_HOME}" sh "${DEB_CTRL}/postrm" purge
assert_contains "$(cat "${KEEP_HOME}/.config/padrelay/profile.conf")" "stable-profile" "postrm config"
assert_contains "$(cat "${KEEP_HOME}/.config/PadRelay-Next/preferences.json")" "next-preferences" "postrm config"

echo "==> [6/10] Checking .rpm metadata and extracted files"
RPM_INFO="$(rpm -qp --info "${RPM_PATH}")"
assert_contains "${RPM_INFO}" "padrelay-next" ".rpm info"
assert_contains "${RPM_INFO}" "2.3.2" ".rpm info"
assert_contains "${RPM_INFO}" "x86_64" ".rpm info"
assert_contains "${RPM_INFO}" "GPL-3.0-only" ".rpm license"
RPM_REQS="$(rpm -qp --requires "${RPM_PATH}")"
assert_contains "${RPM_REQS}" "glibc" ".rpm requires"
assert_contains "${RPM_REQS}" "libxkbcommon" ".rpm requires"
assert_contains "${RPM_REQS}" "libwayland-client" ".rpm requires"
assert_not_contains "${RPM_REQS}" "python3-gobject" ".rpm requires"
RPM_SCRIPTS="$(rpm -qp --scripts "${RPM_PATH}")"
assert_contains "${RPM_SCRIPTS}" "modprobe uinput" ".rpm scripts"
assert_contains "${RPM_SCRIPTS}" "udevadm control --reload-rules" ".rpm scripts"
RPM_FILES="$(rpm -qpl "${RPM_PATH}")"
for expected in \
    /usr/lib/padrelay-next/padrelay-next \
    /usr/lib/padrelay-next/padrelay-access \
    /usr/lib/systemd/system/padrelay-next-input.socket \
    /usr/lib/systemd/system/padrelay-next-input@.service \
    /usr/lib/padrelay-next/libSDL3.so.0 \
    /usr/bin/padrelay-next \
    /usr/share/applications/padrelay-next.desktop \
    /usr/share/icons/hicolor/256x256/apps/padrelay-next.png \
    /usr/lib/udev/rules.d/60-padrelay-next.rules \
    /usr/lib/udev/rules.d/99-padrelay-next-access.rules \
    /usr/lib/modules-load.d/padrelay-next-uinput.conf
do
    assert_contains "${RPM_FILES}" "${expected}" ".rpm files"
done
for forbidden in \
    /usr/bin/padrelay \
    /usr/bin/padrelay-gui \
    /usr/share/applications/padrelay.desktop \
    /usr/lib/udev/rules.d/60-padrelay.rules \
    /usr/lib/modules-load.d/padrelay-uinput.conf \
    /usr/lib/systemd/user/padrelay.service
do
    if grep -Fxq -- "${forbidden}" <<<"${RPM_FILES}"; then
        fail ".rpm contains stable path ${forbidden}"
    fi
done
for forbidden_dir in \
    /usr /usr/bin /usr/lib /usr/share \
    /usr/share/applications /usr/share/metainfo \
    /usr/share/icons /usr/share/icons/hicolor \
    /usr/lib/udev /usr/lib/udev/rules.d \
    /usr/lib/modules-load.d /usr/lib/systemd /usr/lib/systemd/user
do
    if grep -Fxq -- "${forbidden_dir}" <<<"${RPM_FILES}"; then
        fail ".rpm owns shared directory ${forbidden_dir}"
    fi
done
RPM_EXTRACT="${SCRATCH}/rpm"
mkdir -p "${RPM_EXTRACT}"
(cd -- "${RPM_EXTRACT}" && rpm2cpio "${RPM_PATH}" | cpio -id --quiet)
desktop-file-validate "${RPM_EXTRACT}/usr/share/applications/padrelay-next.desktop"
RPM_LAUNCH="$(env -u DISPLAY -u WAYLAND_DISPLAY "${RPM_EXTRACT}/usr/bin/padrelay-next" --from-rpm)"
assert_contains "${RPM_LAUNCH}" "BIN_OK dir=${RPM_EXTRACT}/usr/lib/padrelay-next" "rpm launcher"

echo "==> [7/10] Checking per-user install without touching stable files"
chmod -R a+rX "${SCRATCH}"
FAKE_HOME="${SCRATCH}/home with spaces 80%"
mkdir -p \
    "${FAKE_HOME}/.config/padrelay" \
    "${FAKE_HOME}/.config/PadRelay-Next" \
    "${FAKE_HOME}/.config/systemd/user" \
    "${FAKE_HOME}/.local/bin" \
    "${FAKE_HOME}/.local/share/icons/hicolor/256x256/apps" \
    "${FAKE_HOME}/.local/share/applications"
printf 'stable-profile\n' > "${FAKE_HOME}/.config/padrelay/profile.conf"
printf 'next-preferences\n' > "${FAKE_HOME}/.config/PadRelay-Next/preferences.json"
model="${FAKE_HOME}/.config/PadRelay-Next/controller-3d/controller.mesh"
mkdir -p "$(dirname "$model")"
printf 'user-model\n' > "$model"
printf 'stable-service\n' > "${FAKE_HOME}/.config/systemd/user/padrelay.service"
printf 'stable-icon\n' > "${FAKE_HOME}/.local/share/icons/hicolor/256x256/apps/padrelay.png"
printf '#!/bin/sh\necho stable\n' > "${FAKE_HOME}/.local/bin/padrelay"
chmod 0755 "${FAKE_HOME}/.local/bin/padrelay"

if [[ "${EUID}" -eq 0 ]]; then
    if env HOME="${FAKE_HOME}" bash "${PORTABLE}/install.sh" >/dev/null 2>"${SCRATCH}/root-install.err"; then
        fail "install.sh must refuse to run as root"
    fi
fi
if run_as_user "${FAKE_HOME}" bash "${PORTABLE}/install.sh" --with-service >/dev/null 2>"${SCRATCH}/service.err"; then
    fail "install.sh --with-service must fail"
fi
assert_contains "$(cat "${SCRATCH}/service.err")" "systemd" "service refusal"
assert_not_exists "${FAKE_HOME}/.config/systemd/user/padrelay-next.service"

# An unrelated launcher in the per-user path must be preserved.
printf 'my launcher' > "$FAKE_HOME/.local/bin/padrelay-next"
if run_as_user "$FAKE_HOME" bash "$PORTABLE/install.sh" >/dev/null 2>&1; then fail "Replaced another launcher"; fi
assert_contains "$(cat "$FAKE_HOME/.local/bin/padrelay-next")" "my launcher"
rm "$FAKE_HOME/.local/bin/padrelay-next"

run_as_user "${FAKE_HOME}" bash "${PORTABLE}/install.sh"
USER_APP="${FAKE_HOME}/.local/share/padrelay-next"
assert_exec "${FAKE_HOME}/.local/bin/padrelay-next"
assert_exec "${USER_APP}/lib/padrelay-next"
# A second complete install must not mask damage in a portable copy.
if other="$(run_as_user "$FAKE_HOME" env -u DISPLAY -u WAYLAND_DISPLAY -u PADRELAY_NEXT_ROOT "$BROKEN/padrelay-next" version 2>&1)"; then
    fail "Broken archive used the per-user installation"
fi
assert_contains "$other" "libSDL3.so.0" "unrelated install must be ignored"
assert_file "${USER_APP}/lib/libSDL3.so.0"
assert_file "${FAKE_HOME}/.local/share/applications/padrelay-next.desktop"
assert_file "${FAKE_HOME}/.local/share/icons/hicolor/256x256/apps/padrelay-next.png"
assert_not_exists "${FAKE_HOME}/.local/share/applications/padrelay.desktop"
assert_not_exists "${FAKE_HOME}/.local/bin/padrelay-gui"
if find "${FAKE_HOME}" -name 'setup-udev.sh' | grep -q .; then
    fail "setup-udev.sh must not be copied into the home directory"
fi
desktop-file-validate "${FAKE_HOME}/.local/share/applications/padrelay-next.desktop"
USER_LAUNCH="$(run_as_user "${FAKE_HOME}" env -u DISPLAY -u WAYLAND_DISPLAY \
    "${FAKE_HOME}/.local/bin/padrelay-next" --offline)"
assert_contains "${USER_LAUNCH}" "BIN_OK dir=${USER_APP}/lib" "user launcher"
assert_contains "$(cat "${FAKE_HOME}/.config/padrelay/profile.conf")" "stable-profile" "stable profile"
assert_contains "$(cat "${FAKE_HOME}/.local/bin/padrelay")" "stable" "stable launcher"

assert_contains "$(cat "$FAKE_HOME/.local/share/applications/padrelay-next.desktop")" "80%%"
if python3 -B -c 'from gi.repository import Gio' 2>/dev/null; then
    # GIO resolves the executable as well as validating the desktop file.
    run_as_user "$FAKE_HOME" python3 -B - <<'PYTEST'
from pathlib import Path
from gi.repository import Gio, GLib
entry = Path.home() / ".local/share/applications/padrelay-next.desktop"
app = Gio.DesktopAppInfo.new_from_filename(str(entry))
_, argv = GLib.shell_parse_argv(app.get_commandline().replace("%%", "%"))
assert argv == ["/usr/bin/env", "--", str(Path.home() / ".local/bin/padrelay-next")], argv
PYTEST
fi
# Reinstall over the old form of this launch command too.
sed -i 's|^Exec=/usr/bin/env -- |Exec=|' "$FAKE_HOME/.local/share/applications/padrelay-next.desktop"
run_as_user "$FAKE_HOME" bash "$PORTABLE/install.sh"
printf 'private notes' > "$USER_APP/player.txt"
for action in "" "--uninstall"; do
    if run_as_user "$FAKE_HOME" bash "$PORTABLE/install.sh" ${action:+"$action"} >/dev/null 2>&1; then
        fail "Changed an install containing unrecognized files"
    fi
    assert_contains "$(cat "$USER_APP/player.txt")" "private notes"
done
rm "$USER_APP/player.txt"

mkdir -p "$FAKE_HOME/.config/autostart"
start="$FAKE_HOME/.config/autostart/padrelay-next.desktop"
printf '[Desktop Entry]\nX-PadRelay-Next=true\nExec=/usr/lib/padrelay-next/padrelay-next --play\n' > "$start"
run_as_user "$FAKE_HOME" bash "$PORTABLE/install.sh" --uninstall
assert_file "$start"
run_as_user "$FAKE_HOME" bash "$PORTABLE/install.sh"
printf '[Desktop Entry]\nX-PadRelay-Next=true\nExec=/usr/bin/env -- "%s/lib/padrelay-next" --play\n' "${USER_APP//%/%%}" > "$start"
run_as_user "${FAKE_HOME}" bash "${PORTABLE}/install.sh" --uninstall
assert_not_exists "${USER_APP}"
assert_not_exists "$start"
assert_not_exists "${FAKE_HOME}/.local/bin/padrelay-next"
assert_not_exists "${FAKE_HOME}/.local/share/applications/padrelay-next.desktop"
assert_not_exists "${FAKE_HOME}/.local/share/icons/hicolor/256x256/apps/padrelay-next.png"
assert_file "${FAKE_HOME}/.local/bin/padrelay"
assert_file "${FAKE_HOME}/.local/share/icons/hicolor/256x256/apps/padrelay.png"
assert_file "${FAKE_HOME}/.config/systemd/user/padrelay.service"
assert_contains "$(cat "${FAKE_HOME}/.config/padrelay/profile.conf")" "stable-profile" "preserved stable profile"
assert_contains "$(cat "${FAKE_HOME}/.config/PadRelay-Next/preferences.json")" "next-preferences" "preserved next profile"
assert_contains "$(cat "$model")" "user-model" "preserved controller model"

echo "==> [8/10] Checking prefixed udev setup stays inside the scratch directory"
PREFIX="${SCRATCH}/sysroot"
bash "${PORTABLE}/packaging/setup-udev.sh" --help >/dev/null
bash "${PORTABLE}/packaging/setup-udev.sh" --prefix "${PREFIX}"
assert_file "${PREFIX}/etc/udev/rules.d/60-padrelay-next.rules"
assert_file "${PREFIX}/etc/udev/rules.d/99-padrelay-next-access.rules"
assert_file "${PREFIX}/etc/modules-load.d/padrelay-next-uinput.conf"
assert_exec "$PREFIX/usr/local/lib/padrelay-next/padrelay-access"
assert_file "$PREFIX/usr/local/lib/systemd/system/padrelay-next-input.socket"
assert_contains "$(cat "$PREFIX/usr/local/lib/systemd/system/padrelay-next-input@.service")" 'ExecStart=/usr/local/lib/padrelay-next/padrelay-access'
assert_not_exists "${PREFIX}/etc/udev/rules.d/60-padrelay.rules"
assert_not_exists "${PREFIX}/etc/modules-load.d/padrelay-uinput.conf"
bash "${PORTABLE}/packaging/setup-udev.sh" --prefix "${PREFIX}" --uninstall
assert_not_exists "${PREFIX}/etc/udev/rules.d/60-padrelay-next.rules"
assert_not_exists "${PREFIX}/etc/udev/rules.d/99-padrelay-next-access.rules"
assert_not_exists "${PREFIX}/etc/modules-load.d/padrelay-next-uinput.conf"
assert_not_exists "$PREFIX/usr/local/lib/padrelay-next/padrelay-access"
assert_not_exists "$PREFIX/usr/local/lib/systemd/system/padrelay-next-input.socket"
assert_not_exists "$PREFIX/usr/local/lib/systemd/system/padrelay-next-input@.service"
# Removal after an interrupted installation must leave no privileged parts.
bash "$PORTABLE/packaging/setup-udev.sh" --prefix "$PREFIX"
rm -- "$PREFIX/usr/local/lib/systemd/system/padrelay-next-input.socket"
bash "$PORTABLE/packaging/setup-udev.sh" --prefix "$PREFIX" --uninstall
assert_not_exists "$PREFIX/usr/local/lib/padrelay-next/padrelay-access"
assert_not_exists "$PREFIX/usr/local/lib/systemd/system/padrelay-next-input@.service"
assert_not_exists "$PREFIX/etc/udev/rules.d/99-padrelay-next-access.rules"
printf 'corrupt' >> "$PORTABLE/packaging/padrelay-access"
if bash "$PORTABLE/packaging/setup-udev.sh" --prefix "$PREFIX" >/dev/null 2>&1; then
    fail "Installed an unverified access helper"
fi
assert_not_exists "$PREFIX/usr/local/lib/padrelay-next/padrelay-access"
install -m 0755 "$INPUT/padrelay-access" "$PORTABLE/packaging/padrelay-access"
if bash "${PORTABLE}/packaging/setup-udev.sh" --prefix / >/dev/null 2>"${SCRATCH}/prefix.err"; then
    fail "setup-udev.sh must refuse --prefix /"
fi

# A prefix pointing out of the scratch tree, even through an indirect
# symlink, cannot be used as a staging path.
mkdir -p "$SCRATCH/unrelated/etc"
mkdir -p "$SCRATCH/fake-root"
ln -s "$SCRATCH/unrelated/etc" "$SCRATCH/fake-root/etc"
if bash "$PORTABLE/packaging/setup-udev.sh" --prefix "$SCRATCH/fake-root" >/dev/null 2>&1; then
    fail "Changed a directory outside the chosen root"
fi
assert_not_exists "$SCRATCH/unrelated/etc/modules-load.d"
printf 'custom rules' > "$PREFIX/etc/udev/rules.d/60-padrelay-next.rules"
for action in "" "--uninstall"; do
    if bash "$PORTABLE/packaging/setup-udev.sh" --prefix "$PREFIX" ${action:+"$action"} >/dev/null 2>&1; then
        fail "Changed an existing independent rule"
    fi
    assert_contains "$(cat "$PREFIX/etc/udev/rules.d/60-padrelay-next.rules")" "custom rules"
done

echo "==> [9/10] Checking host device configuration was not modified"
HOST_AFTER="$(snapshot_host)"
[[ "${HOST_BEFORE}" == "${HOST_AFTER}" ]] || fail "Host udev files changed during the test"

echo "==> [10/10] Checking documentation names the packager invocation"
assert_contains "$(cat "${PACKAGE_SCRIPT}")" \
    "bash rust/packaging/linux/package.sh [input directory] [output directory]" \
    "package.sh usage"
assert_contains "$(cat "${SCRIPT_DIR}/README.md")" \
    "bash rust/packaging/linux/package.sh [input directory] [output directory]" \
    "README usage"

echo "PASS: PadRelay Linux packaging tests succeeded."
