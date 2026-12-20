"""Exercise both Windows close requests on an isolated desktop."""
from contextlib import ExitStack
import os
from pathlib import Path
import sys
import tempfile
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
from windows_session import Timeline, Xbox, build, startup, until


@unittest.skipUnless(os.name == "nt", "Requires a private Windows desktop")
class TaskbarClose(unittest.TestCase):
    def test_close_keeps_play_in_tray(self):
        import desktop_windows as win

        with tempfile.TemporaryDirectory(prefix="padrelay-close-") as tmp, ExitStack() as stack:
            exe = build(Path(tmp))
            home = Path(tmp) / "home"
            home.mkdir()
            controller = Timeline(home, False)
            app = startup(exe, home, ())
            stack.callback(app.finish)
            (home / "PadRelay-Next/welcome.seen").touch()
            (home / "panel").touch()
            app.start()
            until("tray registration", (home / "tray").exists)

            # A minimized window is still visible to the taskbar.
            win.require(win.post(app.h, 0x112, 0xF060, 0))  # SC_CLOSE
            until("editor hidden from taskbar", lambda: not win.visible(app.h))
            pad = Xbox(stack, home, 1)
            pad.expect()
            controller.step(1)
            pad.expect(0x2000)  # A mapped to B while hidden
            pad.expect()

            win.require(win.post(app.tray_handle(), 0x8001, 1, 0x400))  # NIN_SELECT
            until("tray restore", lambda: win.visible(app.find()) and not app.minimized())
            win.require(win.post(app.h, 0x112, 0xF020, 0))  # SC_MINIMIZE
            until("ordinary minimize", app.minimized)
            win.require(win.post(app.h, 0x10, 0, 0))  # WM_CLOSE during Play
            until("minimized editor hidden", lambda: not win.visible(app.h))
            controller.step(2)
            controller.step(3)
            pad.expect(0x2000)

            app.remove_panel()
            until("taskbar fallback after tray loss", lambda: win.visible(app.find()) and app.minimized())
            win.require(win.post(app.h, 0x10, 0, 0))
            pad.expect()
            self.assertEqual(win.wait(app.proc, 5000), 0, "Close without a tray must quit")


if __name__ == "__main__":
    unittest.main()
