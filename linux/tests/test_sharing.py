"""Tests for PadRelay Linux GTK3 Layouts & Sharing dialog, Steam VDF import,
and full Windows JSON parity conversion engine.

All fixtures are synthetic; no real user presets or personal paths are used.
Run under Xvfb:
    xvfb-run -a python3 -B -m unittest linux/tests/test_sharing.py -v
"""

from __future__ import annotations

import configparser
import json
import os
from pathlib import Path
import sys
import tempfile
import unittest

_REPO_LINUX_GUI = Path(__file__).resolve().parents[1] / "gui"
if str(_REPO_LINUX_GUI) not in sys.path:
    sys.path.insert(0, str(_REPO_LINUX_GUI))

import gi  # noqa: E402

gi.require_version("Gtk", "3.0")
from gi.repository import GLib, Gtk  # noqa: E402

import backups  # noqa: E402
import sharing  # noqa: E402


SYNTHETIC_DEFAULTS_CONF = sharing.serialize_conf_text(sharing.LinuxProfile.defaults())

STEAM_VDF_SAMPLE = """// synthetic Steam controller_mappings fixture
controller_mappings {
    title "Offline Arena VDF"
    actions {
        Alternate { title "Alternate" }
    }
    group {
        id 1
        mode switches
        inputs {
            button_escape {
                activators {
                    Full_Press { bindings { binding "xinput_button start, , " } }
                    Long_Press { bindings { binding "controller_action CHANGE_PRESET 2 1 1, , " } }
                }
            }
            left_bumper {
                activators {
                    Start_Press { bindings { binding "mouse_wheel scroll_up" } }
                    Release { bindings { binding "mouse_wheel scroll_up" } }
                }
            }
        }
    }
    group {
        id 2
        mode switches
        inputs {
            button_escape {
                activators {
                    Long_Press { bindings { binding "controller_action CHANGE_PRESET 1 1 1, , " } }
                }
            }
        }
    }
    group {
        id 3
        mode trigger
        inputs {
            click {
                activators {
                    Full_Press {
                        bindings { binding "xinput_button TRIGGER_LEFT" }
                        settings { hold_repeats 1 repeat_rate 32 }
                    }
                }
            }
            edge {
                activators {
                    Long_Press {
                        bindings { binding "xinput_button TRIGGER_LEFT" }
                        settings { long_press_time 0 }
                    }
                }
            }
        }
    }
    group {
        id 4
        mode four_buttons
        inputs {
            button_a {
                activators {
                    Full_Press {
                        bindings {
                            binding "key_press space"
                            binding "mouse_button left"
                        }
                    }
                }
            }
            button_b {
                activators {
                    Full_Press {
                        bindings { binding "game_action foo jump" }
                    }
                }
            }
        }
    }
    group {
        id 5
        mode joystick_mouse
    }
    group {
        id 6
        mode scrollwheel
    }
    preset {
        id 0
        name Default
        group_source_bindings {
            1 "switch active"
            3 "left_trigger inactive"
            4 "button_diamond active"
            5 "right_trackpad active"
            6 "left_trackpad active"
            99 "gyro active modeshift"
        }
    }
    preset {
        id 1
        name Alternate
        group_source_bindings {
            2 "switch active"
            3 "left_trigger active"
        }
    }
    preset {
        id 2
        name UnpairedLayer
        group_source_bindings {
            4 "button_diamond active"
        }
    }
}
"""


def make_synthetic_current_conf() -> str:
    prof = sharing.LinuxProfile.defaults()
    prof.name = "Synthetic Arena"
    prof.rumble_scale = 75
    prof.buttons["l4"] = sharing.ButtonBinding(output="a", mode="held")
    prof.buttons["r4"] = sharing.ButtonBinding(
        output="key-32", mode="double", also="mouse-left", delay_ms=120
    )
    prof.buttons["l5"] = sharing.ButtonBinding(output="b", mode="toggle")
    prof.buttons["r5"] = sharing.ButtonBinding(output="wheel-up", mode="rapid-toggle", rate_hz=15)
    prof.buttons["lt-soft"] = sharing.ButtonBinding(output="key-160", mode="held")
    prof.buttons["ls-up"] = sharing.ButtonBinding(output="key-87", mode="held")
    prof.buttons["rg-touch"] = sharing.ButtonBinding(output="mouse-right", mode="press-release")
    prof.buttons["quick"] = sharing.ButtonBinding(output="open-editor", mode="held")
    prof.axes["right-stick"] = sharing.AxisConfig(
        target="right-stick", deadzone=75, sensitivity=10, curve="precision", invert_y=True, threshold=60
    )
    prof.axes["right-pad"] = sharing.AxisConfig(
        target="mouse", deadzone=18, sensitivity=135, curve="linear", threshold=35
    )
    prof.axes["left-trigger"] = sharing.AxisConfig(
        target="left-trigger", deadzone=5, sensitivity=100, curve="linear", threshold=98, soft_threshold=20
    )
    prof.axes["gyro"] = sharing.AxisConfig(
        target="mouse", deadzone=4, sensitivity=125, curve="linear", threshold=60, activation="rs-touch"
    )
    prof.sets = [
        sharing.ActionSet(
            name="aim",
            trigger="l5",
            second="r5",
            toggle=True,
            hold_ms=350,
            buttons={
                "a": sharing.ButtonBinding(output="y", mode="tap", delay_ms=180),
                "x": sharing.ButtonBinding(output="mouse-left", mode="long", delay_ms=450),
                "b": sharing.ButtonBinding(output="rb", mode="press"),
                "y": sharing.ButtonBinding(output="lb", mode="release"),
            },
            axes={
                "gyro": sharing.AxisConfig(
                    target="mouse", deadzone=0, sensitivity=180, curve="linear", threshold=60, activation="always"
                )
            },
        )
    ]
    # Mimic `padrelay show` which prefixes a personal `# Profile path:` comment.
    return "# Profile path: /home/synthetic-user/.config/padrelay/profile.conf\n" + sharing.serialize_conf_text(prof)


class TestConfParsingAndSerialization(unittest.TestCase):
    def test_roundtrip_full_contract_and_strips_profile_path_comment(self) -> None:
        raw = make_synthetic_current_conf()
        self.assertIn("/home/synthetic-user", raw)

        parsed = sharing.parse_conf_text(raw)
        self.assertEqual(parsed.name, "Synthetic Arena")
        self.assertEqual(parsed.rumble_scale, 75)
        self.assertEqual(
            parsed.buttons["r4"],
            sharing.ButtonBinding(output="key-32", mode="double", rate_hz=10, also="mouse-left", delay_ms=120),
        )
        self.assertEqual(parsed.buttons["r4"].format_conf(), "key-32+mouse-left,double,120")
        self.assertEqual(parsed.buttons["r5"].format_conf(), "wheel-up,rapid-toggle,15")
        self.assertEqual(parsed.buttons["lt-soft"].output, "key-160")
        self.assertEqual(parsed.buttons["ls-up"].output, "key-87")
        self.assertEqual(parsed.buttons["rg-touch"].format_conf(), "mouse-right,press-release")
        self.assertEqual(parsed.buttons["quick"].format_conf(), "open-editor")

        self.assertEqual(parsed.axes["right-stick"].deadzone, 75)
        self.assertEqual(parsed.axes["right-stick"].sensitivity, 10)
        self.assertEqual(parsed.axes["right-pad"].target, "mouse")
        self.assertEqual(parsed.axes["left-trigger"].threshold, 98)
        self.assertEqual(parsed.axes["left-trigger"].soft_threshold, 20)
        self.assertEqual(parsed.axes["gyro"].target, "mouse")
        self.assertEqual(parsed.axes["gyro"].activation, "rs-touch")

        self.assertEqual(len(parsed.sets), 1)
        aset = parsed.sets[0]
        self.assertEqual(aset.name, "aim")
        self.assertEqual(aset.trigger, "l5")
        self.assertEqual(aset.second, "r5")
        self.assertTrue(aset.toggle)
        self.assertEqual(aset.hold_ms, 350)
        self.assertEqual(aset.buttons["a"].format_conf(), "y,tap,180")
        self.assertEqual(aset.buttons["x"].format_conf(), "mouse-left,long,450")
        self.assertEqual(aset.buttons["b"].format_conf(), "rb,press")
        self.assertEqual(aset.buttons["y"].format_conf(), "lb,release")
        self.assertEqual(aset.axes["gyro"].activation, "always")

        serialized = sharing.serialize_conf_text(parsed)
        self.assertNotIn("synthetic-user", serialized)
        self.assertNotIn("Profile path", serialized)
        self.assertIn("r4 = key-32+mouse-left,double,120\n", serialized)
        self.assertIn("soft_threshold = 20\n", serialized)
        self.assertIn("second = r5\n", serialized)
        self.assertIn("hold_ms = 350\n", serialized)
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
            "[buttons]\na = a+a\n",
            "[buttons]\na = none+b\n",
            "[buttons]\na = open-editor+a\n",
            "[buttons]\na = open-editor,toggle\n",
            "[axis.left-trigger]\ntarget = mouse\n",
            "[axis.left-trigger]\nsoft_threshold = 100\n",
            "[set.bad]\ntrigger = l4\nsecond = l4\n",
            "[set.bad]\ntrigger = l4\nhold_ms = 4000\n",
            "[general]\nrumble_scale = nope\n",
            "[buttons]\na = a\n\x00",
        ):
            with self.assertRaises(sharing.LayoutError, msg=f"accepted bad conf: {bad!r}"):
                sharing.parse_conf_text(bad)

        huge = "[general]\nname = x\n" + ("# padding\n" * (sharing.MAX_CONF_BYTES // 8))
        with self.assertRaises(sharing.LayoutError):
            sharing.parse_conf_text(huge)


class TestWindowsJsonBidirectionalConversion(unittest.TestCase):
    def test_lossless_roundtrip_full_parity_linux_to_windows_to_linux(self) -> None:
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
        self.assertEqual(
            doc["Profile"]["bindings"]["r4"],
            {"output": "key-32", "also": "mouse-left", "mode": "double", "delayMs": 120},
        )
        self.assertEqual(
            doc["Profile"]["bindings"]["r5"],
            {"output": "wheel-up", "mode": "rapid-toggle", "rate": 15},
        )
        self.assertEqual(doc["Profile"]["bindings"]["lt-soft"], {"output": "key-160", "mode": "held"})
        self.assertEqual(doc["Profile"]["bindings"]["ls-up"], {"output": "key-87", "mode": "held"})
        self.assertEqual(doc["Profile"]["bindings"]["quick"], {"output": "open-editor", "mode": "held"})
        self.assertEqual(doc["Profile"]["axes"]["right-pad"]["target"], "mouse")
        self.assertEqual(doc["Profile"]["axes"]["left-trigger"]["threshold"], 98)
        self.assertEqual(doc["Profile"]["axes"]["left-trigger"]["soft"], 20)
        self.assertEqual(doc["Profile"]["axes"]["gyro"]["activation"], "rs-touch")

        win_set = doc["Profile"]["sets"][0]
        self.assertEqual(win_set["hold"], "l5")
        self.assertEqual(win_set["second"], "r5")
        self.assertTrue(win_set["toggle"])
        self.assertEqual(win_set["holdMs"], 350)
        # Linux "always" gyro activation in action set must serialize as omitted on Windows
        self.assertNotIn("activation", win_set["axes"]["gyro"])

        imported = sharing.import_windows_json_text(exported.text)
        self.assertFalse(imported.is_lossy, imported.limitations)
        self.assertEqual(imported.profile.rumble_scale, 75)
        self.assertEqual(imported.profile.buttons["r4"], prof.buttons["r4"])
        self.assertEqual(imported.profile.buttons["r5"], prof.buttons["r5"])
        self.assertEqual(imported.profile.buttons["lt-soft"], prof.buttons["lt-soft"])
        self.assertEqual(imported.profile.buttons["ls-up"], prof.buttons["ls-up"])
        self.assertEqual(imported.profile.buttons["rg-touch"], prof.buttons["rg-touch"])
        self.assertEqual(imported.profile.buttons["quick"], prof.buttons["quick"])
        self.assertEqual(imported.profile.axes["right-stick"].deadzone, 75)
        self.assertEqual(imported.profile.axes["right-stick"].sensitivity, 10)
        self.assertEqual(imported.profile.axes["right-pad"].target, "mouse")
        self.assertEqual(imported.profile.axes["left-trigger"].soft_threshold, 20)
        self.assertEqual(imported.profile.axes["gyro"].activation, "rs-touch")
        self.assertEqual(imported.profile.sets[0].second, "r5")
        self.assertEqual(imported.profile.sets[0].hold_ms, 350)
        self.assertEqual(imported.profile.sets[0].axes["gyro"].activation, "always")

    def test_windows_to_linux_preserves_new_actions_and_reports_only_true_remaining_limitations(self) -> None:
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
                        "target": "mouse",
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
                        "name": "TouchLayer",
                        "hold": "ls-touch",
                        "bindings": {"a": {"output": "b", "mode": "held"}},
                    },
                ],
            },
        }
        res = sharing.import_windows_json_text(json.dumps(win_doc))
        self.assertTrue(res.is_lossy)
        joined = "\n".join(res.limitations).lower()

        # True Windows-only attachments/feedback/private paths produce explicit limitations
        self.assertIn("custom audio", joined)
        self.assertIn("steam vdf", joined)
        self.assertIn("executable", joined)
        self.assertIn("feedback", joined)

        # Newly supported actions/modes/sources/axes/chords must NOT be degraded or flagged as lossy
        for newly_supported in ("desktop action", "rapid-toggle", "lt-soft", "mouse output", "soft-pull", "two-button chord", "hold delay"):
            self.assertNotIn(newly_supported, joined)

        p = res.profile
        self.assertEqual(p.rumble_scale, 50)
        self.assertEqual(p.buttons["l4"].format_conf(), "a+key-32")
        self.assertEqual(p.buttons["r4"].format_conf(), "key-32")
        self.assertEqual(p.buttons["b"].format_conf(), "x,rapid-toggle,15")
        self.assertEqual(p.buttons["y"].format_conf(), "y,long,400")
        self.assertEqual(p.buttons["lt-soft"].format_conf(), "lb")
        self.assertEqual(p.buttons["ls-up"].format_conf(), "up")
        self.assertEqual(p.axes["left-stick"].deadzone, 75)
        self.assertEqual(p.axes["left-stick"].sensitivity, 10)
        self.assertEqual(p.axes["right-pad"].target, "mouse")
        self.assertEqual(p.axes["left-trigger"].threshold, 98)
        self.assertEqual(p.axes["left-trigger"].soft_threshold, 20)
        self.assertEqual(p.axes["gyro"].target, "mouse")
        self.assertEqual(p.axes["gyro"].activation, "rs-touch")

        self.assertEqual(len(p.sets), 2)
        self.assertEqual(p.sets[0].name, "driving")
        self.assertEqual(p.sets[0].trigger, "l5")
        self.assertEqual(p.sets[0].second, "r5")
        self.assertEqual(p.sets[0].hold_ms, 350)
        self.assertTrue(p.sets[0].toggle)
        self.assertEqual(p.sets[0].buttons["x"].format_conf(), "mouse-left")
        self.assertEqual(p.sets[1].name, "touchlayer")
        self.assertEqual(p.sets[1].trigger, "ls-touch")

        conf_out = sharing.serialize_conf_text(p)
        for secret in ("demo.exe", "demo-alt.exe", "Synthetic Private Game", "UklGR", "SteamVDF", "a" * 32):
            self.assertNotIn(secret, conf_out)

    def test_lossy_linux_to_windows_json_export_limitations(self) -> None:
        prof = sharing.LinuxProfile.defaults()
        prof.name = "Synthetic Custom"
        prof.rumble_scale = 60  # Not a 25% step -> rounds to 50% (reduction 50)
        prof.axes["left-pad"] = sharing.AxisConfig(target="d-pad", deadzone=20, sensitivity=100, threshold=55)
        prof.sets = [
            sharing.ActionSet(name="base", trigger="l4", second="r4", toggle=False),
            sharing.ActionSet(name="dup-reversed", trigger="r4", second="l4", toggle=True),
            sharing.ActionSet(name="padtrig", trigger="lpad-up", toggle=False),
            sharing.ActionSet(name="badsecond", trigger="l5", second="ls-up", toggle=False),
        ]
        res = sharing.export_windows_json(prof)
        self.assertTrue(res.is_lossy)
        joined = "\n".join(res.limitations)
        self.assertIn("25% steps", joined)
        self.assertIn("reserves", joined)
        self.assertIn("duplicate trigger", joined.lower())
        self.assertIn("cannot activate", joined.lower())
        self.assertIn("directional threshold", joined.lower())

        doc = res.payload
        self.assertEqual(doc["Profile"]["gameRumbleReduction"], 50)
        self.assertEqual(len(doc["Profile"]["sets"]), 2)
        self.assertEqual(doc["Profile"]["sets"][0]["name"], "Base layer")
        self.assertEqual(doc["Profile"]["sets"][0]["second"], "r4")
        self.assertNotIn("second", doc["Profile"]["sets"][1])

    def test_rejects_invalid_and_adversarial_windows_json(self) -> None:
        bad_docs = [
            "{}",
            '{"default": {}}',
            '{"format": "padrelay-layout-1"}',
            '{"format": "padrelay-layout-1", "Profile": null}',
            '{"format": "padrelay-layout-1", "Profile": {}, "Title": "Spoof\\nLine"}',
            '{"format": "padrelay-layout-1", "Profile": {}, "Title": "\\u202eSpoof"}',
            '{"format": "padrelay-layout-1", "Profile": {"gameRumbleReduction": true}}',
            '{"format": "padrelay-layout-1", "Profile": {"bindings": {"a": {"mode": "rapid-held", "output": "x"}}}}',
            '{"format": "padrelay-layout-1", "Profile": {"bindings": {"a": {"mode": "rapid-held", "output": "x", "rate": 0}}}}',
            '{"format": "padrelay-layout-1", "Profile": {"bindings": {"a": {"mode": "toggle", "output": "open-editor"}}}}',
            '{"format": "padrelay-layout-1", "Profile": {"bindings": {"a": {"mode": "held", "output": "a", "also": "open-editor"}}}}',
            '{"format": "padrelay-layout-1", "Profile": {"axes": {"left-stick": {"target": "left-stick", "deadzone": 99, "sensitivity": 100, "curve": "linear"}}}}',
            '{"format": "padrelay-layout-1", "Profile": {"axes": {"left-trigger": {"target": "left-trigger", "deadzone": 0, "sensitivity": 100, "curve": "linear", "threshold": 50, "soft": 50}}}}',
            '{"format": "padrelay-layout-1", "Profile": {"sets": [{"name": "Bad\\nSet", "hold": "l4"}]}}',
            '{"format": "padrelay-layout-1", "Profile": {"sets": [{"name": "Base", "hold": "l4"}]}}',
            '{"format": "padrelay-layout-1", "Profile": {"sets": [{"name": "ChordDup", "hold": "l4", "second": "l4"}]}}',
            '{"format": "padrelay-layout-1", "Profile": {"gameRumbleReduction": NaN}}',
            '{"format": "padrelay-layout-1", "Profile": {}, "extraUnknown": 1}',
            '[' + '{},' * 15000 + 'null]',
        ]
        for raw in bad_docs:
            with self.assertRaises(sharing.LayoutError, msg=f"accepted invalid JSON: {raw[:80]}"):
                sharing.import_windows_json_text(raw)


class TestSteamVdfConversion(unittest.TestCase):
    def test_steam_vdf_conversion_actions_sets_and_explicit_limitations(self) -> None:
        res = sharing.import_steam_vdf_text(STEAM_VDF_SAMPLE)
        self.assertEqual(res.source_format, "steam-vdf")
        self.assertEqual(res.title, "Offline Arena VDF")
        self.assertTrue(res.is_lossy)

        p = res.profile
        # Unassigned controls in Steam remain silent ("none") rather than passing through
        self.assertEqual(p.buttons["x"].output, "none")
        self.assertEqual(p.buttons["y"].output, "none")
        self.assertEqual(p.buttons["b"].output, "none")
        # Group 3 is inactive in Default preset -> lt is silent in base
        self.assertEqual(p.buttons["lt"].output, "none")

        # button_a has simultaneous key_press space + mouse_button left
        self.assertEqual(p.buttons["a"].format_conf(), "key-32+mouse-left")
        # left_bumper combines Start_Press + Release on wheel-up -> press-release
        self.assertEqual(p.buttons["lb"].format_conf(), "wheel-up,press-release")
        # button_escape short press is start
        self.assertEqual(p.buttons["start"].format_conf(), "start")
        # right_trackpad joystick_mouse -> mouse with DZ 18
        self.assertEqual(p.axes["right-pad"].target, "mouse")
        self.assertEqual(p.axes["right-pad"].deadzone, 18)

        # Two-way Long_Press CHANGE_PRESET between Default (1) and Alternate (2)
        self.assertEqual(len(p.sets), 1)
        alt = p.sets[0]
        self.assertEqual(alt.name, "alternate")
        self.assertEqual(alt.trigger, "start")
        self.assertTrue(alt.toggle)
        self.assertEqual(alt.hold_ms, 500)
        self.assertEqual(alt.buttons["lt"].format_conf(), "lt,rapid,10")
        self.assertEqual(alt.buttons["lt-soft"].format_conf(), "lt")

        # Verify zero silent loss: every skipped/approximated VDF element is reported
        joined = "\n".join(res.limitations)
        self.assertIn("game_action", joined)
        self.assertIn("scrollwheel", joined)
        self.assertIn("modeshift", joined)
        self.assertIn("UnpairedLayer", joined)
        self.assertIn("repeats 10 times per second", joined)
        self.assertIn("Steam haptics are skipped", joined)

        # Exported .conf and Windows .json must roundtrip cleanly with no raw VDF payload
        conf_text = sharing.serialize_conf_text(p)
        self.assertNotIn("controller_mappings", conf_text)
        reparsed = sharing.parse_conf_text(conf_text)
        self.assertEqual(reparsed, p)

        win_export = sharing.export_windows_json(p, title=res.title)
        self.assertNotIn("SteamVDF", win_export.payload)

    def test_steam_vdf_sanitizes_long_and_bidi_display_names(self) -> None:
        long_title = "🚙" * 135
        vdf = STEAM_VDF_SAMPLE.replace("Offline Arena VDF", long_title, 1)
        vdf = vdf.replace('title "Alternate"', 'title "Next\u202eset\tname"', 1)
        res = sharing.import_steam_vdf_text(vdf)
        self.assertEqual(res.title, "🚙" * 128)
        self.assertEqual(len(res.profile.sets), 1)
        self.assertEqual(res.profile.sets[0].name, "next-set-name")

    def test_rejects_malformed_and_adversarial_steam_vdf(self) -> None:
        bad_vdfs = [
            "",
            STEAM_VDF_SAMPLE[:-2],
            'controller_mappings { title "unterminated }',
            "a {" * 55 + "}" * 55,
            "controller_mappings { }",
            'wrong_root { preset { id 0 name Default } }',
            'controller_mappings { preset { id -1 name Default } }',
            'controller_mappings { preset { id 0 name A } preset { id 0 name B } }',
            "controller_mappings { title x }\x00",
        ]
        for bad in bad_vdfs:
            with self.assertRaises(sharing.LayoutError, msg=f"accepted bad VDF: {bad[:60]!r}"):
                sharing.import_steam_vdf_text(bad)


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

    def test_export_refuses_to_overwrite_live_profile_games_and_backups(self) -> None:
        live = sharing.live_profile_path()
        live.parent.mkdir(parents=True, exist_ok=True)
        live.write_text("# sentinel live profile\n", encoding="utf-8")

        prof = sharing.LinuxProfile.defaults()

        with self.assertRaises(sharing.LayoutError):
            sharing.export_conf_file(prof, live)

        sym = self.root / "link-live.conf"
        os.symlink(live, sym)
        with self.assertRaises(sharing.LayoutError):
            sharing.export_conf_file(prof, sym)

        hard = self.root / "hard-live.conf"
        os.link(live, hard)
        with self.assertRaises(sharing.LayoutError):
            sharing.export_conf_file(prof, hard)

        with self.assertRaises(sharing.LayoutError):
            sharing.export_conf_file(prof, self.root / "bad.txt")
        with self.assertRaises(sharing.LayoutError):
            sharing.export_windows_json_file(prof, self.root / "bad.conf")

        self.assertEqual(live.read_text(encoding="utf-8"), "# sentinel live profile\n")

        games_json = sharing.config_base_dir() / "games.json"
        games_json.write_text("{}\n", encoding="utf-8")
        with self.assertRaises(sharing.LayoutError):
            sharing.export_windows_json_file(prof, games_json)
        games_dir = sharing.config_base_dir() / "games"
        games_dir.mkdir(parents=True, exist_ok=True)
        with self.assertRaises(sharing.LayoutError):
            sharing.export_conf_file(prof, games_dir / "synthetic.conf")

        # Internal backups folder is protected from export and `.bak` files cannot be imported as layouts
        b_path = sharing.config_base_dir() / "profile.conf"
        b_path.unlink()
        backups.save(b_path, SYNTHETIC_DEFAULTS_CONF, lambda t: sharing.serialize_conf_text(sharing.parse_conf_text(t)))
        bak_entries = backups.list_backups(
            b_path,
            lambda t: sharing.serialize_conf_text(sharing.parse_conf_text(t)),
        )
        self.assertEqual(len(bak_entries), 1)
        with self.assertRaises(sharing.LayoutError):
            sharing.import_layout_file(bak_entries[0].path)
        with self.assertRaises(sharing.LayoutError):
            sharing.export_conf_file(prof, sharing.config_base_dir() / "backups" / "injected.conf")

        safe_copy = self.root / "profile.conf"
        sharing.export_conf_file(prof, safe_copy)
        self.assertTrue(safe_copy.exists())

    def test_bounded_read_rejects_oversized_and_fifo(self) -> None:
        oversized = self.root / "big.conf"
        with open(oversized, "wb") as f:
            f.truncate(sharing.MAX_CONF_BYTES + 1)
        with self.assertRaises(sharing.LayoutError):
            sharing.import_layout_file(oversized)

        oversized_vdf = self.root / "big.vdf"
        with open(oversized_vdf, "wb") as f:
            f.truncate(sharing.MAX_VDF_BYTES + 1)
        with self.assertRaises(sharing.LayoutError):
            sharing.import_layout_file(oversized_vdf)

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

        self.assertFalse(sharing.live_profile_path().exists())

        listed = sharing.list_presets()
        self.assertEqual(len(listed), 1)
        self.assertEqual(listed[0].name, "Synthetic Gyro Aim")
        self.assertEqual(listed[0].profile.rumble_scale, 75)

        for bad_name in ("", "   ", "../escape", "sub/dir", "bad\\name", "line\nbreak", "\u202espoof", "!!!"):
            with self.assertRaises(sharing.LayoutError, msg=f"accepted bad preset name: {bad_name!r}"):
                sharing.save_preset(bad_name, prof)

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

    def test_dialog_import_steam_vdf_and_lossy_json_confirm_gate(self) -> None:
        live = sharing.live_profile_path()
        live.parent.mkdir(parents=True, exist_ok=True)
        live.write_text("# untouched live config\n", encoding="utf-8")

        vdf_file = self.root / "synthetic-steam.vdf"
        vdf_file.write_text(STEAM_VDF_SAMPLE, encoding="utf-8")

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
            self.assertTrue(dlg.load_external_file(vdf_file))
            self.assertTrue(dlg.compat_box.get_visible())
            self.assertEqual(dlg.preview_format_badge.get_text(), "Steam VDF → Linux .conf")
            self.assertTrue(dlg.use_btn.get_sensitive())

            # Declining conversion confirmation must NOT return a draft
            allow_confirm[0] = False
            self.assertFalse(dlg.apply_selected())
            self.assertIsNone(dlg.chosen_conf)
            self.assertEqual(len(confirm_calls), 1)
            self.assertTrue(any("game_action" in item for item in confirm_calls[0][1]))

            # Accepting confirmation returns clean normalized Linux .conf draft with new chord actions
            allow_confirm[0] = True
            self.assertTrue(dlg.apply_selected())
            self.assertIsNotNone(dlg.chosen_conf)
            draft_prof = sharing.parse_conf_text(dlg.chosen_conf)
            self.assertEqual(draft_prof.buttons["a"].format_conf(), "key-32+mouse-left")
            self.assertEqual(draft_prof.axes["right-pad"].target, "mouse")
            self.assertEqual(draft_prof.sets[0].hold_ms, 500)
            self.assertEqual(live.read_text(encoding="utf-8"), "# untouched live config\n")
        finally:
            dlg.destroy()

    def test_dialog_preset_save_and_lossy_windows_export_gate(self) -> None:
        confirm_calls: list[tuple[str, list[str]]] = []
        allow_confirm = [False]

        def fake_confirm(title: str, _summary: str, limits: list[str]) -> bool:
            confirm_calls.append((title, list(limits)))
            return allow_confirm[0]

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
            self.assertTrue(dlg.save_current_as_preset("Synthetic Night Preset"))
            self.assertEqual(len(sharing.list_presets()), 1)

            allow_confirm[0] = False
            self.assertFalse(dlg.save_current_as_preset("Synthetic Night Preset"))
            self.assertEqual(len(confirm_calls), 1)
            self.assertIn("Overwrite", confirm_calls[0][0])

            conf_dest = self.root / "exported.conf"
            self.assertTrue(dlg.export_selected_conf(conf_dest))
            self.assertEqual(sharing.parse_conf_text(conf_dest.read_text(encoding="utf-8")).rumble_scale, 60)

            json_dest = self.root / "exported.json"
            allow_confirm[0] = False
            self.assertFalse(dlg.export_selected_windows_json(json_dest))
            self.assertFalse(json_dest.exists())
            self.assertEqual(len(confirm_calls), 2)
            self.assertTrue(any("25% steps" in item for item in confirm_calls[1][1]))

            allow_confirm[0] = True
            self.assertTrue(dlg.export_selected_windows_json(json_dest))
            self.assertTrue(json_dest.exists())
            exported_doc = json.loads(json_dest.read_text(encoding="utf-8"))
            self.assertEqual(exported_doc["format"], "padrelay-layout-1")
            self.assertEqual(exported_doc["Profile"]["gameRumbleReduction"], 50)
        finally:
            dlg.destroy()

    def test_choose_layout_public_api_cancel_returns_none(self) -> None:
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
        text = sharing.serialize_conf_text(sharing.parse_conf_text(make_synthetic_current_conf()))
        cfg = configparser.ConfigParser(interpolation=None)
        cfg.read_string(text)
        self.assertEqual(cfg["general"]["name"], "Synthetic Arena")
        self.assertEqual(cfg["general"]["rumble_scale"], "75")
        self.assertEqual(cfg["buttons"]["r4"], "key-32+mouse-left,double,120")
        self.assertEqual(cfg["axis.left-trigger"]["soft_threshold"], "20")
        self.assertEqual(cfg["set.aim"]["trigger"], "l5")
        self.assertEqual(cfg["set.aim"]["second"], "r5")
        self.assertEqual(cfg["set.aim"]["hold_ms"], "350")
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
