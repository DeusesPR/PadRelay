#!/usr/bin/env python3
"""Follow every callout on a real, isolated editor surface."""

import argparse
import sys
import tempfile
import time
from contextlib import contextmanager
from pathlib import Path

from editor_ui import Editor, Window, require

# Fixed 1360 × 810 reference window. Coordinates are measured on the
# unmarked photos, independent of the renderer and its hit-test geometry.
# Each entry has a label, label center, button center and search radius.
CONTROLS = (
    ("L1 front", 154, 216, 197, 303, 30),
    ("View", 246, 216, 255, 329, 18),
    ("Steam", 340, 216, 340, 361, 18),
    ("Menu", 432, 216, 425, 329, 18),
    ("R1 front", 526, 216, 482, 303, 30),
    ("Left", 74, 259, 168, 364, 21),
    ("Up", 123, 259, 193, 339, 21),
    ("Down", 172, 259, 192, 385, 21),
    ("Right", 222, 259, 218, 362, 21),
    ("X", 458, 259, 459, 360, 18),
    ("Y", 507, 259, 486, 337, 18),
    ("A", 556, 259, 487, 388, 18),
    ("B", 605, 259, 515, 363, 18),
    ("LS", 154, 678, 270, 390, 31),
    ("L pad", 246, 678, 248, 484, 61),
    ("Quick", 340, 678, 340, 484, 24),
    ("R pad", 432, 678, 431, 484, 61),
    ("RS", 526, 678, 410, 390, 31),
    ("R1 back", 841, 216, 873, 296, 36),
    ("R2", 909, 216, 871, 317, 36),
    ("L2", 1131, 216, 1169, 317, 36),
    ("L1 back", 1199, 216, 1167, 296, 36),
    ("R grip", 788, 678, 806, 519, 65),
    ("R5", 881, 678, 867, 551, 29),
    ("R4", 974, 678, 886, 480, 31),
    ("L4", 1067, 678, 1154, 480, 31),
    ("L5", 1159, 678, 1173, 551, 29),
    ("L grip", 1252, 678, 1234, 519, 65),
)


@contextmanager
def highlight(win, x, y, scale):
    # The hidden Windows desktop cannot own the system cursor. Hold the
    # private window's button down for a stable highlight, then release over
    # empty space to avoid opening the inspector. Xvfb has its own cursor.
    win.hover(x, y)
    if sys.platform == "win32":
        win.pointer(x, y, [(0x201, 1)])
    try:
        yield
    finally:
        home = round(715 * scale), round(25 * scale)
        if sys.platform == "win32":
            win.pointer(*home, [(0x200, 1), (0x202, 0)])
        else:
            win.hover(*home)


def connected(sample, bare, scale, control):
    name, x, y, cx, cy, radius = control
    w = round(scale * 1360)
    center = (round(cy * scale) * w + round(cx * scale)) * 4
    require(
        sample[center : center + 3] == bare[center : center + 3], f"{name} is filled"
    )

    # Flood from one visible pixel of the outline to the edge of the key.
    # Include antialiased pixels but exclude the photograph and label text.
    def marked(n):
        i = 4 * n
        if i < 0 or i >= len(sample):
            return False
        # The Steam line crosses a white LED. On saturated pixels only
        # the green and blue channels change under a coral stroke.
        return sample[i + 2] - sample[i + 1] > bare[i + 2] - bare[i + 1] + 14

    # A line can meet the intended rim perfectly yet cover another key.
    # Keep the central patch of each other control clear too.
    for other, _, _, ox, oy, _ in CONTROLS:
        if other == name:
            continue
        point = w * round(oy * scale) + round(ox * scale)
        span = round(3 * scale)
        if any(
            marked(point + j * w + i)
            for j in range(-span, span + 1)
            for i in range(-span, span + 1)
        ):
            raise AssertionError(f"{name} wire crosses {other}")

    edge = round((y + (19 if y < cy else -19)) * scale)
    follow(name, scale, marked, (cx, cy, radius), x, edge, 40)


def follow(name, scale, marked, control, x, edge, tolerance):
    w = round(scale * 1360)
    cx, cy, radius = control
    tx, ty = round(cx * scale), round(cy * scale)
    seeds = []
    for offset in range(1, round(radius * scale) + 1):
        candidates = [
            w * (ty + offset) + tx,
            w * (ty - offset) + tx,
            w * ty + tx + offset,
            w * ty + tx - offset,
        ]
        seeds = [n for n in candidates if marked(n)]
        if seeds:
            break
    require(seeds, f"{name} outline is missing")
    stack = [seeds[0]]
    seen = set(stack)
    while stack:
        n = stack.pop()
        row, col = divmod(n, w)
        if (
            abs(row - edge) <= max(2, round(scale * 2))
            and abs(col - x * scale) < tolerance * scale
        ):
            return
        for delta in (-w - 1, -w, -w + 1, -1, 1, w - 1, w, w + 1):
            other = n + delta
            if other not in seen and marked(other):
                stack.append(other)
                seen.add(other)
    raise AssertionError(f"{name} line stops short of its outline")


def front(app):
    app.click(1126, 119)
    app.app.hover(app.px(718), app.px(28))
    time.sleep(0.65)
    neutral = app.frame()
    # The single-face Steam link comes from the right-hand column. A
    # direct path would run through the names stamped on X and B.
    with highlight(app.app, app.px(1252), app.px(323), app.scale):
        steam = app.frame()
        require(
            app.region(steam, 652, 282, 54, 54)
            != app.region(neutral, 652, 282, 54, 54),
            "Steam did not highlight",
        )
        for point in [(842, 309), (917, 312), (879, 274), (879, 345), (796, 266)]:
            x, y = point
            box = (x - 14, y - 12, 28, 24)
            require(
                app.region(steam, *box) == app.region(neutral, *box),
                f"Steam wire obscures button at {point}",
            )


def motion(app):
    # Test > Front > Movement is available without a controller or driver.
    # Read the native client surface after the simulated mapper has settled.
    app.click(335, 34)
    app.click(1251, 119)
    app.click(1188, 228)
    time.sleep(0.45)
    neutral = app.frame()
    art = (230, 253, 540, 391)
    for dx, dy in [(-1, -1), (1, 1), (-1, 0), (0, 1)]:
        app.click(1076 + dx * 51, 310 + dy * 51)
        shot = app.frame()

        def ink(n):
            i = 3 * n
            return 0 <= i < len(shot) and shot[i + 1] - shot[i] > 22

        # Measure the left and right rim from a known point on the cap.
        # The cap centre must follow the drag. The wire should track it
        # and start just beyond the longer line of the side label.
        name = f"LS {dx},{dy}"
        cx = 433 + dx * (11 if dy else 15)
        cy = 375 + dy * (10 if dx else 14)
        line = app.px(cy) * app.dimensions[0] + app.px(cx)
        offsets = [i for i in range(-app.px(35), app.px(35) + 1) if ink(line + i)]
        for sign in [-1, 1]:
            require(
                any(app.px(21) <= sign * i <= app.px(31) for i in offsets),
                f"{name} rim did not move",
            )
        require(
            all(abs(i) > app.px(17) for i in offsets), f"{name} has a filled centre"
        )
        follow(name, app.scale, ink, (cx, cy, 35), 193, app.px(568), 5)
        require(
            app.region(shot, 541, 343, 64, 65) == app.region(neutral, 541, 343, 64, 65),
            "Moving LS changed RS",
        )
    app.click(1244, 348)
    require(
        app.region(app.frame(), *art) == app.region(neutral, *art),
        "Stick failed to return to the unmarked photo",
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--scale", type=float, choices=(1, 1.25, 1.5, 2), default=1)
    options = parser.parse_args()
    options.output = None
    with tempfile.TemporaryDirectory(prefix="padrelay-photo-") as home:
        win = Window(options.exe, home, options.scale)
        try:
            app = Editor(win, options)
            win.start()
            app.size(1360, 810)
            win.hover(app.px(715), app.px(25))
            time.sleep(1)
            bare = win.snapshot()
            errors = []
            for control in CONTROLS:
                _, x, y, *_ = control
                with highlight(win, app.px(x), app.px(y), options.scale):
                    for retry in range(5):
                        try:
                            connected(win.snapshot(), bare, options.scale, control)
                            break
                        except AssertionError as e:
                            if retry == 4:
                                errors.append(str(e))
                            else:
                                time.sleep(0.06)
            require(not errors, " / ".join(errors))
            front(app)
            motion(app)
            print(
                f"All {len(CONTROLS)} controls, live stick outlines, lines and release passed at {options.scale:g}x"
            )
        finally:
            win.finish()


if __name__ == "__main__":
    main()
