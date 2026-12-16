#!/usr/bin/env bash
# Run the actual Linux relay and evdev reader in a disposable, diskless guest.
# No root, network, shared directories or input permissions on the build host.
set -euo pipefail
cd "$(dirname "$0")/.."
kernel=$(printenv PADRELAY_GUEST_KERNEL || echo "/boot/vmlinuz-$(uname -r)")
qemu=$(printenv QEMU || echo qemu-system-x86_64)
busybox=$(command -v busybox)
[[ -r "$kernel" ]] || { echo 'Set PADRELAY_GUEST_KERNEL to a readable x86_64 kernel with built-in evdev and uinput.' >&2; exit 1; }
file "$busybox" | grep -q 'statically linked' || { echo 'Use busybox-static.' >&2; exit 1; }
work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
umask 022
root="$work/root"
mkdir -p "$root"/{bin,dev,proc,sys,run,tmp,relay,steam}
export CARGO_TARGET_DIR=$(realpath -m "$(printenv CARGO_TARGET_DIR || echo target)")
cargo test --release --locked --no-run --test linux_guest --message-format=json > "$work/build.json"
runner=$(python3 - "$work/build.json" <<'PY'
import json,sys
for line in open(sys.argv[1], encoding="utf-8"):
    obj = json.loads(line)
    if obj.get("target",{}).get("name") == "linux_guest" and obj.get("executable"):
        print(obj["executable"])
        break
else:
    raise SystemExit("Cargo did not produce the Linux guest test binary")
PY
)
cp "$runner" "$root/bin/verify"
cp "$CARGO_TARGET_DIR/release/padrelay" "$root/relay/padrelay"
rustc --edition 2024 --crate-type cdylib --crate-name sdl3 -C panic=abort -C opt-level=2 \
    tests/fixtures/fake_sdl.rs -o "$root/relay/libSDL3.so.0"
# A second relay runs against the same SDL build that ships with the
# desktop package. The test creates its virtual Steam slot inside the guest.
bash build-linux.sh --sdl-only "$root/steam"
ln "$root/relay/padrelay" "$root/steam/padrelay"
cp "$busybox" "$root/bin/busybox"
ln -s busybox "$root/bin/sh"
extra_libs=()
if [[ ${PADRELAY_GUEST_SYSTEMD:-0} == 1 ]]; then
    [[ -n ${PADRELAY_GUEST_HID:-} ]] || { echo "Use --hid for the systemd guest." >&2; exit 1; }
    export PADRELAY_GUEST_UDEV=1
fi
if [[ -n ${PADRELAY_GUEST_HID:-} ]]; then
    cp "$CARGO_TARGET_DIR/release/padrelay-access" "$root/bin/"
    cp "$PADRELAY_GUEST_HID"/{hid,hid-generic,uhid}.ko "$root/"
    # Keep the client's SDL independent of the relay, so an unmodified
    # upstream build can also be checked without changing the package.
    mkdir "$root/game"
    cp -L "${PADRELAY_GAME_SDL:-$root/steam/libSDL3.so.0}" "$root/game/libSDL3.so.0"
    cc -std=c11 -O2 -Wall -Wextra -Werror -I../deps/SDL/include qa/game-reader.c \
        "$root/game/libSDL3.so.0" -Wl,-rpath,'$ORIGIN' -o "$root/game/game-reader"
    chmod 644 "$root/game/libSDL3.so.0"
    # SDL loads this at runtime to find devices via sysfs.
    udev=$(ldconfig -p | awk '$1 == "libudev.so.1" && /x86-64/ && !n++ {print $NF}')
    [[ -r $udev ]] || { echo 'Missing libudev.so.1' >&2; exit 1; }
    cp -L --parents "$udev" "$root"
    extra_libs=("$udev" "$root/game/libSDL3.so.0" "$root/game/game-reader")
    # Desktop hotplug needs the daemon as well as libudev. Run only
    # inside the guest, using input classification and no host settings.
    if [[ ${PADRELAY_GUEST_UDEV:-0} == 1 ]]; then
        cp -L /lib/systemd/systemd-udevd "$root/bin/systemd-udevd"
        mkdir -p "$root/etc/udev/rules.d"
        cp /lib/udev/rules.d/60-input-id.rules "$root/etc/udev/rules.d/"
        mkdir -p "$root/usr/lib/padrelay-next"
        ln "$root/bin/padrelay-access" "$root/usr/lib/padrelay-next/padrelay-access"
        install -m 0644 packaging/linux/{60-padrelay-next,99-padrelay-next-access}.rules "$root/etc/udev/rules.d/"
        if [[ ${PADRELAY_GUEST_SYSTEMD:-0} == 1 ]]; then
            cp /lib/udev/rules.d/73-seat-late.rules "$root/etc/udev/rules.d/"
        elif [[ -z ${PADRELAY_EARLY_HID:-} ]]; then
            echo 'ACTION=="add", SUBSYSTEM=="hidraw", KERNEL=="hidraw*", OWNER:="1000", GROUP:="1000", MODE:="0600"' > "$root/etc/udev/rules.d/70-guest-permission.rules"
        fi
        if [[ ${PADRELAY_UDEV_TRACE:-0} == 1 ]]; then
            touch "$root/trace-udev"
            cp -L "$(command -v udevadm)" "$root/bin/udevadm"
            extra_libs+=("$root/bin/udevadm")
        fi
        extra_libs+=("$root/bin/systemd-udevd")
    fi
fi
if [[ ${PADRELAY_GUEST_SYSTEMD:-0} == 1 ]]; then
    bash qa/stage-systemd.sh "$root"
    extra_libs+=("$root/lib/systemd/systemd")
fi
for file in "${extra_libs[@]}" "$root"/relay/* "$root/steam/libSDL3.so.0" "$root/bin/verify"; do
    ldd "$file" | awk '/=> \// {print $3} /^[[:space:]]*\// {print $1}' | while read -r lib; do
        cp -L --parents "$lib" "$root"
    done
done
ram=512
if [[ -n ${PADRELAY_GUEST_X11:-} ]]; then
    bash qa/stage-x11.sh "$root"
    ram=1024
fi
cat > "$root/init" <<'INIT'
#!/bin/sh
set -e
export PATH=/bin HOME=/run XDG_CONFIG_HOME=/run TMPDIR=/tmp
busybox mount -t proc proc /proc
busybox mount -t sysfs sysfs /sys
busybox mount -t devtmpfs devtmpfs /dev
exec </dev/console >/dev/console 2>&1
busybox uname -srv
if [ -x /lib/systemd/systemd ]; then
    exec /lib/systemd/systemd --system --log-target=console --show-status=yes
fi
if [ -c /dev/uinput ]; then
    busybox chmod 1777 /tmp
    busybox chmod 0600 /dev/uinput
    busybox chown 1000:1000 /dev/uinput /run
    if [ -e /bin/systemd-udevd ]; then
        if [ -e /trace-udev ]; then
            systemd-udevd --debug --daemon || busybox poweroff -f
            udevadm monitor --udev --kernel &
        else
            systemd-udevd --daemon || busybox poweroff -f
        fi
        echo 'Using udev for hotplug in the guest'
    elif [ -e /uhid.ko ]; then
        # This minimal initramfs has libudev but no udev events. Have
        # SDL watch /dev/input with inotify for this guest only.
        export SDL_JOYSTICK_DISABLE_UDEV=1
        echo 'Using inotify for hotplug in the guest'
    fi
    if [ -e /uhid.ko ]; then
        busybox mount -t cgroup2 none /sys/fs/cgroup
        for driver in hid hid-generic uhid; do
            busybox insmod "/$driver.ko" || busybox poweroff -f
        done
    fi
    if [ -f /desktop-x11 ]; then
        if /bin/sh /seat; then echo 'PadRelay guest test finished.'; fi
    elif /bin/verify --ignored --test-threads=1 --nocapture --exact non_root_relay_in_kernel; then
        echo 'PadRelay guest test finished.'
    fi
else
    echo 'No /dev/uinput. Choose a guest kernel with CONFIG_INPUT_UINPUT=y.'
fi
busybox poweroff -f
INIT
chmod 755 "$root/init" "$root" "$root/steam" "$root/relay" "$root/relay/padrelay"
chmod 644 "$root/relay/libSDL3.so.0" "$root/steam/libSDL3.so.0"
(cd "$root" && find . -print0 | cpio -o --null --quiet --owner=0:0 -H newc | gzip -1) > "$work/guest.gz"
extra=()
if [[ -n "$(printenv PADRELAY_QEMU_DATA || true)" ]]; then
    extra+=(-L "$PADRELAY_QEMU_DATA")
fi
timeout 110 "$qemu" "${extra[@]}" -nodefaults -no-user-config -no-reboot -nic none \
    -machine pc,accel=tcg -cpu max -smp 2 -m "$ram" -display none -serial stdio -monitor none \
    -kernel "$kernel" -initrd "$work/guest.gz" \
    -append 'console=ttyS0 quiet panic=-1 padrelay_qa_guest=1' </dev/null | tee "$work/serial.log"
if [[ ${PADRELAY_GUEST_SYSTEMD:-0} == 1 ]]; then
    grep -q 'Packaged systemd input checks passed' "$work/serial.log"
    grep -q 'PadRelay guest test finished' "$work/serial.log"
    exit 0
elif [[ -n ${PADRELAY_GUEST_X11:-} ]]; then
    grep -q 'PadRelay X11 controller and focus checks passed' "$work/serial.log"
else
    grep -q 'Real SDL Steam Input checks passed' "$work/serial.log"
    grep -q 'PadRelay kernel relay checks passed' "$work/serial.log"
fi
grep -q 'PadRelay guest test finished' "$work/serial.log"
if [[ -n ${PADRELAY_GUEST_HID:-} ]]; then
    grep -q 'Real SDL direct HID checks passed' "$work/serial.log"
fi
