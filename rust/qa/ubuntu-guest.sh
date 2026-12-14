#!/usr/bin/env bash
# Ubuntu x86-64 and Ubuntu on WSL. Extract distro packages to a private build
# cache, never install a kernel or load a driver on the development machine.
set -euo pipefail
export LC_ALL=C
export PATH="$HOME/.cargo/bin:$PATH"
cd "$(dirname "$0")/.."
download="$PWD/qa/download-guest.sh"
if [[ $(uname -m) != x86_64 ]]; then echo 'Use an x86_64 Ubuntu build environment.' >&2; exit 1; fi
for tool in apt-get apt-cache dpkg-deb rustc cargo cpio file busybox python3 gzip; do
    command -v "$tool" >/dev/null || { echo "Missing build tool: $tool" >&2; exit 1; }
done
meta=$(printenv PADRELAY_GUEST_META || echo linux-image-virtual)
[[ "$meta" =~ ^linux-image-virtual(-hwe-[0-9]+\.[0-9]+)?$ ]] || { echo 'Expected an Ubuntu virtual kernel package.' >&2; exit 1; }
kernel=$(apt-cache depends "$meta" | awk '/Depends: linux-image-[0-9]/ && !k {k=$2} END {print k}')
[[ "$kernel" =~ ^linux-image-[0-9.-]+-generic$ ]] || { echo "Cannot resolve $meta from the local apt index." >&2; exit 1; }
qemu=$(apt-cache policy qemu-system-x86 | awk '/Candidate:/ {print $2}')
[[ "$qemu" =~ ^[0-9a-zA-Z.:+~-]+$ ]] || { echo 'Cannot resolve qemu-system-x86 from the local apt index.' >&2; exit 1; }
cache=$(printenv XDG_CACHE_HOME || echo "$HOME/.cache")
cache="$cache/PadRelay-Next"
umask 077
mkdir -p "$cache"
cache=$(cd "$cache" && pwd)
bundle="$cache/guest-$kernel-${qemu//:/_}"
if [[ ! -f "$bundle/ready" ]]; then
    work=$(mktemp -d "$cache/stage.XXXXXXXX")
    trap 'rm -rf -- "$work"' EXIT
    (
        cd "$work"
        mkdir deps tools
        cd deps
        # Only use the signed package indexes and their checksums. Include
        # QEMU itself even when the distribution version is already installed.
        apt-get -s --no-install-recommends install qemu-system-x86 > plan
        awk '/^Inst / {print $2}' plan > list
        printf '%s\n' qemu-system-x86 qemu-system-common qemu-system-data seabios "$kernel" >> list
        mapfile -t packages < <(sort -u list)
        bash "$download" "${packages[@]}"
        for deb in ./*.deb; do dpkg-deb -x "$deb" ../tools; done
        cd ../tools
        cp usr/share/seabios/bios-256k.bin usr/share/qemu/
        cat > qemu <<'LAUNCH'
#!/usr/bin/env bash
set -eu
root="$(dirname "$0")/usr"
export LD_LIBRARY_PATH="$root/lib/x86_64-linux-gnu"
export QEMU_MODULE_DIR="$root/lib/x86_64-linux-gnu/qemu"
exec "$root/bin/qemu-system-x86_64" "$@"
LAUNCH
        chmod +x qemu
        ./qemu -version
        touch ready
    )
    mv -T "$work/tools" "$bundle" || test -f "$bundle/ready"
fi
export QEMU="$bundle/qemu"
export PADRELAY_QEMU_DATA="$bundle/usr/share/qemu"
export PADRELAY_GUEST_KERNEL="$bundle/boot/vmlinuz-${kernel#linux-image-}"
# Keep Linux Cargo objects on the Linux filesystem when running on WSL.
export CARGO_TARGET_DIR="${CARGO_TARGET_DIR:-$cache/target}"
export CARGO_BUILD_JOBS="${CARGO_BUILD_JOBS:-4}"
case "$*" in
    '') bash qa/kernel-guest.sh ;;
    --hid)
        # Export only the three matching modules to the initramfs builder.
        # Module insertion happens in the isolated kernel, never on this host.
        version=${kernel#linux-image-}
        folder="$cache/hid-$version"
        if [[ ! -f "$folder/ready" ]]; then
            (
                work=$(mktemp -d "$cache/hid.XXXXXXXX")
                trap 'rm -rf -- "$work"' EXIT
                cd "$work"
                bash "$download" "linux-modules-$version" "linux-modules-extra-$version"
                mkdir stage
                for deb in ./*.deb; do
                    # Keep the compressed module until extraction has finished.
                    dpkg-deb --fsys-tarfile "$deb" | tar -xf - -C stage --transform='s:.*/::' \
                        --wildcards --no-wildcards-match-slash "*/lib/modules/$version/kernel/drivers/hid/*hid*.ko*"
                done
                mkdir selected
                for driver in hid hid-generic uhid; do
                    if [[ -f "stage/$driver.ko.zst" ]]; then
                        zstd -dc "stage/$driver.ko.zst" > "selected/$driver.ko"
                    elif [[ -f "stage/$driver.ko.xz" ]]; then
                        xz -dc "stage/$driver.ko.xz" > "selected/$driver.ko"
                    else
                        cp -- "stage/$driver.ko" selected/
                    fi
                done
                touch selected/ready
                mv -T selected "$folder" || test -f "$folder/ready"
            )
        fi
        PADRELAY_GUEST_HID="$folder" bash qa/kernel-guest.sh ;;
    --x11) PADRELAY_GUEST_X11=1 bash qa/kernel-guest.sh ;;
    --wayland) bash qa/wayland-guest.sh ;;
    --packages) bash qa/package-guest.sh ;;
    *) echo 'Expected no arguments, --hid, --x11, --wayland or --packages.' >&2; exit 2 ;;
esac
