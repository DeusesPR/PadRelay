#!/usr/bin/env bash
# Exercise our .deb on a private unprivileged Wayland seat in a disposable
# QEMU guest. This script is called by ubuntu-guest.sh --wayland.
set -euo pipefail
export LC_ALL=C
cd "$(dirname "$0")/.."
download="$PWD/qa/download-guest.sh"
: "${QEMU:?Run ubuntu-guest.sh --wayland}"
: "${PADRELAY_GUEST_KERNEL:?Missing test kernel}" "${PADRELAY_QEMU_DATA:?Missing QEMU data}"
for tool in wayland-scanner gcc setpriv sha256sum ldd rustc; do
    command -v "$tool" >/dev/null || { echo "Missing test tool: $tool" >&2; exit 1; }
done
pkg="$PWD/../dist/rust-next-linux-packages/PadRelay-Next-linux-x86_64.deb"
[[ -f $pkg ]] || { echo 'Build the Linux .deb first.' >&2; exit 1; }
(cd "$(dirname "$pkg")" && sha256sum --strict --check "$(basename "$pkg").sha256")

# Use the actual versions from the local distro indexes. Neither the window
# manager nor the screen capture tool is installed or run on the host.
cache=$(dirname "$(dirname "$QEMU")")
revision=$(apt-cache policy sway grim | awk '/Candidate:/ {print $2}' | sha256sum | cut -c1-16)
base="$cache/wayland-$revision"
wr=$(mktemp -d "$cache/desktop.XXXXXXXX")
trap 'rm -rf -- "$wr"' EXIT
if [[ ! -f "$base/ready" ]]; then
    (
        cd "$wr"
        mkdir tools
        apt-get -s --no-install-recommends install sway grim > plan
        awk '/^Inst / {print $2}' plan > list
        printf '%s\n' sway grim >> list
        mapfile -t packages < <(sort -u list)
        bash "$download" "${packages[@]}"
        for deb in ./*.deb; do dpkg-deb -x "$deb" tools; done
        touch tools/ready
        mv -T tools "$base" || test -f "$base/ready"
    )
fi
# Build the pointer fixture from the XML shipped with our locked Cargo crate.
version=$(awk '/name = "wayland-protocols-wlr"/ {getline; gsub(/"/, "", $3); print $3; exit}' Cargo.lock)
cargo_home=${CARGO_HOME:-"$HOME/.cargo"}
xml=wlr-protocols/unstable/wlr-virtual-pointer-unstable-v1.xml
paths=("$cargo_home"/registry/src/*/wayland-protocols-wlr-"$version"/"$xml")
proto=${paths[0]}
[[ -f $proto ]] || { echo 'Missing protocol XML. Fetch the locked Cargo dependencies first.' >&2; exit 1; }
misc=$(awk '/name = "wayland-protocols-misc"/ {getline; gsub(/"/, "", $3); print $3; exit}' Cargo.lock)
keyboards=("$cargo_home"/registry/src/*/wayland-protocols-misc-"$misc"/protocols/virtual-keyboard-unstable-v1.xml)
[[ -f ${keyboards[0]} ]] || { echo 'Missing Wayland keyboard XML. Fetch the locked Cargo dependencies first.' >&2; exit 1; }
root="$wr/root"
umask 022
mkdir -p "$root"/{bin,lib,lib64,etc,dev,proc,sys,run,tmp,home/test,usr/share}
dpkg-deb -x "$pkg" "$root"
wayland-scanner client-header "$proto" "$wr/pointer.h"
wayland-scanner private-code "$proto" "$wr/pointer.c"
wayland-scanner client-header "${keyboards[0]}" "$wr/keyboard.h"
wayland-scanner private-code "${keyboards[0]}" "$wr/keyboard.c"
gcc -std=c11 -Wall -Werror -Wextra -O2 -I"$wr" "$wr/pointer.c" "$wr/keyboard.c" qa/wayland-guest.c \
    -lwayland-client -lxkbcommon -o "$root/bin/trace-wayland"
# Give a separate copy of the packaged binary a scripted input library.
# The first editor continues to use the unmodified desktop package.
mkdir "$root/relay"
cp "$root/usr/lib/padrelay-next/padrelay-next" "$root/relay/"
rustc --edition 2024 --crate-type cdylib --crate-name sdl3 -C panic=abort -C opt-level=2 \
    tests/fixtures/fake_sdl.rs -o "$root/relay/libSDL3.so.0"
cp "$(command -v busybox)" "$root/bin/busybox"
ln -s busybox "$root/bin/sh"
ln -s /bin/busybox "$root/usr/bin/env"
cp "$(command -v setpriv)" "$root/bin/droppriv"
cp "$(command -v bash)" "$root/bin/bash"
cp "$base/usr/bin/"{sway,swaymsg,grim} "$root/bin/"
libdir=x86_64-linux-gnu
mkdir -p "$root/lib/$libdir"
for name in libwayland-client.so.0 libwayland-cursor.so.0 libxkbcommon.so.0 libdbus-1.so.3 libudev.so.1; do
    cp -L "/usr/lib/$libdir/$name" "$root/lib/$libdir/"
done
export LD_LIBRARY_PATH="$base/usr/lib/$libdir"
for bin in "$root/bin/"{sway,swaymsg,grim,droppriv,bash,trace-wayland} "$root"/usr/lib/padrelay-next/{padrelay-next,libSDL3.so.0} "$root"/lib/"$libdir"/*.so.*; do
    ldd "$bin" >>"$wr/ldd.log"
done
if grep "not found" "$wr/ldd.log"; then exit 1; fi
awk '/=> \// {print $3} /^[[:space:]]*\// {print $1}' "$wr/ldd.log"|sort -u | while read -r lib; do
    if [[ "$lib" == /lib64/* ]];then d=lib64;else d=lib/$libdir;fi
    cp -L "$lib" "$root/$d/"
done
unset LD_LIBRARY_PATH
cp -a --parents /usr/share/X11/xkb /usr/share/fonts/truetype/dejavu "$root/"
mkdir -p "$root/etc/fonts"
echo '<fontconfig><dir>/usr/share/fonts</dir><cachedir>/tmp/cache</cachedir></fontconfig>' > "$root/etc/fonts/fonts.conf"
printf 'root:x:0:0:root:/root:/bin/sh\ntest:x:1000:1000:Test:/home/test:/bin/sh\n' > "$root/etc/passwd"
printf 'root:x:0:\ntest:x:1000:\n' > "$root/etc/group"
cat >"$root/etc/sway.conf" <<'SWAY'
xwayland disable
output * mode 1360x810
default_border none
default_floating_border none
seat seat0 hide_cursor 120
SWAY
cat > "$root/init" <<'INIT'
#!/bin/sh
export PATH=/bin:/usr/bin HOME=/home/test LANG=C XDG_RUNTIME_DIR=/run
/bin/busybox --install -s /bin
mount -t proc proc /proc
mount -t sysfs sysfs /sys
mount -t devtmpfs devtmpfs /dev
exec </dev/console >/dev/console 2>&1
uname -srv
mkdir -p /dev/shm
mount -t tmpfs tmpfs /dev/shm
chmod 1777 /tmp /dev/shm
chmod 0700 /run
chown 1000:1000 /home/test /run
# The guest has no host devices. Grant the simulated seat only its virtual pad.
chown 1000:1000 /dev/uinput
(
    while :; do
        for event in /sys/class/input/event*; do
            if [ -f "$event/device/name" ] && [ "$(cat "$event/device/name")" = "Microsoft X-Box 360 pad" ]; then
                chown 1000:1000 "/dev/input/${event##*/}" && exit 0
            fi
        done
        sleep .1
    done
) &
if /bin/droppriv --reuid=1000 --regid=1000 --clear-groups --no-new-privs /bin/bash /desktop; then
    echo 'PadRelay Wayland desktop checks passed.'
else
    echo 'Wayland test failed'
    tail -30 /home/test/sway.log
    tail -30 /home/test/editor.log
    tail -20 /home/test/live.log /home/test/seat.log
fi
poweroff -f
INIT
cat > "$root/desktop" <<'DESKTOP'
set -euo pipefail
cd "$HOME"
export WLR_BACKENDS=headless WLR_RENDERER=pixman WLR_LIBINPUT_NO_DEVICES=1 WLR_RENDERER_ALLOW_SOFTWARE=1
sway -c /etc/sway.conf >sway.log 2>&1 &
display=$!
trap 'kill "${app:-}" "$display" 2>/dev/null || true' EXIT
for _ in {1..150}; do
    kill -0 "$display"
    if [[ -S /run/wayland-0 || -S /run/wayland-1 ]]; then break; fi
    sleep .1
done
SWAYSOCK=$(find /run -type s -name "sway-ipc.*" | head -1)
WAYLAND_DISPLAY=$(basename "$(find /run -type s -name 'wayland-*' | head -1)")
export SWAYSOCK WAYLAND_DISPLAY
[[ -S $SWAYSOCK && -S /run/$WAYLAND_DISPLAY ]]
echo "Starting Wayland app as $(id -u)"
/usr/bin/padrelay-next --offline >editor.log 2>&1 &
app=$!
check_editor() {
    kill -0 "$app"
    swaymsg -r -t get_tree > windows.json
    [[ $(grep -c '"app_id": "padrelay-next"' windows.json) == 1 ]]
    grep -q "\"pid\": $app," windows.json
}
for _ in {1..250}; do
    kill -0 "$app"
    swaymsg -r -t get_tree > windows.json
    if grep -q '"name": "PadRelay Next"' windows.json; then break; fi
    sleep .1
done
check_editor
sleep 1
grim -t png initial.png
# A second launch must return to the running editor.
timeout 10 /usr/bin/padrelay-next --offline
check_editor
trace-wayland
prefs=.config/PadRelay-Next/preferences.json
for _ in {1..100}; do
    if [[ -s $prefs ]]; then break; fi
    kill -0 "$app"
    sleep .1
done
check_editor
grep -Fq '"hold":"back","toggle":false,"delay":0' "$prefs"
grep -Fq '"l4":{"output":"x","mode":"rapid-held","rate":10}' "$prefs"
grim -t png saved.png
[[ -s saved.png && -s initial.png ]]
if cmp -s initial.png saved.png; then echo 'Editor never redrew.'; exit 1; fi
echo 'One Wayland window. View holds Custom. L4 repeats Xbox X at 10 Hz.'

# In the guest only, register the first editor's executable as our saved
# game. An empty workspace must not start play even while it is running.
profile=$(sed -n 's/^{"version":2,"default":\(.*\),"games":\[\],.*/\1/p' "$prefs")
[[ -n $profile ]]
printf '{"version":2,"default":%s,"games":[{"name":"Test game","executables":["/usr/lib/padrelay-next/padrelay-next"],"profile":%s}]}' \
    "$profile" "$profile" >"$prefs"
# Open the live editor on workspace 2 and switch without a key event.
: >seat.log
trace-wayland seat >seat.log 2>&1 &
seat=$!
for _ in {1..100}; do
    kill -0 "$seat"
    if grep -q 'Seat ready' seat.log; then break; fi
    sleep .1
done
grep -q 'Seat ready' seat.log
cat > fake.script <<'EVENTS'
poll 1000000000
add 11 0x28de 0x1302
end
poll 1100000000
button 11 0 1 1100000000
end
poll 1200000000
button 11 0 0 1200000000
end
poll 1300000000
button 11 0 1 1300000000
end
EVENTS
echo 0 >fake.cursor
swaymsg -q workspace number 2
PADRELAY_SDL_SCRIPT="$PWD/fake.script" PADRELAY_SDL_CURSOR="$PWD/fake.cursor" \
    /relay/padrelay-next >live.log 2>&1 &
live=$!
trap 'kill "$seat" "$live" "$app" "$display" 2>/dev/null || true' EXIT
for _ in {1..150}; do
    kill -0 "$live"
    swaymsg -r -t get_tree >windows.json
    if grep -q "\"pid\": $live," windows.json; then break; fi
    sleep .1
done
grep -q "\"pid\": $live," windows.json
sleep 1
swaymsg -q workspace number 3
sleep 1
for event in /sys/class/input/event*; do
    if [[ -f $event/device/name && $(<"$event/device/name") == "Microsoft X-Box 360 pad" ]]; then
        echo 'A saved game behind an empty workspace started Play'
        exit 1
    fi
done
echo 'An empty workspace left the editor paused while a saved game was running.'
swaymsg -q workspace number 1
for _ in {1..120}; do
    kill -0 "$live"
    for event in /sys/class/input/event*; do
        if [[ -f $event/device/name && $(<"$event/device/name") == "Microsoft X-Box 360 pad" ]]; then
            pad=/dev/input/${event##*/}
            if [[ -r $pad ]]; then break 2; fi
        fi
    done
    sleep .1
done
[[ -n ${pad:-} && -r $pad ]] || { echo 'No virtual controller after leaving Edit'; exit 1; }
echo 1 >fake.cursor
trace-wayland down "$pad"
echo 'A reached the game. Returning to the live editor while holding A.'
swaymsg -q workspace number 2
trace-wayland up "$pad"
echo 'The editor released A. Switching back to the game.'
swaymsg -q workspace number 1
sleep .5
trace-wayland up "$pad"
echo 2 >fake.cursor
sleep .25
echo 3 >fake.cursor
trace-wayland down "$pad"
kill -0 "$live"
echo 'Wayland workspace changes resumed saved controls and cleared held input on return.'
DESKTOP
chmod 755 "$root/init" "$root/desktop"
(cd "$root" && find . -print0 | cpio -o --null --quiet --owner=0:0 -H newc | gzip -1) > "$wr/guest.gz"
echo "Desktop initramfs $(wc -c <"$wr/guest.gz")"
timeout 120 "$QEMU" -L "$PADRELAY_QEMU_DATA" -nodefaults -no-user-config -no-reboot -nic none \
    -machine pc,accel=tcg -cpu max -smp 2 -m 1280 -display none -serial stdio -monitor none \
    -kernel "$PADRELAY_GUEST_KERNEL" -initrd "$wr/guest.gz" \
    -append 'console=ttyS0 quiet panic=-1 padrelay_qa_guest=1' </dev/null | tee "$wr/serial.log"
grep -q 'PadRelay Wayland desktop checks passed' "$wr/serial.log"
