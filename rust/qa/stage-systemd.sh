#!/usr/bin/env bash
# Build the small systemd boot environment for the diskless controller test.
# This script copies files into a staging root. It never starts host services.
set -euo pipefail
root="${1:?Expected kernel-guest.sh staging directory}"
[[ "$root" != / && -f "$root/bin/verify" && -f "$root/uhid.ko" && -f "$root/bin/systemd-udevd" ]]
units="$root/usr/lib/systemd/system"
mkdir -p "$units" "$root"/{etc/systemd/system,root,home,lib/systemd,var/tmp,usr/bin}
cp /lib/systemd/systemd "$root/lib/systemd/"
cp /lib/systemd/system/{basic,local-fs,local-fs-pre,sysinit,shutdown,umount,paths,swap,slices,sockets,timers}.target "$units/"
install -m 0644 packaging/linux/padrelay-next-input{.socket,@.service} "$units/"
if [[ ${PADRELAY_GUEST_SLOW_SERVICE:-0} == 1 ]]; then
    # Reproduce a cold service start while a game scans for reconnected pads.
    # Only the disposable guest gets this drop-in.
    slow="$units/padrelay-next-input@.service.d"
    mkdir -p "$slow"
    printf '[Service]\nExecStartPre=/bin/busybox sleep 1\n' > "$slow/slow-start.conf"
fi
cp -L /usr/lib/os-release "$root/etc/os-release"
touch "$root/etc/machine-id"
ln -s /run "$root/var/run"
echo 'root:x:0:0::/root:/bin/sh' > "$root/etc/passwd"
echo 'root:x:0:' > "$root/etc/group"
echo 'player:x:1000:1000::/run/player:/bin/sh' >> "$root/etc/passwd"
echo 'player:x:1000:' >> "$root/etc/group"
echo 'nobody:x:65534:65534::/:/bin/sh' >> "$root/etc/passwd"
echo 'nogroup:x:65534:' >> "$root/etc/group"
cat > "$root/etc/systemd/system.conf" <<'CONF'
[Manager]
DefaultStandardOutput=tty
DefaultStandardError=tty
DefaultTimeoutStartSec=10s
CONF
cat > "$units/padrelay-qa.service" <<'UNIT'
[Unit]
Description=Isolated PadRelay controller test
Requires=padrelay-next-input.socket
After=padrelay-next-input.socket

[Service]
Slice=user-1000.slice
Type=oneshot
StandardOutput=tty
StandardError=inherit
ExecStart=/bin/sh /test-session
TimeoutStartSec=80s
UNIT
cat > "$root/etc/systemd/system/default.target" <<'TARGET'
[Unit]
Description=Controller QA
Requires=padrelay-qa.service
After=padrelay-qa.service
TARGET
cat > "$root/test-session" <<'GUEST'
#!/bin/sh
set -eu
export PATH=/bin HOME=/run/player XDG_CONFIG_HOME=/run/player TMPDIR=/tmp
trap 'busybox poweroff -f' EXIT
busybox mkdir -p /run/player /run/systemd/seats /run/systemd/sessions
# Exercise udev's real uaccess builtin for a simulated active login.
printf 'ACTIVE=1\nACTIVE_UID=1000\nSESSIONS=1\nUIDS=1000\n' > /run/systemd/seats/seat0
printf 'UID=1000\nACTIVE=1\nSEAT=seat0\n' > /run/systemd/sessions/1
busybox chmod 1777 /tmp
busybox chmod 0600 /dev/uinput
busybox chown 1000:1000 /dev/uinput /run/player
for driver in hid hid-generic uhid; do
    busybox insmod "/$driver.ko"
done
if [ -e /trace-udev ]; then
    systemd-udevd --debug --daemon
    udevadm monitor --udev --kernel &
else
    systemd-udevd --daemon
fi
/bin/verify --ignored --test-threads=1 --nocapture --exact automatic_systemd_input
echo 'PadRelay guest test finished.'
GUEST
