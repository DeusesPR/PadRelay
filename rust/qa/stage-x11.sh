#!/usr/bin/env bash
# Add a real X server and window manager to the diskless relay guest.
# The build host only supplies files. Nothing connects to its display.
set -euo pipefail
export LC_ALL=C
root=${1:?Missing private root for the test kernel}
[[ -f "$root/bin/verify" && -f "$root/relay/libSDL3.so.0" && -f "$root/bin/busybox" ]]
for tool in Xvfb xkbcomp setpriv; do
    command -v "$tool" >/dev/null || { echo "Missing test tool: $tool" >&2; exit 1; }
done
download="$PWD/qa/download-guest.sh"
cache="${XDG_CACHE_HOME:-$HOME/.cache}/PadRelay-Next"
revision=$(apt-cache policy openbox | awk '/Candidate:/ {print $2}' | sha256sum | cut -c1-16)
base="$cache/x11-$revision"
if [[ ! -f "$base/ready" ]]; then
    mkdir -p "$cache"
    wr=$(mktemp -d "$cache/desktop.XXXXXXXX")
    trap 'rm -rf -- "$wr"' EXIT
    (
        cd "$wr"
        mkdir tools
        apt-get -s --no-install-recommends install openbox > plan
        awk '/^Inst / {print $2}' plan > list
        echo openbox >>list
        mapfile -t packages < <(sort -u list)
        bash "$download" "${packages[@]}"
        for deb in ./*.deb; do dpkg-deb -x "$deb" tools; done
        touch tools/ready
        mv -T tools "$base" || test -f "$base/ready"
    )
fi

libdir=x86_64-linux-gnu
mkdir -p "$root"/{etc,usr/bin,usr/share,lib64} "$root/lib/$libdir"
cp "$(command -v Xvfb)" "$root/bin/Xvfb"
cp "$(command -v xkbcomp)" "$root/usr/bin/xkbcomp"
cp "$(command -v setpriv)" "$root/bin/droppriv"
cp "$base/usr/bin/openbox" "$root/bin/"
cp -a "$base/usr/share/themes" "$root/usr/share/"
cp -a --parents /usr/share/X11/xkb /usr/share/X11/locale /usr/share/fonts/truetype/dejavu "$root/"
mkdir -p "$root/etc/fonts"
echo '<fontconfig><dir>/usr/share/fonts</dir><cachedir>/tmp/cache</cachedir></fontconfig>' > "$root/etc/fonts/fonts.conf"
printf 'root:x:0:0:root:/root:/bin/sh\ntest:x:1000:1000:Test:/run:/bin/sh\n' > "$root/etc/passwd"
printf 'root:x:0:\ntest:x:1000:\n' > "$root/etc/group"
cat > "$root/etc/openbox.xml" <<'XML'
<openbox_config xmlns="http://openbox.org/3.4/rc">
  <focus><focusNew>yes</focusNew><followMouse>no</followMouse></focus>
  <theme><name>Clearlooks</name></theme>
</openbox_config>
XML
# winit loads these on demand, so ldd on the editor alone is insufficient.
for name in libX11.so.6 libX11-xcb.so.1 libXcursor.so.1 libXi.so.6 libXrandr.so.2 \
            libxkbcommon.so.0 libxkbcommon-x11.so.0 libdbus-1.so.3; do
    cp -L "/usr/lib/$libdir/$name" "$root/lib/$libdir/"
done
export LD_LIBRARY_PATH="$base/usr/lib/$libdir"
for bin in "$root/bin/"{openbox,Xvfb,droppriv} "$root/usr/bin/xkbcomp" "$root"/lib/"$libdir"/*.so.*; do
    ldd "$bin" >>"$root/../ldd.log"
done
unset LD_LIBRARY_PATH
if grep "not found" "$root/../ldd.log"; then exit 1; fi
awk '/=> \// {print $3} /^[[:space:]]*\// {print $1}' "$root/../ldd.log" | sort -u | while read -r lib; do
    if [[ "$lib" == /lib64/* ]];then d=lib64;else d=lib/$libdir;fi
    cp -L "$lib" "$root/$d/"
done

cat > "$root/desktop-x11" <<'DESKTOP'
#!/bin/sh
set -e
cd /run
export DISPLAY=:1 XDG_SESSION_TYPE=x11 XDG_RUNTIME_DIR=/run
Xvfb :1 -nolisten tcp -screen 0 1600x1000x24 +extension RANDR >server.log 2>&1 &
server=$!
trap 'kill "$server" "${wm:-}" 2>/dev/null || true' EXIT
while ! test -S /tmp/.X11-unix/X1; do kill -0 "$server"; sleep .1; done
# The root EWMH properties appear while Openbox is still processing its
# startup queue. A client mapped in that interval can lose its first MapRequest.
openbox --config-file /etc/openbox.xml --startup '/bin/busybox touch /run/wm-ready' >wm.log 2>&1 &
wm=$!
for i in $(seq 1 150); do
    test ! -f /run/wm-ready || break
    kill -0 "$wm"
    sleep .1
done
test -f /run/wm-ready || { echo "Openbox did not finish startup"; exit 1; }
/bin/verify --ignored --test-threads=1 --nocapture x11_guest::
DESKTOP
cat > "$root/seat" <<'SEAT'
#!/bin/sh
set -e
[ "$(busybox readlink /proc/1/exe)" = /bin/busybox ]
# Model an active local session. Grant access only to this guest's Xbox pad.
busybox --install -s /bin
export PATH=/bin:/usr/bin
chmod 0700 /run
mkdir -p /dev/shm /tmp/.X11-unix /var/lib/xkb
mount -t tmpfs tmpfs /dev/shm
chmod 1777 /dev/shm /tmp/.X11-unix /var/lib/xkb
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
if ! /bin/droppriv --reuid=1000 --regid=1000 --clear-groups --no-new-privs /bin/sh /desktop-x11; then
    tail -20 /run/server.log /run/wm.log || true
    exit 1
fi
SEAT
