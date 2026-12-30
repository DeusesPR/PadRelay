#!/usr/bin/env python3
"""Drive the real editor on a disposable desktop and verify what it saves and draws."""

import argparse
import hashlib
import json
import struct
import sys
import tempfile
import time
import zlib
from pathlib import Path

if sys.platform == "win32":
    from desktop_windows import Window
elif sys.platform == "linux":
    from desktop_linux import Window
else:
    raise SystemExit("Run this desktop test on Windows or Linux")


# Colors from Ink in src/ui/common.slint, as RGB.
BASE = bytes.fromhex("101116")
SELECTED = bytes.fromhex("3b262c")  # a chosen page in Settings


def coral(area):
    """Count the pixels of a primary button. Its face is a gradient around CORAL."""
    return sum(
        r > 245 and 95 < g < 150 and 90 < b < 130
        for r, g, b in zip(area[::3], area[1::3], area[2::3])
    )


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def until(description, predicate, timeout=5):
    deadline = time.monotonic() + timeout
    while not (result := predicate()):
        require(time.monotonic() < deadline, f"Timed out waiting for {description}")
        time.sleep(0.05)
    return result


def chunk(kind, data):
    return (
        struct.pack(">I", len(data))
        + kind
        + data
        + struct.pack(">I", zlib.crc32(kind + data))
    )


def png(w, h, rgb):
    rows = b"".join(b"\x00" + rgb[j : j + w * 3] for j in range(0, len(rgb), w * 3))
    return (
        b"\x89PNG\r\n\x1a\n"
        + chunk(b"IHDR", struct.pack(">2I5B", w, h, 8, 2, 0, 0, 0))
        + chunk(b"IDAT", zlib.compress(rows))
        + chunk(b"IEND", b"")
    )


class Editor:
    """Positions are logical pixels in a 1360x810 window, unless noted."""

    def __init__(self, app, options):
        self.app = app
        self.output = options.output
        self.scale = options.scale
        self.dimensions = None
        self.file = app.home / "PadRelay-Next" / "preferences.json"
        self.hashes = {}
        self.shared_controls = {}
        if self.output:
            self.output.mkdir(parents=True, exist_ok=True)

    def px(self, value):
        return round(self.scale * value)

    def size(self, w, h):
        expected = self.px(w), self.px(h)
        # Window managers can deliver a queued DPI resize after the first
        # SetWindowPos. Wait for the exact client size before capturing pixels.
        for _ in range(4):
            if self.app.size() == expected:
                break
            self.app.resize(*expected)
        actual = self.app.size()
        require(actual == expected, f"Expected {expected}, got {actual}")
        self.dimensions = expected

    def click(self, x, y):
        self.app.click(self.px(x), self.px(y))

    def compact(self):
        w, h = (v / self.scale for v in self.dimensions)
        return w < 1000 and h < 600

    def open(self, tab):
        i = ("controls", "games", "settings").index(tab)
        x, y = ((100, 185, 269)[i], 24) if self.compact() else ((125, 245, 358)[i], 30)
        self.click(x, y)

    def settings(self, section, row=None):
        """Open a section of Settings and then one of its rows."""
        self.open("settings")
        time.sleep(0.2)
        # A wide window keeps the page in the middle.
        left = max(20, (self.dimensions[0] / self.scale - 1068) / 2)
        self.click(*((80, 120 + 44 * section) if self.compact() else (left + 104, 150 + 50 * section)))
        if row is not None:
            time.sleep(0.2)
            self.click(*((480, 133 + 57 * row) if self.compact() else (left + 654, 166 + 65 * row)))
            time.sleep(0.4)

    def back(self):
        self.click(*((25, 67) if self.compact() else (28, 83)))

    def park(self):
        """Move the pointer off every control, so nothing is drawn as hovered."""
        self.app.hover(self.px(3), self.px(3))

    def frame(self, name=None):
        w, h = self.app.size()
        require((w, h) == self.dimensions, f"Window changed size at {name}")
        # Wait for a stable paint. The full resolution photographs can arrive
        # a few frames after the thumbnails, most of all in a debug build.
        if name and name.startswith("controls"):
            time.sleep(1.4)
        last = None
        for _ in range(32):
            time.sleep(0.16)
            raw = self.app.snapshot()
            if raw == last:
                break
            last = raw
        else:
            raise AssertionError(f"Editor did not finish painting at {name}")
        require(len(raw) == w * h * 4, "Use a 32-bit display surface")
        rgb = bytearray(w * h * 3)
        for i in range(3):
            rgb[i::3] = raw[(2 - i) :: 4]
        require(max(rgb) > 200 and min(rgb) < 50, "Editor did not draw")
        if name:
            digest = hashlib.sha256(rgb).hexdigest()
            self.hashes[name] = digest
            if name.startswith("controls") and name != "controls-l4":
                # Quick setup's Steam subtitle lists different actions on Windows and Linux.
                # Keep the full checksum for same-platform tests and the unmodified PNG.
                right, top = (278, 184) if self.compact() else (321, 210)
                left = w - self.px(right)
                shared = rgb.copy()
                for y in range(self.px(top), self.px(top + 19)):
                    i = (y * w + left) * 3
                    shared[i : i + self.px(220) * 3] = bytes(self.px(220) * 3)
                self.shared_controls[name] = hashlib.sha256(shared).hexdigest()
            print(f"{name:18} {w}x{h}  {digest[:12]}", flush=True)
            if self.output:
                (self.output / f"{name}.png").write_bytes(png(w, h, rgb))
        return rgb

    def region(self, image, x, y, width, height, channels=3):
        stride = self.dimensions[0] * channels
        start = self.px(x) * channels
        end = self.px(x + width) * channels
        return b"".join(
            image[j * stride + start : j * stride + end]
            for j in range(self.px(y), self.px(y + height))
        )

    def saved(self):
        return json.loads(self.file.read_bytes()) if self.file.exists() else {}

    def binding(self, source, game=None):
        library = self.saved()
        profile = library["games"][game]["profile"] if game is not None else library.get("default", {})
        return profile.get("base", {}).get(source)

    def expect(self, source, **wanted):
        """Changes save by themselves a moment after the click."""
        until(
            f"{source} to save as {wanted}",
            lambda: (now := self.binding(source)) and all(now.get(k) == v for k, v in wanted.items()),
        )

    def verify(self):
        self.app.start()
        self.size(1360, 810)
        self.park()
        controls = self.frame("controls")
        seam = self.region(controls, 498, 176, 17, 10)
        require(seam == BASE * (len(seam) // 3), "A visible seam separates the controller views")
        require(not self.file.exists(), "Opening PadRelay wrote the controls")
        self.remap()
        self.keys()
        # Start page captures without the six-second confirmation from the last edit.
        self.app.stop()
        self.app.start()
        self.pages()
        self.look()
        self.restart()
        if self.output:
            (self.output / "frames.json").write_text(
                json.dumps(
                    {"platform": sys.platform, "shared_controls": self.shared_controls, **self.hashes},
                    indent=2,
                ) + "\n",
                encoding="utf-8",
            )

    def remap(self):
        self.click(880, 470)  # L4 on the back
        time.sleep(0.3)
        self.click(1226, 252)  # X
        self.expect("l4", output="x", mode="held")
        self.click(1180, 513)  # How it presses
        time.sleep(0.3)
        self.click(1180, 268)  # Turbo
        self.expect("l4", output="x", mode="rapid-held")
        self.click(1045, 143)  # Back to L4
        self.park()
        self.frame("controls-l4")
        # Every step comes back in order, on screen and on disk.
        self.click(743, 142)  # Undo
        self.expect("l4", output="x", mode="held")
        self.click(743, 142)
        self.expect("l4", output="")
        self.click(1045, 143)
        self.click(428, 362)  # B on the front
        time.sleep(0.3)
        self.click(1307, 252)  # Y
        self.expect("b", output="y")
        copies = self.file.parent / "backups"
        require((copies / "current.bak").exists(), "No spare copy of the controls")
        print("A change, press style and Undo each saved without a button.")

    def keys(self):
        self.click(1045, 143)
        self.click(880, 470)
        time.sleep(0.3)
        self.click(1153, 199)  # Keyboard
        time.sleep(0.3)
        self.click(1066, 328)  # Space
        self.expect("l4", output="key-32")
        # The keyboard alone can pick a control: focus stays in the panel.
        before = self.file.read_bytes()
        for _ in range(3):
            self.app.key("Tab")
        self.app.key("Escape")
        time.sleep(0.8)
        require(self.file.read_bytes() == before, "Tab and Escape changed the controls")
        print("L4 sends Space. Tab and Escape change nothing.")

    def pages(self):
        """Every page opens at every supported size and leads back."""
        before = self.file.read_bytes()
        for w, h in ((1360, 810), (1280, 642), (1020, 640), (800, 400)):
            self.size(w, h)
            wide = f"{w}x{h}"
            self.open("controls")
            self.park()
            home = self.frame("controls-" + wide)
            bar = self.region(home, w - 6, 12, 5, 24)
            require(bar == bar[:3] * (len(bar) // 3), "The top bar left the window")
            self.open("games")
            self.park()
            self.frame("games-" + wide)
            seen = set()
            for section in range(4):
                self.settings(section)
                self.park()
                seen.add(bytes(self.frame(f"settings-{section}-{wide}")))
            require(len(seen) == 4, "A section of Settings did not open")
        for section, rows in ((0, 5), (2, 4)):
            for row in range(rows):
                self.size(1360, 810)
                self.settings(section, row)
                self.park()
                page = self.frame(f"page-{section}-{row}")
                self.size(800, 400)
                self.park()
                self.frame(f"page-{section}-{row}-small")
                self.back()
                self.size(1360, 810)
                self.park()
                require(self.frame() != page, f"No way back from page {section}-{row}")
        require(self.file.read_bytes() == before, "Looking around changed the controls")
        print("Every page opened at four sizes and led back.")

    def look(self):
        self.settings(1)
        self.click(1160, 364)  # OLED
        display = self.file.parent / "padrelay-next-display.json"
        until("the theme to save", display.exists)
        self.park()
        dark = self.frame("oled")
        require(set(self.region(dark, 20, 700, 80, 40)) == {0}, "OLED is not black")
        self.click(1104, 364)  # Dark
        self.park()
        sample = self.region(self.frame(), 20, 700, 1, 1)
        require(sample == BASE * (len(sample) // 3), "Dark did not come back")
        self.click(1160, 364)

    def restart(self):
        library = self.saved()
        self.app.stop()
        self.app.start()
        self.size(1360, 810)
        self.park()
        again = self.frame("controls-again")
        require(set(self.region(again, 20, 700, 4, 4)) == {0}, "The theme was not kept")
        require(self.saved() == library, "A restart changed the controls")
        self.expect("b", output="y")
        self.expect("l4", output="key-32")
        print("The controls and the theme survived a restart.")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--scale", type=float, default=1.0, choices=(1, 1.25, 1.5, 2))
    parser.add_argument(
        "--output", type=Path, help="Write captures and a manifest here"
    )
    parser.add_argument(
        "--compare",
        type=Path,
        help="Compare raw RGB checksums with a previous frames.json",
    )
    options = parser.parse_args()
    expected = json.loads(options.compare.read_bytes()) if options.compare else None
    with tempfile.TemporaryDirectory(prefix="padrelay-ui-") as home:
        win = Window(options.exe, home, options.scale)
        try:
            test = Editor(win, options)
            test.verify()
            if expected is not None:
                platform = expected.pop("platform", sys.platform)
                shared = expected.pop("shared_controls", {})
                actual = test.hashes
                require(expected.keys() == test.hashes.keys(), "Different pages were captured")
                pages = expected.keys()
                if platform != sys.platform:
                    # Sign-in options and driver diagnostics depend on the operating system.
                    pages = [p for p in pages if not p.startswith(("settings-3-", "page-2-0"))]
                    require(shared.keys() == test.shared_controls.keys(), "Refresh comparison captures")
                    expected.update(shared)
                    actual = {**test.hashes, **test.shared_controls}
                changed = sorted(p for p in pages if expected[p] != actual[p])
                require(not changed, f"Rendered frames differ: {changed}")
                print(f"All {len(pages)} comparable RGB checksums match")
        finally:
            win.finish()
    print("PadRelay editor checks passed")


if __name__ == "__main__":
    main()
