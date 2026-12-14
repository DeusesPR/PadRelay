"""Verify a staged Rust notice directory against the release build on this host."""

import argparse
import hashlib
import json
import subprocess
from pathlib import Path


def check(root: Path, *, build: bool) -> None:
    index = json.loads((root / "INDEX.json").read_bytes())
    if index["missing_notices"] or not index["crates"]:
        raise ValueError("Incomplete third-party notices.")
    names = set()
    for pkg in index["crates"]:
        names.add((pkg["name"], pkg["version"]))
        if not any(f["kind"] == "license" for f in pkg["files"]):
            raise ValueError(f"Missing license for {pkg['name']}.")
        for item in pkg["files"]:
            path = root / item["path"]
            if not path.resolve().is_relative_to(root.resolve()):
                raise ValueError("Unexpected path in notice index.")
            data = path.read_bytes()
            if hashlib.sha256(data).hexdigest() != item["sha256"]:
                raise ValueError(f"Corrupt notice {item['path']}.")
    for required in (
        "Inter/OFL.txt",
        "std/COPYRIGHT-library.html",
        "ATTRIBUTION.txt",
        "VERSIONS.txt",
    ):
        if not (root / required).read_bytes():
            raise ValueError(f"Empty {required}.")
    if build:
        manifest = Path(__file__).resolve().parents[2] / "Cargo.toml"
        cargo = [
            "cargo",
            "build",
            "--manifest-path",
            str(manifest),
            "--release",
            "--locked",
            "--offline",
            "--message-format=json",
        ]
        messages = subprocess.check_output(cargo, encoding="utf-8")
        compiled = set()
        for line in messages.splitlines():
            msg = json.loads(line)
            if msg["reason"] != "compiler-artifact":
                continue
            pid = msg["package_id"]
            if (
                pid.startswith("path+")
                and Path(msg["manifest_path"]).resolve() == manifest
            ):
                continue
            crate, version = pid.rsplit("#", 1)[1].split("@", 1)
            compiled.add((crate, version))
        if compiled != names:
            raise ValueError(
                f"Missing {sorted(compiled - names)}, extra {sorted(names - compiled)}."
            )
    print(f"Verified {len(names)} crate notices for {index['target']}.")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("bundle", type=Path, help="Extracted licenses/Rust directory")
    parser.add_argument(
        "--build",
        action="store_true",
        help="Require an exact match with local Cargo release artifacts",
    )
    args = parser.parse_args()
    check(args.bundle, build=args.build)
