from pathlib import Path
import os
import sys
import tempfile
import unittest
from unittest.mock import patch

import gi
gi.require_version("Gtk", "3.0")
sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "gui"))
import players
from games import GameLibrary
from tools_dialog import Desktop


class PlayerTests(unittest.TestCase):
    def test_independent_pins_and_unchanged_peers(self):
        with tempfile.TemporaryDirectory() as folder:
            root = Path(folder)
            library = GameLibrary(root)
            (root / "profile.conf").write_text("base")
            (root / "games").mkdir()
            for name in ("one", "two"):
                library.path(name).write_text(name)
            pins = [None, "", "two", None]
            with patch.object(library, "running", return_value="one"):
                result = players.resolve(library, root, pins, 42, [None]*4, Path.read_text)
            self.assertEqual(result, [("one","one"), ("","base"), ("two","two"), ("one","one")])
            with patch.object(library, "running", return_value="two"):
                result = players.resolve(library, root, pins, 28, [k for k, _ in result], Path.read_text)
            self.assertEqual(result, [("two","two"), ("",None), ("two",None), ("two","two")])

    def test_x11_foreground(self):
        if not os.getenv("PADRELAY_XVFB_TEST"):
            self.skipTest("Only manipulate the foreground property on an isolated Xvfb server")
        from Xlib import Xatom, display
        from gi.repository import Gtk
        win = Gtk.Window()
        self.addCleanup(win.destroy)
        win.show_all()
        win.get_display().sync()
        d = display.Display()
        self.addCleanup(d.close)
        d.screen().root.change_property(d.intern_atom("_NET_ACTIVE_WINDOW"), Xatom.WINDOW,
                                        32, [win.get_window().get_xid()])
        d.sync()
        with patch.dict(os.environ, WAYLAND_DISPLAY=""):
            self.assertEqual(players.foreground_pid(), os.getpid())

    def test_daily_consent(self):
        with tempfile.TemporaryDirectory() as folder:
            desk = Desktop.__new__(Desktop)
            desk.timer = 0
            desk.timestamp = Path(folder)/"last-check"
            desk.opt_in = Path(folder)/"automatic-checks"
            with patch("tools_dialog.GLib.timeout_add_seconds", return_value=1) as schedule, \
                    patch("tools_dialog.GLib.source_remove"), patch("tools_dialog.check_updates") as check:
                desk.arm()
                schedule.assert_not_called()
                desk.set_auto(True)
                self.assertEqual(schedule.call_args.args[0], 30)
                desk.due()
                self.assertGreater(schedule.call_args.args[0], 86390)
                desk.set_auto(False)
                self.assertEqual(desk.timer, 0)
                desk.due()
                check.assert_called_once()
