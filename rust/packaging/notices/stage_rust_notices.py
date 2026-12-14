#!/usr/bin/env python3
"""Offline cross-platform tool to stage Rust dependency licenses and notices.

Discovers the resolved target-specific non-dev dependency graph using:
    cargo tree --offline --locked --target <triple> --edges normal,build
    cargo metadata --format-version 1 --offline --locked --filter-platform <triple>

Stages verbatim upstream license, copyright, and notice files along with
machine-readable and human-readable indexes and a missing-notices report,
without leaking host-local filesystem paths into distribution outputs.
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import re
import shutil
import subprocess
import sys
from collections import Counter
from pathlib import Path
from typing import Any

SCHEMA_VERSION = 1

# Top-level filenames that represent license texts.
LICENSE_FILE_RE = re.compile(
    r"^(?:licen[cs]es?|copying|unlicen[cs]e|eula)(?:[._-].*)?$",
    re.IGNORECASE,
)

# Top-level filenames that represent copyright, notice, patent, or author files.
NOTICE_FILE_RE = re.compile(
    r"^(?:copyrights?|notices?|patents?|authors?|third[-_ ]?party|legal)(?:[._-].*)?$",
    re.IGNORECASE,
)

# Subdirectory filenames (outside tests/benches/examples) that carry embedded
# third-party license or notice texts.
EMBEDDED_FILE_RE = re.compile(
    r"^(?:licen[cs]es?|copying|copyrights?|notices?|unlicen[cs]e|patents?|third[-_ ]?party|legal)(?:[._-].*)?$",
    re.IGNORECASE,
)

EMBEDDED_EXT_RE = re.compile(r"\.(?:license|copying|notice)$", re.IGNORECASE)

# Top-level directories dedicated to license/legal texts (e.g. REUSE LICENSES/).
LICENSE_DIR_NAMES = frozenset({"licenses", "license", "legal", "notices"})

# Subdirectories skipped when scanning for embedded third-party notices.
SKIP_SUBDIRS = frozenset(
    {
        ".git",
        ".github",
        "target",
        "tests",
        "test",
        "benches",
        "bench",
        "examples",
        "example",
        "fuzz",
    }
)

# File extensions that are source code, configs, or binary assets rather than
# license/notice texts.
EXCLUDED_EXTENSIONS = frozenset(
    {
        ".rs",
        ".c",
        ".cc",
        ".cpp",
        ".cxx",
        ".h",
        ".hh",
        ".hpp",
        ".m",
        ".mm",
        ".py",
        ".js",
        ".mjs",
        ".cjs",
        ".ts",
        ".tsx",
        ".jsx",
        ".sh",
        ".bash",
        ".ps1",
        ".bat",
        ".cmd",
        ".slint",
        ".json",
        ".toml",
        ".lock",
        ".yml",
        ".yaml",
        ".xml",
        ".html",
        ".htm",
        ".css",
        ".png",
        ".jpg",
        ".jpeg",
        ".gif",
        ".bmp",
        ".ico",
        ".svg",
        ".ttf",
        ".otf",
        ".woff",
        ".woff2",
        ".wasm",
        ".bin",
        ".dat",
        ".o",
        ".a",
        ".so",
        ".dll",
        ".lib",
        ".exe",
        ".natvis",
        ".proto",
        ".stderr",
        ".stdout",
        ".dng",
    }
)

WINDOWS_RESERVED_NAMES = frozenset(
    {
        "con",
        "prn",
        "aux",
        "nul",
        *(f"com{i}" for i in range(1, 10)),
        *(f"lpt{i}" for i in range(1, 10)),
    }
)

TINY_LICENSE_THRESHOLD_BYTES = 200
STAGED_TOP_LEVEL_ITEMS = (
    "INDEX.json",
    "INDEX.md",
    "ATTRIBUTION.txt",
    "MISSING-NOTICES.md",
    "crates",
    "std",
    "Inter",
    "VERSIONS.txt",
)


def detect_host_triple() -> str:
    """Return the active rustc host target triple."""
    try:
        out = subprocess.check_output(["rustc", "-vV"], text=True)
    except (OSError, subprocess.CalledProcessError) as exc:
        raise RuntimeError(
            "Unable to detect host target triple via `rustc -vV`; pass --target explicitly."
        ) from exc
    for line in out.splitlines():
        if line.startswith("host:"):
            return line.split(":", 1)[1].strip()
    raise RuntimeError(
        "Could not parse host triple from `rustc -vV`; pass --target explicitly."
    )


def run_cargo_metadata(
    manifest_path: Path,
    target: str,
    features: str | None,
    no_default_features: bool,
    all_features: bool,
) -> dict[str, Any]:
    """Run cargo metadata offline and locked for a single target triple."""
    cmd = [
        "cargo",
        "metadata",
        "--format-version",
        "1",
        "--manifest-path",
        str(manifest_path),
        "--offline",
        "--locked",
        "--filter-platform",
        target,
    ]
    if no_default_features:
        cmd.append("--no-default-features")
    if all_features:
        cmd.append("--all-features")
    if features:
        cmd.extend(["--features", features])

    proc = subprocess.run(cmd, capture_output=True, encoding="utf-8")
    if proc.returncode != 0:
        stderr = proc.stderr.strip()
        raise RuntimeError(
            f"cargo metadata failed (exit {proc.returncode}) for target {target}:\n{stderr}"
        )
    return json.loads(proc.stdout)


def enabled_packages(
    manifest_path: Path,
    target: str,
    features: str | None,
    no_default_features: bool,
    all_features: bool,
    include_build_deps: bool,
) -> set[tuple[str, str]]:
    # Metadata also includes optional backends enabled by dev dependencies.
    # Ask Cargo for the packages selected by this exact binary build.
    args = [
        "cargo",
        "tree",
        "--offline",
        "--locked",
        "--manifest-path",
        str(manifest_path),
        "--target",
        target,
        "--format",
        "{p}",
        "--prefix",
        "none",
        "--edges",
        "normal,build" if include_build_deps else "normal",
    ]
    if no_default_features:
        args.append("--no-default-features")
    if all_features:
        args.append("--all-features")
    if features:
        args.extend(["--features", features])
    proc = subprocess.run(args, capture_output=True, encoding="utf-8")
    if proc.returncode:
        raise RuntimeError(f"cargo tree failed for {target}.\n{proc.stderr}")
    active = set()
    for line in proc.stdout.splitlines():
        match = re.fullmatch(r"(\S+) v(\S+)(?: .*)?", line)
        if not match:
            raise RuntimeError(f"Unrecognized cargo tree entry {line!r}.")
        active.add(match.groups())
    return active


def resolve_non_dev_dependencies(
    metadata: dict[str, Any],
    active: set[tuple[str, str]],
    include_build_deps: bool = True,
) -> tuple[dict[str, Any], list[dict[str, Any]]]:
    """Follow the enabled tree, tracking reachability via a build edge."""
    packages = {p["id"]: p for p in metadata["packages"]}
    graph = metadata["resolve"]
    nodes = {n["id"]: n for n in graph["nodes"]}
    root_id = graph["root"]
    root_pkg = packages[root_id]
    direct: set[str] = set()
    paths: dict[str, set[str]] = {}
    stack = [(root_id, "normal")]
    while stack:
        node, scope = stack.pop()
        reached = paths.setdefault(node, set())
        if scope in reached:
            continue
        reached.add(scope)
        for edge in nodes[node]["deps"]:
            pid = edge["pkg"]
            pkg = packages[pid]
            if (pkg["name"], pkg["version"]) not in active:
                continue
            for dep in edge["dep_kinds"]:
                kind = dep["kind"]
                if kind == "dev" or (kind == "build" and not include_build_deps):
                    continue
                if node == root_id:
                    direct.add(pid)
                stack.append((pid, "build" if kind == "build" else scope))

    records = []
    names = set()
    for pid, scopes in paths.items():
        pkg = packages[pid]
        key = pkg["name"], pkg["version"]
        if key in names:
            raise RuntimeError(
                f"Multiple sources for {key}, review them before packaging."
            )
        names.add(key)
        if pid == root_id:
            continue
        records.append(
            {
                "package": pkg,
                "scope": "normal+build" if len(scopes) == 2 else next(iter(scopes)),
                "direct": pid in direct,
                "is_proc_macro": any(
                    "proc-macro" in t["crate_types"] for t in pkg["targets"]
                ),
            }
        )

    if active != names:
        raise RuntimeError(
            f"Cargo metadata and tree disagree on {sorted(active ^ names)}."
        )
    records.sort(key=lambda r: (r["package"]["name"].lower(), r["package"]["version"]))
    return root_pkg, records


def upstream_files(pkg: dict[str, Any]) -> list[dict[str, Any]]:
    """Use the parent project's text only when the packaged git revision matches."""
    root = Path(__file__).resolve().parent / "upstream"
    vcs = Path(pkg["manifest_path"]).with_name(".cargo_vcs_info.json")
    if not vcs.is_file():
        return []
    stamp = json.loads(vcs.read_text(encoding="utf-8"))["git"]
    if stamp.get("dirty"):
        return []
    commit = stamp["sha1"]
    for source in json.loads((root / "sources.json").read_text(encoding="utf-8")):
        if (
            source["repository"] != pkg["repository"]
            or commit not in source["revisions"]
        ):
            continue
        files = []
        for name, digest in source["files"].items():
            if not LICENSE_FILE_RE.fullmatch(name) or Path(name).name != name:
                raise RuntimeError("Unexpected upstream license name.")
            path = root / source["folder"] / name
            if sha256_bytes(path.read_bytes()) != digest:
                raise RuntimeError(f"Changed upstream license text in {path}.")
            files.append(
                {
                    "src_path": path,
                    "rel_dest": name,
                    "kind": "license",
                    "origin": f"{source['repository']}/blob/{commit}/{name}",
                }
            )
        return files
    return []


def safe_dirname(name: str, version: str) -> str:
    """Create a cross-platform filesystem-safe directory name for a crate."""
    raw = f"{name}-{version}"
    cleaned = re.sub(r"[^A-Za-z0-9._+-]", "_", raw).strip(" .")
    if not cleaned or cleaned.lower() in WINDOWS_RESERVED_NAMES:
        cleaned = f"crate_{cleaned}"
    return cleaned


def is_candidate_text_file(path: Path) -> bool:
    """Return True if path is a regular file with an allowed extension."""
    if not path.is_file():
        return False
    ext = path.suffix.lower()
    if ext in EXCLUDED_EXTENSIONS:
        return False
    return True


def detect_workspace_inherited_license(crate_dir: Path) -> bool:
    """Check Cargo.toml.orig (or Cargo.toml) for workspace-inherited license fields."""
    for name in ("Cargo.toml.orig", "Cargo.toml"):
        manifest = crate_dir / name
        if not manifest.is_file():
            continue
        try:
            text = manifest.read_text(encoding="utf-8", errors="replace")
        except OSError:
            continue
        if re.search(
            r"(?m)^\s*license(?:-file)?\s*(?:\.\s*workspace\s*=\s*true|=\s*\{[^}]*\bworkspace\s*=\s*true)",
            text,
        ):
            return True
    return False


def discover_crate_files(
    pkg: dict[str, Any],
    workspace_root: Path | None,
) -> list[dict[str, Any]]:
    """Discover verbatim license, copyright, and notice files for a crate.

    Returns a list of dicts:
        {
            "src_path": Path,
            "rel_dest": str,       # POSIX relative path inside crates/<name>-<ver>/
            "kind": str,           # "license" | "notice" | "embedded_notice"
            "origin": str,         # "package" | "workspace_root"
        }
    """
    manifest_path = Path(pkg["manifest_path"])
    crate_dir = manifest_path.parent
    if not crate_dir.is_dir():
        return []

    found: list[dict[str, Any]] = []
    seen_src: set[Path] = set()
    seen_dest: set[str] = set()

    def add_file(src: Path, rel_dest: str, kind: str, origin: str) -> None:
        try:
            resolved = src.resolve()
        except OSError:
            return
        if not resolved.is_file():
            return
        norm_dest = rel_dest.replace("\\", "/").lstrip("/")
        if resolved in seen_src or norm_dest.lower() in seen_dest:
            return
        seen_src.add(resolved)
        seen_dest.add(norm_dest.lower())
        found.append(
            {
                "src_path": resolved,
                "rel_dest": norm_dest,
                "kind": kind,
                "origin": origin,
            }
        )

    # 1. Explicit license_file from Cargo metadata (may point to parent dir for
    #    workspace-inherited local crates).
    license_file = pkg.get("license_file")
    if license_file:
        lf_path = (crate_dir / license_file).resolve()
        if lf_path.is_file():
            try:
                rel = lf_path.relative_to(crate_dir.resolve()).as_posix()
                add_file(lf_path, rel, "license", "package")
            except ValueError:
                # Pointed outside crate_dir (e.g., workspace root).
                add_file(lf_path, lf_path.name, "license", "workspace_root")

    # 2. Top-level license/notice files and dedicated LICENSES/ directories.
    for entry in sorted(crate_dir.iterdir(), key=lambda p: p.name.lower()):
        if entry.is_file():
            if not is_candidate_text_file(entry):
                continue
            if LICENSE_FILE_RE.match(entry.name):
                add_file(entry, entry.name, "license", "package")
            elif NOTICE_FILE_RE.match(entry.name):
                add_file(entry, entry.name, "notice", "package")
        elif entry.is_dir() and entry.name.lower() in LICENSE_DIR_NAMES:
            for sub in sorted(entry.rglob("*"), key=lambda p: p.as_posix().lower()):
                if not is_candidate_text_file(sub):
                    continue
                rel = sub.relative_to(crate_dir).as_posix()
                kind = "notice" if NOTICE_FILE_RE.match(sub.name) else "license"
                add_file(sub, rel, kind, "package")

    # 3. Embedded third-party license/notice files inside non-test subdirectories.
    for root, dirs, files in os.walk(crate_dir):
        root_path = Path(root)
        rel_root = root_path.relative_to(crate_dir)
        # Prune skipped directories and already-scanned top-level LICENSE_DIR_NAMES.
        dirs[:] = sorted(
            d
            for d in dirs
            if d.lower() not in SKIP_SUBDIRS
            and not (rel_root == Path(".") and d.lower() in LICENSE_DIR_NAMES)
        )
        if rel_root == Path("."):
            continue
        for fname in sorted(files, key=str.lower):
            fpath = root_path / fname
            if not is_candidate_text_file(fpath):
                continue
            if EMBEDDED_FILE_RE.match(fname) or EMBEDDED_EXT_RE.search(fname):
                rel = fpath.relative_to(crate_dir).as_posix()
                add_file(fpath, rel, "embedded_notice", "package")

    # 4. Local/path inherited package fallback: if this is a local package
    #    (source is None) and no license text was found in its own directory,
    #    check ancestor directories up to workspace_root.
    has_license = any(f["kind"] == "license" for f in found)
    if not has_license and pkg.get("source") is None and workspace_root is not None:
        ws_resolved = workspace_root.resolve()
        cur = crate_dir.resolve().parent
        while True:
            try:
                cur.relative_to(ws_resolved)
            except ValueError:
                break
            for entry in sorted(cur.iterdir(), key=lambda p: p.name.lower()):
                if entry.is_file() and is_candidate_text_file(entry):
                    if LICENSE_FILE_RE.match(entry.name):
                        add_file(
                            entry,
                            f"workspace/{entry.name}",
                            "license",
                            "workspace_root",
                        )
                    elif NOTICE_FILE_RE.match(entry.name):
                        add_file(
                            entry, f"workspace/{entry.name}", "notice", "workspace_root"
                        )
                elif entry.is_dir() and entry.name.lower() in LICENSE_DIR_NAMES:
                    for sub in sorted(
                        entry.rglob("*"), key=lambda p: p.as_posix().lower()
                    ):
                        if is_candidate_text_file(sub):
                            rel = sub.relative_to(cur).as_posix()
                            kind = (
                                "notice"
                                if NOTICE_FILE_RE.match(sub.name)
                                else "license"
                            )
                            add_file(sub, f"workspace/{rel}", kind, "workspace_root")
            if any(f["kind"] == "license" for f in found) or cur == ws_resolved:
                break
            cur = cur.parent

    found.sort(key=lambda f: f["rel_dest"].lower())
    return found


def extract_inline_hints(crate_dir: Path) -> list[str]:
    """Extract brief copyright or SPDX header lines from README/lib.rs for missing-license crates."""
    hints: list[str] = []
    seen: set[str] = set()
    candidates = ("src/lib.rs", "lib.rs", "README.md", "README.txt", "README")
    for rel in candidates:
        fpath = crate_dir / rel
        if not fpath.is_file():
            continue
        try:
            lines = fpath.read_text(encoding="utf-8", errors="replace").splitlines()
        except OSError:
            continue
        # Scan top 30 lines (copyright/SPDX headers) and bottom 20 lines (README license sections).
        sample = list(lines[:30])
        if len(lines) > 30 and rel.lower().startswith("readme"):
            sample.extend(lines[-20:])
        for line in sample:
            stripped = line.strip()
            if not stripped:
                continue
            low = stripped.lower()
            if "copyright" in low or "spdx-license-identifier" in low:
                # Avoid raw markdown badge URLs.
                if stripped.startswith("[!["):
                    continue
                entry = f"{rel}: {stripped[:160]}"
                if entry not in seen:
                    seen.add(entry)
                    hints.append(entry)
                if len(hints) >= 4:
                    return hints
    return hints


def normalize_repo_url(url: str | None) -> str:
    """Normalize a repository URL for sibling-crate comparison."""
    if not url:
        return ""
    norm = url.strip().rstrip("/")
    if norm.endswith(".git"):
        norm = norm[:-4]
    return norm.lower()


def sha256_bytes(data: bytes) -> str:
    return hashlib.sha256(data).hexdigest()


def prepare_output_dir(output_dir: Path, clean: bool) -> None:
    """Create or clean the staged output directory safely."""
    if output_dir.is_symlink() or output_dir.absolute() != output_dir.resolve():
        raise RuntimeError(f"Choose a regular output directory: {output_dir}")
    if output_dir.exists():
        if not output_dir.is_dir():
            raise RuntimeError(
                f"Output path exists and is not a directory: {output_dir}"
            )
        existing = list(output_dir.iterdir())
        if existing:
            if not clean:
                raise RuntimeError(
                    f"Output directory is not empty: {output_dir} (pass --clean to replace previous staged notices)."
                )
            index = output_dir / "INDEX.json"
            if (
                any(
                    p.is_symlink() or p.name not in STAGED_TOP_LEVEL_ITEMS
                    for p in existing
                )
                or not index.is_file()
                or json.loads(index.read_bytes()).get("schema_version")
                != SCHEMA_VERSION
            ):
                raise RuntimeError(
                    "Choose an empty directory or a previous notice bundle."
                )
            for name in STAGED_TOP_LEVEL_ITEMS:
                target = output_dir / name
                if target.is_dir():
                    shutil.rmtree(target)
                elif target.exists():
                    target.unlink()
    else:
        output_dir.mkdir(parents=True, exist_ok=True)


def render_index_md(index_data: dict[str, Any]) -> str:
    """Render human-readable Markdown index."""
    root = index_data["root_package"]
    summary = index_data["summary"]
    target = index_data["target"]
    lines: list[str] = [
        f"# Rust Dependency Licenses and Notices ({target})",
        "",
        f"- Root package: `{root['name']}` `{root['version']}` (`{root['license'] or 'UNSPECIFIED'}`)",
        f"- Target triple: `{target}`",
        f"- Resolved third-party non-dev crates: **{summary['total_crates']}** "
        f"({summary['by_scope'].get('normal', 0)} normal, "
        f"{summary['by_scope'].get('normal+build', 0)} normal+build, "
        f"{summary['by_scope'].get('build', 0)} build-only)",
        f"- Direct non-dev dependencies: **{summary['direct_crates']}**",
        f"- Crates with verbatim upstream license texts staged: **{summary['crates_with_license_text']}**",
        f"- Crates missing packaged upstream license text: **{summary['crates_missing_license_text']}** "
        f"(see [MISSING-NOTICES.md](MISSING-NOTICES.md))",
        f"- Total verbatim upstream files staged: **{summary['total_staged_files']}**",
        "",
        "## SPDX License Expression Summary",
        "",
        "| SPDX License Expression | Crate Count |",
        "| --- | ---: |",
    ]
    for expr, count in summary["spdx_counts"].items():
        lines.append(f"| `{expr}` | {count} |")

    lines.extend(
        [
            "",
            "## Direct Non-Dev Dependencies",
            "",
            "| Crate | Version | Scope | SPDX License | Staged Files |",
            "| --- | --- | --- | --- | --- |",
        ]
    )
    for c in index_data["crates"]:
        if not c["direct"]:
            continue
        file_links = _format_md_file_links(c)
        lines.append(
            f"| `{c['name']}` | `{c['version']}` | {c['dependency_scope']} | "
            f"`{c['spdx_license'] or 'UNSPECIFIED'}` | {file_links} |"
        )

    lines.extend(
        [
            "",
            "## All Resolved Non-Dev Dependencies",
            "",
            "| Crate | Version | Scope | Direct | SPDX License | Status | Staged Files |",
            "| --- | --- | --- | --- | --- | --- | --- |",
        ]
    )
    for c in index_data["crates"]:
        direct_str = "yes" if c["direct"] else "no"
        file_links = _format_md_file_links(c)
        lines.append(
            f"| `{c['name']}` | `{c['version']}` | {c['dependency_scope']} | {direct_str} | "
            f"`{c['spdx_license'] or 'UNSPECIFIED'}` | `{c['license_status']}` | {file_links} |"
        )

    lines.append("")
    return "\n".join(lines)


def _format_md_file_links(crate_entry: dict[str, Any]) -> str:
    files = crate_entry["files"]
    if not files:
        return "_missing (see [MISSING-NOTICES.md](MISSING-NOTICES.md))_"
    links = [f"[{Path(f['path']).name}]({f['path']})" for f in files]
    return ", ".join(links)


def render_missing_notices_md(index_data: dict[str, Any]) -> str:
    """Render dedicated report of crates missing verbatim upstream license texts."""
    target = index_data["target"]
    missing = index_data["missing_notices"]
    lines: list[str] = [
        f"# Missing Upstream Rust License Texts ({target})",
        "",
        "This report lists resolved non-dev crates whose published Cargo crate archive did not",
        "include a verbatim license text file (or included only a short pointer without full text).",
        "Their declared SPDX license metadata is preserved in `INDEX.json` and `ATTRIBUTION.txt`,",
        "and each upstream repository is listed below for review or manual supplemental staging.",
        "",
        f"- Target triple: `{target}`",
        f"- Total crates needing attention: **{len(missing)}**",
        "",
    ]

    if not missing:
        lines.append(
            "None. Every resolved non-dev crate had verbatim upstream license text staged."
        )
        lines.append("")
        return "\n".join(lines)

    normal_missing = [m for m in missing if m["dependency_scope"] != "build"]
    build_missing = [m for m in missing if m["dependency_scope"] == "build"]

    def append_section(title: str, items: list[dict[str, Any]]) -> None:
        if not items:
            return
        lines.extend(
            [
                f"## {title} ({len(items)})",
                "",
                "| Crate | Version | Scope | Declared SPDX | Workspace-Inherited | Upstream Repository | Reason |",
                "| --- | --- | --- | --- | --- | --- | --- |",
            ]
        )
        for item in items:
            repo = item["repository"] or item["homepage"] or "_none_"
            inherited = "yes" if item["workspace_inherited_license"] else "no"
            lines.append(
                f"| `{item['name']}` | `{item['version']}` | {item['dependency_scope']} | "
                f"`{item['spdx_license'] or 'UNSPECIFIED'}` | {inherited} | {repo} | {item['reason']} |"
            )
        lines.append("")

        hints_items = [
            i for i in items if i.get("inline_hints") or i.get("same_repo_siblings")
        ]
        if hints_items:
            lines.append("### Extracted Source/README Hints")
            lines.append("")
            for item in hints_items:
                lines.append(f"- **`{item['name']} {item['version']}`**:")
                for hint in item.get("inline_hints", []):
                    lines.append(f"  - `{hint}`")
                if item.get("same_repo_siblings"):
                    sibs = ", ".join(f"`{s}`" for s in item["same_repo_siblings"])
                    lines.append(
                        f"  - Same-repository sibling crates with license files: {sibs}"
                    )
            lines.append("")

    append_section("Runtime / Normal Dependencies", normal_missing)
    append_section("Build-Only Dependencies", build_missing)
    return "\n".join(lines)


def render_attribution_txt(index_data: dict[str, Any]) -> str:
    """Render plain-text consolidated attribution index."""
    root = index_data["root_package"]
    summary = index_data["summary"]
    target = index_data["target"]

    lines: list[str] = [
        f"Third-Party Rust Dependency Attribution ({target})",
        "=" * 72,
        f"Root package : {root['name']} {root['version']} ({root['license'] or 'UNSPECIFIED'})",
        f"Target triple: {target}",
        f"Crates       : {summary['total_crates']} third-party non-dev crates "
        f"({summary['crates_with_license_text']} with verbatim license files, "
        f"{summary['crates_missing_license_text']} missing packaged license files)",
        "",
        "Verbatim upstream license, copyright, and notice texts are stored under",
        "the relative `crates/<name>-<version>/` paths listed below.",
    ]
    if summary["crates_missing_license_text"] > 0:
        lines.append(
            "See MISSING-NOTICES.md for the exact list of crates whose upstream crate"
        )
        lines.append("archives omitted a standalone license file.")
    lines.extend(["", "-" * 72, ""])

    for c in index_data["crates"]:
        lines.append(f"{c['name']} {c['version']}")
        lines.append(f"  License : {c['spdx_license'] or 'UNSPECIFIED'}")
        lines.append(
            f"  Scope   : {c['dependency_scope']}"
            + (" (direct)" if c["direct"] else " (transitive)")
            + (" [proc-macro]" if c["is_proc_macro"] else "")
        )
        if c["authors"]:
            lines.append(f"  Authors : {', '.join(c['authors'])}")
        if c["repository"]:
            lines.append(f"  Repo    : {c['repository']}")
        elif c["homepage"]:
            lines.append(f"  Homepage: {c['homepage']}")
        if c["files"]:
            lines.append("  Files   :")
            for f in c["files"]:
                lines.append(f"    - {f['path']} ({f['kind']})")
        else:
            lines.append(
                "  Files   : [MISSING IN CRATE ARCHIVE - see MISSING-NOTICES.md]"
            )
        lines.append("")

    return "\n".join(lines)


def stage_desktop_notices(output_dir: Path, packages: list[dict[str, Any]]) -> None:
    """Copy standard library and embedded font notices for a desktop bundle."""
    rust = subprocess.check_output(
        ["rustc", "--print", "sysroot"], encoding="utf-8"
    ).strip()
    docs = Path(rust) / "share/doc/rust"
    std = output_dir / "std"
    licenses = ("COPYRIGHT-library.html", "licenses/MIT.txt", "licenses/Apache-2.0.txt")
    for filename in licenses:
        if not (docs / filename).is_file():
            raise RuntimeError(
                f"Install the rust-docs component for this toolchain. Missing {filename}."
            )
    std.mkdir()
    shutil.copyfile(docs / licenses[0], std / licenses[0])
    shutil.copytree(docs / "licenses", std / "licenses")
    font = Path(__file__).resolve().parents[2] / "assets/fonts"
    inter = output_dir / "Inter"
    inter.mkdir()
    for name in ("OFL.txt", "README.md"):
        shutil.copyfile(font / name, inter / name)
    version = subprocess.check_output(["rustc", "-V"], encoding="utf-8").strip()
    versions = [version, "# Direct dependencies and winit"]
    versions.extend(
        f"{p['name']} {p['version']}"
        for p in packages
        if p["direct"] or p["name"] == "winit"
    )
    (output_dir / "VERSIONS.txt").write_text(
        "\n".join(versions) + "\n", encoding="utf-8", newline="\n"
    )


def stage_notices(
    manifest_path: Path,
    target: str,
    output_dir: Path,
    *,
    features: str | None = None,
    no_default_features: bool = False,
    all_features: bool = False,
    include_build_deps: bool = True,
    clean: bool = False,
    desktop: bool = False,
) -> dict[str, Any]:
    """Run metadata discovery and stage all notices and indexes to output_dir."""
    metadata = run_cargo_metadata(
        manifest_path=manifest_path,
        target=target,
        features=features,
        no_default_features=no_default_features,
        all_features=all_features,
    )
    root_pkg, records = resolve_non_dev_dependencies(
        metadata,
        enabled_packages(
            manifest_path,
            target,
            features,
            no_default_features,
            all_features,
            include_build_deps,
        ),
        include_build_deps=include_build_deps,
    )
    workspace_root_str = metadata.get("workspace_root")
    workspace_root = Path(workspace_root_str) if workspace_root_str else None

    prepare_output_dir(output_dir, clean=clean)
    crates_root = output_dir / "crates"
    crates_root.mkdir(parents=True, exist_ok=True)

    # First pass: discover files for every crate so we can also cross-reference
    # same-repository sibling crates for missing-notice reporting.
    discovered: list[tuple[dict[str, Any], list[dict[str, Any]]]] = []
    repo_siblings_with_lic: dict[tuple[str, str], list[str]] = {}

    for rec in records:
        pkg = rec["package"]
        files = discover_crate_files(pkg, workspace_root)
        if not any(f["kind"] == "license" for f in files):
            files.extend(upstream_files(pkg))
        discovered.append((rec, files))
        repo_norm = normalize_repo_url(pkg.get("repository"))
        spdx = pkg.get("license") or ""
        if repo_norm and any(f["kind"] == "license" for f in files):
            repo_siblings_with_lic.setdefault((repo_norm, spdx), []).append(
                f"{pkg['name']} {pkg['version']}"
            )

    crate_entries: list[dict[str, Any]] = []
    missing_entries: list[dict[str, Any]] = []
    scope_counts: Counter[str] = Counter()
    spdx_counts: Counter[str] = Counter()
    total_staged_files = 0
    crates_with_license_text = 0

    for rec, files in discovered:
        pkg = rec["package"]
        crate_dir = Path(pkg["manifest_path"]).parent
        dirname = safe_dirname(pkg["name"], pkg["version"])
        spdx = pkg.get("license") or None
        ws_inherited = detect_workspace_inherited_license(crate_dir)

        staged_files_meta: list[dict[str, Any]] = []
        license_sizes: list[int] = []

        for f in files:
            raw_bytes = f["src_path"].read_bytes()
            dest_rel = f"crates/{dirname}/{f['rel_dest']}"
            dest_abs = output_dir / Path(*dest_rel.split("/"))
            dest_abs.parent.mkdir(parents=True, exist_ok=True)
            dest_abs.write_bytes(raw_bytes)
            size = len(raw_bytes)
            if f["kind"] == "license":
                license_sizes.append(size)
            staged_files_meta.append(
                {
                    "path": dest_rel,
                    "kind": f["kind"],
                    "origin": f["origin"],
                    "bytes": size,
                    "sha256": sha256_bytes(raw_bytes),
                }
            )
            total_staged_files += 1

        if not license_sizes:
            status = "missing_license_text"
            reason = (
                "No standalone license text file in crate archive (workspace-inherited metadata)"
                if ws_inherited
                else "No standalone license text file in crate archive"
            )
        elif max(license_sizes) < TINY_LICENSE_THRESHOLD_BYTES:
            status = "pointer_only"
            reason = (
                f"Only short license file(s) (<{TINY_LICENSE_THRESHOLD_BYTES} bytes) found; "
                "verify full upstream license text"
            )
        else:
            status = "ok"
            reason = ""
            crates_with_license_text += 1

        inline_hints: list[str] = []
        siblings: list[str] = []
        if status != "ok":
            inline_hints = extract_inline_hints(crate_dir)
            repo_norm = normalize_repo_url(pkg.get("repository"))
            if repo_norm:
                siblings = sorted(
                    repo_siblings_with_lic.get((repo_norm, spdx or ""), [])
                )

        scope_counts[rec["scope"]] += 1
        spdx_counts[spdx or "UNSPECIFIED"] += 1

        entry: dict[str, Any] = {
            "name": pkg["name"],
            "version": pkg["version"],
            "spdx_license": spdx,
            "dependency_scope": rec["scope"],
            "direct": rec["direct"],
            "is_proc_macro": rec["is_proc_macro"],
            "authors": pkg.get("authors") or [],
            "repository": pkg.get("repository") or None,
            "homepage": pkg.get("homepage") or None,
            "workspace_inherited_license": ws_inherited,
            "license_status": status,
            "files": staged_files_meta,
        }
        if inline_hints:
            entry["inline_hints"] = inline_hints
        crate_entries.append(entry)

        if status != "ok":
            missing_entries.append(
                {
                    "name": pkg["name"],
                    "version": pkg["version"],
                    "spdx_license": spdx,
                    "dependency_scope": rec["scope"],
                    "direct": rec["direct"],
                    "repository": pkg.get("repository") or None,
                    "homepage": pkg.get("homepage") or None,
                    "workspace_inherited_license": ws_inherited,
                    "license_status": status,
                    "reason": reason,
                    "inline_hints": inline_hints,
                    "same_repo_siblings": siblings,
                }
            )

    index_data: dict[str, Any] = {
        "schema_version": SCHEMA_VERSION,
        "target": target,
        "include_build_deps": include_build_deps,
        "feature_flags": {
            "features": features,
            "no_default_features": no_default_features,
            "all_features": all_features,
        },
        "root_package": {
            "name": root_pkg["name"],
            "version": root_pkg["version"],
            "license": root_pkg.get("license") or None,
        },
        "summary": {
            "total_crates": len(crate_entries),
            "direct_crates": sum(1 for c in crate_entries if c["direct"]),
            "by_scope": dict(sorted(scope_counts.items())),
            "crates_with_license_text": crates_with_license_text,
            "crates_missing_license_text": len(missing_entries),
            "total_staged_files": total_staged_files,
            "spdx_counts": dict(
                sorted(spdx_counts.items(), key=lambda kv: (-kv[1], kv[0]))
            ),
        },
        "crates": crate_entries,
        "missing_notices": missing_entries,
    }

    (output_dir / "INDEX.json").write_text(
        json.dumps(index_data, indent=2, ensure_ascii=False) + "\n",
        encoding="utf-8",
        newline="\n",
    )
    (output_dir / "INDEX.md").write_text(
        render_index_md(index_data),
        encoding="utf-8",
        newline="\n",
    )
    (output_dir / "MISSING-NOTICES.md").write_text(
        render_missing_notices_md(index_data),
        encoding="utf-8",
        newline="\n",
    )
    (output_dir / "ATTRIBUTION.txt").write_text(
        render_attribution_txt(index_data),
        encoding="utf-8",
        newline="\n",
    )

    if desktop:
        stage_desktop_notices(output_dir, crate_entries)
    return index_data


def default_manifest_path() -> Path:
    """Resolve SISR/rust/Cargo.toml relative to this script."""
    return Path(__file__).resolve().parents[2] / "Cargo.toml"


def build_arg_parser() -> argparse.ArgumentParser:
    parser = argparse.ArgumentParser(
        description=(
            "Stage verbatim Rust dependency license and notice files for a target "
            "triple using offline locked cargo metadata."
        )
    )
    parser.add_argument(
        "--manifest-path",
        type=Path,
        default=default_manifest_path(),
        help="Path to Rust Cargo.toml (default: ../../Cargo.toml relative to script).",
    )
    parser.add_argument(
        "--target",
        default=None,
        help="Target triple for --filter-platform (default: active rustc host triple).",
    )
    parser.add_argument(
        "--output",
        type=Path,
        required=True,
        help="Output directory where staged notices and indexes will be written.",
    )
    parser.add_argument(
        "--features",
        default=None,
        help="Optional comma/space-separated Cargo features passed to cargo metadata.",
    )
    parser.add_argument(
        "--no-default-features",
        action="store_true",
        help="Pass --no-default-features to cargo metadata.",
    )
    parser.add_argument(
        "--all-features",
        action="store_true",
        help="Pass --all-features to cargo metadata.",
    )
    parser.add_argument(
        "--exclude-build-deps",
        action="store_true",
        help="Exclude build-only dependencies (keep only normal dependency graph).",
    )
    parser.add_argument(
        "--clean",
        action="store_true",
        help="Remove previous staged outputs (INDEX.*, ATTRIBUTION.txt, MISSING-NOTICES.md, crates/) in --output before staging.",
    )
    parser.add_argument(
        "--strict-missing",
        action="store_true",
        help="Exit with code 2 if any resolved crate is missing verbatim upstream license text.",
    )
    parser.add_argument(
        "--desktop",
        action="store_true",
        help="Include the Rust standard library notices and Inter font credits.",
    )
    return parser


def main(argv: list[str] | None = None) -> int:
    parser = build_arg_parser()
    args = parser.parse_args(argv)

    manifest_path = args.manifest_path.resolve()
    if not manifest_path.is_file():
        print(f"error: manifest not found: {manifest_path}", file=sys.stderr)
        return 1

    try:
        target = args.target or detect_host_triple()
        index_data = stage_notices(
            manifest_path=manifest_path,
            target=target,
            output_dir=args.output,
            features=args.features,
            no_default_features=args.no_default_features,
            all_features=args.all_features,
            include_build_deps=not args.exclude_build_deps,
            clean=args.clean,
            desktop=args.desktop,
        )
    except RuntimeError as exc:
        print(f"error: {exc}", file=sys.stderr)
        return 1

    summary = index_data["summary"]
    print(f"Staged Rust dependency notices for {target}:")
    print(f"  Output directory       : {args.output}")
    print(
        f"  Third-party crates     : {summary['total_crates']} ({summary['direct_crates']} direct)"
    )
    print(f"  With license text      : {summary['crates_with_license_text']}")
    print(f"  Missing license text   : {summary['crates_missing_license_text']}")
    print(f"  Verbatim files staged  : {summary['total_staged_files']}")

    if args.strict_missing and summary["crates_missing_license_text"] > 0:
        print(
            "error: missing upstream license texts detected (--strict-missing enabled); "
            f"see {args.output / 'MISSING-NOTICES.md'}",
            file=sys.stderr,
        )
        return 2

    return 0


if __name__ == "__main__":
    raise SystemExit(main())
