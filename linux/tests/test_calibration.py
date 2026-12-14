"""Tests for PadRelay Linux per-player Calibration & Diagnostics GUI (linux/gui/calibration.py).

Run headless under Xvfb:
    PYTHONDONTWRITEBYTECODE=1 xvfb-run -a python3 -B -m unittest linux/tests/test_calibration.py -v
"""

from __future__ import annotations

import math
import os
from pathlib import Path
import sys
import tempfile
import unittest

import cairo
import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")

from gi.repository import Gdk, GLib, Gtk

REPO_ROOT = Path(__file__).resolve().parents[2]
LINUX_GUI_DIR = REPO_ROOT / "linux" / "gui"
if str(LINUX_GUI_DIR) not in sys.path:
    sys.path.insert(0, str(LINUX_GUI_DIR))

import calibration  # noqa: E402


def _pump_events() -> None:
    while Gtk.events_pending():
        Gtk.main_iteration_do(False)


def _render_widget(widget: Gtk.Widget, width: int = 620, height: int = 210, scale: int = 1) -> cairo.ImageSurface:
    _pump_events()
    widget.get_preferred_size()
    alloc = Gdk.Rectangle()
    alloc.x = 0
    alloc.y = 0
    alloc.width = width
    alloc.height = height
    widget.size_allocate(alloc)
    surface = cairo.ImageSurface(cairo.FORMAT_ARGB32, width * scale, height * scale)
    surface.set_device_scale(float(scale), float(scale))
    cr = cairo.Context(surface)
    widget.draw(cr)
    surface.flush()
    return surface


def _count_rgb_pixels(
    surface: cairo.ImageSurface,
    target_rgb: tuple[int, int, int],
    tolerance: int = 24,
) -> int:
    data = bytes(surface.get_data())
    tr, tg, tb = target_rgb
    hits = 0
    for i in range(0, len(data), 4):
        b, g, r = data[i], data[i + 1], data[i + 2]
        if abs(r - tr) <= tolerance and abs(g - tg) <= tolerance and abs(b - tb) <= tolerance:
            hits += 1
    return hits


class TestCalibrationModelAndFileSafety(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.config_dir = Path(self._tmp.name) / "padrelay"

    def tearDown(self) -> None:
        self._tmp.cleanup()

    def test_validation_bounds_and_math(self) -> None:
        ident = calibration.PlayerCalibration()
        self.assertTrue(ident.is_identity())
        ident.validate()

        valid = calibration.PlayerCalibration(
            left_stick=calibration.StickOffset(0.08, -0.05),
            right_stick=calibration.StickOffset(-0.02, 0.03),
            left_trigger=calibration.TriggerRange(6, 88),
            right_trigger=calibration.TriggerRange(0, 100),
            gyro=calibration.GyroBias(0.06, -0.09, 0.02),
        )
        self.assertFalse(valid.is_identity())
        valid.validate()

        bad_cases = [
            calibration.PlayerCalibration(left_stick=calibration.StickOffset(0.36, 0.0)),
            calibration.PlayerCalibration(left_stick=calibration.StickOffset(0.0, -0.36)),
            calibration.PlayerCalibration(right_stick=calibration.StickOffset(math.nan, 0.0)),
            calibration.PlayerCalibration(right_stick=calibration.StickOffset(0.0, math.inf)),
            calibration.PlayerCalibration(left_trigger=calibration.TriggerRange(-1, 100)),
            calibration.PlayerCalibration(left_trigger=calibration.TriggerRange(51, 100)),
            calibration.PlayerCalibration(left_trigger=calibration.TriggerRange(0, 19)),
            calibration.PlayerCalibration(left_trigger=calibration.TriggerRange(0, 101)),
            calibration.PlayerCalibration(left_trigger=calibration.TriggerRange(25, 25)),
            calibration.PlayerCalibration(gyro=calibration.GyroBias(2.01, 0.0, 0.0)),
            calibration.PlayerCalibration(gyro=calibration.GyroBias(0.0, -math.inf, 0.0)),
        ]
        for idx, bad in enumerate(bad_cases):
            with self.assertRaises(calibration.CalibrationError, msg=f"accepted bad case {idx}: {bad}"):
                bad.validate()

        # Stick rescaling: resting drift maps to 0, full extremes reach -32768 / +32767
        self.assertLessEqual(abs(calibration.recalibrate_stick_i16(2621, 0.08)), 2)
        self.assertEqual(calibration.recalibrate_stick_i16(32767, 0.08), 32767)
        self.assertEqual(calibration.recalibrate_stick_i16(-32768, 0.08), -32768)

        # Trigger range remap
        tr = calibration.TriggerRange(6, 88)
        self.assertEqual(calibration.calibrate_trigger_i16(1640, tr), 0)
        self.assertEqual(calibration.calibrate_trigger_i16(29160, tr), 32767)

        # Gyro bias subtraction
        gx, gy, gz = valid.apply_gyro((0.06, -0.09, 0.02))
        self.assertAlmostEqual(gx, 0.0, places=6)
        self.assertAlmostEqual(gy, 0.0, places=6)
        self.assertAlmostEqual(gz, 0.0, places=6)

    def test_per_player_save_load_and_filesystem_guards(self) -> None:
        # Missing files return identity without creating files
        for p in range(1, 5):
            self.assertTrue(calibration.load_calibration(self.config_dir, p).is_identity())

        # Invalid player slots rejected
        for bad_player in (0, -1, 5, True, "1"):  # type: ignore[arg-type]
            with self.assertRaises(calibration.CalibrationError):
                calibration.calibration_path(self.config_dir, bad_player)  # type: ignore[arg-type]

        # Save distinct calibration1.txt..calibration4.txt and verify roundtrip
        for p in range(1, 5):
            cal = calibration.PlayerCalibration(
                left_stick=calibration.StickOffset(round(0.03 * p, 4), round(-0.02 * p, 4)),
                left_trigger=calibration.TriggerRange(p * 4, 100 - p * 3),
                gyro=calibration.GyroBias(round(0.02 * p, 4), round(-0.04 * p, 4), 0.01),
            )
            written = calibration.save_calibration(self.config_dir, p, cal)
            self.assertEqual(written, self.config_dir / f"calibration{p}.txt")
            loaded = calibration.load_calibration(self.config_dir, p)
            self.assertEqual(loaded, cal)

        # Malformed text cases rejected
        for bad_text in (
            "left_x = 0.80\n",
            "left_trigger_min = 45\nleft_trigger_max = 30\n",
            "gyro_z = 9.0\n",
            "unknown_field = 1\n",
            "[bad_section]\nleft_x = 0.1\n",
            "broken_line\n",
            "left_x = 0.1\n\x00",
        ):
            with self.assertRaises(calibration.CalibrationError):
                calibration.parse_calibration_text(bad_text)

        # Refuse symlink read & overwrite
        real_file = Path(self._tmp.name) / "outside.txt"
        real_file.write_text("left_x = 0.1\n", encoding="utf-8")
        sym_path = self.config_dir / "calibration1.txt"
        sym_path.unlink()
        os.symlink(real_file, sym_path)
        with self.assertRaises(calibration.CalibrationError):
            calibration.load_calibration(self.config_dir, 1)
        with self.assertRaises(calibration.CalibrationError):
            calibration.save_calibration(self.config_dir, 1, calibration.PlayerCalibration())
        sym_path.unlink()

        # Refuse FIFO read
        fifo_path = self.config_dir / "calibration2.txt"
        fifo_path.unlink()
        os.mkfifo(fifo_path)
        with self.assertRaises(calibration.CalibrationError):
            calibration.load_calibration(self.config_dir, 2)
        fifo_path.unlink()

        # Refuse oversized file
        big_path = self.config_dir / "calibration3.txt"
        with open(big_path, "wb") as stream:
            stream.truncate(calibration.MAX_CALIBRATION_BYTES + 10)
        with self.assertRaises(calibration.CalibrationError):
            calibration.load_calibration(self.config_dir, 3)


class TestSamplersAndInputTimingDiagnostics(unittest.TestCase):
    def test_stick_drift_trigger_range_and_gyro_bias_samplers(self) -> None:
        # 1. Stick drift sampler
        s = calibration.StickDriftSampler()
        s.start(now_s=10.0, window_s=1.0)
        offsets = [(2620, -1640), (2880, -1420), (2400, -1820), (2700, -1580), (2550, -1720)]
        for i in range(25):
            lx, ly = offsets[i % len(offsets)]
            s.add((lx, ly, (i % 3 - 1) * 60, ((i + 1) % 3 - 1) * 50))
        self.assertFalse(s.done(10.5))
        self.assertTrue(s.done(11.0))
        l_res, r_res = s.finish()
        self.assertFalse(l_res.moved)
        self.assertFalse(r_res.moved)
        self.assertAlmostEqual(l_res.center.x, 0.08, delta=0.01)
        self.assertAlmostEqual(l_res.center.y, -0.05, delta=0.01)
        self.assertGreaterEqual(l_res.recommended_deadzone, 3)
        self.assertLess(l_res.recommended_deadzone, l_res.deadzone_without_bias)
        self.assertTrue(r_res.center.is_zero())

        # Motion rejection when stick is held away from center
        s.start(now_s=20.0, window_s=0.5)
        for _ in range(10):
            s.add((22000, 0, 0, 0))
        moved_l, moved_r = s.finish()
        self.assertTrue(moved_l.moved)
        self.assertFalse(moved_r.moved)

        # 2. Trigger range calibrator
        tc = calibration.TriggerRangeCalibrator()
        tc.start(now_s=0.0)
        for _ in range(5):
            tc.add((1640, 0))
        for v in (12000, 22000, 29160, 25000, 1640):
            tc.add((v, 0))
        lt_res, rt_res = tc.finish()
        self.assertTrue(lt_res.calibrated)
        self.assertFalse(rt_res.calibrated)
        self.assertEqual(lt_res.cal, calibration.TriggerRange(6, 88))

        # 3. Gyro bias sampler
        gs = calibration.GyroBiasSampler()
        gs.start(now_s=0.0, window_s=1.0)
        for i in range(30):
            j = (i % 3 - 1) * 0.004
            gs.add_sample(0.06 + j, -0.09 - j, 0.02 + j)
        g_res = gs.finish()
        self.assertFalse(g_res.moved)
        self.assertFalse(g_res.insufficient)
        self.assertAlmostEqual(g_res.bias.x, 0.06, delta=0.002)
        self.assertAlmostEqual(g_res.bias.y, -0.09, delta=0.002)
        self.assertAlmostEqual(g_res.bias.z, 0.02, delta=0.002)

        # Motion rejection on rotating controller
        gs.start(now_s=0.0, window_s=1.0)
        for i in range(20):
            gs.add_sample(i * 0.05, 0.0, 0.0)
        self.assertTrue(gs.finish().moved)

        # Insufficient samples rejection
        gs.start(now_s=0.0, window_s=1.0)
        gs.add_sample(0.0, 0.0, 0.0)
        self.assertTrue(gs.finish().insufficient)

    def test_input_timing_tracker_rate_latency_and_adaptive_gaps(self) -> None:
        tr = calibration.InputTimingTracker()
        now = 100.0
        for _ in range(40):
            now += 0.004
            tr.add_sample(interval_us=4000.0, mapping_us=12.5, now_s=now)

        snap = tr.snapshot(now + 0.002)
        self.assertEqual(snap.total_reports, 40)
        self.assertEqual(snap.total_gaps, 0)
        self.assertTrue(snap.streaming)
        self.assertAlmostEqual(snap.rate_hz, 250.0, delta=2.0)
        self.assertAlmostEqual(snap.avg_interval_us, 4000.0, places=2)
        self.assertAlmostEqual(snap.avg_mapping_us, 12.5, places=2)

        # Inject 2 stalls (35 ms and 42 ms)
        now += 0.035
        tr.add_sample(interval_us=35_000.0, mapping_us=28.0, now_s=now)
        now += 0.042
        tr.add_sample(interval_us=42_000.0, mapping_us=15.0, now_s=now)
        snap = tr.snapshot(now + 0.002)
        self.assertEqual(snap.total_gaps, 2)
        self.assertAlmostEqual(snap.max_gap_us, 42_000.0, places=1)
        self.assertAlmostEqual(snap.peak_mapping_us, 28.0, places=1)

        # Idle pause (>= 500 ms) must not count as a gap
        now += 1.2
        tr.add_sample(interval_us=1_200_000.0, mapping_us=10.0, now_s=now)
        snap = tr.snapshot(now + 0.01)
        self.assertEqual(snap.total_gaps, 2)
        self.assertTrue(snap.idle)

        # 60 Hz Bluetooth stream (~17 ms with 22 ms jitter) adapts gap threshold without false positives
        tr.reset()
        now = 200.0
        for i in range(25):
            dt_us = 22_000.0 if (i % 5 == 0) else 17_000.0
            now += dt_us / 1_000_000.0
            tr.add_sample(interval_us=dt_us, mapping_us=11.0, now_s=now)
        bt = tr.snapshot(now + 0.005)
        self.assertEqual(bt.total_gaps, 0)
        self.assertGreaterEqual(bt.gap_threshold_us, 50_000.0)

        # Real 70 ms Bluetooth drop is caught
        now += 0.070
        tr.add_sample(interval_us=70_000.0, mapping_us=14.0, now_s=now)
        bt = tr.snapshot(now + 0.005)
        self.assertEqual(bt.total_gaps, 1)
        self.assertAlmostEqual(bt.max_gap_us, 70_000.0, places=1)


class _FakeParent(Gtk.Window):
    def __init__(self) -> None:
        super().__init__(title="Synthetic PadRelay Editor")
        self.state: dict = {
            "player": 1,
            "players": 2,
            "battery": 84,
            "axes": [0, 0, 0, 0, 0, 0],
            "gyro": [0.0, 0.0, 0.0],
            "mapping_us": 14,
            "interval_us": 4000,
        }
        self.sent_commands: list[str] = []

    def send(self, cmd: str) -> None:
        self.sent_commands.append(cmd)
        if cmd.startswith("player "):
            self.state = dict(self.state, player=int(cmd.split()[1]))


class TestGtkCalibrationDialogAndPublicShowAPI(unittest.TestCase):
    def setUp(self) -> None:
        self._tmp = tempfile.TemporaryDirectory()
        self.config_dir = Path(self._tmp.name) / "config"
        self.parent = _FakeParent()
        self._apply_theme_if_present()

    def tearDown(self) -> None:
        self.parent.destroy()
        _pump_events()
        self._tmp.cleanup()

    @staticmethod
    def _apply_theme_if_present() -> None:
        theme_path = LINUX_GUI_DIR / "theme.css"
        if theme_path.is_file() and Gdk.Screen.get_default() is not None:
            provider = Gtk.CssProvider()
            provider.load_from_path(str(theme_path))
            Gtk.StyleContext.add_provider_for_screen(
                Gdk.Screen.get_default(),
                provider,
                Gtk.STYLE_PROVIDER_PRIORITY_APPLICATION,
            )

    def test_dialog_end_to_end_tabs_rendering_and_multiplayer_save(self) -> None:
        clock = [100.0]
        dlg = calibration.CalibrationDialog(
            self.parent,
            self.config_dir,
            now_fn=lambda: clock[0],
            start_timer=False,
        )
        try:
            # 1. Sticks tab: measure drift & apply recommended
            dlg.toggle_stick_measurement()
            self.assertTrue(dlg.stick_sampler.active)
            for i in range(12):
                jitter = (i % 3 - 1) * 180
                self.parent.state = {
                    "player": 1,
                    "players": 2,
                    "battery": 84,
                    "axes": [2400 + jitter, -1500 - jitter, 60, -40, 0, 0],
                    "gyro": [0.05, -0.07, 0.01],
                    "mapping_us": 14,
                    "interval_us": 4000,
                }
                clock[0] += 0.15
                dlg.poll_telemetry()

            self.assertTrue(dlg.has_stick_results)
            self.assertFalse(dlg.stick_results[0].moved)
            dlg.apply_stick_measurement()
            self.assertFalse(dlg.cal.left_stick.is_zero())
            self.assertIn("Left stick raw", dlg.accessible_canvas_text(calibration.TAB_STICKS))

            self.assertTrue(dlg.pages[calibration.TAB_STICKS].get_visible())
            self.assertFalse(dlg.pages[calibration.TAB_TRIGGERS].get_visible())
            self.assertTrue(dlg.canvases[calibration.TAB_STICKS].get_visible())

            stick_surf = _render_widget(dlg.canvases[calibration.TAB_STICKS], 620, 180, scale=2)
            self.assertGreater(_count_rgb_pixels(stick_surf, (0x60, 0xE3, 0xBA)), 20)
            self.assertGreater(_count_rgb_pixels(stick_surf, (0xFF, 0x70, 0x5F)), 20)

            # 2. Triggers tab: calibrate L2 range & verify spinbutton min < max guard
            dlg.select_tab(calibration.TAB_TRIGGERS)
            dlg.toggle_trigger_calibration()
            self.parent.state = dict(self.parent.state, axes=[0, 0, 0, 0, 1500, 0])
            dlg.poll_telemetry()
            self.parent.state = dict(self.parent.state, axes=[0, 0, 0, 0, 29500, 0])
            dlg.poll_telemetry()
            dlg.toggle_trigger_calibration()  # Finish
            self.assertGreater(dlg.cal.left_trigger.min, 0)
            self.assertLess(dlg.cal.left_trigger.max, 100)

            # Spinbutton guard: setting R2 min=40 when max=25 automatically bumps max > min
            dlg.rt_max_spin.set_value(25.0)
            dlg.rt_min_spin.set_value(40.0)
            self.assertLess(dlg.cal.right_trigger.min, dlg.cal.right_trigger.effective_max())
            dlg.reset_triggers()
            self.assertTrue(dlg.cal.right_trigger.is_zero())
            _render_widget(dlg.canvases[calibration.TAB_TRIGGERS], 620, 170)

            # 3. Gyro tab: stationary bias calibration
            dlg.select_tab(calibration.TAB_GYRO)
            dlg.toggle_gyro_calibration()
            for i in range(15):
                self.parent.state = dict(
                    self.parent.state,
                    gyro=[0.05, -0.08, 0.015],
                    interval_us=4000,
                    mapping_us=16,
                )
                clock[0] += 0.12
                dlg.poll_telemetry()
            self.assertFalse(dlg.cal.gyro.is_zero())
            self.assertAlmostEqual(dlg.cal.gyro.x, 0.05, places=3)
            self.assertAlmostEqual(dlg.cal.gyro.y, -0.08, places=3)
            _render_widget(dlg.canvases[calibration.TAB_GYRO], 620, 180)

            # 4. Diagnostics tab: verify interval_us, mapping_us, gap spike, report & reset
            dlg.select_tab(calibration.TAB_DIAG)
            self.parent.state = dict(self.parent.state, interval_us=38_000, mapping_us=25)
            clock[0] += 0.038
            dlg.poll_telemetry()
            diag_snap = dlg.timing.snapshot(clock[0])
            self.assertGreaterEqual(diag_snap.total_gaps, 1)
            report = dlg.copy_diagnostics()
            self.assertIn("Pad 1", report)
            self.assertIn("84%", report)
            self.assertIn("Mapping latency:", report)
            _render_widget(dlg.canvases[calibration.TAB_DIAG], 620, 220)

            dlg.reset_diagnostics()
            self.assertEqual(dlg.timing.snapshot(clock[0]).total_reports, 0)

            # 5. Switch to Player 2, apply distinct offset, and save both slots
            p1_expected = dlg.cal.clone()
            dlg.select_player(2)
            self.assertIn("player 2", self.parent.sent_commands)
            self.assertTrue(dlg.cal.is_identity())
            dlg.lx_spin.set_value(-12.5)
            p2_expected = dlg.cal.clone()
            self.assertAlmostEqual(p2_expected.left_stick.x, -0.125, places=4)

            written = dlg.save_all()
            self.assertEqual(
                written,
                [self.config_dir / "calibration1.txt", self.config_dir / "calibration2.txt"],
            )
            self.assertEqual(calibration.load_calibration(self.config_dir, 1), p1_expected)
            self.assertEqual(calibration.load_calibration(self.config_dir, 2), p2_expected)
            self.assertFalse((self.config_dir / "calibration3.txt").exists())
            self.assertFalse((self.config_dir / "calibration4.txt").exists())
        finally:
            dlg.destroy()

    def test_public_show_cancel_and_save_via_gtk_timer(self) -> None:
        # 1. Cancel writes nothing and returns False
        def cancel_modal() -> bool:
            for win in Gtk.Window.list_toplevels():
                if isinstance(win, calibration.CalibrationDialog):
                    win.lx_spin.set_value(10.0)
                    win.response(Gtk.ResponseType.CANCEL)
                    return False
            return True

        GLib.idle_add(cancel_modal)
        self.assertFalse(calibration.show(self.parent, self.config_dir))
        self.assertFalse((self.config_dir / "calibration1.txt").exists())

        # 2. Save on Player 3 after GTK timer ticks writes calibration3.txt and returns True
        self.parent.state = {
            "player": 3,
            "players": 3,
            "battery": 65,
            "axes": [1600, -800, 0, 0, 5000, 10000],
            "gyro": [0.02, -0.03, 0.01],
            "mapping_us": 11,
            "interval_us": 4000,
        }

        def adjust_and_save_after_timer() -> bool:
            for win in Gtk.Window.list_toplevels():
                if isinstance(win, calibration.CalibrationDialog):
                    if win.timing.snapshot().total_reports < 1:
                        return True  # wait for at least one real GTK timer poll
                    self.assertEqual(win.player, 3)
                    win.lx_spin.set_value(7.5)
                    win.lt_min_spin.set_value(4.0)
                    win.lt_max_spin.set_value(92.0)
                    win.gx_spin.set_value(0.025)
                    win.save_btn.clicked()
                    return False
            return True

        GLib.timeout_add(25, adjust_and_save_after_timer)
        self.assertTrue(calibration.show(self.parent, self.config_dir))
        self.assertTrue((self.config_dir / "calibration3.txt").is_file())
        saved_p3 = calibration.load_calibration(self.config_dir, 3)
        self.assertAlmostEqual(saved_p3.left_stick.x, 0.075, places=4)
        self.assertEqual(saved_p3.left_trigger, calibration.TriggerRange(4, 92))
        self.assertAlmostEqual(saved_p3.gyro.x, 0.025, places=4)


if __name__ == "__main__":
    unittest.main()
