"""Reject local build paths in the executable and its runtime libraries."""

import os
import re
import sys
from pathlib import Path


def fixed_roots() -> set[str]:
    paths = {
        str(Path(__file__).resolve().parents[2]),
        *(
            os.environ.get(name, "")
            for name in ("CARGO_HOME", "CARGO_TARGET_DIR", "USERPROFILE", "HOME")
        ),
    }
    return {
        p.rstrip("\\/") + os.sep for p in paths if len(p) > 5 and Path(p).is_absolute()
    }


def has_local_path(data: bytes, roots: set[str]) -> bool:
    folded = data.lower()
    # Include paths from a separate builder, for instance a WSL machine
    # preparing an archive from a Windows-mounted build directory.
    if re.search(rb"(?:[a-z]:[\\/]{1,2}users[\\/]|/mnt/[a-z]/users/)", folded):
        return True
    if re.search(
        rb"(?:/root|/home/[^/\0]+)/\.cargo/|/tmp/[^/\0]*padrelay[^/\0]*/", folded
    ):
        return True
    for root in roots:
        for form in {root, root.replace("\\", "/")}:
            for encoding in ("utf-8", "utf-16-le"):
                if form.encode(encoding).lower() in folded:
                    return True
    return False


def main() -> None:
    roots = fixed_roots()
    if len(sys.argv) < 2:
        raise SystemExit("Supply the application and its runtime libraries.")
    for filename in sys.argv[1:]:
        path = Path(filename)
        if has_local_path(path.read_bytes(), roots):
            raise SystemExit(
                f"{path.name} contains a local build path. Rebuild with the packaging build script."
            )
    print(f"Checked {len(sys.argv) - 1} package binaries for build paths.")


if __name__ == "__main__":
    main()
