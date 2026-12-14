"""Exercise the desktop with native preview, private settings and no game output."""
import os
from pathlib import Path
import sys
import tempfile
import time
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parents[1] / "gui"))
import main
from main import Gtk, Gdk
from tools_dialog import newer


def wait(ready=lambda: True):
    end = time.monotonic() + 4
    while True:
        while Gtk.events_pending():
            Gtk.main_iteration()
        if ready():
            return
        if time.monotonic() >= end:
            raise AssertionError("No expected desktop state within four seconds")
        time.sleep(.015)


def click(parent, title):
    for child in parent.get_children():
        if isinstance(child, Gtk.Button) and child.get_label() == title:
            child.clicked()
            return True
        if isinstance(child, Gtk.Container) and click(child, title):
            return True
    return False


class Desktop(unittest.TestCase):
    def test_release_channel(self):
        self.assertEqual(newer(["padrelay-v1.2.0", "linux-v0.2.1", "linux-v0.3.0-beta"]), (0, 2, 1))

    def test_edit_test_save(self):
        temp = tempfile.TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        main.CONFIG = Path(temp.name)
        main.atomic(main.CONFIG / "welcome-seen", "1")
        app = Gtk.Application()
        app.register()
        main.activate(app)
        w = app.get_active_window()
        self.addCleanup(w.destroy)
        wait(lambda: w.state)
        def shot(filename):
            if os.getenv("SHOTS"):
                until = time.monotonic() + .3
                wait(lambda: time.monotonic() > until)
                image = Gdk.pixbuf_get_from_window(w.get_window(), 0, 0, w.get_allocated_width(), w.get_allocated_height())
                image.savev(os.path.join(os.environ["SHOTS"], filename+".png"), "png", [], [])
                image.scale_simple(740, 468, 2).savev(os.path.join(os.environ["SHOTS"], filename+"-sm.png"), "png", [], [])
        shot("linux")
        w.pick("l4")
        self.assertTrue(click(w.side, "A"))
        self.assertEqual(w.draft.value("l4"), "a")
        shot("linux-edit")
        w.undo(-1)
        self.assertEqual(w.draft.value("l4"), "none")
        w.undo(1)
        w.set_editor()
        w.pick("back")
        self.assertTrue(click(w.side, "Edit buttons"))
        self.assertEqual(w.draft.layer, "custom")
        w.pick("a")
        w.change("a", "x,rapid,12")
        w.test(True)
        w.pick("back")
        wait(lambda: w.state["set"].lower() == "custom")
        w.pick("a")
        wait(lambda: w.state["count"] >= 3)
        self.assertIn("Xbox X", w.values[2].get_text())
        shot("linux-test")
        w.release_all()
        wait(lambda: not w.state["pressed"] and not w.state["outputs"])
        w.test(False)
        self.assertTrue(w.save())
        self.assertFalse(w.draft.dirty)
        self.assertIn("x,rapid,12", main.read(main.BINARY, w.path()))
        for key in ("left-stick", "left-trigger", "left-pad", "gyro"):
            w.pick(key)
            w.done()


if __name__ == "__main__":
    unittest.main()
