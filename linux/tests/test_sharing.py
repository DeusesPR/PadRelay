"""Tests for PadRelay Linux GTK3 Layouts & Sharing dialog and conversion engine.

All fixtures are synthetic; no real user presets or personal paths are used.
Run under Xvfb:
    xvfb-run -a python3 -m unittest linux/tests/test_sharing.py -v
"""

from __future__ import annotations

import json
import os
import sys
import tempfile
import unittest
from pathlib import Path

_REPO_LINUX_GUI = Path(__file__).resolve().parents[1] / "gui"
if str(_REPO_LINUX_GUI) not in sys.path:
    sys.path.insert(0, str(_REPO_LINUX_GUI))

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk  # noqa: E402

import sharing  # noqa: E402


SYNTHETIC_DEFAULTS_CONF = sharing.serialize_conf_text(sharing.LinuxProfile.defaults())


def make_synthetic_current_conf() -> str:
    prof = sharing.LinuxProfile.defaults()
    prof.name = "Synthetic Arena"
    prof.rumble_scale = 75
    prof.buttons["l4"] = sharing.ButtonBinding(output="a", mode="held")
    prof.buttons["r4"] = sharing.ButtonBinding(output="x", mode="rapid", rate_hz=12)
    prof.buttons["l5"] = sharing.ButtonBinding(output="b", mode="toggle")
    prof.axes["right-stick"] = sharing.AxisConfig(
        target="right-stick", deadzone=12, sensitivity=140, curve="precision", invert_y=True, threshold=60
    )
    prof.axes["gyro"] = sharing.AxisConfig(
        target="right-stick", deadzone=0, sensitivity=125, curve="linear", threshold=60, activation="lt"
    )
    prof.sets = [
        sharing.ActionSet(
            name="aim",
            trigger="r5",
            toggle=False,
            buttons={"a": sharing.ButtonBinding(output="y", mode="held")},
            axes={
                "gyro": sharing.AxisConfig(
                    target="right-stick", deadzone=0, sensitivity=180, curve="linear", threshold=60, activation="always"
                )
            },
        )
    ]
    # Mimic `padrelay show` which prefixes a personal `# Profile path:` comment.
    return "# Profile path: /home/synthetic-user/.config/padrelay/profile.conf\n" + sharing.serialize_conf_text(prof)


class TestConfParsingAndSerialization(unittest.TestCase):
    def test_roundtrip_and_strips_profile_path_comment(self) -> None:
        raw = make_synthetic_current_conf()
        self.assertIn("/home/synthetic-user", raw)

        parsed = sharing.parse_conf_text(raw)
        self.assertEqual(parsed.name, "Synthetic Arena")
        self.assertEqual(parsed.rumble_scale, 75)
        self.assertEqual(parsed.buttons["l4"], sharing.ButtonBinding("a", "held", 10))
        self.assertEqual(parsed.buttons["r4"], sharing.ButtonBinding("x", "rapid", 12))
        self.assertEqual(parsed.buttons["l5"], sharing.ButtonBinding("b", "toggle", 10))
        self.assertEqual(parsed.axes["right-stick"].curve, "precision")
        self.assertTrue(parsed.axes["right-stick"].invert_y)
        self.assertEqual(parsed.axes["gyro"].activation, "lt")
        self.assertEqual(len(parsed.sets), 1)
        self.assertEqual(parsed.sets[0].name, "aim")
        self.assertEqual(parsed.sets[0].axes["gyro"].activation, "always")

        serialized = sharing.serialize_conf_text(parsed)
        self.assertNotIn("synthetic-user", serialized)
        self.assertNotIn("Profile path", serialized)
        reparsed = sharing.parse_conf_text(serialized)
        self.assertEqual(parsed, reparsed)

    def test_sanitizes_comment_delimiters_in_profile_name(self) -> None:
        prof = sharing.LinuxProfile.defaults()
        prof.name = "Arena #1; Night"
        text = sharing.serialize_conf_text(prof)
        reparsed = sharing.parse_conf_text(text)
        self.assertEqual(reparsed.name, "Arena 1 Night")
        self.assertNotIn("#1", reparsed.name)

    def test_rejects_invalid_and_oversized_conf(self) -> None:
        for bad in (
            "",
            "a = b\n",
            "[unknown]\nx = 1\n",
            "[buttons]\nfakebtn = a\n",
            "[buttons]\na = unknown_out\n",
            "[axis.left-stick]\ntarget = mouse\n",
            "[general]\nrumble_scale = nope\n",
            "[buttons]\na = a\n\x00",
        ):
            with self.assertRaises(sharing.LayoutError, msg=f"accepted bad conf: {bad!r}"):
                sharing.parse_conf_text(bad)

        huge = "[general]\nname = x\n" + ("# padding\n" * (sharing.MAX_CONF_BYTES // 8))
        with self.assertRaises(sharing.LayoutError):
            sharing.parse_conf_text(huge)


class TestWindowsJsonBidirectionalConversion(unittest.TestCase):
    def test_lossless_roundtrip_linux_to_windows_to_linux(self) -> None:
        prof = sharing.parse_conf_text(make_synthetic_current_conf())
        exported = sharing.export_windows_json(prof, title="Synthetic Arena")
        self.assertFalse(exported.is_lossy, exported.limitations)

        doc = json.loads(exported.text)
        self.assertEqual(doc["format"], "padrelay-layout-1")
        self.assertEqual(doc["Title"], "Synthetic Arena")
        self.assertNotIn("executable", doc["Profile"])
        self.assertNotIn("aliases", doc["Profile"])
        self.assertNotIn("title", doc["Profile"])
        self.assertNotIn("sounds", doc)
        self.assertNotIn("SteamVDF", doc)
        self.assertEqual(doc["Profile"]["gameRumbleReduction"], 25)
        self.assertEqual(doc["Profile"]["bindings"]["r4"], {"output": "x", "mode": "rapid-held", "rate": 12})
        # Linux "always" gyro activation in action set must serialize as omitted on Windows!
        self.assertNotIn("activation", doc["Profile"]["sets"][0]["axes"]["gyro"])

        imported = sharing.import_windows_json_text(exported.text)
        self.assertFalse(imported.is_lossy, imported.limitations)
        self.assertEqual(imported.profile.rumble_scale, 75)
        self.assertEqual(imported.profile.buttons["l4"], sharing.ButtonBinding("a", "held", 10))
        self.assertEqual(imported.profile.buttons["r4"], sharing.ButtonBinding("x", "rapid", 12))
        self.assertEqual(imported.profile.buttons["l5"], sharing.ButtonBinding("b", "toggle", 10))
        self.assertEqual(imported.profile.axes["right-stick"].curve, "precision")
        self.assertEqual(imported.profile.axes["gyro"].activation, "lt")
        self.assertEqual(imported.profile.sets[0].axes["gyro"].activation, "always")

    def test_lossy_windows_to_linux_reports_all_limitations_and_drops_paths_and_sounds(self) -> None:
        win_doc = {
            "format": "padrelay-layout-1",
            "Title": "Synthetic Windows Share",
            "Notes": ["Synthetic note from Windows export"],
            "SteamVDF": "U3ludGhldGljIFZERg==",
            "sounds": {
                "a" * 64: "UklGRiQAAABXQVZFZm10IBAAAAABAAEA",
            },
            "Profile": {
                "title": "Synthetic Private Game",
                "executable": "C:\\Users\\synthetic\\Games\\demo.exe",
                "aliases": ["C:\\Users\\synthetic\\Games\\demo-alt.exe"],
                "gameRumbleReduction": 50,
                "bindings": {
                    "l4": {"output": "a", "also": "key-32", "mode": "held"},
                    "r4": {"output": "key-32", "mode": "held"},
                    "b": {"output": "x", "mode": "rapid-toggle", "rate": 15},
                    "y": {"output": "y", "mode": "long", "delayMs": 400},
                    "lt-soft": {"output": "lb", "mode": "held"},
                    "ls-up": {"output": "up", "mode": "held"},
                },
                "axes": {
                    "left-stick": {
                        "target": "left-stick",
                        "deadzone": 75,
                        "sensitivity": 10,
                        "curve": "linear",
                    },
                    "right-pad": {
                        "target": "mouse",
                        "deadzone": 18,
                        "sensitivity": 100,
                        "curve": "linear",
                    },
                    "left-trigger": {
                        "target": "left-trigger",
                        "deadzone": 5,
                        "sensitivity": 100,
                        "curve": "linear",
                        "threshold": 98,
                        "soft": 20,
                    },
                    "gyro": {
                        "target": "right-stick",
                        "deadzone": 0,
                        "sensitivity": 110,
                        "curve": "linear",
                        "activation": "rs-touch",
                    },
                },
                "sets": [
                    {
                        "name": "Driving",
                        "hold": "l5",
                        "second": "r5",
                        "toggle": True,
                        "holdMs": 350,
                        "onSound": "a" * 64,
                        "offSound": "chime",
                        "vibration": 2,
                        "pulseMs": 220,
                        "notice": 1,
                        "bindings": {
                            "a": {"output": "rt", "mode": "held"},
                            "x": {"output": "mouse-left", "mode": "held"},
                        },
                    },
                    {
                        "name": "TouchOnly",
                        "hold": "ls-touch",
                        "bindings": {"a": {"output": "b", "mode": "held"}},
                    },
                ],
            },
        }
        res = sharing.import_windows_json_text(json.dumps(win_doc))
        self.assertTrue(res.is_lossy)
        joined = "\n".join(res.limitations)

        # Verify every unsupported feature produced an explicit limitation
        self.assertIn("custom audio", joined.lower())
        self.assertIn("steam vdf", joined.lower())
        self.assertIn("executable", joined.lower())
        self.assertIn("secondary", joined.lower())
        self.assertIn("desktop action", joined.lower())
        self.assertIn("rapid-toggle", joined.lower())
        self.assertIn("long", joined.lower())
        self.assertIn("lt-soft", joined.lower())
        self.assertIn("mouse output", joined.lower())
        self.assertIn("deadzone", joined.lower())
        self.assertIn("sensitivity", joined.lower())
        self.assertIn("soft-pull", joined.lower())
        self.assertIn("rs-touch", joined.lower())
        self.assertIn("two-button chord", joined.lower())
        self.assertIn("hold delay", joined.lower())
        self.assertIn("feedback", joined.lower())
        self.assertIn("ls-touch", joined.lower())

        # Verify converted Linux profile values and strict privacy
        p = res.profile
        self.assertEqual(p.rumble_scale, 50)
        self.assertEqual(p.buttons["l4"], sharing.ButtonBinding("a", "held", 10))
        self.assertEqual(p.buttons["r4"], sharing.ButtonBinding("none", "held", 10))
        self.assertEqual(p.buttons["b"], sharing.ButtonBinding("x", "rapid", 15))
        self.assertEqual(p.buttons["y"], sharing.ButtonBinding("y", "held", 10))
        self.assertEqual(p.axes["left-stick"].deadzone, 50)
        self.assertEqual(p.axes["left-stick"].sensitivity, 25)
        self.assertEqual(p.axes["right-pad"].target, "off")
        self.assertEqual(p.axes["left-trigger"].threshold, 95)
        self.assertEqual(p.axes["gyro"].target, "off")
        self.assertEqual(len(p.sets), 1)
        self.assertEqual(p.sets[0].name, "driving")
        self.assertEqual(p.sets[0].trigger, "l5")
        self.assertTrue(p.sets[0].toggle)
        self.assertEqual(p.sets[0].buttons["a"], sharing.ButtonBinding("rt", "held", 10))
        self.assertEqual(p.sets[0].buttons["x"], sharing.ButtonBinding("none", "held", 10))

        conf_out = sharing.serialize_conf_text(p)
        for secret in ("demo.exe", "demo-alt.exe", "Synthetic Private Game", "UklGR", "SteamVDF", "a" * 32):
            self.assertNotIn(secret, conf_out)

    def test_lossy_linux_to_windows_json_export_limitations(self) -> None:
        prof = sharing.LinuxProfile.defaults()
        prof.name = "Synthetic Custom"
        prof.rumble_scale = 60  # Not a 25% step -> rounds to 50% (reduction 50)
        prof.axes["left-pad"] = sharing.AxisConfig(target="d-pad", deadzone=20, sensitivity=100, threshold=55)
        prof.sets = [
            sharing.ActionSet(name="base", trigger="l4", toggle=False),
            sharing.ActionSet(name="dup", trigger="l4", toggle=True),
            sharing.ActionSet(name="padtrig", trigger="lpad-up", toggle=False),
        ]
        res = sharing.export_windows_json(prof)
        self.assertTrue(res.is_lossy)
        joined = "\n".join(res.limitations)
        self.assertIn("25% steps", joined)
        self.assertIn("reserved" if "reserved" in joined else "reserves", joined)
        self.assertIn("duplicate trigger", joined.lower())
        self.assertIn("cannot activate", joined.lower())
        self.assertIn("directional threshold", joined.lower())

        doc = res.payload
        self.assertEqual(doc["Profile"]["gameRumbleReduction"], 50)
        self.assertEqual(len(doc["Profile"]["sets"]), 1)
        self.assertEqual(doc["Profile"]["sets"][0]["name"], "Base layer")

    def test_rejects_invalid_and_adversarial_windows_json(self) -> None:
        bad_docs = [
            "{}",
            '{"default": {}}',  # standalone-profiles.json, not a portable layout
            '{"format": "padrelay-layout-1"}',  # missing Profile
            '{"format": "padrelay-layout-1", "Profile": null}',
            '{"format": "padrelay-layout-1", "Profile": {}, "Title": "Spoof\\nLine"}',
            '{"format": "padrelay-layout-1", "Profile": {}, "Title": "\\u202eSpoof"}',
            '{"format": "padrelay-layout-1", "Profile": {"gameRumbleReduction": true}}',
            '{"format": "padrelay-layout-1", "Profile": {"bindings": {"a": {"mode": "rapid-held", "output": "x"}}}}',
            '{"format": "padrelay-layout-1", "Profile": {"bindings": {"a": {"mode": "rapid-held", "output": "x", "rate": 0}}}}',
            '{"format": "padrelay-layout-1", "Profile": {"axes": {"left-stick": {"target": "left-stick", "deadzone": 99, "sensitivity": 100, "curve": "linear"}}}}',
            '{"format": "padrelay-layout-1", "Profile": {"sets": [{"name": "Bad\\nSet", "hold": "l4"}]}}',
            '{"format": "padrelay-layout-1", "Profile": {"gameRumbleReduction": NaN}}',
            '{"format": "padrelay-layout-1", "Profile": {}, "extraUnknown": 1}',
            '[' + '{},' * 15000 + 'null]',  # JSON object bomb
        ]
        for raw in bad_docs:
            with self.assertRaises(sharing.LayoutError, msg=f"accepted invalid JSON: {raw[:80]}"):
                sharing.import_windows_json_text(raw)


class TestFileSafetyAndPresets(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self._old_xdg = os.environ.get("XDG_CONFIG_HOME")
        os.environ["XDG_CONFIG_HOME"] = str(self.root / "xdg")

    def tearDown(self) -> None:
        if self._old_xdg is None:
            os.environ.pop("XDG_CONFIG_HOME", None)
        else:
            os.environ["XDG_CONFIG_HOME"] = self._old_xdg
        self._tmp.cleanup()

    def test_export_refuses_to_overwrite_live_profile_including_links(self) -> None:
        live = sharing.live_profile_path()
        live.parent.mkdir(parents=True, exist_ok=True)
        live.write_text("# sentinel live profile\n", encoding="utf-8")

        prof = sharing.LinuxProfile.defaults()

        # Direct live path
        with self.assertRaises(sharing.LayoutError):
            sharing.export_conf_file(prof, live)

        # Symlink pointing at live profile
        sym = self.root / "link-live.conf"
        os.symlink(live, sym)
        with self.assertRaises(sharing.LayoutError):
            sharing.export_conf_file(prof, sym)

        # Hardlink pointing at live profile
        hard = self.root / "hard-live.conf"
        os.link(live, hard)
        with self.assertRaises(sharing.LayoutError):
            sharing.export_conf_file(prof, hard)

        # Wrong extension
        with self.assertRaises(sharing.LayoutError):
            sharing.export_conf_file(prof, self.root / "bad.txt")
        with self.assertRaises(sharing.LayoutError):
            sharing.export_windows_json_file(prof, self.root / "bad.conf")

        # Live file untouched
        self.assertEqual(live.read_text(encoding="utf-8"), "# sentinel live profile\n")

        # Internal games.json and games/*.conf are also protected
        games_json = sharing.config_base_dir() / "games.json"
        games_json.write_text("{}\n", encoding="utf-8")
        with self.assertRaises(sharing.LayoutError):
            sharing.export_windows_json_file(prof, games_json)
        games_dir = sharing.config_base_dir() / "games"
        games_dir.mkdir(parents=True, exist_ok=True)
        with self.assertRaises(sharing.LayoutError):
            sharing.export_conf_file(prof, games_dir / "synthetic.conf")

        # Same basename in another folder is permitted
        safe_copy = self.root / "profile.conf"
        sharing.export_conf_file(prof, safe_copy)
        self.assertTrue(safe_copy.exists())

    def test_bounded_read_rejects_oversized_and_fifo(self) -> None:
        oversized = self.root / "big.conf"
        with open(oversized, "wb") as f:
            f.truncate(sharing.MAX_CONF_BYTES + 1)
        with self.assertRaises(sharing.LayoutError):
            sharing.import_layout_file(oversized)

        fifo = self.root / "pipe.conf"
        os.mkfifo(fifo)
        with self.assertRaises(sharing.LayoutError):
            sharing.import_layout_file(fifo)

    def test_personal_named_presets_crud_and_path_traversal_guard(self) -> None:
        prof = sharing.parse_conf_text(make_synthetic_current_conf())
        saved = sharing.save_preset("Synthetic Gyro Aim", prof)
        self.assertEqual(saved.path.parent.resolve(), sharing.layouts_dir().resolve())
        self.assertEqual(saved.path.name, "synthetic-gyro-aim.conf")
        self.assertNotIn("synthetic-user", saved.path.read_text(encoding="utf-8"))

        # Live profile was never created/modified
        self.assertFalse(sharing.live_profile_path().exists())

        listed = sharing.list_presets()
        self.assertEqual(len(listed), 1)
        self.assertEqual(listed[0].name, "Synthetic Gyro Aim")
        self.assertEqual(listed[0].profile.rumble_scale, 75)

        for bad_name in ("", "   ", "../escape", "sub/dir", "bad\\name", "line\nbreak", "\u202espoof", "!!!"):
            with self.assertRaises(sharing.LayoutError, msg=f"accepted bad preset name: {bad_name!r}"):
                sharing.save_preset(bad_name, prof)

        # Delete strictly inside layouts dir
        outside = self.root / "outside.conf"
        outside.write_text(SYNTHETIC_DEFAULTS_CONF, encoding="utf-8")
        with self.assertRaises(sharing.LayoutError):
            sharing.delete_preset(outside)
        self.assertTrue(outside.exists())

        sharing.delete_preset(saved.path)
        self.assertEqual(sharing.list_presets(), [])


class TestGtkModalDialog(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.root = Path(self._tmp.name)
        self._old_xdg = os.environ.get("XDG_CONFIG_HOME")
        os.environ["XDG_CONFIG_HOME"] = str(self.root / "xdg")
        self.parent = Gtk.Window(title="Synthetic Parent")

    def tearDown(self) -> None:
        self.parent.destroy()
        while Gtk.events_pending():
            Gtk.main_iteration_do(False)
        if self._old_xdg is None:
            os.environ.pop("XDG_CONFIG_HOME", None)
        else:
            os.environ["XDG_CONFIG_HOME"] = self._old_xdg
        self._tmp.cleanup()

    def test_dialog_import_lossy_confirm_gate_and_draft_return(self) -> None:
        live = sharing.live_profile_path()
        live.parent.mkdir(parents=True, exist_ok=True)
        live.write_text("# untouched live config\n", encoding="utf-8")

        lossy_json = self.root / "synthetic-lossy.json"
        lossy_json.write_text(
            json.dumps({
                "format": "padrelay-layout-1",
                "Title": "Synthetic Lossy",
                "sounds": {"b" * 64: "UklGRg=="},
                "Profile": {
                    "executable": "C:\\Users\\synthetic\\app.exe",
                    "bindings": {
                        "l4": {"output": "b", "mode": "held"},
                        "r4": {"output": "key-32", "mode": "held"},
                    },
                },
            }),
            encoding="utf-8",
        )

        confirm_calls: list[tuple[str, list[str]]] = []
        allow_confirm = [False]

        def fake_confirm(title: str, _summary: str, limits: list[str]) -> bool:
            confirm_calls.append((title, list(limits)))
            return allow_confirm[0]

        dlg = sharing.LayoutsDialog(
            self.parent,
            make_synthetic_current_conf(),
            SYNTHETIC_DEFAULTS_CONF,
            confirm_callback=fake_confirm,
        )
        try:
            self.assertTrue(dlg.load_external_file(lossy_json))
            self.assertTrue(dlg.compat_box.get_visible())
            self.assertTrue(dlg.use_btn.get_sensitive())

            # Declining lossy confirmation must NOT return a draft
            allow_confirm[0] = False
            self.assertFalse(dlg.apply_selected())
            self.assertIsNone(dlg.chosen_conf)
            self.assertEqual(len(confirm_calls), 1)
            self.assertTrue(any("desktop action" in item.lower() for item in confirm_calls[0][1]))

            # Accepting lossy confirmation stages a clean normalized Linux .conf draft
            allow_confirm[0] = True
            self.assertTrue(dlg.apply_selected())
            self.assertIsNotNone(dlg.chosen_conf)
            draft_prof = sharing.parse_conf_text(dlg.chosen_conf)
            self.assertEqual(draft_prof.buttons["l4"].output, "b")
            self.assertEqual(draft_prof.buttons["r4"].output, "none")
            self.assertNotIn("app.exe", dlg.chosen_conf)
            self.assertNotIn("UklGRg", dlg.chosen_conf)

            # Live config must never be modified
            self.assertEqual(live.read_text(encoding="utf-8"), "# untouched live config\n")
        finally:
            dlg.destroy()

    def test_dialog_preset_save_and_lossy_windows_export_gate(self) -> None:
        confirm_calls: list[tuple[str, list[str]]] = []
        allow_confirm = [False]

        def fake_confirm(title: str, _summary: str, limits: list[str]) -> bool:
            confirm_calls.append((title, list(limits)))
            return allow_confirm[0]

        # Current profile has rumble_scale = 60 (triggers lossy 25%-step rounding on Windows export)
        prof = sharing.LinuxProfile.defaults()
        prof.name = "Synthetic Rumble 60"
        prof.rumble_scale = 60
        current_conf = sharing.serialize_conf_text(prof)

        dlg = sharing.LayoutsDialog(
            self.parent,
            current_conf,
            SYNTHETIC_DEFAULTS_CONF,
            confirm_callback=fake_confirm,
        )
        try:
            # Save a named preset via dialog
            self.assertTrue(dlg.save_current_as_preset("Synthetic Night Preset"))
            self.assertEqual(len(sharing.list_presets()), 1)

            # Attempting to overwrite the same preset requires confirmation
            allow_confirm[0] = False
            self.assertFalse(dlg.save_current_as_preset("Synthetic Night Preset"))
            self.assertEqual(len(confirm_calls), 1)
            self.assertIn("Overwrite", confirm_calls[0][0])

            # Export .conf cleanly
            conf_dest = self.root / "exported.conf"
            self.assertTrue(dlg.export_selected_conf(conf_dest))
            self.assertEqual(sharing.parse_conf_text(conf_dest.read_text(encoding="utf-8")).rumble_scale, 60)

            # Export Windows JSON: decline lossy confirmation -> file must NOT be written
            json_dest = self.root / "exported.json"
            allow_confirm[0] = False
            self.assertFalse(dlg.export_selected_windows_json(json_dest))
            self.assertFalse(json_dest.exists())
            self.assertEqual(len(confirm_calls), 2)
            self.assertTrue(any("25% steps" in item for item in confirm_calls[1][1]))

            # Confirm lossy export -> valid Windows JSON written
            allow_confirm[0] = True
            self.assertTrue(dlg.export_selected_windows_json(json_dest))
            self.assertTrue(json_dest.exists())
            exported_doc = json.loads(json_dest.read_text(encoding="utf-8"))
            self.assertEqual(exported_doc["format"], "padrelay-layout-1")
            self.assertEqual(exported_doc["Profile"]["gameRumbleReduction"], 50)
        finally:
            dlg.destroy()

    def test_choose_layout_public_api_cancel_returns_none(self) -> None:
        # Close any modal dialog immediately on idle to exercise the exact public entrypoint.
        def close_active_dialog() -> bool:
            for win in Gtk.Window.list_toplevels():
                if isinstance(win, sharing.LayoutsDialog):
                    win.response(Gtk.ResponseType.CANCEL)
                    return False
            return True

        GLib.idle_add(close_active_dialog)
        res = sharing.choose_layout(self.parent, make_synthetic_current_conf(), SYNTHETIC_DEFAULTS_CONF)
        self.assertIsNone(res)

    def test_choose_layout_public_api_apply_defaults_returns_conf(self) -> None:
        def pick_defaults_and_apply() -> bool:
            for win in Gtk.Window.list_toplevels():
                if isinstance(win, sharing.LayoutsDialog):
                    for row in win.listbox.get_children():
                        item = getattr(row, "_catalog_item", None)
                        if item and item.item_id == "defaults":
                            win.listbox.select_row(row)
                            win.apply_selected()
                            return False
            return True

        GLib.idle_add(pick_defaults_and_apply)
        res = sharing.choose_layout(self.parent, make_synthetic_current_conf(), SYNTHETIC_DEFAULTS_CONF)
        self.assertIsNotNone(res)
        parsed = sharing.parse_conf_text(res)
        self.assertEqual(parsed, sharing.LinuxProfile.defaults())

    def test_serialized_conf_compatible_with_configparser_and_global_theme(self) -> None:
        import configparser

        text = sharing.serialize_conf_text(sharing.parse_conf_text(make_synthetic_current_conf()))
        cfg = configparser.ConfigParser(interpolation=None)
        cfg.read_string(text)
        self.assertEqual(cfg["general"]["name"], "Synthetic Arena")
        self.assertEqual(cfg["general"]["rumble_scale"], "75")
        self.assertEqual(cfg["buttons"]["r4"], "x,rapid,12")
        self.assertEqual(cfg["set.aim"]["trigger"], "r5")
        self.assertEqual(cfg["set.aim.axis.gyro"]["activation"], "always")

        theme_path = _REPO_LINUX_GUI / "theme.css"
        if theme_path.exists():
            from gi.repository import Gdk

            provider = Gtk.CssProvider()
            provider.load_from_path(str(theme_path))
            Gtk.StyleContext.add_provider_for_screen(
                Gdk.Screen.get_default(), provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
            )
            dlg = sharing.LayoutsDialog(self.parent, text, SYNTHETIC_DEFAULTS_CONF)
            try:
                while Gtk.events_pending():
                    Gtk.main_iteration_do(False)
            finally:
                dlg.destroy()


if __name__ == "__main__":
    unittest.main()
