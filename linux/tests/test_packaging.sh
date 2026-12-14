#!/usr/bin/env bash
# End-to-end scratch verification of PadRelay Linux desktop packaging:
#   - linux/scripts/package-desktop.sh
#   - linux/packaging/{padrelay-gui.sh,install.sh,setup-udev.sh,padrelay.desktop,...}
#   - .tar.gz repack + portable launcher + user install/uninstall fallback
#   - .deb metadata, file tree, permissions, desktop validation, postinst/postrm simulation
#   - .rpm metadata, requires, scripts, file ownership, extraction validation
#   - Security invariants (no root scripts in $HOME, no pkexec/sudo escalation, config preservation)
#
# Runs strictly in an isolated mktemp directory using a synthetic bin/padrelay fixture.
# Never installs to the host system and never modifies repository files.
set -euo pipefail

SCRIPT_DIR="$(cd -- "$(dirname -- "${BASH_SOURCE[0]}")" && pwd)"
REPO_ROOT="$(cd -- "${SCRIPT_DIR}/../.." && pwd)"
PACKAGING_DIR="${REPO_ROOT}/linux/packaging"
PACKAGE_SCRIPT="${REPO_ROOT}/linux/scripts/package-desktop.sh"

SCRATCH="$(mktemp -d)"
chmod 0755 "${SCRATCH}"
trap 'rm -rf -- "${SCRATCH}"' EXIT

run_as_user() {
    local target_home="$1"
    shift
    if [[ "${EUID}" -eq 0 ]]; then
        chown -R nobody:nogroup "${target_home}"
        su -s /bin/bash nobody -c '
            export HOME="$1"
            export XDG_DATA_HOME="$1/.local/share"
            export XDG_CONFIG_HOME="$1/.config"
            shift
            "$@"
        ' -- _ "${target_home}" "$@"
    else
        env HOME="${target_home}" \
            XDG_DATA_HOME="${target_home}/.local/share" \
            XDG_CONFIG_HOME="${target_home}/.config" \
            "$@"
    fi
}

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
    [[ ! -e "$1" && ! -L "$1" ]] || fail "Expected path NOT to exist: $1"
}

assert_contains() {
    local haystack="$1"
    local needle="$2"
    local label="${3:-output}"
    printf '%s\n' "${haystack}" | grep -Fq -- "${needle}" \
        || fail "Expected ${label} to contain '${needle}'"
}

echo "==> [test 1/8] Checking script syntax and line endings"
for sh_file in \
    "${PACKAGE_SCRIPT}" \
    "${PACKAGING_DIR}/padrelay-gui.sh" \
    "${PACKAGING_DIR}/install.sh" \
    "${PACKAGING_DIR}/setup-udev.sh"; do
    bash -n "${sh_file}"
    if grep -q $'\r' "${sh_file}"; then
        fail "CRLF line ending detected in ${sh_file}"
    fi
done
for sh_file in "${PACKAGING_DIR}/deb-postinst.sh" "${PACKAGING_DIR}/deb-postrm.sh"; do
    sh -n "${sh_file}"
    if grep -q $'\r' "${sh_file}"; then
        fail "CRLF line ending detected in ${sh_file}"
    fi
done
desktop-file-validate "${PACKAGING_DIR}/padrelay.desktop"

echo "==> [test 2/8] Preparing synthetic build-package.sh stage fixture"
DIST_DIR="${SCRATCH}/dist/linux"
STAGE_DIR="${DIST_DIR}/PadRelay-linux-x86_64"
mkdir -p \
    "${STAGE_DIR}/bin" \
    "${STAGE_DIR}/packaging" \
    "${STAGE_DIR}/licenses/PadRelay" \
    "${STAGE_DIR}/licenses/SDL3"

cat > "${STAGE_DIR}/bin/padrelay" <<'EOF'
#!/usr/bin/env bash
case "${1:-}" in
    version) echo "PadRelay 0.2.0 (Linux, fixture)" ;;
    doctor)  echo "doctor: ok (synthetic fixture)" ;;
    *)       echo "padrelay fixture: $*" ;;
esac
EOF
chmod 0755 "${STAGE_DIR}/bin/padrelay"
install -m 0755 "${PACKAGING_DIR}/install.sh" "${STAGE_DIR}/install.sh"
install -m 0644 "${PACKAGING_DIR}/60-padrelay.rules" "${STAGE_DIR}/packaging/60-padrelay.rules"
install -m 0644 "${PACKAGING_DIR}/padrelay-uinput.conf" "${STAGE_DIR}/packaging/padrelay-uinput.conf"
install -m 0755 "${PACKAGING_DIR}/setup-udev.sh" "${STAGE_DIR}/packaging/setup-udev.sh"
install -m 0644 "${PACKAGING_DIR}/padrelay.service" "${STAGE_DIR}/packaging/padrelay.service"
install -m 0644 "${PACKAGING_DIR}/NOTICE-LINUX.md" "${STAGE_DIR}/NOTICE-LINUX.md"
install -m 0644 "${REPO_ROOT}/linux/README.md" "${STAGE_DIR}/README.md"
install -m 0644 "${REPO_ROOT}/LICENSE.txt" "${STAGE_DIR}/licenses/PadRelay/LICENSE.txt"
install -m 0644 "${REPO_ROOT}/NOTICE.md" "${STAGE_DIR}/licenses/PadRelay/NOTICE.md"
printf 'SDL3 zlib license fixture\n' > "${STAGE_DIR}/licenses/SDL3/LICENSE.txt"
cat > "${STAGE_DIR}/SOURCE-REVISION.txt" <<'EOF'
PadRelay-Linux 0.1.0-linux
PadRelay-Commit deadbee
SDL ea3042350d3aac4b83ae83047185ba703d8f0a5c
EOF

# Provide synthetic GUI fixture so packaging tests work independently of GUI implementation.
GUI_FIXTURE="${SCRATCH}/gui-fixture"
mkdir -p "${GUI_FIXTURE}/widgets"
cat > "${GUI_FIXTURE}/main.py" <<'EOF'
#!/usr/bin/env python3
import os
import pathlib
import sys

here = pathlib.Path(__file__).resolve()
root = here.parent.parent
assert (root / "gui" / "main.py").is_file(), f"missing gui/main.py under {root}"
assert (root / "gui" / "theme.css").is_file(), f"missing gui/theme.css under {root}"
assert (root / "bin" / "padrelay").is_file(), f"missing bin/padrelay under {root}"
assert (root / "art" / "front.png").is_file(), f"missing art/front.png under {root}"
assert (root / "art" / "rear.png").is_file(), f"missing art/rear.png under {root}"
assert (root / "art" / "icon.png").is_file(), f"missing art/icon.png under {root}"
assert (root / "icon.png").is_file(), f"missing icon.png under {root}"
print(f"GUI_OK root={root} env_root={os.environ.get('PADRELAY_ROOT', '')} args={sys.argv[1:]}")
EOF
printf 'HELPER = True\n' > "${GUI_FIXTURE}/helper.py"
printf 'WIDGET = True\n' > "${GUI_FIXTURE}/widgets/panel.py"
printf 'window { background: #111; }\n' > "${GUI_FIXTURE}/theme.css"
mkdir -p "${GUI_FIXTURE}/__pycache__"
printf 'garbage\n' > "${GUI_FIXTURE}/__pycache__/main.cpython-310.pyc"

echo "==> [test 3/8] Running package-desktop.sh against scratch stage directory"
PADRELAY_GUI_DIR="${GUI_FIXTURE}" bash "${PACKAGE_SCRIPT}" "${STAGE_DIR}"

TAR_PATH="${DIST_DIR}/PadRelay-linux-x86_64.tar.gz"
DEB_PATH="${DIST_DIR}/PadRelay-linux-x86_64.deb"
RPM_PATH="${DIST_DIR}/PadRelay-linux-x86_64.rpm"
assert_file "${TAR_PATH}"
assert_file "${TAR_PATH}.sha256"
assert_file "${DEB_PATH}"
assert_file "${DEB_PATH}.sha256"
assert_file "${RPM_PATH}"
assert_file "${RPM_PATH}.sha256"

(
    cd -- "${DIST_DIR}"
    sha256sum -c PadRelay-linux-x86_64.tar.gz.sha256
    sha256sum -c PadRelay-linux-x86_64.deb.sha256
    sha256sum -c PadRelay-linux-x86_64.rpm.sha256
)

echo "==> [test 4/8] Verifying portable tar.gz layout, launchers, and GUI user install fallback"
TAR_EXTRACT="${SCRATCH}/tar-extract"
mkdir -p "${TAR_EXTRACT}"
tar -xzf "${TAR_PATH}" -C "${TAR_EXTRACT}"
PORTABLE="${TAR_EXTRACT}/PadRelay-linux-x86_64"

assert_exec "${PORTABLE}/bin/padrelay"
assert_exec "${PORTABLE}/padrelay-gui"
assert_exec "${PORTABLE}/bin/padrelay-gui"
assert_exec "${PORTABLE}/install.sh"
assert_file "${PORTABLE}/gui/main.py"
assert_file "${PORTABLE}/gui/helper.py"
assert_file "${PORTABLE}/gui/theme.css"
assert_file "${PORTABLE}/gui/widgets/panel.py"
assert_not_exists "${PORTABLE}/gui/__pycache__"
assert_file "${PORTABLE}/art/front.png"
assert_file "${PORTABLE}/art/rear.png"
assert_file "${PORTABLE}/art/icon.png"
assert_file "${PORTABLE}/icon.png"
assert_file "${PORTABLE}/packaging/padrelay.desktop"
assert_file "${PORTABLE}/packaging/60-padrelay.rules"
assert_file "${PORTABLE}/packaging/padrelay-uinput.conf"
assert_exec "${PORTABLE}/packaging/setup-udev.sh"
assert_contains "$(cat "${PORTABLE}/SOURCE-REVISION.txt")" "PadRelay-Linux 0.2.0" "SOURCE-REVISION.txt"

# Test portable launcher from both root and bin/
OUT_ROOT="$(env -u DISPLAY -u WAYLAND_DISPLAY "${PORTABLE}/padrelay-gui" --demo)"
assert_contains "${OUT_ROOT}" "GUI_OK root=${PORTABLE}" "portable ./padrelay-gui"
assert_contains "${OUT_ROOT}" "args=['--demo']" "portable ./padrelay-gui args"

OUT_BIN="$(env -u DISPLAY -u WAYLAND_DISPLAY "${PORTABLE}/bin/padrelay-gui" --from-bin)"
assert_contains "${OUT_BIN}" "GUI_OK root=${PORTABLE}" "portable ./bin/padrelay-gui"

# Test missing GTK3/GI dependency error handling cleanly
FAKE_PY_DIR="${SCRATCH}/fake-py"
mkdir -p "${FAKE_PY_DIR}"
cat > "${FAKE_PY_DIR}/python3" <<'EOF'
#!/usr/bin/env bash
exit 1
EOF
chmod 0755 "${FAKE_PY_DIR}/python3"
if MISSING_OUT="$(env -u DISPLAY -u WAYLAND_DISPLAY PADRELAY_PYTHON="${FAKE_PY_DIR}/python3" "${PORTABLE}/padrelay-gui" 2>&1)"; then
    fail "padrelay-gui should fail when GTK3/GI/Cairo python check fails"
fi
assert_contains "${MISSING_OUT}" "python3-gi-cairo" "missing deps hint"
assert_contains "${MISSING_OUT}" "python3-gobject" "missing deps fedora hint"

# Test per-user GUI install fallback in a HOME path containing a space!
FAKE_HOME="${SCRATCH}/home with spaces"
mkdir -p "${FAKE_HOME}/.config/padrelay"
printf '[profile]\nrumble_scale = 75\n' > "${FAKE_HOME}/.config/padrelay/profile.conf"

if [[ "${EUID}" -eq 0 ]]; then
    # Verify install.sh refuses to run as root
    if env HOME="${FAKE_HOME}" bash "${PORTABLE}/install.sh" >/dev/null 2>&1; then
        fail "install.sh must refuse to run as root"
    fi
fi

run_as_user "${FAKE_HOME}" bash "${PORTABLE}/install.sh" --with-service

USER_APP="${FAKE_HOME}/.local/share/padrelay"
assert_exec "${FAKE_HOME}/.local/bin/padrelay"
assert_exec "${FAKE_HOME}/.local/bin/padrelay-gui"
assert_file "${USER_APP}/gui/main.py"
assert_file "${USER_APP}/gui/theme.css"
assert_file "${USER_APP}/art/front.png"
assert_file "${USER_APP}/art/rear.png"
assert_file "${USER_APP}/art/icon.png"
assert_file "${USER_APP}/icon.png"
assert_file "${FAKE_HOME}/.local/share/applications/padrelay.desktop"
assert_file "${FAKE_HOME}/.local/share/icons/hicolor/256x256/apps/padrelay.png"
assert_file "${FAKE_HOME}/.local/share/icons/hicolor/scalable/apps/padrelay.svg"
assert_file "${FAKE_HOME}/.config/systemd/user/padrelay.service"

# Security invariant: NEVER copy setup-udev.sh or root scripts into $HOME!
if find "${FAKE_HOME}" -name 'setup-udev.sh' | grep -q .; then
    fail "setup-udev.sh must NOT be copied into \$HOME"
fi

# Validate generated user desktop file (including space-quoted Exec=)
desktop-file-validate "${FAKE_HOME}/.local/share/applications/padrelay.desktop"

# Launch installed user GUI via ~/.local/bin/padrelay-gui
OUT_USER="$(run_as_user "${FAKE_HOME}" env -u DISPLAY -u WAYLAND_DISPLAY "${FAKE_HOME}/.local/bin/padrelay-gui" --user-installed)"
assert_contains "${OUT_USER}" "GUI_OK root=${USER_APP}" "user installed padrelay-gui"

# Uninstall user install and verify personal config is preserved
run_as_user "${FAKE_HOME}" bash "${PORTABLE}/install.sh" --uninstall
assert_not_exists "${USER_APP}"
assert_not_exists "${FAKE_HOME}/.local/bin/padrelay"
assert_not_exists "${FAKE_HOME}/.local/bin/padrelay-gui"
assert_not_exists "${FAKE_HOME}/.local/share/applications/padrelay.desktop"
assert_not_exists "${FAKE_HOME}/.local/share/icons/hicolor/256x256/apps/padrelay.png"
assert_file "${FAKE_HOME}/.config/padrelay/profile.conf"
assert_contains "$(cat "${FAKE_HOME}/.config/padrelay/profile.conf")" "rumble_scale = 75" "preserved config"

echo "==> [test 5/8] Verifying .deb metadata, contents, desktop entry, and postinst/postrm"
DEB_INFO="$(dpkg-deb --info "${DEB_PATH}")"
assert_contains "${DEB_INFO}" "Package: padrelay" ".deb control"
assert_contains "${DEB_INFO}" "Version: 0.2.0" ".deb control"
assert_contains "${DEB_INFO}" "Architecture: amd64" ".deb control"
assert_contains "${DEB_INFO}" "python3-gi" ".deb Depends"
assert_contains "${DEB_INFO}" "python3-gi-cairo" ".deb Depends"
assert_contains "${DEB_INFO}" "python3-cairo" ".deb Depends"
assert_contains "${DEB_INFO}" "gir1.2-gtk-3.0" ".deb Depends"

DEB_CONTENTS="$(dpkg-deb --contents "${DEB_PATH}")"
for expected in \
    "./usr/lib/padrelay/bin/padrelay" \
    "./usr/lib/padrelay/gui/main.py" \
    "./usr/lib/padrelay/gui/theme.css" \
    "./usr/lib/padrelay/gui/widgets/panel.py" \
    "./usr/lib/padrelay/art/front.png" \
    "./usr/lib/padrelay/art/rear.png" \
    "./usr/lib/padrelay/art/icon.png" \
    "./usr/lib/padrelay/icon.png" \
    "./usr/bin/padrelay" \
    "./usr/bin/padrelay-gui" \
    "./usr/share/applications/padrelay.desktop" \
    "./usr/share/metainfo/io.github.deusespr.padrelay.metainfo.xml" \
    "./usr/share/icons/hicolor/256x256/apps/padrelay.png" \
    "./usr/share/icons/hicolor/scalable/apps/padrelay.svg" \
    "./usr/lib/udev/rules.d/60-padrelay.rules" \
    "./usr/lib/modules-load.d/padrelay-uinput.conf" \
    "./usr/lib/systemd/user/padrelay.service" \
    "./usr/share/doc/padrelay/copyright"; do
    assert_contains "${DEB_CONTENTS}" "${expected}" ".deb contents"
done

# Ensure .deb owns everything as root/root and ships no setup-udev.sh or /etc/udev rules
if printf '%s\n' "${DEB_CONTENTS}" | grep -Eq 'setup-udev\.sh|/etc/udev/'; then
    fail ".deb must not ship setup-udev.sh or /etc/udev files"
fi
if printf '%s\n' "${DEB_CONTENTS}" | awk '$2 != "root/root" { found=1 } END { exit !found }'; then
    fail ".deb contains non-root file ownership"
fi

DEB_EXTRACT="${SCRATCH}/deb-extract"
DEB_CTRL="${SCRATCH}/deb-ctrl"
mkdir -p "${DEB_EXTRACT}" "${DEB_CTRL}"
dpkg-deb -x "${DEB_PATH}" "${DEB_EXTRACT}"
dpkg-deb -e "${DEB_PATH}" "${DEB_CTRL}"
desktop-file-validate "${DEB_EXTRACT}/usr/share/applications/padrelay.desktop"
assert_exec "${DEB_CTRL}/postinst"
assert_exec "${DEB_CTRL}/postrm"
assert_file "${DEB_CTRL}/md5sums"
(cd -- "${DEB_EXTRACT}" && md5sum -c "${DEB_CTRL}/md5sums" >/dev/null)

# Simulate postinst and postrm with stubbed system commands (no host modification!)
MOCK_BIN="${SCRATCH}/mock-bin"
MOCK_LOG="${SCRATCH}/mock-calls.log"
mkdir -p "${MOCK_BIN}"
for tool in modprobe udevadm update-desktop-database gtk-update-icon-cache; do
    cat > "${MOCK_BIN}/${tool}" <<EOF
#!/bin/sh
printf '%s %s\n' "${tool}" "\$*" >> "${MOCK_LOG}"
exit 0
EOF
    chmod 0755 "${MOCK_BIN}/${tool}"
done

env PATH="${MOCK_BIN}:/usr/bin:/bin" HOME="${FAKE_HOME}" sh "${DEB_CTRL}/postinst" configure
POSTINST_LOG="$(cat "${MOCK_LOG}")"
assert_contains "${POSTINST_LOG}" "modprobe uinput" "postinst log"
assert_contains "${POSTINST_LOG}" "udevadm control --reload-rules" "postinst log"
assert_contains "${POSTINST_LOG}" "udevadm trigger --subsystem-match=misc --sysname-match=uinput" "postinst log"
assert_contains "${POSTINST_LOG}" "udevadm trigger --subsystem-match=hidraw" "postinst log"
assert_contains "${POSTINST_LOG}" "update-desktop-database -q /usr/share/applications" "postinst log"
assert_contains "${POSTINST_LOG}" "gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor" "postinst log"
assert_file "${FAKE_HOME}/.config/padrelay/profile.conf"

: > "${MOCK_LOG}"
env PATH="${MOCK_BIN}:/usr/bin:/bin" HOME="${FAKE_HOME}" sh "${DEB_CTRL}/postrm" remove
POSTRM_LOG="$(cat "${MOCK_LOG}")"
assert_contains "${POSTRM_LOG}" "udevadm control --reload-rules" "postrm log"
assert_contains "${POSTRM_LOG}" "udevadm trigger --subsystem-match=misc --sysname-match=uinput" "postrm log"
assert_contains "${POSTRM_LOG}" "udevadm trigger --subsystem-match=hidraw" "postrm log"
assert_contains "${POSTRM_LOG}" "update-desktop-database -q /usr/share/applications" "postrm log"
assert_contains "${POSTRM_LOG}" "gtk-update-icon-cache -q -t -f /usr/share/icons/hicolor" "postrm log"
assert_file "${FAKE_HOME}/.config/padrelay/profile.conf"

: > "${MOCK_LOG}"
env PATH="${MOCK_BIN}:/usr/bin:/bin" HOME="${FAKE_HOME}" sh "${DEB_CTRL}/postrm" purge
assert_file "${FAKE_HOME}/.config/padrelay/profile.conf"

echo "==> [test 6/8] Verifying .rpm metadata, requires, scripts, and file ownership"
RPM_INFO="$(rpm -qp --info "${RPM_PATH}")"
assert_contains "${RPM_INFO}" "Name        : padrelay" ".rpm info"
assert_contains "${RPM_INFO}" "Version     : 0.2.0" ".rpm info"
assert_contains "${RPM_INFO}" "Release     : 1" ".rpm info"
assert_contains "${RPM_INFO}" "Architecture: x86_64" ".rpm info"
assert_contains "${RPM_INFO}" "GPL-3.0-or-later" ".rpm license"

RPM_REQS="$(rpm -qp --requires "${RPM_PATH}")"
assert_contains "${RPM_REQS}" "python3" ".rpm requires"
assert_contains "${RPM_REQS}" "python3-gobject" ".rpm requires"
assert_contains "${RPM_REQS}" "python3-cairo" ".rpm requires"
assert_contains "${RPM_REQS}" "gtk3" ".rpm requires"

RPM_SCRIPTS="$(rpm -qp --scripts "${RPM_PATH}")"
assert_contains "${RPM_SCRIPTS}" "modprobe uinput" ".rpm %post"
assert_contains "${RPM_SCRIPTS}" "udevadm control --reload-rules" ".rpm scripts"
assert_contains "${RPM_SCRIPTS}" "update-desktop-database" ".rpm scripts"
assert_contains "${RPM_SCRIPTS}" "gtk-update-icon-cache" ".rpm scripts"

RPM_FILES="$(rpm -qpl "${RPM_PATH}")"
for expected in \
    "/usr/lib/padrelay/bin/padrelay" \
    "/usr/lib/padrelay/gui/main.py" \
    "/usr/lib/padrelay/gui/theme.css" \
    "/usr/lib/padrelay/art/front.png" \
    "/usr/lib/padrelay/art/rear.png" \
    "/usr/lib/padrelay/art/icon.png" \
    "/usr/lib/padrelay/icon.png" \
    "/usr/bin/padrelay" \
    "/usr/bin/padrelay-gui" \
    "/usr/share/applications/padrelay.desktop" \
    "/usr/share/metainfo/io.github.deusespr.padrelay.metainfo.xml" \
    "/usr/share/icons/hicolor/256x256/apps/padrelay.png" \
    "/usr/share/icons/hicolor/scalable/apps/padrelay.svg" \
    "/usr/lib/udev/rules.d/60-padrelay.rules" \
    "/usr/lib/modules-load.d/padrelay-uinput.conf" \
    "/usr/lib/systemd/user/padrelay.service"; do
    assert_contains "${RPM_FILES}" "${expected}" ".rpm file list"
done

# Ensure RPM does NOT claim shared system directories (would conflict on Fedora/RHEL)
for forbidden_dir in \
    "/usr" "/usr/bin" "/usr/lib" "/usr/share" \
    "/usr/share/applications" "/usr/share/metainfo" \
    "/usr/share/icons" "/usr/share/icons/hicolor" \
    "/usr/lib/udev" "/usr/lib/udev/rules.d" \
    "/usr/lib/modules-load.d" "/usr/lib/systemd" "/usr/lib/systemd/user"; do
    if printf '%s\n' "${RPM_FILES}" | grep -Fxq -- "${forbidden_dir}"; then
        fail ".rpm must NOT claim ownership of shared system directory: ${forbidden_dir}"
    fi
done

RPM_EXTRACT="${SCRATCH}/rpm-extract"
mkdir -p "${RPM_EXTRACT}"
(cd -- "${RPM_EXTRACT}" && rpm2cpio "${RPM_PATH}" | cpio -id --quiet)
desktop-file-validate "${RPM_EXTRACT}/usr/share/applications/padrelay.desktop"
assert_exec "${RPM_EXTRACT}/usr/bin/padrelay-gui"
assert_exec "${RPM_EXTRACT}/usr/lib/padrelay/bin/padrelay"

# Verify packaged padrelay-gui runs with PADRELAY_ROOT pointing at extracted /usr/lib/padrelay
OUT_PKG="$(env -u DISPLAY -u WAYLAND_DISPLAY PADRELAY_ROOT="${RPM_EXTRACT}/usr/lib/padrelay" \
    "${RPM_EXTRACT}/usr/bin/padrelay-gui" --pkg-test)"
assert_contains "${OUT_PKG}" "GUI_OK root=${RPM_EXTRACT}/usr/lib/padrelay" "packaged padrelay-gui"

echo "==> [test 7/8] Verifying CLI-only install.sh backwards compatibility"
CLI_ONLY="${SCRATCH}/cli-only"
mkdir -p "${CLI_ONLY}/bin"
install -m 0755 "${STAGE_DIR}/bin/padrelay" "${CLI_ONLY}/bin/padrelay"
install -m 0755 "${PACKAGING_DIR}/install.sh" "${CLI_ONLY}/install.sh"
CLI_HOME="${SCRATCH}/cli-home"
mkdir -p "${CLI_HOME}"
run_as_user "${CLI_HOME}" bash "${CLI_ONLY}/install.sh"
assert_exec "${CLI_HOME}/.local/bin/padrelay"
assert_not_exists "${CLI_HOME}/.local/share/applications/padrelay.desktop"

echo "==> [test 8/8] Auditing packaging scripts for security invariants"
if grep -En 'pkexec' \
    "${PACKAGING_DIR}/padrelay-gui.sh" \
    "${PACKAGING_DIR}/install.sh" \
    "${PACKAGING_DIR}/padrelay.desktop" \
    "${PACKAGING_DIR}/deb-postinst.sh" \
    "${PACKAGING_DIR}/deb-postrm.sh" \
    "${PACKAGING_DIR}/padrelay.spec.in"; then
    fail "Unexpected pkexec privilege escalation found in packaging scripts"
fi
if grep -En 'rm[[:space:]].*(\.config/padrelay|/home)' \
    "${PACKAGING_DIR}/install.sh" \
    "${PACKAGING_DIR}/deb-postinst.sh" \
    "${PACKAGING_DIR}/deb-postrm.sh" \
    "${PACKAGING_DIR}/padrelay.spec.in"; then
    fail "Packaging scripts must never remove user configs or /home paths"
fi

echo "PASS: all PadRelay Linux desktop packaging tests succeeded."
