"""Offline release guard tests with temporary package files only."""
import io
import json
import tarfile
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

import release
from revision import RECEIPT, TARGETS, digest, receipt


class ReleaseTests(unittest.TestCase):
    commit = "1" * 40
    pin = "2" * 40

    def setUp(self):
        self.temp = tempfile.TemporaryDirectory()
        self.addCleanup(self.temp.cleanup)
        self.root = Path(self.temp.name)
        repo = patch.object(release, "ROOT", self.root)
        repo.start()
        self.addCleanup(repo.stop)
        self.out = self.root / "verified"
        self.out.mkdir()
        for target, names in TARGETS.items():
            directory = self.directory(target)
            directory.mkdir(parents=True)
            for name in names:
                package = directory / name
                if name.endswith(".tar.gz"):
                    with tarfile.open(package, "w:gz") as tar:
                        info = tarfile.TarInfo(name[:-7] + "/SOURCE-REVISION.txt")
                        data = (f"PadRelay-Commit {self.commit}\nSDL {self.pin}\n"
                                "Package-Version 2.0.10\n").encode()
                        info.size = len(data)
                        tar.addfile(info, io.BytesIO(data))
                else:
                    package.write_bytes(name.encode())
                (directory / (name + ".sha256")).write_bytes(release.sums({name: digest(package)}))
            record = receipt(directory, target, self.commit)
            (directory / RECEIPT).write_text(json.dumps(record), encoding="utf-8")

    def directory(self, target):
        return self.root / f"dist/rust-next-{target}-packages"

    def stage(self, commit=None, pin=None):
        return release.stage_packages(self.out, commit or self.commit, "2.0.10", pin or self.pin)

    def test_approved_packages_match(self):
        staged = self.stage()
        self.assertEqual(staged, {p.name: digest(p) for p in self.out.iterdir()})
        self.assertEqual(len(staged), 4)

    def test_source_includes_all_locked_manifests_cargo_reads_on_both_targets(self):
        def metadata(manifest, triple, *_):
            self.assertEqual(manifest, self.root / "Cargo.toml")
            platform = "windows" if "windows" in triple else "linux"
            return {"packages": [{"name": name, "version": "1.0.0"}
                                 for name in ("padrelay", "optional", platform)]}

        lock = self.root / "Cargo.lock"
        checksum = "a" * 64
        lock.write_text("".join(
            f'[[package]]\nname = "{name}"\nversion = "1.0.0"\n'
            f'source = "{release.CRATES_IO}"\nchecksum = "{checksum}"\n'
            for name in ("windows", "linux", "optional", "other-platform")
        ), encoding="utf-8")
        with patch.object(release, "MANIFEST", self.root / "Cargo.toml"), \
                patch.object(release, "run_cargo_metadata", metadata):
            self.assertEqual(release.dependencies("1.0.0"), {
                f"{name}-1.0.0.crate": checksum for name in ("windows", "linux", "optional")
            })
            with self.assertRaisesRegex(ValueError, "Missing PadRelay"):
                release.dependencies("2.0.10")
            lock.write_text("package = []", encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "Cargo.lock"):
                release.dependencies("1.0.0")

    def test_previous_build_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "Rebuild"):
            self.stage(commit="3" * 40)

    def test_unrelated_sdl_is_rejected(self):
        with self.assertRaisesRegex(ValueError, "source revision"):
            self.stage(pin="4" * 40)

    def test_wrong_checksum_is_rejected(self):
        name = TARGETS["windows"][0]
        (self.directory("windows") / (name + ".sha256")).write_bytes(release.sums({name: "0" * 64}))
        with self.assertRaisesRegex(ValueError, "checksum"):
            self.stage()

    def test_edited_package_with_new_checksum_still_invalidates_build_record(self):
        name = TARGETS["linux"][0]
        package = self.directory("linux") / name
        package.write_bytes(b"new package")
        (package.parent / (name + ".sha256")).write_bytes(release.sums({name: digest(package)}))
        with self.assertRaisesRegex(ValueError, "Rebuild"):
            self.stage()

    def test_local_data_is_rejected(self):
        for name in release.ASSETS:
            release.check_path(name)
        for name in ("rust/assets/chimes/user.wav", "logs/console.txt", "tools/.env",
                     "rust/src/sounds/profile.json", "dist/editor", "a/../b", "C:/user"):
            with self.subTest(name=name), self.assertRaises(ValueError):
                release.check_path(name)


if __name__ == "__main__":
    unittest.main()
