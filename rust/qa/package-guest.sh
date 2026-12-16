#!/usr/bin/env bash
# Exercise both package managers inside a diskless Linux guest. Only package
# resolution and assembly of the guest filesystem take place on the host.
set -euo pipefail
cd "$(dirname "$0")/.."
export LC_ALL=C
packages=../dist/rust-next-linux-packages
name=PadRelay-Next-linux-x86_64
kernel=${PADRELAY_GUEST_KERNEL:?Run bash rust/qa/ubuntu-guest.sh --packages}
qemu=${QEMU:?Missing QEMU}
data=${PADRELAY_QEMU_DATA:?Missing QEMU data}
for kind in deb rpm; do
    (cd "$packages"; sha256sum --strict --check "$name.$kind.sha256")
done
# No apt/dnf or network inside the VM. Validate the Debian dependencies
# against this host's actual package index without changing anything.
apt-get -s --no-install-recommends -o Debug::NoLocking=true install "$packages/$name.deb" >/dev/null

work=$(mktemp -d)
trap 'rm -rf -- "$work"' EXIT
umask 022
root="$work/root"
mkdir -p "$root"/{bin,dev,proc,sys,run,tmp,etc,root,usr/lib,usr/bin,usr/sbin} \
    "$root"/var/lib/{dpkg/{updates,info,parts,triggers},rpm} "$root"/var/log
touch "$root/var/lib/dpkg/status"
printf 'root:x:0:0:root:/root:/bin/sh\ntest:x:1000:1000:Test:/run/player:/bin/sh\n' > "$root/etc/passwd"
printf 'root:x:0:\ntest:x:1000:\n' > "$root/etc/group"

busybox=$(command -v busybox)
file "$busybox" | grep -q 'statically linked' || { echo 'Use busybox-static.' >&2; exit 1; }
cp "$busybox" "$root/bin/busybox"
ln -s busybox "$root/bin/sh"
# Stage the host tools and their dependencies, never the host package
# databases, accounts, actual controller nodes, or desktop configuration.
symbols="$work/libraries"
for tool in dpkg dpkg-deb dpkg-query dpkg-split tar rpm rpmdb rpmkeys udevadm setpriv bash env \
            start-stop-daemon ldconfig update-desktop-database gtk-update-icon-cache; do
    src=$(command -v "$tool")
    dest=usr/bin
    case "$tool" in
        ldconfig|start-stop-daemon) dest=usr/sbin ;;
        bash) dest=bin ;;
    esac
    cp -L "$src" "$root/$dest/$tool"
    if file -L "$src" | grep -q 'dynamically linked'; then
        ldd "$src" >>"$symbols"
    fi
done
cp -a /usr/lib/rpm "$root/usr/lib/"
# Do not run ldd on the package payload. Resolve its extra shared libraries
# by name, including those loaded dynamically by SDL.
for name_so in libfontconfig.so.1 libgcc_s.so.1 libudev.so.1; do
    lib=$(ldconfig -p | awk -v n="$name_so" '$1 == n && /x86-64/ && !seen++ {print $NF}')
    [[ -r "$lib" ]] || { echo "Missing $name_so" >&2; exit 1; }
    cp -L --parents "$lib" "$root"
    ldd "$lib" >>"$symbols"
done
awk '/=> \// {print $3} /^[[:space:]]*\// {print $1}' "$symbols" | sort -u |
    while read -r lib; do cp -L --parents "$lib" "$root"; done
cp "$packages/$name.deb" "$root/next.deb"
cp "$packages/$name.rpm" "$root/next.rpm"
cat > "$root/init" <<'INIT'
#!/bin/bash
set -eu -o pipefail
[ "$$" = 1 ] || exit 1
export PATH=/usr/bin:/usr/sbin:/bin HOME=/root LC_ALL=C TMPDIR=/tmp
/bin/busybox mount -t proc proc /proc
/bin/busybox grep -qw padrelay_package_guest=1 /proc/cmdline || exit 1
exec </dev/console >/dev/console 2>&1
/bin/busybox --install -s /bin
trap '/bin/busybox poweroff -f' EXIT
mount -t sysfs sysfs /sys
mount -t devtmpfs devtmpfs /dev
chmod 1777 /tmp
uname -srv
mkdir -p /run/player/.config/padrelay /usr/lib/udev/rules.d /usr/share/icons/hicolor
printf 'earlier game\n' > /run/player/.config/padrelay/profile.conf
printf 'earlier executable\n' > /usr/bin/padrelay
printf '# Earlier PadRelay rules\n' > /usr/lib/udev/rules.d/60-padrelay.rules
sha256sum /run/player/.config/padrelay/profile.conf /usr/bin/padrelay \
          /usr/lib/udev/rules.d/60-padrelay.rules >/earlier.sha256
chown -R 1000:1000 /run/player

player() {
    HOME=/run/player XDG_CONFIG_HOME=/run/player/.config \
        setpriv --reuid=1000 --regid=1000 --clear-groups /usr/bin/padrelay-next "$@"
}
check_install() {
    [ -f /usr/lib/padrelay-next/libSDL3.so.0 ]
    [ -x /usr/lib/padrelay-next/padrelay-next ]
    [ -x /usr/lib/padrelay-next/padrelay-access ]
    [ -f /usr/lib/systemd/system/padrelay-next-input.socket ]
    [ -f /usr/lib/systemd/system/padrelay-next-input@.service ]
    [ -f /usr/lib/modules-load.d/padrelay-next-uinput.conf ]
    [ -f /usr/share/applications/padrelay-next.desktop ]
    [ -f /usr/lib/udev/rules.d/60-padrelay-next.rules ]
    [ -f /usr/lib/udev/rules.d/99-padrelay-next-access.rules ]
    # Run the rules against the guest kernel, which has uinput built in.
    if ! udevadm test /sys/class/misc/uinput >/udev.log 2>&1 ||
        ! grep -qF '60-padrelay-next.rules' /udev.log ||
        ! grep -Eq '^(CURRENT_)?TAGS=.*:uaccess:' /udev.log; then
        tail -25 /udev.log
        exit 1
    fi
    player version
    sha256sum -c /earlier.sha256
}
check_remove() {
    for path in /usr/bin/padrelay-next /usr/lib/padrelay-next \
                /usr/lib/systemd/system/padrelay-next-input.socket \
                /usr/lib/systemd/system/padrelay-next-input@.service \
                /usr/share/applications/padrelay-next.desktop \
                /usr/lib/modules-load.d/padrelay-next-uinput.conf \
                /usr/lib/udev/rules.d/60-padrelay-next.rules \
                /usr/lib/udev/rules.d/99-padrelay-next-access.rules; do
        if [ -e "$path" ]; then echo "Left behind: $path"; exit 1; fi
    done
    sha256sum -c /earlier.sha256
    sha256sum -c /saved.sha256
}

# The package databases start empty. Only binary package transactions,
# hooks and file ownership are under test here. This is an Ubuntu kernel,
# so the RPM check does not assess dependency resolution on Fedora.
install_deb() {
    /usr/bin/dpkg --force-depends -i /next.deb >/dpkg.log 2>&1 || { cat /dpkg.log; exit 1; }
    /usr/bin/dpkg-query -W -f='${Status}\n' padrelay-next | grep -q 'install ok installed'
    /usr/bin/dpkg --verify padrelay-next >/verify.log
    if [ -s /verify.log ]; then cat /verify.log; exit 1; fi
    check_install
}
install_rpm() {
    rpm --dbpath /var/lib/rpm -U --nodeps --replacepkgs /next.rpm
    rpm --dbpath /var/lib/rpm -V --nodeps padrelay-next
    check_install
}
save_controls() {
    player map l4 "$1" >/map.log
    sha256sum /run/player/.config/PadRelay-Next/preferences.json >/saved.sha256
    player export "/run/player/layout-$1.json"
    player validate "/run/player/layout-$1.json" >/validate.log
}

echo 'Installing .deb'
install_deb
save_controls x
echo 'Reinstalling .deb with saved controls'
install_deb
sha256sum -c /saved.sha256
/usr/bin/dpkg -P padrelay-next
check_remove
echo 'Installing .rpm over retained preferences'
rpm --dbpath /var/lib/rpm --initdb
install_rpm
sha256sum -c /saved.sha256
save_controls y
echo 'Reinstalling .rpm with saved controls'
install_rpm
sha256sum -c /saved.sha256
rpm --dbpath /var/lib/rpm --nodeps -e padrelay-next
check_remove
echo 'PadRelay Linux package transactions passed'
INIT

chmod 755 "$root" "$root/init"
(cd "$root" && find . -print0 | cpio -o --null --quiet --owner=0:0 -H newc | gzip -1) > "$work/initrd.gz"
timeout 240 "$qemu" -L "$data" -nodefaults -no-user-config -no-reboot -nic none \
    -machine pc,accel=tcg -cpu max -smp 2 -m 1024 -display none -serial stdio -monitor none \
    -kernel "$kernel" -initrd "$work/initrd.gz" \
    -append 'console=ttyS0 quiet panic=-1 padrelay_package_guest=1' </dev/null | tee "$work/serial.log"
grep -q 'PadRelay Linux package transactions passed' "$work/serial.log"
