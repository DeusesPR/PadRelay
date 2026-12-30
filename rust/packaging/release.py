"""Stage a verified desktop release locally. Requires Python 3.11+, Git and Cargo."""
from __future__ import annotations

import argparse
import datetime as dt
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
import tarfile
import tempfile
import tomllib
from pathlib import Path
from zipfile import ZIP_DEFLATED, ZIP_STORED, BadZipFile, ZipFile, ZipInfo

from notices.stage_rust_notices import run_cargo_metadata
from revision import RECEIPT, ROOT, TARGETS, clean_commit, digest, git, receipt

SDL = ROOT / "deps/SDL"
MANIFEST = ROOT / "rust/Cargo.toml"
CRATES_IO = "registry+https://github.com/rust-lang/crates.io-index"
# Only these project-owned files may match the personal data exclusions.
ASSETS = {
    "rust/src/sounds/import.rs",
    "rust/src/sounds/tests.rs",
    "rust/packaging/notices/upstream/sources.json",
    *(f"rust/assets/chimes/{name}-{state}.wav"
      for name in ("arcade", "glass", "orbit", "velvet") for state in ("on", "off")),
}
LOCAL = re.compile(
    r"(^|/)(data|layouts|sounds|logs)/|\.(vdf|log|wav|pfx|p12|pem|key|blend[0-9]*|exe|dll|syso|json)$"
    r"|(^|/)(\.env(\..*)?|diagnose\.txt|(padrelay|config|standalone-profiles)\.(toml|ya?ml))$", re.I
)


def dependencies(version: str) -> dict[str, str]:
    # Cargo also reads manifests it does not compile, including optional
    # desktop backends. Use the full resolution for each supported target.
    # The smaller set of linked packages is appropriate only for notices.
    selected = set()
    for triple in ("x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu"):
        metadata = run_cargo_metadata(MANIFEST, triple, None, False, False)
        packages = {(p["name"], p["version"]) for p in metadata["packages"]}
        if ("padrelay", version) not in packages:
            raise ValueError(f"Missing PadRelay {version} in the {triple} dependency graph.")
        selected.update(packages - {("padrelay", version)})
    locked = tomllib.loads(MANIFEST.with_name("Cargo.lock").read_text("utf-8"))["package"]
    result = {}
    for item in locked:
        key = item["name"], item["version"]
        if key in selected:
            if item.get("source") != CRATES_IO or not re.fullmatch("[a-f0-9]{64}", item.get("checksum", "")):
                raise ValueError(f"Expected a pinned registry source for {key}.")
            result[f"{key[0]}-{key[1]}.crate"] = item["checksum"]
    if not selected or len(result) != len(selected):
        raise ValueError("Cargo.lock does not cover the desktop dependency graph.")
    return result


def check_path(name: str) -> None:
    parts = name.lower().split("/")
    if (re.search(r'[\\:*?"<>|\x00-\x1f]', name)
            or any(p in ("", ".", "..", ".git", ".env", "target", "__pycache__", ".ruff_cache")
                   or p.endswith((" ", ".")) for p in parts)
            or ("dist" in parts and name != "deps/SDL/src/hidapi/dist/hidapi.podspec")
            or (not name.startswith("deps/SDL/") and LOCAL.search(name) and name not in ASSETS)):
        raise ValueError(f"Check for local data or unsafe source path: {name}")


def blobs(repo: Path, revision: str, pin: str):
    """Read original committed bytes, independent of checkout newline settings."""
    entries = git(repo, "ls-tree", "-rz", revision).split(b"\0")
    with subprocess.Popen(["git", "cat-file", "--batch"], cwd=repo,
                          stdin=subprocess.PIPE, stdout=subprocess.PIPE) as proc:
        for entry in entries:
            if not entry:
                continue
            meta, raw = entry.split(b"\t", 1)
            mode, kind, oid = meta.split()
            # The optional Valve assets on the website are distributed separately.
            if repo == ROOT and raw.startswith(b"docs/controller/model/"):
                continue
            if repo == ROOT and raw == b"deps/SDL" and kind == b"commit" and oid.decode() == pin:
                continue
            if kind != b"blob" or mode not in (b"100644", b"100755"):
                raise ValueError(f"Unexpected tree entry {entry!r}.")
            proc.stdin.write(oid + b"\n")
            proc.stdin.flush()
            ident, typ, size = proc.stdout.readline().split()
            data = proc.stdout.read(int(size))
            actual = hashlib.sha1(b"blob " + size + b"\0" + data).hexdigest().encode()
            if (ident != oid or typ != b"blob" or len(data) != int(size)
                    or proc.stdout.read(1) != b"\n" or actual != oid):
                raise ValueError(f"Git blob verification failed for {raw!r}.")
            yield raw.decode("utf-8"), data, int(mode, 8)
        proc.stdin.close()
        if proc.wait():
            raise ValueError("git cat-file failed.")


def sums(entries: dict[str, str]) -> bytes:
    return "".join(f"{sha}  {name}\n" for name, sha in sorted(entries.items())).encode()


def source_zip(output: Path, version: str, commit: str, pin: str, caches: list[Path]) -> Path:
    packages = dependencies(version)
    prefix = f"PadRelay-v{version}/"
    target = output / f"PadRelay-v{version}-source.zip"
    stamp = dt.datetime.fromtimestamp(
        int(git(ROOT, "show", "-s", "--format=%ct", commit)), dt.timezone.utc
    ).timetuple()[:6]
    hashes = {}

    def add(name: str, data: bytes, mode: int = 0o100644) -> None:
        check_path(name)
        full = prefix + name
        if full in hashes or len(full) >= 240:
            raise ValueError(f"Duplicate or overly long source path {name!r}.")
        hashes[full] = hashlib.sha256(data).hexdigest()
        entry = ZipInfo(full, stamp)
        entry.create_system = 3
        entry.external_attr = mode << 16
        codec = ZIP_STORED if name.endswith((".crate", ".png", ".mp4", ".jar")) else ZIP_DEFLATED
        archive.writestr(entry, data, compress_type=codec, compresslevel=6)

    with ZipFile(target, "w") as archive:
        for repo, revision, folder in ((ROOT, commit, ""), (SDL, pin, "deps/SDL/")):
            for path, data, mode in blobs(repo, revision, pin):
                add(folder + path, data, mode)
        for filename, expected in sorted(packages.items()):
            file = next((p / filename for p in caches if (p / filename).is_file()), None)
            if not file or file.is_symlink():
                raise ValueError(f"Missing {filename}. Fetch both targets before staging.")
            data = file.read_bytes()
            if hashlib.sha256(data).hexdigest() != expected:
                raise ValueError(f"Cargo.lock checksum mismatch for {filename}.")
            add("dependency-sources/" + filename, data)
        add("dependency-sources/SHA256SUMS.txt", sums(packages))
        add("SOURCE-REVISION.txt", (
            f"PadRelay {version}\nPadRelay-Commit {commit}\nSDL {pin}\n"
            f"Source https://github.com/DeusesPR/PadRelay/tree/{commit}\n"
            "Build instructions are in rust/README.md.\n"
            "The dependency-sources directory holds the locked Windows and Linux crate archives.\n"
        ).encode())
    with ZipFile(target) as archive:
        names = archive.namelist()
        if len({n.casefold() for n in names}) != len(names) or set(names) != hashes.keys():
            raise ValueError("Missing, unexpected or duplicate files in the source ZIP.")
        for name in names:
            if hashlib.sha256(archive.read(name)).hexdigest() != hashes[name]:
                raise ValueError(f"Source ZIP verification failed for {name}.")
    print(f"Verified {len(hashes)} ZIP entries including {len(packages)} crates.")
    return target


def stage_packages(output: Path, commit: str, version: str, pin: str) -> dict[str, str]:
    result = {}
    for target in TARGETS:
        directory = ROOT / f"dist/rust-next-{target}-packages"
        actual = receipt(directory, target, commit)
        if json.loads((directory / RECEIPT).read_text("utf-8")) != actual:
            raise ValueError(f"Rebuild the {target} packages from {commit}.")
        for name, expected in actual["sha256"].items():
            file = output / name
            shutil.copyfile(directory / name, file)
            if digest(file) != expected:
                raise ValueError(f"{name} changed while staging.")
            result[name] = expected
            if name.endswith(".tar.gz"):
                with tarfile.open(file, "r:gz") as tar:
                    source = tar.extractfile(name[:-7] + "/SOURCE-REVISION.txt")
                    expected_lines = {f"PadRelay-Commit {commit}", f"SDL {pin}",
                                      "Package-Version " + version.replace("-", "~", 1)}
                    if not source or not expected_lines.issubset(source.read().decode().splitlines()):
                        raise ValueError("The portable package has the wrong source revision.")
    return result


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, help="New directory for the release files")
    parser.add_argument("--source-only", action="store_true", help="Skip both desktop packages")
    parser.add_argument("--cache", type=Path, action="append", default=[],
                        help="Additional directory containing Cargo .crate archives")
    parser.add_argument("--expect", help="Only stage this exact Git commit")
    args = parser.parse_args()
    commit = clean_commit()
    if args.expect is not None and args.expect != commit:
        raise ValueError("HEAD differs from the reviewed commit.")
    pin = git(ROOT, "rev-parse", commit + ":deps/SDL").decode().strip()
    version = tomllib.loads(git(ROOT, "show", commit + ":rust/Cargo.toml").decode())["package"]["version"]
    if not re.fullmatch(r"\d+\.\d+\.\d+(?:-[0-9A-Za-z.]+)?", version):
        raise ValueError("Invalid desktop package version.")
    cache = Path(os.environ.get("CARGO_HOME", Path.home() / ".cargo")) / "registry/cache"
    caches = args.cache + sorted(cache.glob("index.crates.io-*"))
    output = args.output or ROOT / f"dist/PadRelay-v{version}"
    if output.exists() or output.is_symlink():
        raise ValueError(f"Choose a new release directory. {output} already exists.")
    output.parent.mkdir(parents=True, exist_ok=True)
    with tempfile.TemporaryDirectory(dir=output.parent) as temp:
        staging = Path(temp) / "assets"
        staging.mkdir()
        hashes = {} if args.source_only else stage_packages(staging, commit, version, pin)
        archive = source_zip(staging, version, commit, pin, caches)
        hashes[archive.name] = digest(archive)
        (staging / "SHA256SUMS.txt").write_bytes(sums(hashes))
        if clean_commit() != commit:
            raise ValueError("HEAD changed during staging.")
        staging.rename(output)
    print(f"Staged PadRelay {version} from {commit} in {output}.")


if __name__ == "__main__":
    try:
        main()
    except (OSError, KeyError, ValueError, RuntimeError, subprocess.CalledProcessError,
            BadZipFile, tarfile.TarError) as error:
        sys.exit(f"Release staging failed. {error}")
