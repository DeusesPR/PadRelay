"""Drive the Test reminder with real controller reports on an isolated desktop."""
import json
import os
from pathlib import Path
import subprocess
import sys
import tempfile
import time
import unittest
from contextlib import ExitStack
from types import SimpleNamespace

sys.path.insert(0, str(Path(__file__).resolve().parent))
import app_switch as qa


def exercise(exe, home):
    home.mkdir()
    profiles = qa.settings(home, False)
    (home / "panel").touch()
    env = dict(os.environ, APPDATA=str(home), LOCALAPPDATA=str(home),
               XDG_CONFIG_HOME=str(home), USERPROFILE=str(home), HOME=str(home))
    subprocess.run([exe, "map", "b", "y"], cwd=home, env=env, check=True, timeout=12)
    prefs = profiles / "preferences.json"
    saved = prefs.read_bytes()
    commands = [
        "add 11 0x28de 0x1302\nstate 11 path first",
        "axis 11 5 29000",  # Raises Test reminder. Must not also click it.
        "state 11 pad 1 1 0.2 0.6",
        "axis 11 5 0",
        "state 11 pad 1 0 0 0",
        "axis 11 5 28000", "axis 11 5 0",  # No trackpad.
        "state 11 pad 0 1 0.5 0.5",
        "axis 11 5 28000", "axis 11 5 0",  # Wrong trackpad.
        "state 11 pad 0 0 0 0",
        "state 11 pad 1 1 0.3 0.5",
        "state 11 pad 1 1 0.7 0.6",
        "axis 11 5 29000", "axis 11 5 14000",  # Partial release stays paused.
        "axis 11 5 0",
        "state 11 pad 1 0 0 0",
        "button 11 1 1", "button 11 1 0",
    ]
    script = ""
    for i, command in enumerate(commands):
        clock = 1_000_000_000 + i * 100_000_000
        stamp = f" {clock}" if command.startswith(("axis", "button")) else ""
        script += f"poll {clock}\n{command}{stamp}\nend\n"
    (home / "script").write_text(script, encoding="ascii")

    with ExitStack() as stack:
        app = qa.SwitchSession(exe, home, 1)
        stack.callback(app.finish)
        if qa.WINDOWS:
            switch = qa.WindowsSwitch(app, stack)
        app.start()
        editor = qa.Editor(app, SimpleNamespace(scale=1, output=None))
        editor.size(1360, 810)
        if not qa.WINDOWS:
            switch = qa.LinuxSwitch(app, stack)
        time.sleep(1.5)
        editor.click(672, 167)  # B
        time.sleep(0.32)
        editor.click(1222, 300)  # Draft X, saved Y.
        time.sleep(0.35)
        editor.open("test")
        time.sleep(0.5)
        switch.leave()
        qa.until("Test watch", (home / "watch-ready").exists)
        qa.advance_cursor(home, 1)
        qa.until("Test reminder", lambda: switch.popup(resume=True))
        for i in range(2, 15):
            qa.advance_cursor(home, i)
            switch.stays_open()
            assert switch.popup(resume=True), f"Early resume on step {i}"
        qa.advance_cursor(home, 15)
        qa.until("right pad and R2 release to resume", lambda: not switch.popup(resume=True),
                 timeout=1.0)
        switch.minimize()
        qa.advance_cursor(home, 16)
        expect = qa.output_reader(stack, home)
        expect(0)
        qa.advance_cursor(home, 17)
        expect(1 << 4)
        qa.advance_cursor(home, 18)
        expect(0)
        assert prefs.read_bytes() == saved
        switch.restore("taskbar")
        time.sleep(0.75)
        editor.click(1152, 30)  # Save
        qa.until("draft restored for explicit Save", lambda: prefs.read_bytes() != saved)
        assert json.loads(prefs.read_bytes())["default"]["base"]["b"]["output"] == "x"


class TestReminder(unittest.TestCase):
    def test_right_trackpad_and_r2(self):
        with tempfile.TemporaryDirectory(prefix="padrelay-reminder-") as work:
            folder = Path(work)
            exercise(qa.build(folder, qa.delay_pause_reply), folder / "home")


if __name__ == "__main__":
    unittest.main()
