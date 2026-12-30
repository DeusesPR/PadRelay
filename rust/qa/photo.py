#!/usr/bin/env python3
"""Click every control on the picture of the controller, in the editor and in the test."""

import argparse
import tempfile
import time
from pathlib import Path

from editor_ui import Editor, Window, require, until

# Fixed 1360 x 810 window. Measured on the plain photographs, independent of
# the hit tests: name in the saved file, center, radius of its outline.
CONTROLS = (
    ("back", 178, 327, 20),
    ("guide", 258, 357, 20),
    ("start", 338, 327, 20),
    ("up", 120, 338, 24),
    ("down", 120, 378, 24),
    ("left", 100, 358, 24),
    ("right", 141, 358, 24),
    ("x", 370, 357, 20),
    ("y", 396, 333, 20),
    ("a", 397, 382, 20),
    ("b", 423, 358, 20),
    ("quick", 258, 473, 24),
    ("r4", 628, 468, 32),
    ("l4", 881, 469, 32),
    ("r5", 610, 535, 32),
    ("l5", 900, 535, 32),
)
MINT = 40  # how much greener than red a pixel of a pressed outline is


def pick(app):
    for name, x, y, _ in CONTROLS:
        app.click(x, y)
        time.sleep(0.12)
        if name == "guide":
            app.click(1066, 199)  # Steam opens Apps. Switch to Xbox before choosing X.
        app.click(*((1066, 252) if name == "x" else (1226, 252)))  # A or X
        time.sleep(0.12)

    def wrong():
        return [
            name
            for name, *_ in CONTROLS
            if (app.binding(name) or {}).get("output") != ("a" if name == "x" else "x")
        ]

    try:
        until("the last change to save", lambda: not wrong())
    except AssertionError:
        raise AssertionError(f"The picture changed other buttons than {wrong()}")


def marked(app, shot, x, y, radius):
    area = app.region(shot, x - radius, y - radius, 2 * radius, 2 * radius)
    return sum(area[i + 1] > area[i] + MINT for i in range(0, len(area), 3))


def press(app, neutral):
    for name, x, y, radius in CONTROLS:
        app.click(x, y)
        app.park()
        shot = app.frame()
        require(marked(app, shot, x, y, radius) > 20 * app.scale, f"{name} has no outline")
        for other, ox, oy, _ in CONTROLS:
            if other != name:
                # The middle of every other button stays clean.
                require(not marked(app, shot, ox, oy, 4), f"{name} marked {other}")
        app.click(x, y)
    app.park()
    require(
        app.region(app.frame(), 20, 260, 980, 380) == app.region(neutral, 20, 260, 980, 380),
        "A released button left a mark on the picture",
    )


def move(app, neutral):
    app.click(1190, 216)  # Movement
    for dx, dy in [(-1, -1), (1, 1), (-1, 0), (0, 1)]:
        app.click(1086 + dx * 40, 304 + dy * 40)
        app.park()
        shot = app.frame()
        require(
            app.region(shot, 162, 356, 60, 60) != app.region(neutral, 162, 356, 60, 60),
            "The left stick did not move",
        )
        require(
            app.region(shot, 294, 356, 60, 60) == app.region(neutral, 294, 356, 60, 60),
            "Moving the left stick changed the right one",
        )
    # A click alone misses rebuilt sliders that let go of the pointer as soon
    # as their value changes. Check both sides of the thumb during one drag.
    for name, y in (("L2", 382), ("R2", 418)):

        def check(x, y=y, name=name):
            shot = app.frame()
            for at, filled in ((x - 24, True), (x + 24, False)):
                if 1074 <= at <= 1278:
                    r, g, _ = app.region(shot, at, y, 1, 1)[:3]
                    require((r - g > 65) == filled, f"{name} stopped following at {x}")

        app.app.drag(app.px(1115), app.px(y), "press")
        try:
            check(1115)
            for x in (1232, 1140, 1184):
                app.app.drag(app.px(x), app.px(y), "move")
                check(x)
        finally:
            app.app.drag(app.px(1184), app.px(y), "release")
        for key, x in (("End", 1280), ("Home", 1072)):
            app.app.key(key)
            check(x)
        app.app.key("End")
    app.park()
    app.frame("photo-moved")
    app.click(1112, 559)  # Let go of everything
    app.park()
    time.sleep(0.5)
    require(
        app.region(app.frame("photo-rest"), 20, 260, 980, 380) == app.region(neutral, 20, 260, 980, 380),
        "Letting go left a stick or trigger out of place",
    )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--scale", type=float, choices=(1, 1.25, 1.5, 2), default=1)
    parser.add_argument("--output", type=Path)
    options = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="padrelay-photo-") as home:
        win = Window(options.exe, home, options.scale)
        try:
            app = Editor(win, options)
            win.start()
            app.size(1360, 810)
            time.sleep(1)
            app.click(870, 142)  # Test controls
            app.park()
            time.sleep(1)
            neutral = app.frame("photo-test")
            press(app, neutral)
            move(app, neutral)
            require(not app.file.exists(), "Testing changed the controls")
            app.click(962, 142)  # Done
            time.sleep(0.3)
            pick(app)
            app.park()
            app.frame("photo-picked")
            print(f"{len(CONTROLS)} buttons, a stick and both triggers passed at {options.scale:g}x")
        finally:
            win.finish()


if __name__ == "__main__":
    main()
