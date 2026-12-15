"""Verify the locator in an isolated editor with two scripted SDL controllers."""

import argparse
import hashlib
import io
import json
import math
import os
import shutil
import struct
import subprocess
import sys
import tempfile
import time
import wave
from pathlib import Path

from editor_ui import Editor, Window, require

ROOT = Path(__file__).resolve().parents[1]
WINDOWS = sys.platform == "win32"

SCRIPT = """poll 1000000000
add 11 0x28de 0x1302
state 11 path first
add 12 0x28de 0x1304
state 12 path second
end
poll 1200000000
button 12 5 1 1100000000
button 12 5 0 1150000000
end
poll 1400000000
button 11 5 1 1300000000
button 11 5 0 1350000000
end
poll 1440000000
end
poll 1500000000
end
poll 1600000000
remove 11
end
poll 1700000000
add 13 0x28de 0x1302
state 13 path replacement
end
"""


class Session(Window):
    def _session_environment(self):
        return {
            "PADRELAY_QA_DIR": str(self.home),
            "PADRELAY_SDL_SCRIPT": str(self.home / "script"),
            "PADRELAY_SDL_CURSOR": str(self.home / "cursor"),
            "PADRELAY_SDL_RUMBLE": str(self.home / "events.rumble"),
            "SteamGameId": "0",
            "SteamAppId": "0",
            "SteamVirtualGamepadInfo": str(self.home / "missing"),
        }

    def _spawn(self, handoff=()):
        config = self._session_environment()
        if WINDOWS:
            return self._launch(handoff, config)
        return subprocess.Popen(
            [self.exe, *handoff], cwd=self.home, env=dict(self.env, **config)
        )


def stage(folder, binary):
    if WINDOWS:
        from windows_session import build

        return build(folder)
    exe = folder / "padrelay"
    shutil.copy2(binary.resolve(strict=True), exe)
    subprocess.run(
        [
            "rustc",
            "--edition=2024",
            "--crate-name=sdl3",
            "--crate-type=cdylib",
            "-Cpanic=abort",
            ROOT / "tests/fixtures/fake_sdl.rs",
            "-o",
            folder / "libSDL3.so.0",
        ],
        cwd=folder,
        check=True,
    )
    return exe


def settings(home, custom):
    folder = home / "PadRelay-Next"
    folder.mkdir()
    (folder / "welcome.seen").touch()
    (home / "script").write_text(SCRIPT, encoding="ascii")
    (home / "cursor").write_bytes(b"0\n")
    if custom:
        buf = io.BytesIO()
        with wave.open(buf, "wb") as wav:
            wav.setparams((1, 2, 16000, 0, "NONE", ""))
            wav.writeframes(
                b"".join(
                    struct.pack("<h", round(9500 * math.sin(i / 6)))
                    for i in range(3200)
                )
            )
        clip = buf.getvalue()
        digest = hashlib.sha256(clip).hexdigest()
        sounds = folder / "sounds"
        sounds.mkdir()
        (sounds / (digest + ".wav")).write_bytes(clip)
        (sounds / (digest + ".txt")).write_text("Rooftop whistle.wav", encoding="utf-8")
        (folder / "padrelay-next-locator.json").write_text(
            json.dumps({"tone": "Custom", "level": "Normal", "custom": digest}),
            encoding="utf-8",
        )
    return folder


def run(exe, home, options, custom=False):
    home.mkdir()
    config = settings(home, custom)
    log = home / "events.hid"

    def step(n):
        (home / "cursor").write_bytes(f"{n}\n".encode())
        time.sleep(0.17)

    def packets():
        return log.read_text(encoding="ascii").splitlines() if log.is_file() else []

    def wait(prefix):
        for _ in range(200):
            sent = packets()
            if sent and sent[-1].startswith(prefix):
                return
            time.sleep(0.015)
        raise AssertionError(f"Missing {prefix}, got {packets()[-5:]}")

    win = Session(exe, home, options.scale)
    editor = Editor(win, options)
    name = "custom" if custom else "locator"

    def capture(suffix):
        win.hover(
            editor.px(690 if editor.dimensions[0] > editor.px(800) else 488),
            editor.px(26),
        )
        time.sleep(0.4)
        return editor.frame(name + suffix)

    try:
        win.start()
        editor.size(1360, 810)
        # The first frame uses thumbnails while both full-size photos
        # are decoded. At 2x the rear photo can take another second.
        time.sleep(1.4)
        if custom:
            editor.click(790, 33)
        else:
            capture("-home")
            editor.click(40, 770)
            capture("-tools")
            editor.click(650, 112)
        if options.scale > 1.5:
            time.sleep(0.9)
        capture("-ready")
        editor.size(800, 400)
        compact = capture("-compact")
        if custom:
            editor.click(410, 290)
            wait("11 86020208")
            step(1)
            wait("11 881f")
            step(2)
            wait("11 86010200")
            capture("-found")
            editor.click(410, 290)
            wait("11 86020208")
            step(3)
            wait("11 881f")
            capture("-preview")
            editor.click(621, 290)
            wait("11 86010200")
            editor.click(621, 290)
            wait("11 86020208")
            step(4)
            wait("11 881f")
            editor.click(768, 75)
            wait("11 86010200")
            transitions = [p for p in packets() if not p.startswith("11 881f")]
            require(
                transitions == ["11 86020208", "11 86010200"] * 3,
                f"Three streams did not end cleanly: {transitions}",
            )
        else:
            editor.click(631, 286)
            wait("11 85020cfa")
            step(1)
            active = capture("-active")
            require(
                packets() == ["11 85020cfa"], "Other player's Steam stopped the search"
            )
            require(
                editor.region(compact, 10, 105, 320, 231)
                != editor.region(active, 10, 105, 320, 231),
                "Missing active panel",
            )
            step(2)
            wait("11 82020000")
            found = capture("-found")
            require(
                editor.region(compact, 40, 308, 280, 28)
                != editor.region(found, 40, 308, 280, 28),
                "Missing found message",
            )
            editor.size(1360, 810)
            editor.click(790, 33)
            capture("-again")
            editor.click(859, 345)
            # Selection highlight follows the system accent and is not a parity frame.
            time.sleep(0.3)
            editor.click(768, 511)
            capture("-melody")
            editor.size(800, 400)
            editor.click(739, 241)
            editor.click(629, 285)
            wait("11 86020208")
            step(3)
            wait("11 881f")
            selected = json.loads(
                (config / "padrelay-next-locator.json").read_text(encoding="utf-8")
            )
            require(
                selected == {"tone": "Beacon", "level": "Strong"},
                "Failed to remember strength",
            )
            step(5)
            capture("-unplugged")
            require(
                packets()[-1].startswith("11 881f"),
                "Sent a stop command to a disconnected controller",
            )
            before = packets()
            step(6)
            capture("-reconnected")
            require(packets() == before, "Replacement inherited a search")
        log_lines = (home / "events.rumble").read_text(encoding="ascii").splitlines()
        require(
            all(line.endswith(" 0 0 0") for line in log_lines),
            f"Unexpected vibration fallback: {log_lines}",
        )
    finally:
        win.finish()
    require(not (config / "preferences.json").exists(), "Locator changed the layout")
    return editor.hashes


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--exe",
        type=Path,
        default=Path(os.environ.get("CARGO_TARGET_DIR", ROOT / "target"))
        / "debug/padrelay",
    )
    parser.add_argument("--scale", type=float, default=1)
    parser.add_argument("--output", type=Path)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="padrelay-finder-") as name:
        folder = Path(name)
        exe = stage(folder, options.exe)
        hashes = run(exe, folder / "ring", options)
        hashes.update(run(exe, folder / "custom", options, True))
        if options.output:
            (options.output / "frames.json").write_text(
                json.dumps(hashes, indent=2), encoding="ascii"
            )


if __name__ == "__main__":
    main()
