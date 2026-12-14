# Desktop package notices

The Windows and Linux packagers call `stage_rust_notices.py` with `--desktop --strict-missing`. Use Python 3.10 or newer, Cargo, a populated Cargo cache and the `rust-docs` component from the same toolchain used to build the app. No network access is required.

From the repository root, run both commands on the target OS. On Windows use `python`.

```sh
python3 -B rust/packaging/notices/stage_rust_notices.py --desktop --strict-missing --output dist/check-notices --clean
python3 -B rust/packaging/notices/check_bundle.py dist/check-notices --build
```

The first command asks `cargo tree` for the locked normal and build dependencies for the target. It looks up their package metadata and files with `cargo metadata`. Both calls use the same target and features. This excludes optional renderers and test backends absent from the desktop build.

The second command checks every staged Cargo file against the SHA-256 digest in `INDEX.json`. With `--build` it also compares the complete list against compiler artifacts from a locked offline release build on this computer. Without `--build` it can verify the extracted `licenses/Rust` directory on another computer.

## Contents of licenses/Rust

- `INDEX.md` and `ATTRIBUTION.txt` identify the resolved versions, declared terms, authors, repositories and files for each crate. The index includes procedural macros and build dependencies.
- `crates/` holds unmodified license files, notices and embedded third-party credits from the packages.
- `std/` contains the standard library copyright document and the Rust toolchain's license texts. `Inter/` contains the embedded font's SIL Open Font License and provenance. `VERSIONS.txt` identifies Rust, the direct dependencies and winit.
- `MISSING-NOTICES.md` lists unresolved or very short license files. The package scripts stop on missing texts.

## Updating a dependency

If an archive omits the parent workspace's license, inspect its `.cargo_vcs_info.json`. The [upstream sources](upstream/sources.json) specify the repository, exact Git revisions and SHA-256 of each unmodified file. The script copies these files only for the listed repository and a matching clean Git revision. The installed index records a link to that revision. Verify each new revision before adding it. Never infer an author's license text from another crate's SPDX expression alone.

For a different configuration, inspect `--help`. Both packagers supply an explicit target. `--clean` is intended only for a prior notice bundle. SDL, the project license and platform-specific notices are staged separately.
