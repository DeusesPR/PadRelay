"""Isolated unit and GTK3 Xvfb tests for linux/gui/backups.py.

All fixtures use temporary directories and synthetic profiles; no user files
under $HOME or ~/.config are read or modified.
Run under Xvfb:
    xvfb-run -a python3 -B -m unittest linux/tests/test_backups.py -v
"""

from __future__ import annotations

import configparser
import io
import json
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest

_REPO_LINUX_GUI = Path(__file__).resolve().parents[1] / "gui"
if str(_REPO_LINUX_GUI) not in sys.path:
    sys.path.insert(0, str(_REPO_LINUX_GUI))

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk  # noqa: E402

import backups  # noqa: E402


def strict_validate_conf(text: str) -> str:
    """Strict synthetic validator mirroring Editor.validate(text) -> normalized str."""
    if not isinstance(text, str) or "\x00" in text:
        raise ValueError("invalid profile text")
    if len(text.encode("utf-8")) > 512 * 1024:
        raise ValueError("profile exceeds 512 KiB")

    # Strip `#` and `;` comment lines (like `# Profile path: ...`)
    cleaned_lines = []
    for raw_line in text.splitlines():
        for idx, ch in enumerate(raw_line):
            if ch in "#;":
                raw_line = raw_line[:idx]
                break
        if raw_line.strip():
            cleaned_lines.append(raw_line.strip())

    cfg = configparser.ConfigParser(interpolation=None)
    try:
        cfg.read_string("\n".join(cleaned_lines))
    except configparser.Error as exc:
        raise ValueError(f"invalid INI syntax: {exc}") from exc

    if not cfg.has_section("general") or not cfg.has_section("buttons"):
        raise ValueError("profile missing required [general] or [buttons] section")

    rumble_raw = cfg["general"].get("rumble_scale", "100").strip()
    if not rumble_raw.isdigit() or not (0 <= int(rumble_raw) <= 100):
        raise ValueError("invalid rumble_scale")

    # Emit canonical deterministic INI text
    ordered: dict[str, dict[str, str]] = {}
    for sec in ["general", "buttons", *sorted(s for s in cfg.sections() if s not in ("general", "buttons"))]:
        ordered[sec] = {k.strip().lower(): v.strip() for k, v in sorted(cfg[sec].items())}

    out = configparser.ConfigParser(interpolation=None)
    out.read_dict(ordered)
    buf = io.StringIO()
    out.write(buf)
    return buf.getvalue().strip() + "\n"


def make_synthetic_conf(
    tag: str,
    *,
    name: str = "Synthetic Profile",
    rumble: int = 100,
    with_set: bool = False,
) -> str:
    lines = [
        "# Synthetic test comment",
        "[general]",
        f"name = {name}",
        f"rumble_scale = {rumble}",
        "",
        "[buttons]",
        "a = a",
        "b = b",
        f"l4 = {tag}",
        "r4 = x,rapid,12",
        "",
        "[axis.left-stick]",
        "target = left-stick",
        "deadzone = 10",
        "sensitivity = 100",
        "curve = linear",
        "",
        "[axis.gyro]",
        "target = right-stick",
        "sensitivity = 125",
        "activation = lt",
    ]
    if with_set:
        lines.extend([
            "",
            "[set.aim]",
            "trigger = r5",
            "toggle = false",
            "a = y",
            "",
            "[set.aim.axis.gyro]",
            "target = right-stick",
            "sensitivity = 175",
            "activation = always",
        ])
    return "\n".join(lines) + "\n"


def _collect_all_labels_and_buttons(widget: Gtk.Widget) -> tuple[list[str], list[str]]:
    labels: list[str] = []
    buttons: list[str] = []
    if isinstance(widget, Gtk.Button):
        buttons.append(widget.get_label() or "")
    elif isinstance(widget, Gtk.Label):
        labels.append(widget.get_text() or "")
    if isinstance(widget, Gtk.Container):
        for child in widget.get_children():
            cl, cb = _collect_all_labels_and_buttons(child)
            labels.extend(cl)
            buttons.extend(cb)
    return labels, buttons


class TestRollingBackupsCore(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_keeps_last_three_valid_backups_and_deduplicates(self) -> None:
        prof_path = self.root / "profile.conf"
        versions = [
            make_synthetic_conf("a", name="V1", rumble=100),
            make_synthetic_conf("b", name="V2", rumble=80),
            make_synthetic_conf("x", name="V3", rumble=75),
            make_synthetic_conf("y", name="V4", rumble=50),
            make_synthetic_conf("lb", name="V5", rumble=25, with_set=True),
        ]
        normalized_versions: list[str] = []

        for idx, raw in enumerate(versions):
            norm = backups.save(prof_path, raw, strict_validate_conf)
            normalized_versions.append(norm)
            self.assertEqual(prof_path.read_text(encoding="utf-8"), norm)

            listed = backups.list_backups(prof_path, strict_validate_conf)
            want_count = min(idx + 1, 3)
            self.assertEqual(len(listed), want_count)
            for j in range(want_count):
                self.assertEqual(listed[j].normalized, normalized_versions[idx - j])

        # Re-saving semantically identical profile (even with extra comments/whitespace)
        # must NOT push V4 or V3 out of the 3-slot rolling window.
        noisy_v5 = "# Profile path: /tmp/synthetic/profile.conf\n\n" + versions[-1] + "\n# trailing\n"
        norm_dup = backups.save(prof_path, noisy_v5, strict_validate_conf)
        self.assertEqual(norm_dup, normalized_versions[-1])

        listed = backups.list_backups(prof_path, strict_validate_conf)
        self.assertEqual(len(listed), 3)
        self.assertEqual(
            [b.normalized for b in listed],
            [normalized_versions[4], normalized_versions[3], normalized_versions[2]],
        )

        # Verify only 3 `backup-*.bak` files remain on disk and no `.conf` exists under backups/
        slot_dir = backups.backup_dir(prof_path)
        bak_files = [
            p for p in slot_dir.iterdir()
            if backups.parse_backup_filename(p.name) is not None
        ]
        self.assertEqual(len(bak_files), 3)
        for sub in (self.root / "backups").rglob("*"):
            self.assertNotEqual(sub.suffix.lower(), ".conf")
            self.assertNotEqual(sub.suffix.lower(), ".json")

    def test_captures_pre_existing_known_good_file_before_first_overwrite(self) -> None:
        prof_path = self.root / "profile.conf"
        v0_raw = make_synthetic_conf("a", name="LegacyPreExisting", rumble=90)
        prof_path.write_text(v0_raw, encoding="utf-8")
        past = time.time() - 7200
        os.utime(prof_path, (past, past))

        v1_raw = make_synthetic_conf("b", name="FirstManagedSave", rumble=70)
        v1_norm = backups.save(prof_path, v1_raw, strict_validate_conf)
        v0_norm = strict_validate_conf(v0_raw)

        listed = backups.list_backups(prof_path, strict_validate_conf)
        self.assertEqual(len(listed), 2)
        self.assertEqual(listed[0].normalized, v1_norm)
        self.assertEqual(listed[1].normalized, v0_norm)
        self.assertAlmostEqual(listed[1].saved_at, past, delta=2.0)

    def test_failed_validation_never_modifies_target_or_backups(self) -> None:
        prof_path = self.root / "profile.conf"
        v1_norm = backups.save(prof_path, make_synthetic_conf("a", name="Good"), strict_validate_conf)

        for bad in (
            "not valid ini",
            "[general]\nrumble_scale = 999\n[buttons]\na = a\n",
            "[general]\nname = x\n[buttons]\na = a\n\x00",
        ):
            with self.assertRaises(ValueError):
                backups.save(prof_path, bad, strict_validate_conf)

        # Disk file and backups remain completely untouched
        self.assertEqual(prof_path.read_text(encoding="utf-8"), v1_norm)
        listed = backups.list_backups(prof_path, strict_validate_conf)
        self.assertEqual(len(listed), 1)
        self.assertEqual(listed[0].normalized, v1_norm)
        self.assertEqual(backups.list_corrupt_backups(prof_path), [])

    def test_corrupt_on_disk_preserved_and_never_deleted_by_rotation(self) -> None:
        prof_path = self.root / "profile.conf"
        v1 = backups.save(prof_path, make_synthetic_conf("a", name="One"), strict_validate_conf)
        v2 = backups.save(prof_path, make_synthetic_conf("b", name="Two"), strict_validate_conf)

        corrupt_bytes = b"[general\nbroken = \xff\xfe\x00corrupt"
        prof_path.write_bytes(corrupt_bytes)

        v3 = backups.save(prof_path, make_synthetic_conf("x", name="Three"), strict_validate_conf)
        preserved = backups.list_corrupt_backups(prof_path)
        self.assertEqual(len(preserved), 1)
        self.assertEqual(preserved[0].read_bytes(), corrupt_bytes)

        listed = backups.list_backups(prof_path, strict_validate_conf)
        self.assertEqual([b.normalized for b in listed], [v3, v2, v1])

        # Rotate through 4 more saves; preserved corrupt copy must survive untouched
        for idx, tag in enumerate(("y", "lb", "rb", "ls"), start=4):
            backups.save(prof_path, make_synthetic_conf(tag, name=f"Save{idx}"), strict_validate_conf)

        self.assertTrue(preserved[0].exists())
        self.assertEqual(preserved[0].read_bytes(), corrupt_bytes)
        self.assertEqual(len(backups.list_backups(prof_path, strict_validate_conf)), 3)

    def test_default_and_multiple_game_profiles_isolated(self) -> None:
        default_path = self.root / "profile.conf"
        games_dir = self.root / "games"
        games_dir.mkdir(parents=True, exist_ok=True)
        (self.root / "games.json").write_text(
            json.dumps({
                "version": 1,
                "games": {
                    "starlight": {"id": "starlight", "name": "Starlight Odyssey"},
                    "nebula": {"id": "nebula", "name": "Nebula Drift"},
                },
            }),
            encoding="utf-8",
        )
        game_a = games_dir / "starlight.conf"
        game_b = games_dir / "nebula.conf"

        for tag in ("a", "b", "x", "y"):
            backups.save(default_path, make_synthetic_conf(tag, name=f"Def-{tag}"), strict_validate_conf)
        for tag in ("lb", "rb"):
            backups.save(game_a, make_synthetic_conf(tag, name=f"Star-{tag}"), strict_validate_conf)
        backups.save(game_b, make_synthetic_conf("ls", name="Neb-ls"), strict_validate_conf)

        def_list = backups.list_backups(default_path, strict_validate_conf)
        a_list = backups.list_backups(game_a, strict_validate_conf)
        b_list = backups.list_backups(game_b, strict_validate_conf)

        self.assertEqual(len(def_list), 3)
        self.assertEqual(len(a_list), 2)
        self.assertEqual(len(b_list), 1)
        self.assertIn("name = Def-y", def_list[0].normalized)
        self.assertIn("name = Star-rb", a_list[0].normalized)
        self.assertIn("name = Neb-ls", b_list[0].normalized)

        self.assertEqual(backups.describe_profile_target(default_path), ("DEFAULT PROFILE", "Default profile"))
        self.assertEqual(
            backups.describe_profile_target(game_a),
            ("GAME PROFILE", "Game profile · Starlight Odyssey"),
        )

    def test_rejects_symlinks_fifos_and_skips_hardlinked_or_corrupt_baks(self) -> None:
        prof_path = self.root / "profile.conf"
        v1 = backups.save(prof_path, make_synthetic_conf("a", name="V1"), strict_validate_conf)
        v2 = backups.save(prof_path, make_synthetic_conf("b", name="V2"), strict_validate_conf)

        # Refuses to overwrite a symlink target
        sym_target = self.root / "sym-profile.conf"
        os.symlink(prof_path, sym_target)
        with self.assertRaises(backups.BackupError):
            backups.save(sym_target, make_synthetic_conf("x"), strict_validate_conf)

        # Refuses to overwrite a FIFO
        fifo_target = self.root / "fifo-profile.conf"
        os.mkfifo(fifo_target)
        with self.assertRaises(backups.BackupError):
            backups.save(fifo_target, make_synthetic_conf("x"), strict_validate_conf)

        # Inject corrupt, symlinked, and hardlinked `.bak` files into backup slot
        slot = backups.backup_dir(prof_path)
        (slot / "backup-00000099-20261213-220000.bak").write_text("broken", encoding="utf-8")

        ext_file = self.root / "external.conf"
        ext_file.write_text(strict_validate_conf(make_synthetic_conf("y", name="Injected")), encoding="utf-8")

        hard_bak = slot / "backup-00000098-20261213-220000.bak"
        os.link(ext_file, hard_bak)

        sym_bak = slot / "backup-00000097-20261213-220000.bak"
        os.symlink(ext_file, sym_bak)

        listed = backups.list_backups(prof_path, strict_validate_conf)
        self.assertEqual([b.normalized for b in listed], [v2, v1])


class TestBackupsGtkRestoreUI(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self.parent = Gtk.Window(title="Synthetic Editor Parent")

    def tearDown(self) -> None:
        self.parent.destroy()
        while Gtk.events_pending():
            Gtk.main_iteration_do(False)
        self._tmp.cleanup()

    def test_empty_state_disables_restore_and_has_no_export_controls(self) -> None:
        prof_path = self.root / "profile.conf"
        dlg = backups.BackupsDialog(self.parent, prof_path, strict_validate_conf)
        try:
            self.assertEqual(len(dlg.backups), 0)
            self.assertFalse(dlg.restore_btn.get_sensitive())
            self.assertFalse(dlg.accept_selected())
            self.assertEqual(dlg.preview_title_lbl.get_text(), "No local backups yet")

            _labels, btn_labels = _collect_all_labels_and_buttons(dlg.dialog)
            for bl in btn_labels:
                self.assertNotIn("export", bl.lower())
        finally:
            dlg.destroy()

    def test_dialog_selection_preview_and_tamper_reverification(self) -> None:
        games_dir = self.root / "games"
        games_dir.mkdir(parents=True, exist_ok=True)
        (self.root / "games.json").write_text(
            json.dumps({"version": 1, "games": {"comet": {"id": "comet", "name": "Comet Arena"}}}),
            encoding="utf-8",
        )
        game_path = games_dir / "comet.conf"
        v1 = backups.save(game_path, make_synthetic_conf("a", name="Comet V1", rumble=85), strict_validate_conf)
        v2 = backups.save(
            game_path,
            make_synthetic_conf("b", name="Comet V2", rumble=65, with_set=True),
            strict_validate_conf,
        )
        v3 = backups.save(game_path, make_synthetic_conf("x", name="Comet V3", rumble=50), strict_validate_conf)

        dlg = backups.BackupsDialog(self.parent, game_path, strict_validate_conf)
        try:
            self.assertEqual(len(dlg.backups), 3)
            self.assertEqual(dlg.target_badge_lbl.get_text(), "GAME PROFILE")
            self.assertIn("Comet Arena", dlg.dialog.get_title())
            self.assertTrue(dlg.restore_btn.get_sensitive())
            self.assertEqual(dlg.preview_badge_lbl.get_text(), "CURRENT SAVE")

            # Select slot index 1 (v2) and inspect preview text
            dlg.select_backup(1)
            buf = dlg.preview_view.get_buffer()
            preview_text = buf.get_text(buf.get_start_iter(), buf.get_end_iter(), False)
            self.assertIn("Comet V2", preview_text)
            self.assertIn("65%", preview_text)
            self.assertIn("aim", preview_text)

            # Corrupting the selected `.bak` file while the dialog is open must fail re-verification
            dlg.backups[1].path.write_text("corrupted while open", encoding="utf-8")
            self.assertFalse(dlg.accept_selected())
            self.assertIsNone(dlg.chosen_text)

            # Selecting valid slot index 2 (v1) succeeds without modifying game_path on disk
            dlg.select_backup(2)
            self.assertTrue(dlg.accept_selected())
            self.assertEqual(dlg.chosen_text, v1)
            self.assertEqual(game_path.read_text(encoding="utf-8"), v3)
        finally:
            dlg.destroy()

    def test_corrupt_disk_file_shows_recovery_banner_and_leaves_file_untouched(self) -> None:
        prof_path = self.root / "profile.conf"
        backups.save(prof_path, make_synthetic_conf("a", name="KnownGood"), strict_validate_conf)
        corrupt_raw = b"unreadable broken profile"
        prof_path.write_bytes(corrupt_raw)

        dlg = backups.BackupsDialog(self.parent, prof_path, strict_validate_conf)
        try:
            self.assertIsNotNone(dlg.corrupt_banner)
            self.assertEqual(dlg.cancel_btn.get_label(), "Cancel")
            self.assertEqual(prof_path.read_bytes(), corrupt_raw)
        finally:
            dlg.destroy()

    def test_public_restore_api_cancel_and_apply(self) -> None:
        prof_path = self.root / "profile.conf"
        v1 = backups.save(prof_path, make_synthetic_conf("a", name="First"), strict_validate_conf)
        v2 = backups.save(prof_path, make_synthetic_conf("b", name="Second"), strict_validate_conf)

        # 1. Cancel returns None
        def cancel_modal() -> bool:
            for win in Gtk.Window.list_toplevels():
                if isinstance(win, Gtk.Dialog) and "Profile Backups" in (win.get_title() or ""):
                    win.response(Gtk.ResponseType.CANCEL)
                    return False
            return True

        GLib.idle_add(cancel_modal)
        self.assertIsNone(backups.restore(self.parent, prof_path, strict_validate_conf))

        # 2. Choosing older slot #2 (index 1 -> v1) and clicking Restore Backup returns v1
        def choose_older_and_restore() -> bool:
            for win in Gtk.Window.list_toplevels():
                if isinstance(win, Gtk.Dialog) and "Profile Backups" in (win.get_title() or ""):
                    _, _ = _collect_all_labels_and_buttons(win)
                    # Find ListBox and Restore Backup button inside dialog tree
                    listbox = None
                    restore_btn = None

                    def walk(w: Gtk.Widget) -> None:
                        nonlocal listbox, restore_btn
                        if isinstance(w, Gtk.ListBox):
                            listbox = w
                        elif isinstance(w, Gtk.Button) and w.get_label() == "Restore Backup":
                            restore_btn = w
                        elif isinstance(w, Gtk.Container):
                            for ch in w.get_children():
                                walk(ch)

                    walk(win)
                    if listbox is not None and restore_btn is not None:
                        row1 = listbox.get_row_at_index(1)
                        if row1 is not None:
                            listbox.select_row(row1)
                            restore_btn.clicked()
                            return False
            return True

        GLib.idle_add(choose_older_and_restore)
        restored = backups.restore(self.parent, prof_path, strict_validate_conf)
        self.assertEqual(restored, v1)
        # Disk file remains at v2 until editor explicitly calls backups.save()
        self.assertEqual(prof_path.read_text(encoding="utf-8"), v2)


if __name__ == "__main__":
    unittest.main()
