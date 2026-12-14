#!/usr/bin/env bash
# Run the script on stdin with a disposable home, PID namespace and X server.
# Only the installer, system programs, fonts and optional Wine are available.
set -euo pipefail
artifact=${1:?Specify the installer or archive}
wine_root=${2:-}
runtime=()
case "$artifact" in
  *.tar.gz) runtime+=(--ro-bind "$artifact" /test/next.tar.gz) ;;
  *.exe) runtime+=(--ro-bind "$artifact" /test/setup.exe --ro-bind "${wine_root:?Missing Wine}" /opt/wine-stable) ;;
  *) exit 2 ;;
esac
(cd "$(dirname "$artifact")"; sha256sum --check --strict "$(basename "$artifact").sha256")
for program in bwrap xvfb-run xauth mawk; do
    command -v "$program" >/dev/null || { echo "Missing test dependency: $program" >&2; exit 1; }
done
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
mkdir -p "$work"/etc/{fonts,alternatives}
ln -s /usr/bin/mawk "$work/etc/alternatives/awk"
printf 'tester:x:1100:1100:Test user:/tmp/home:/bin/bash\nroot:x:0:0:root:/root:/bin/bash\n' > "$work/etc/passwd"
printf 'tester:x:1100:\nroot:x:0:\n' > "$work/etc/group"
cp /etc/ld.so.cache "$work/etc/"
cat >"$work/check.sh"
# No network, host display socket, controller devices, program registry,
# or writable host files. Everything the installer creates lives in tmpfs.
timeout -k 5 180 bwrap --unshare-user --unshare-all --uid 1100 --gid 1100 \
    --die-with-parent --new-session --clearenv \
    --ro-bind /usr /usr --symlink usr/bin /bin --symlink usr/sbin /sbin \
    --symlink usr/lib /lib --symlink usr/lib64 /lib64 \
    --ro-bind "$work/etc" /etc --ro-bind /etc/fonts /etc/fonts \
    "${runtime[@]}" --ro-bind "$work/check.sh" /test/check.sh \
    --dev /dev --proc /proc --tmpfs /tmp --chmod 1777 /tmp --dir /var --symlink /tmp /var/tmp --dir /run \
    --setenv HOME /tmp/home --setenv USER tester --setenv LOGNAME tester --setenv LC_ALL C.UTF-8 \
    --setenv PATH /opt/wine-stable/bin:/usr/bin:/usr/sbin:/bin --chdir /tmp \
    /usr/bin/xvfb-run -a -s '-screen 0 1600x1000x24' bash /test/check.sh
