#!/usr/bin/env bash
# Check the files players download. Never install anything or change device permissions.
set -euo pipefail
cd "$(dirname "$0")/../../.."
root=$PWD
build="$root/dist/rust-next-linux"
pkgs="$root/dist/rust-next-linux-packages"
name=PadRelay-Next-linux-x86_64
work=$(mktemp -d /tmp/padrelay-next-verify.XXXXXXXX)
trap 'rm -rf -- "$work"' EXIT
unset PADRELAY_NEXT_ROOT
commit=$(git rev-parse --verify HEAD)
case "$commit" in *[!0-9a-f]*|'') echo 'Build from a Git checkout.' >&2; exit 1;; esac
if [[ $# -gt 0 ]]; then
    compare=(--compare "$1")
else
    compare=()
fi

for ext in deb rpm tar.gz; do
    archive="$name.$ext"
    (cd "$pkgs"; sha256sum --strict --check "$archive.sha256")
    stage="$work/$ext"
    mkdir "$stage"
    case "$ext" in
        deb) dpkg-deb --extract "$pkgs/$archive" "$stage" ;;
        rpm) (cd "$stage"; rpm2cpio "$pkgs/$archive" | cpio -id --quiet --no-absolute-filenames) ;;
        tar.gz) tar --extract --no-same-owner --file="$pkgs/$archive" --directory="$stage" ;;
    esac
    if [[ "$ext" == tar.gz ]]; then
        docs="$stage/$name"
        app="$docs/lib"
        launcher="$docs/padrelay-next"
        cmp "$build/padrelay-access" "$docs/packaging/padrelay-access"
        cmp rust/packaging/linux/padrelay-next-input.socket "$docs/packaging/padrelay-next-input.socket"
        cmp rust/packaging/linux/60-padrelay-next.rules "$docs/packaging/60-padrelay-next.rules"
        sed 's|/usr/lib/padrelay-next/padrelay-access|/usr/local/lib/padrelay-next/padrelay-access|g' \
            rust/packaging/linux/99-padrelay-next-access.rules | cmp - "$docs/packaging/99-padrelay-next-access.rules"
        grep -Fqx 'ExecStart=/usr/local/lib/padrelay-next/padrelay-access' "$docs/packaging/padrelay-next-input@.service"
    else
        docs="$stage/usr/share/doc/padrelay-next"
        app="$stage/usr/lib/padrelay-next"
        launcher="$stage/usr/bin/padrelay-next"
        cmp "$build/padrelay-access" "$app/padrelay-access"
        for rule in 60-padrelay-next.rules 99-padrelay-next-access.rules; do
            cmp "rust/packaging/linux/$rule" "$stage/usr/lib/udev/rules.d/$rule"
        done
        for unit in padrelay-next-input.socket padrelay-next-input@.service; do
            cmp "rust/packaging/linux/$unit" "$stage/usr/lib/systemd/system/$unit"
        done
        desktop-file-validate "$stage/usr/share/applications/padrelay-next.desktop"
        cmp "$docs/SOURCE-REVISION.txt" "$app/SOURCE-REVISION.txt"
    fi
    grep -Fqx "PadRelay-Commit $commit" "$docs/SOURCE-REVISION.txt" || {
        echo "Rebuild $archive at the current revision." >&2
        exit 1
    }
    for file in padrelay-next libSDL3.so.0; do
        cmp "$build/$file" "$app/$file"
    done
    cmp rust/packaging/linux/padrelay-next.sh "$launcher"
    python3 -B rust/packaging/notices/check_bundle.py "$docs/licenses/Rust"
    python3 -B rust/qa/console.py "$launcher"
    python3 -B rust/qa/editor_ui.py "$launcher" --output "$work/frames-$ext" "${compare[@]}"
    if [[ "$ext" == deb ]]; then
        compare=(--compare "$work/frames-deb/frames.json")
    fi
done
echo "All three extracted Linux packages passed."
