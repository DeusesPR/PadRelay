"""Bind local release packages to a clean build of a single commit."""
from __future__ import annotations

import argparse
import hashlib
import json
import platform
import re
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
TARGETS = {
    "windows": ("PadRelay-Next-Setup-x64.exe",),
    "linux": tuple("PadRelay-Next-linux-x86_64." + ext for ext in ("deb", "rpm", "tar.gz")),
}
RECEIPT = "package-revision.json"


def git(repo: Path, *args: str) -> bytes:
    flags = ["git", "--no-optional-locks"]
    # WSL and Windows share the checkout, but read different global configs.
    # SDL has no .gitattributes. Apply the same CRLF normalization to its index.
    if "microsoft" in platform.release().lower() and re.match(r"^/mnt/[a-z]/", str(repo)):
        flags += ["-c", "core.autocrlf=true"]
    return subprocess.check_output([*flags, *args], cwd=repo)


def clean_commit(root: Path = ROOT) -> str:
    if not (root / ".git").exists() or not (root / "deps/SDL/.git").exists():
        raise ValueError("Package from a Git checkout with the SDL submodule initialized.")
    commit = git(root, "rev-parse", "--verify", "HEAD").decode().strip()
    if not re.fullmatch(r"[0-9a-f]{40}", commit):
        raise ValueError("Unexpected PadRelay revision.")
    if git(root, "status", "--porcelain=v1", "-z", "--untracked-files=all",
           "--ignore-submodules=none"):
        raise ValueError("Package only a clean checkout, including its SDL submodule.")
    if git(root, "rev-parse", commit + ":deps/SDL") != git(root / "deps/SDL", "rev-parse", "HEAD"):
        raise ValueError("SDL differs from the pinned revision.")
    if git(root, "rev-parse", "HEAD").decode().strip() != commit:
        raise ValueError("HEAD changed during the release check.")
    return commit


def digest(path: Path) -> str:
    if not path.is_file() or path.is_symlink():
        raise ValueError(f"Expected a regular file for {path.name}.")
    sha = hashlib.sha256()
    with path.open("rb") as stream:
        for block in iter(lambda: stream.read(1024 * 1024), b""):
            sha.update(block)
    return sha.hexdigest()


def receipt(directory: Path, target: str, commit: str) -> dict:
    hashes = {}
    for name in TARGETS[target]:
        package = directory / name
        if not 0 < package.stat().st_size <= 256 * 1024 * 1024:
            raise ValueError(f"Package size outside updater limits for {name}.")
        sha = digest(package)
        if (directory / (name + ".sha256")).read_bytes() != f"{sha}  {name}\n".encode():
            raise ValueError(f"Invalid or outdated checksum for {name}.")
        hashes[name] = sha
    return {"commit": commit, "sha256": hashes}


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--expect", help="Check that the build started at this commit")
    parser.add_argument("--record", choices=TARGETS, help="Record a successful full build")
    args = parser.parse_args()
    commit = clean_commit()
    if args.expect and args.expect != commit:
        raise ValueError("HEAD changed during the build. Rebuild both packages.")
    if args.record:
        if not args.expect:
            parser.error("--record requires --expect")
        directory = ROOT / f"dist/rust-next-{args.record}-packages"
        manifest = receipt(directory, args.record, commit)
        with (directory / RECEIPT).open("w", encoding="utf-8", newline="\n") as stream:
            json.dump(manifest, stream, indent=2)
            stream.write("\n")
    print(commit)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as error:
        sys.exit(f"Release check failed. {error}")
