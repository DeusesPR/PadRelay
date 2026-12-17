"""Check the actual gyro picker on a private desktop and optional X11 inputs."""
import argparse
import json
import os
import subprocess
import sys
import tempfile
from pathlib import Path

from editor_ui import Editor, Window, read_change, require


def x11_keys(window):
    from Xlib import X, XK
    from Xlib.ext import xtest

    # Window verified the private Xvfb server's socket owner before this point.
    env = dict(os.environ, DISPLAY=window.env["DISPLAY"], XDG_SESSION_TYPE="x11",
               PADRELAY_QA_GYRO_DISPLAY=window.env["DISPLAY"])
    env.pop("WAYLAND_DISPLAY", None)
    env.pop("WAYLAND_SOCKET", None)
    for key in (XK.XK_a, XK.XK_c):
        xtest.fake_input(window.d, X.KeyPress, window.d.keysym_to_keycode(key))
    for button in (3, 8):
        xtest.fake_input(window.d, X.ButtonPress, button)
    window.d.sync()
    for test in (["--test", "gyro", "x11_desktop_shortcut"],
                 ["--lib", "relay::tests::x11_resume_with_physical_keys_held"]):
        subprocess.run(
            ["cargo", "test", "--locked", "--offline", *test, "--", "--ignored", "--exact"],
            cwd=Path(__file__).resolve().parents[1], env=env, check=True,
        )


def check(options):
    exe = options.exe.resolve(strict=True)
    with tempfile.TemporaryDirectory(prefix="controller-gyro-") as home:
        window = Window(exe, home, options.scale)
        try:
            env = getattr(window, "env", dict(os.environ, APPDATA=home, LOCALAPPDATA=home, USERPROFILE=home))
            subprocess.run(
                [exe, "axis", "gyro", "--target", "mouse", "--activation", "rpad-touch"],
                capture_output=True, env=env, cwd=home, check=True,
            )
            editor = Editor(window, options)
            window.start(timeout=15)
            editor.size(1360, 810)
            editor.frame()
            editor.click(1280, 120)  # Gyro
            editor.click(1300, 325)  # More
            editor.frame("gyro-controls")
            editor.click(1183, 388)  # Keyboard
            editor.click(1150, 468)  # Press a key
            window.key("Right")
            editor.frame("gyro-chord")
            editor.click(790, 675)  # Add L4 directly from the back of the controller.
            editor.click(1300, 190)  # Done
            editor.frame("gyro-summary")
            previous = json.loads(editor.file.read_bytes())
            editor.click(1130, 774)  # Save
            saved = read_change(editor.file, previous, "Saving the gyro shortcut")["default"]
            require('"l4+rpad-touch+key-39"' in json.dumps(saved), "The shortcut wasn't saved")
            editor.click(1300, 325)  # Edit
            editor.size(1130, 670)
            editor.frame("gyro-compact")
            if options.x11:
                require(sys.platform.startswith("linux"), "--x11 requires Linux")
                window.stop()
                x11_keys(window)
            print("Gyro shortcut capture and save passed.")
        finally:
            window.finish()


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--scale", type=float, default=1.0)
    parser.add_argument("--output", type=Path)
    parser.add_argument("--x11", action="store_true", help="Also test the X11 reader in Xvfb")
    check(parser.parse_args())
