"""Isolated synthetic unit and GTK3 Xvfb tests for profile_model.py and inspector.py.

Run headless under Xvfb without touching user directories or shared build dirs:
    PYTHONDONTWRITEBYTECODE=1 xvfb-run -a python3 -m unittest linux/tests/test_inspector.py -v
"""
from __future__ import annotations

from pathlib import Path
import shutil
import subprocess
import sys
import tempfile
import unittest

import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
from gi.repository import Gdk, Gtk  # noqa: E402

REPO_ROOT = Path(__file__).resolve().parents[2]
LINUX_GUI_DIR = REPO_ROOT / "linux" / "gui"
if str(LINUX_GUI_DIR) not in sys.path:
    sys.path.insert(0, str(LINUX_GUI_DIR))

import inspector  # noqa: E402
from inspector import Inspector  # noqa: E402
import profile_model  # noqa: E402
from profile_model import (  # noqa: E402
    ALL_BUTTON_SOURCES,
    AXIS_SOURCES,
    BUTTON_MODES,
    DISCRETE_BUTTON_SET,
    Draft,
    dump,
    format_binding,
    name,
    output,
    parse,
    parse_binding,
)
from widgets import box, style  # noqa: E402


def _make_synthetic_defaults_conf() -> str:
    """Build a synthetic default .conf matching linux/src/profile.cpp Profile::defaults()."""
    lines = [
        "[general]",
        "name = default",
        "rumble_scale = 100",
        "",
        "[buttons]",
    ]
    direct = {
        "a", "b", "x", "y", "lb", "rb", "ls", "rs",
        "back", "start", "guide", "up", "down", "left", "right",
    }
    for src in ALL_BUTTON_SOURCES:
        if src in direct:
            val = src
        elif any(src.startswith(p) and src[len(p):] in ("up", "down", "left", "right")
                 for p in ("lpad-", "rpad-", "ls-", "rs-")):
            val = src.split("-", 1)[1]
        else:
            val = "none"
        lines.append(f"{src} = {val}")
    lines.append("")

    axes = {
        "left-stick": ("left-stick", 10, 100, "linear", "false", "false", 60, ""),
        "right-stick": ("right-stick", 10, 100, "linear", "false", "false", 60, ""),
        "left-trigger": ("left-trigger", 5, 100, "linear", "false", "false", 65, ""),
        "right-trigger": ("right-trigger", 5, 100, "linear", "false", "false", 65, ""),
        "left-pad": ("off", 20, 100, "linear", "false", "false", 35, ""),
        "right-pad": ("off", 20, 100, "linear", "false", "false", 35, ""),
        "gyro": ("off", 0, 100, "linear", "false", "false", 60, "lt"),
    }
    for ax_name in AXIS_SOURCES:
        target, dz, sens, curve, ix, iy, th, act = axes[ax_name]
        lines.extend([
            f"[axis.{ax_name}]",
            f"target = {target}",
            f"deadzone = {dz}",
            f"sensitivity = {sens}",
            f"curve = {curve}",
            f"invert_x = {ix}",
            f"invert_y = {iy}",
            f"threshold = {th}",
        ])
        if act:
            lines.append(f"activation = {act}")
        lines.append("")
    return "\n".join(lines)


SYNTHETIC_DEFAULTS = _make_synthetic_defaults_conf()


def _pump_gtk() -> None:
    while Gtk.events_pending():
        Gtk.main_iteration_do(False)


def _walk_widgets(root: Gtk.Widget):
    yield root
    if isinstance(root, Gtk.Container):
        for child in root.get_children():
            yield from _walk_widgets(child)


def _find_button(root: Gtk.Widget, label_text: str) -> Gtk.Button | None:
    for w in _walk_widgets(root):
        if isinstance(w, Gtk.Button) and w.get_label() == label_text:
            return w
    return None


def _click_button(root: Gtk.Widget, label_text: str) -> bool:
    btn = _find_button(root, label_text)
    if btn is None:
        return False
    btn.clicked()
    _pump_gtk()
    return True


def _find_combos(root: Gtk.Widget) -> list[Gtk.ComboBoxText]:
    return [w for w in _walk_widgets(root) if isinstance(w, Gtk.ComboBoxText)]


def _find_scales(root: Gtk.Widget) -> list[Gtk.Scale]:
    return [w for w in _walk_widgets(root) if isinstance(w, Gtk.Scale)]


def _find_spins(root: Gtk.Widget) -> list[Gtk.SpinButton]:
    return [w for w in _walk_widgets(root) if isinstance(w, Gtk.SpinButton)]


def _find_entries(root: Gtk.Widget) -> list[Gtk.Entry]:
    return [w for w in _walk_widgets(root) if isinstance(w, Gtk.Entry) and not isinstance(w, Gtk.SpinButton)]


def _all_label_texts(root: Gtk.Widget) -> list[str]:
    return [w.get_text() for w in _walk_widgets(root) if isinstance(w, Gtk.Label)]


class _SyntheticInspectorHost(Gtk.Window, Inspector):
    """Minimal synthetic host matching Editor's Inspector interface without subprocesses or disk IO."""

    def __init__(self, text: str | None = None) -> None:
        super().__init__(type=Gtk.WindowType.TOPLEVEL, title="Synthetic PadRelay Test")
        self.set_default_size(980, 720)
        self.draft = Draft(text or SYNTHETIC_DEFAULTS, SYNTHETIC_DEFAULTS)
        self.selected = ""
        self.testing = False
        self.setting = False
        self.listening = False
        self.simulated: list[str] = []
        self.infos: list[tuple[str, str]] = []
        self.toolbar_count = 0
        self.measure_calls: list[str] = []

        root = box(False, 0)
        self.add(root)
        self.hint = Gtk.Label(label="")
        root.pack_start(self.hint, True, True, 0)

        self.scroll = style(Gtk.ScrolledWindow(), "panel")
        self.scroll.set_policy(Gtk.PolicyType.NEVER, Gtk.PolicyType.AUTOMATIC)
        self.scroll.set_size_request(328, -1)
        self.side = box(True, 12, 18, "panel")
        self.scroll.add(self.side)
        root.pack_start(self.scroll, False, False, 0)

        self.show_all()
        self.done()
        _pump_gtk()

    def info(self, title: str, text: str) -> None:
        self.infos.append((title, text))

    def changed(self) -> None:
        self.draft.record()
        self.refresh()

    def refresh(self) -> None:
        self.labels, self.marked = self.draft.labels()

    def toolbar(self) -> None:
        self.toolbar_count += 1

    def select_layer(self, layer: str) -> None:
        self.draft.layer = layer
        self.done()
        self.toolbar()

    def simulate(self, key: str) -> None:
        self.simulated.append(key)

    def test(self, enabled: bool) -> None:
        self.testing = enabled

    def measure(self, key: str, _scale) -> None:
        self.measure_calls.append(key)


class TestProfileModelAndProtocol(unittest.TestCase):
    def test_binding_protocol_all_modes_dual_actions_and_outputs(self) -> None:
        # Exact Core agent integration contract example
        spec = parse_binding("key-32+mouse-left,double,120")
        self.assertEqual(spec.output, "key-32")
        self.assertEqual(spec.also, "mouse-left")
        self.assertEqual(spec.mode, "double")
        self.assertEqual(spec.delay, 120)
        self.assertEqual(spec.to_conf(), "key-32+mouse-left,double,120")

        # All 10 modes round-trip
        cases = {
            "a": ("a", "", "held", 10, 250),
            "b,toggle": ("b", "", "toggle", 10, 250),
            "x,rapid,18": ("x", "", "rapid", 18, 250),
            "y,rapid-toggle,22": ("y", "", "rapid-toggle", 22, 250),
            "mouse-right,tap,180": ("mouse-right", "", "tap", 10, 180),
            "key-65,long,650": ("key-65", "", "long", 10, 650),
            "wheel-up+key-160,double,90": ("wheel-up", "key-160", "double", 10, 90),
            "lb,press": ("lb", "", "press", 10, 250),
            "rb,release": ("rb", "", "release", 10, 250),
            "ls+rs,press-release": ("ls", "rs", "press-release", 10, 250),
            "open-editor": ("open-editor", "", "held", 10, 250),
            "none": ("none", "", "held", 10, 250),
        }
        for raw, (out_id, also_id, mode, rate, delay) in cases.items():
            b = parse_binding(raw)
            self.assertEqual((b.output, b.also, b.mode, b.rate, b.delay), (out_id, also_id, mode, rate, delay))
            self.assertEqual(b.to_conf(), raw)

        # Aliases and open-editor invariants
        self.assertEqual(parse_binding("a,rapid-held,14").to_conf(), "a,rapid,14")
        self.assertEqual(parse_binding("open-editor+a,rapid,20").to_conf(), "open-editor")
        self.assertEqual(parse_binding("a+open-editor,toggle").to_conf(), "a,toggle")
        self.assertEqual(parse_binding("a+a,held").to_conf(), "a")
        self.assertEqual(format_binding("key-96", "tap", delay=40), "key-96,tap,50")
        self.assertEqual(format_binding("key-96", "long", delay=5000), "key-96,long,3000")
        self.assertEqual(output("key-32"), "Keyboard Space")
        self.assertEqual(output("mouse-left"), "Mouse left button")
        self.assertEqual(output("open-editor"), "Open PadRelay editor")

    def test_return_keys_active_open_editor_incl_base(self) -> None:
        d = Draft(SYNTHETIC_DEFAULTS, SYNTHETIC_DEFAULTS)
        self.assertEqual(d.return_keys(), set())

        # Base discrete open-editor binding
        d.assign("guide", "open-editor")
        self.assertEqual(d.return_keys(), {"guide"})

        # Synthetic sources (triggers, touches, directions) never dismiss the editor
        for synth in ("lt", "rt", "lt-soft", "rt-soft", "lpad-touch", "ls-touch", "lg-touch", "lpad-up", "ls-up"):
            d.assign(synth, "open-editor")
        self.assertEqual(d.return_keys(), {"guide"})

        # Action set overrides guide -> back and adds r4 -> open-editor.
        # Even while editing the set (or base), BOTH base 'guide' and set 'r4' are active!
        d.data["set.aim"] = {"trigger": "l5", "toggle": "false", "guide": "back", "r4": "open-editor"}
        d.layer = "aim"
        self.assertEqual(d.value("guide"), "back")
        self.assertEqual(d.return_keys(), {"guide", "r4"})
        d.layer = ""
        self.assertEqual(d.return_keys(), {"guide", "r4"})

        # Immediate 0ms single-button set shortcut on 'guide' consumes 'guide'
        d.data["set.menu"] = {"trigger": "guide", "toggle": "false"}
        self.assertEqual(d.return_keys(), {"r4"})

        # Adding a hold delay (250 ms) makes 'guide' unconsumed (short tap fires open-editor!)
        d.data["set.menu"]["hold_ms"] = "250"
        self.assertEqual(d.return_keys(), {"guide", "r4"})

        # Two-button immediate chord (guide + back) also leaves single 'guide' press active
        d.data["set.menu"] = {"trigger": "guide", "second": "back", "toggle": "true"}
        self.assertEqual(d.return_keys(), {"guide", "r4"})

        # Immediate single-button switch on 'guide' superseded by overlapping delayed chord (guide + start, 300ms)
        d.data["set.instant"] = {"trigger": "guide", "toggle": "false"}
        self.assertEqual(d.return_keys(), {"r4"})
        d.data["set.chord"] = {"trigger": "guide", "second": "start", "toggle": "false", "hold_ms": "300"}
        self.assertEqual(d.return_keys(), {"guide", "r4"})

    def test_all_48_sources_and_labels(self) -> None:
        d = Draft(SYNTHETIC_DEFAULTS, SYNTHETIC_DEFAULTS)
        self.assertEqual(len(ALL_BUTTON_SOURCES), 48)
        self.assertEqual(len(DISCRETE_BUTTON_SET), 22)

        d.assign("lt-soft", "lb")
        d.assign("lt", "key-32,rapid,15")
        d.assign("ls-touch", "mouse-middle")
        d.assign("lg-touch", "key-160")
        labels, changed = d.labels()
        self.assertIn("left-trigger", changed)
        self.assertIn("lt-soft", changed)
        self.assertIn("left-stick", changed)
        self.assertIn("Soft LB", labels["left-trigger"])
        self.assertIn("Full Space", labels["left-trigger"])

        # Dormant stick direction isn't marked changed until stick target is d-pad
        d.assign("ls-up", "key-87")
        _, changed_off = d.labels()
        self.assertNotIn("ls-up", changed_off)
        d.assign("left-stick", dict(d.value("left-stick"), target="d-pad"))
        _, changed_dpad = d.labels()
        self.assertIn("ls-up", changed_dpad)


class TestGtkInspector(unittest.TestCase):
    @classmethod
    def setUpClass(cls) -> None:
        theme_path = LINUX_GUI_DIR / "theme.css"
        screen = Gdk.Screen.get_default()
        if theme_path.is_file() and screen is not None:
            provider = Gtk.CssProvider()
            provider.load_from_path(str(theme_path))
            Gtk.StyleContext.add_provider_for_screen(
                screen, provider, Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION
            )

    def setUp(self) -> None:
        self.host = _SyntheticInspectorHost()

    def tearDown(self) -> None:
        self.host.destroy()
        _pump_gtk()

    def _assert_sidebar_fits_328(self, context: str) -> None:
        min_w, _nat_w = self.host.side.get_preferred_width()
        self.assertLessEqual(min_w, 328, f"{context}: sidebar min width {min_w}px exceeds 328px")

    def test_browse_families_without_dirtying_and_assign_all_output_types(self) -> None:
        for src in ("b", "l4", "rt"):
            self.host.pick(src)
            for fam in ("Keyboard", "Mouse", "PadRelay", "Xbox"):
                self.assertTrue(_click_button(self.host.side, fam))
                self.assertFalse(self.host.draft.dirty, f"Browsing {fam} on {src} dirtied draft")
                self._assert_sidebar_fits_328(f"{src}-{fam}")

        # Xbox tile assignment (matches test_desktop.py click(w.side, "A"))
        self.host.pick("l4")
        self.assertTrue(_click_button(self.host.side, "A"))
        self.assertEqual(self.host.draft.value("l4"), "a")
        self.assertTrue(self.host.draft.dirty)

        # Mouse tile assignment
        self.assertTrue(_click_button(self.host.side, "Mouse"))
        self.assertTrue(_click_button(self.host.side, "Left click"))
        self.assertEqual(self.host.draft.value("l4"), "mouse-left")

        # Keyboard combo assignment + placeholder preservation
        self.assertTrue(_click_button(self.host.side, "Keyboard"))
        key_combo = _find_combos(self.host.side)[0]
        key_combo.set_active_id("key-32")
        _pump_gtk()
        self.assertEqual(self.host.draft.value("l4"), "key-32")
        # Selecting placeholder "" must preserve key-32
        key_combo = _find_combos(self.host.side)[0]
        key_combo.set_active_id("")
        _pump_gtk()
        self.assertEqual(self.host.draft.value("l4"), "key-32")

        # Live key capture via Gdk.EventKey (Escape cancels, key assigns)
        self.assertTrue(_click_button(self.host.side, "Press a key…"))
        cap_btn = self.host._capture_btn
        self.assertEqual(cap_btn.get_label(), "Press key · Esc cancels")

        esc_ev = Gdk.Event.new(Gdk.EventType.KEY_PRESS)
        esc_ev.key.keyval = Gdk.KEY_Escape
        cap_btn.emit("key-press-event", esc_ev)
        _pump_gtk()
        self.assertEqual(self.host.draft.value("l4"), "key-32")
        self.assertEqual(cap_btn.get_label(), "Press a key…")

        self.assertTrue(_click_button(self.host.side, "Press a key…"))
        shift_ev = Gdk.Event.new(Gdk.EventType.KEY_PRESS)
        shift_ev.key.keyval = Gdk.KEY_Shift_L
        self.host._capture_btn.emit("key-press-event", shift_ev)
        _pump_gtk()
        self.assertEqual(self.host.draft.value("l4"), "key-160")

        # Reset returns draft to clean state
        self.assertTrue(_click_button(self.host.side, "Reset mapping"))
        self.assertEqual(self.host.draft.value("l4"), "none")
        self.assertFalse(self.host.draft.dirty)

    def test_dual_actions_all_ten_modes_and_open_editor_exclusivity(self) -> None:
        self.host.pick("r4")
        self.assertTrue(_click_button(self.host.side, "Keyboard"))
        _find_combos(self.host.side)[0].set_active_id("key-32")
        _pump_gtk()

        # Combos in Keyboard view with assigned key: [key_combo, also_combo, mode_combo]
        combos = _find_combos(self.host.side)
        self.assertEqual(len(combos), 3)
        also_combo, mode_combo = combos[1], combos[2]

        # Ensure open-editor is excluded from Also press
        self.assertFalse(also_combo.set_active_id("open-editor"))
        self.assertTrue(also_combo.set_active_id("mouse-left"))
        _pump_gtk()
        self.assertEqual(self.host.draft.value("r4"), "key-32+mouse-left")

        # Exercise all 10 modes
        for mode_id in BUTTON_MODES:
            combos = _find_combos(self.host.side)
            combos[-1].set_active_id(mode_id)
            _pump_gtk()
            self.assertEqual(parse_binding(self.host.draft.value("r4")).mode, mode_id)
            self._assert_sidebar_fits_328(f"mode-{mode_id}")

        # Set Double press with 120 ms interval -> exact contract string
        _find_combos(self.host.side)[-1].set_active_id("double")
        _pump_gtk()
        spins = _find_spins(self.host.side)
        self.assertEqual(len(spins), 1)
        spins[0].set_value(120)
        _pump_gtk()
        self.assertEqual(self.host.draft.value("r4"), "key-32+mouse-left,double,120")

        # Assigning open-editor resets mode to held, clears also, and hides behavior/also widgets
        self.assertTrue(_click_button(self.host.side, "PadRelay"))
        self.assertTrue(_click_button(self.host.side, "Open PadRelay editor"))
        self.assertEqual(self.host.draft.value("r4"), "open-editor")
        self.assertEqual(self.host.draft.return_keys(), {"r4"})
        self.assertEqual(_find_combos(self.host.side), [])
        self.assertEqual(_find_spins(self.host.side), [])
        texts = "\n".join(_all_label_texts(self.host.side))
        self.assertIn("Press again to return to your game", texts)

        # Synthetic trigger open-editor shows non-return caption and stays out of return_keys
        self.host.pick("lt-soft")
        self.assertTrue(_click_button(self.host.side, "PadRelay"))
        self.assertTrue(_click_button(self.host.side, "Open PadRelay editor"))
        self.assertEqual(self.host.draft.value("lt-soft"), "open-editor")
        self.assertEqual(self.host.draft.return_keys(), {"r4"})
        lt_texts = "\n".join(_all_label_texts(self.host.side))
        self.assertIn("Opens or restores the PadRelay editor.", lt_texts)

    def test_analog_mouse_and_dual_stage_triggers(self) -> None:
        # Analog mouse on sticks, trackpads, and gyro
        for axis_key in ("left-stick", "right-stick", "left-pad", "right-pad", "gyro"):
            self.host.pick(axis_key)
            target_combo = _find_combos(self.host.side)[0]
            self.assertTrue(target_combo.set_active_id("mouse"), f"mouse missing on {axis_key}")
            _pump_gtk()
            self.assertEqual(self.host.draft.value(axis_key)["target"], "mouse")
            scales = _find_scales(self.host.side)
            scales[0].set_value(80)  # deadzone up to 95
            scales[1].set_value(15)  # sensitivity down to 1
            _pump_gtk()
            self.assertEqual(self.host.draft.value(axis_key)["deadzone"], "80")
            self.assertEqual(self.host.draft.value(axis_key)["sensitivity"], "15")
            self._assert_sidebar_fits_328(f"axis-{axis_key}-mouse")

        # Triggers do NOT allow mouse, and enforce soft_threshold < threshold
        self.host.pick("left-trigger")
        trig_combo = _find_combos(self.host.side)[0]
        self.assertFalse(trig_combo.set_active_id("mouse"))
        # Scales on left-trigger: [deadzone, sensitivity, soft_pull, full_pull]
        scales = _find_scales(self.host.side)
        self.assertEqual(len(scales), 4)
        soft_scale, full_scale = scales[2], scales[3]
        full_scale.set_value(50)
        soft_scale.set_value(60)  # Pushing soft above full bumps full to 61
        _pump_gtk()
        cfg = self.host.draft.value("left-trigger")
        self.assertLess(int(cfg["soft_threshold"]), int(cfg["threshold"]))
        self.assertEqual((cfg["soft_threshold"], cfg["threshold"]), ("60", "61"))

        full_scale.set_value(30)  # Lowering full below soft lowers soft to 29
        _pump_gtk()
        cfg = self.host.draft.value("left-trigger")
        self.assertEqual((cfg["soft_threshold"], cfg["threshold"]), ("29", "30"))

        # Navigate via subtabs to Soft pull and Full pull on right-trigger
        self.host.pick("right-trigger")
        self.assertTrue(_click_button(self.host.side, "Full pull"))
        self.assertEqual(self.host.selected, "rt")
        # Assigning unrelated Xbox X turns off default analog travel
        self.assertTrue(_click_button(self.host.side, "X"))
        self.assertEqual(self.host.draft.value("rt"), "x")
        self.assertEqual(self.host.draft.value("right-trigger")["target"], "off")

        # One-click mix toggle restores analog travel alongside digital stage
        self.assertTrue(_click_button(self.host.side, "Analog off  ·  Turn on"))
        self.assertEqual(self.host.draft.value("right-trigger")["target"], "right-trigger")

        # Soft pull stage assignment
        self.assertTrue(_click_button(self.host.side, "Soft pull"))
        self.assertEqual(self.host.selected, "rt-soft")
        self.assertTrue(_click_button(self.host.side, "RB"))
        self.assertEqual(self.host.draft.value("rt-soft"), "rb")

        # Resetting both stages restores clean trigger state
        self.host.change("rt", "none")
        self.host.change("rt-soft", None)
        self.host.change("rt", None)
        self.assertEqual(self.host.draft.value("right-trigger")["target"], "right-trigger")

    def test_two_button_chord_and_delayed_set_shortcuts(self) -> None:
        # 1. Immediate single-button set reserves button in base
        self.host.set_editor()
        self.host.pick("back")
        self._assert_sidebar_fits_328("new-set-editor")
        self.assertTrue(_click_button(self.host.side, "Edit buttons"))
        self.assertEqual(self.host.draft.layer, "custom")
        self.assertEqual(self.host.draft.data["set.custom"]["trigger"], "back")
        self.assertNotIn("second", self.host.draft.data["set.custom"])
        self.assertNotIn("hold_ms", self.host.draft.data["set.custom"])

        # Inspecting reserved button in Base hides action tiles and shows hold-delay hint
        self.host.select_layer("")
        self.host.pick("back")
        self.assertIsNone(_find_button(self.host.side, "Xbox"))
        self.assertIn("add a hold delay", "\n".join(_all_label_texts(self.host.side)).lower())

        # Edit shortcut to add 300 ms delay -> 'back' is now unreserved for tap actions!
        self.assertTrue(_click_button(self.host.side, "Edit switch shortcut"))
        _find_spins(self.host.side)[0].set_value(300)
        _pump_gtk()
        self.assertTrue(_click_button(self.host.side, "Edit buttons"))
        self.assertEqual(self.host.draft.data["set.custom"]["hold_ms"], "300")
        self.host.select_layer("")
        self.host.pick("back")
        self.assertIsNotNone(_find_button(self.host.side, "Xbox"))
        self.assertTrue(_click_button(self.host.side, "PadRelay"))
        self.assertTrue(_click_button(self.host.side, "Open PadRelay editor"))
        self.assertIn("back", self.host.draft.return_keys())

        # 2. Two-button chord set picked interactively + duplicate chord rejection
        self.host.set_editor()
        entries = _find_entries(self.host.side)
        self.assertEqual(entries[0].get_text(), "Custom 2")
        entries[0].set_text("Chord Set")
        self.host.pick("l4")  # Slot 0 -> First button
        self.assertTrue(_click_button(self.host.side, "Second (chord)"))
        self.host.pick("r4")  # Slot 1 -> Second button
        # Toggle on / off
        _find_combos(self.host.side)[2].set_active_id("true")
        _pump_gtk()
        self.assertTrue(_click_button(self.host.side, "Edit buttons"))
        self.assertEqual(self.host.draft.layer, "chord set")
        self.assertEqual(
            self.host.draft.data["set.chord set"],
            {"trigger": "l4", "second": "r4", "toggle": "true"},
        )

        # Reversed duplicate chord (r4 + l4) or reserved name "Base" must be rejected
        self.host.infos.clear()
        self.host.set_editor()
        _find_entries(self.host.side)[0].set_text("Base")
        self.host.pick("a")
        self.assertTrue(_click_button(self.host.side, "Edit buttons"))
        self.assertEqual(len(self.host.infos), 1)

        self.host.infos.clear()
        _find_entries(self.host.side)[0].set_text("Dup Chord")
        self.host.pick("r4")
        self.assertTrue(_click_button(self.host.side, "Second (chord)"))
        self.host.pick("l4")
        self.assertTrue(_click_button(self.host.side, "Edit buttons"))
        self.assertEqual(len(self.host.infos), 1)
        self.assertNotIn("set.dup chord", self.host.draft.data)

        # Serialized dump parses cleanly back into Draft
        dumped = dump(self.host.draft.data)
        reloaded = Draft(dumped, SYNTHETIC_DEFAULTS)
        self.assertEqual(reloaded.set_info("chord set")["second"], "r4")
        self.assertEqual(reloaded.set_info("custom")["hold_ms"], 300)
        self.assertIn("back", reloaded.return_keys())

    @unittest.skipUnless(shutil.which("g++"), "g++ not installed")
    def test_cpp_core_profile_roundtrip_isolated(self) -> None:
        controls_cpp = REPO_ROOT / "linux" / "src" / "controls.cpp"
        profile_cpp = REPO_ROOT / "linux" / "src" / "profile.cpp"
        with tempfile.TemporaryDirectory(prefix="padrelay-cpp-verify-") as tmp:
            tmp_path = Path(tmp)
            harness = tmp_path / "harness.cpp"
            binary = tmp_path / "harness"
            harness.write_text(
                '#include "profile.hpp"\n'
                "#include <iostream>\n"
                "#include <sstream>\n"
                "int main() {\n"
                "  std::ostringstream ss;\n"
                "  ss << std::cin.rdbuf();\n"
                "  auto r = padrelay::parse_profile_text(ss.str());\n"
                "  if (!r.ok) { std::cerr << r.error << '\\n'; return 1; }\n"
                "  std::cout << padrelay::serialize_profile_text(r.profile);\n"
                "  return 0;\n"
                "}\n",
                encoding="utf-8",
            )
            subprocess.run(
                [
                    "g++", "-std=c++20",
                    f"-I{REPO_ROOT / 'linux' / 'src'}",
                    str(harness), str(controls_cpp), str(profile_cpp),
                    "-o", str(binary),
                ],
                check=True,
                capture_output=True,
                text=True,
            )

            cpp_defaults = subprocess.check_output([str(binary)], input="", text=True)
            d = Draft(cpp_defaults, cpp_defaults)
            d.assign("r4", "key-32+mouse-left,double,120")
            d.assign("l4", "wheel-up,rapid-toggle,19")
            d.assign("guide", "open-editor")
            d.assign("lt-soft", "mouse-right,tap,180")
            d.assign("lt", "key-160,long,450")
            d.assign("ls-touch", "a,press")
            d.assign("lg-touch", "b,release")
            d.assign("rg-touch", "x,press-release")
            d.assign("left-stick", dict(d.value("left-stick"), target="mouse", deadzone="75", sensitivity="12"))
            d.assign("right-pad", dict(d.value("right-pad"), target="mouse", deadzone="18", sensitivity="140"))
            d.assign("gyro", dict(d.value("gyro"), target="mouse", activation="rs-touch"))
            d.assign("left-trigger", dict(d.value("left-trigger"), soft_threshold="22", threshold="78"))
            d.data["set.chord"] = {
                "trigger": "l5",
                "second": "r5",
                "toggle": "true",
                "hold_ms": "350",
                "a": "key-13+y,toggle",
                "quick": "open-editor",
            }

            roundtripped = subprocess.check_output([str(binary)], input=dump(d.data), text=True)
            d2 = Draft(roundtripped, cpp_defaults)
            self.assertEqual(d2.value("r4"), "key-32+mouse-left,double,120")
            self.assertEqual(d2.value("l4"), "wheel-up,rapid-toggle,19")
            self.assertEqual(d2.value("lt-soft"), "mouse-right,tap,180")
            self.assertEqual(d2.value("lt"), "key-160,long,450")
            self.assertEqual(d2.value("ls-touch"), "a,press")
            self.assertEqual(d2.value("lg-touch"), "b,release")
            self.assertEqual(d2.value("rg-touch"), "x,press-release")
            self.assertEqual(d2.value("left-stick")["target"], "mouse")
            self.assertEqual(d2.value("left-stick")["deadzone"], "75")
            self.assertEqual(d2.value("left-stick")["sensitivity"], "12")
            self.assertEqual(d2.value("gyro")["activation"], "rs-touch")
            self.assertEqual(d2.value("left-trigger")["soft_threshold"], "22")
            self.assertEqual(d2.value("left-trigger")["threshold"], "78")
            self.assertEqual(d2.set_info("chord"), {"trigger": "l5", "second": "r5", "toggle": True, "hold_ms": 350})
            self.assertEqual(d2.return_keys(), {"guide", "quick"})


if __name__ == "__main__":
    unittest.main()
