#!/usr/bin/env bash
# Build and open just the offline editor from each extracted Linux package.
set -euo pipefail
cd "$(dirname "$0")/.."
export PATH="$HOME/.cargo/bin:$PATH"
bash rust/build-linux.sh
bash rust/packaging/linux/test.sh
bash rust/packaging/linux/package.sh dist/rust-next-linux dist/rust-next-linux-packages
# The combined task checks the packages against the Windows editor's captures.
if [[ ${1:-} != --from-windows ]]; then
    bash rust/packaging/linux/verify.sh
fi
