"""Tests for PadRelay Linux GTK3/Cairo ControllerView (linux/gui/controller.py).

Run headless under Xvfb:
    xvfb-run -a python3 -m unittest linux/tests/test_controller.py -v
"""

from __future__ import annotations

import os
import re
import sys
import tempfile
import unittest
from pathlib import Path

import cairo
import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")

from gi.repository import Gdk, Gtk

REPO_ROOT = Path(__file__).resolve().parents[2]
LINUX_GUI_DIR = REPO_ROOT / "linux" / "gui"
ART_DIR = REPO_ROOT / "standalone" / "art"
CONTROLS_CPP = REPO_ROOT / "linux" / "src" / "controls.cpp"

if str(LINUX_GUI_DIR) not in sys.path:
    sys.path.insert(0, str(LINUX_GUI_DIR))

from controller import ALL_CONTROLLER_SOURCES, ControllerView  # noqa: E402


def _parse_controls_cpp_sources() -> tuple[set[str], set[str]]:
    """Parse exact button and axis source names from linux/src/controls.cpp."""
    text = CONTROLS_CPP.read_text(encoding="utf-8")
    btn_block = re.search(
        r"kButtonSources\s*=\s*\{\{(.*?)\}\};", text, re.DOTALL
    )
    axis_block = re.search(
        r"kAxisSources\s*=\s*\{\{(.*?)\}\};", text, re.DOTALL
    )
    assert btn_block is not None and axis_block is not None
    buttons = set(
        re.findall(r"ButtonSource::\w+\s*,\s*\"([^\"]+)\"", btn_block.group(1))
    )
    axes = set(
        re.findall(r"AxisSource::\w+\s*,\s*\"([^\"]+)\"", axis_block.group(1))
    )
    return buttons, axes


def _pump_events() -> None:
    while Gtk.events_pending():
        Gtk.main_iteration_do(False)


def _render_widget_to_surface(
    widget: Gtk.Widget, width: int, height: int, scale: int = 1
) -> cairo.ImageSurface:
    """Allocate a widget at (width, height) and draw it into a Cairo surface."""
    alloc = Gdk.Rectangle()
    alloc.x = 0
    alloc.y = 0
    alloc.width = width
    alloc.height = height
    widget.size_allocate(alloc)
    surface = cairo.ImageSurface(
        cairo.FORMAT_ARGB32, width * scale, height * scale
    )
    surface.set_device_scale(float(scale), float(scale))
    cr = cairo.Context(surface)
    widget.draw(cr)
    surface.flush()
    return surface


def _count_matching_pixels(
    surface: cairo.ImageSurface,
    target_rgb: tuple[int, int, int],
    tolerance: int = 24,
) -> int:
    """Count pixels in an ARGB32 (BGRA little-endian) surface near target_rgb."""
    data = bytes(surface.get_data())
    tr, tg, tb = target_rgb
    hits = 0
    for i in range(0, len(data), 4):
        b = data[i]
        g = data[i + 1]
        r = data[i + 2]
        if (
            abs(r - tr) <= tolerance
            and abs(g - tg) <= tolerance
            and abs(b - tb) <= tolerance
        ):
            hits += 1
    return hits


def _rects_overlap(
    a: tuple[float, float, float, float],
    b: tuple[float, float, float, float],
    margin: float = 0.0,
) -> bool:
    ax, ay, aw, ah = a
    bx, by, bw, bh = b
    return not (
        ax + aw + margin <= bx
        or bx + bw + margin <= ax
        or ay + ah + margin <= by
        or by + bh + margin <= ay
    )


class TestControllerView(unittest.TestCase):
    def setUp(self) -> None:
        self.picked: list[str] = []
        self.window = Gtk.Window(type=Gtk.WindowType.TOPLEVEL)
        self.window.set_default_size(1200, 680)
        self.view = ControllerView(str(ART_DIR), self.picked.append)
        self.window.add(self.view)
        self.window.show_all()
        _pump_events()

    def tearDown(self) -> None:
        self.window.destroy()
        _pump_events()

    def test_is_gtk_box_and_sources_match_controls_cpp(self) -> None:
        self.assertIsInstance(self.view, Gtk.Box)
        buttons, axes = _parse_controls_cpp_sources()
        valid = buttons | axes
        self.assertTrue(ALL_CONTROLLER_SOURCES.issubset(valid))
        # Ensure all 6 controller-body axis sources are present
        for axis in (
            "left-stick",
            "right-stick",
            "left-trigger",
            "right-trigger",
            "left-pad",
            "right-pad",
        ):
            self.assertIn(axis, ALL_CONTROLLER_SOURCES)
        # Ensure Windows-only grip sensors absent from Linux controls.cpp are not emitted
        self.assertNotIn("lg-touch", ALL_CONTROLLER_SOURCES)
        self.assertNotIn("rg-touch", ALL_CONTROLLER_SOURCES)

    def test_minimum_size_bounds_in_all_modes(self) -> None:
        for mode in ("both", "front", "back"):
            self.view.set_view(mode)
            _pump_events()
            min_req, _nat_req = self.view.get_preferred_size()
            self.assertLessEqual(
                min_req.width, 500, f"{mode}: min width {min_req.width} > 500"
            )
            self.assertLessEqual(
                min_req.height, 310, f"{mode}: min height {min_req.height} > 310"
            )

    def test_set_view_visibility_and_show_all_safety(self) -> None:
        self.assertEqual(self.view.view_mode, "both")
        self.assertTrue(self.view.front_canvas.get_visible())
        self.assertTrue(self.view.back_canvas.get_visible())

        self.view.set_view("front")
        self.window.show_all()  # Must not unhide back_canvas
        _pump_events()
        self.assertEqual(self.view.view_mode, "front")
        self.assertTrue(self.view.front_canvas.get_visible())
        self.assertFalse(self.view.back_canvas.get_visible())

        self.view.set_view("back")
        self.window.show_all()  # Must not unhide front_canvas
        _pump_events()
        self.assertEqual(self.view.view_mode, "back")
        self.assertFalse(self.view.front_canvas.get_visible())
        self.assertTrue(self.view.back_canvas.get_visible())

        self.view.set_view("both")
        _pump_events()
        self.assertTrue(self.view.front_canvas.get_visible())
        self.assertTrue(self.view.back_canvas.get_visible())

        with self.assertRaises(ValueError):
            self.view.set_view("invalid-mode")

    def test_callout_clicks_fire_exact_source_names(self) -> None:
        buttons, axes = _parse_controls_cpp_sources()
        valid = buttons | axes

        for mode, canvases in (
            ("both", (self.view.front_canvas, self.view.back_canvas)),
            ("front", (self.view.front_canvas,)),
            ("back", (self.view.back_canvas,)),
        ):
            self.view.set_view(mode)
            w = 600 if mode == "both" else 1100
            h = 620
            for canvas in canvases:
                _render_widget_to_surface(canvas, w, h)
                for ctrl in canvas._controls:
                    rect = canvas.callout_rect(ctrl.source)
                    self.assertIsNotNone(rect)
                    cx = rect[0] + rect[2] * 0.5
                    cy = rect[1] + rect[3] * 0.5
                    self.assertEqual(canvas.control_at(cx, cy), ctrl.source)

                    # Simulate real GTK button-press event
                    self.picked.clear()
                    ev = Gdk.Event.new(Gdk.EventType.BUTTON_PRESS)
                    ev.button.button = 1
                    ev.button.x = cx
                    ev.button.y = cy
                    canvas._on_button_press(canvas, ev)
                    self.assertEqual(self.picked, [ctrl.source])
                    self.assertIn(ctrl.source, valid)

    def test_photo_direct_clicks_hit_hardware_controls(self) -> None:
        self.view.set_view("both")
        _render_widget_to_surface(self.view.front_canvas, 600, 620)
        _render_widget_to_surface(self.view.back_canvas, 600, 620)

        front_checks = {
            "a": (567, 141),
            "b": (598, 113),
            "x": (535, 110),
            "y": (566, 83),
            "guide": (400, 110),
            "quick": (400, 250),
            "back": (304, 75),
            "start": (496, 75),
            "left-stick": (321, 143),
            "right-stick": (479, 143),
            "left-pad": (296, 250),
            "right-pad": (503, 250),
            "up": (234, 86),
            "down": (233, 138),
            "left": (205, 114),
            "right": (262, 112),
            "lb": (245, 44),
            "rb": (555, 44),
        }
        for expected, (ax, ay) in front_checks.items():
            wx, wy = self.view.front_canvas.art_to_widget(ax, ay)
            self.assertEqual(
                self.view.front_canvas.control_at(wx, wy),
                expected,
                f"Front art ({ax},{ay}) -> ({wx:.1f},{wy:.1f}) missed {expected}",
            )

        rear_checks = {
            "rb": (240, 36),
            "right-trigger": (235, 58),
            "lb": (560, 36),
            "left-trigger": (565, 58),
            "r4": (250, 245),
            "l4": (550, 245),
            "r5": (228, 325),
            "l5": (572, 325),
        }
        for expected, (ax, ay) in rear_checks.items():
            wx, wy = self.view.back_canvas.art_to_widget(ax, ay)
            self.assertEqual(
                self.view.back_canvas.control_at(wx, wy),
                expected,
                f"Rear art ({ax},{ay}) -> ({wx:.1f},{wy:.1f}) missed {expected}",
            )

    def test_responsive_layout_no_callout_overlap_640x380_to_4k(self) -> None:
        sizes = ((640, 380), (960, 560), (1280, 720), (1920, 1080), (3840, 2160))
        for total_w, total_h in sizes:
            # Test 'both' mode (each canvas gets half width)
            self.view.set_view("both")
            pane_w = total_w // 2
            for canvas in (self.view.front_canvas, self.view.back_canvas):
                alloc = Gdk.Rectangle()
                alloc.width, alloc.height = pane_w, total_h
                canvas.size_allocate(alloc)
                rects = [
                    (c.source, canvas.callout_rect(c.source))
                    for c in canvas._controls
                ]
                for i, (name_a, ra) in enumerate(rects):
                    self.assertIsNotNone(ra)
                    self.assertGreaterEqual(ra[0], 0.0, f"{total_w}x{total_h} {name_a} left OOB")
                    self.assertLessEqual(ra[0] + ra[2], pane_w + 1.0, f"{total_w}x{total_h} {name_a} right OOB")
                    self.assertGreaterEqual(ra[1], 0.0, f"{total_w}x{total_h} {name_a} top OOB")
                    self.assertLessEqual(ra[1] + ra[3], total_h + 1.0, f"{total_w}x{total_h} {name_a} bottom OOB")
                    for name_b, rb in rects[i + 1 :]:
                        self.assertFalse(
                            _rects_overlap(ra, rb),
                            f"Both {total_w}x{total_h}: {name_a} {ra} overlaps {name_b} {rb}",
                        )

            # Test 'front' and 'back' single modes (full width)
            for mode, canvas in (
                ("front", self.view.front_canvas),
                ("back", self.view.back_canvas),
            ):
                self.view.set_view(mode)
                alloc = Gdk.Rectangle()
                alloc.width, alloc.height = total_w, total_h
                canvas.size_allocate(alloc)
                rects = [
                    (c.source, canvas.callout_rect(c.source))
                    for c in canvas._controls
                ]
                for i, (name_a, ra) in enumerate(rects):
                    self.assertIsNotNone(ra)
                    for name_b, rb in rects[i + 1 :]:
                        self.assertFalse(
                            _rects_overlap(ra, rb),
                            f"{mode} {total_w}x{total_h}: {name_a} {ra} overlaps {name_b} {rb}",
                        )

    def test_update_state_aliases_rendering_and_hidpi(self) -> None:
        self.view.set_view("both")
        # Include alias keys ('ls', 'lt', 'lpad-touch') to confirm full normalization
        self.view.update_state(
            labels={
                "a": "Xbox A",
                "l4": "Xbox A · Rapid 12 Hz",
                "ls": "Left stick",
                "right-pad": "Right stick",
                "lt": "Xbox LT",
            },
            changed={"l4", "ls"},
            selected="a",
            pressed={"right-pad", "lt"},
        )
        self.assertIn("left-stick", self.view.front_canvas._changed)
        self.assertIn("l4", self.view.back_canvas._changed)
        self.assertEqual(self.view.front_canvas._selected, "a")
        self.assertEqual(self.view.back_canvas._selected, "")
        self.assertIn("right-pad", self.view.front_canvas._pressed)
        self.assertIn("left-trigger", self.view.back_canvas._pressed)

        # Render at 1x and 2x HiDPI and check accent (#ff705f) & live mint (#68e7bc) pixels
        front_1x = _render_widget_to_surface(self.view.front_canvas, 600, 560, scale=1)
        back_2x = _render_widget_to_surface(self.view.back_canvas, 600, 560, scale=2)
        self.assertEqual(back_2x.get_width(), 1200)
        self.assertEqual(back_2x.get_height(), 1120)

        self.assertGreater(
            _count_matching_pixels(front_1x, (0xFF, 0x70, 0x5F)),
            20,
            "Expected accent coral pixels for selected A and remap dot",
        )
        self.assertGreater(
            _count_matching_pixels(front_1x, (0x68, 0xE7, 0xBC)),
            40,
            "Expected live mint highlight pixels for pressed right-pad",
        )
        self.assertGreater(
            _count_matching_pixels(back_2x, (0x68, 0xE7, 0xBC)),
            80,
            "Expected live mint highlight pixels for pressed left-trigger at 2x DPI",
        )

        # Verify empty selected='' clears selection cleanly
        self.view.update_state(labels={}, changed=set(), selected="", pressed=set())
        self.assertEqual(self.view.front_canvas._selected, "")
        self.assertEqual(self.view.back_canvas._selected, "")

        # Verify zoomed single views render cleanly at compact 640x380
        self.view.set_view("front")
        self.view.update_state(
            labels={"a": "Xbox A", "left-stick": "Left stick", "lpad-click": "D-pad"},
            changed={"a"},
            selected="left-stick",
            pressed={"b"},
        )
        single_surf = _render_widget_to_surface(self.view.front_canvas, 640, 380)
        self.assertGreater(
            _count_matching_pixels(single_surf, (0xFF, 0x70, 0x5F)),
            20,
        )

    def test_hover_motion_and_leave_and_missing_art_fallback(self) -> None:
        self.view.set_view("both")
        _render_widget_to_surface(self.view.front_canvas, 600, 560)
        rect = self.view.front_canvas.callout_rect("y")
        self.assertIsNotNone(rect)

        motion = Gdk.Event.new(Gdk.EventType.MOTION_NOTIFY)
        motion.x = rect[0] + rect[2] * 0.5
        motion.y = rect[1] + rect[3] * 0.5
        self.view.front_canvas._on_motion(self.view.front_canvas, motion)
        self.assertEqual(self.view.front_canvas._hovered, "y")

        leave = Gdk.Event.new(Gdk.EventType.LEAVE_NOTIFY)
        self.view.front_canvas._on_leave(self.view.front_canvas, leave)
        self.assertEqual(self.view.front_canvas._hovered, "")

        # Missing art directory should still construct and draw safely without crashing
        with tempfile.TemporaryDirectory() as tmpdir:
            fallback = ControllerView(tmpdir, None)
            surf = _render_widget_to_surface(fallback.front_canvas, 500, 310)
            self.assertEqual(surf.get_width(), 500)


if __name__ == "__main__":
    unittest.main()
