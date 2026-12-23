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
    ("L1 front", 222, 124, 247, 247, 34),
    ("View", 314, 124, 312, 276, 20),
    ("Steam", 406, 124, 408, 312, 20),
    ("Menu", 498, 124, 504, 276, 20),
    ("R1 front", 590, 124, 568, 247, 34),
    ("Left", 141, 167, 214, 315, 24),
    ("Up", 190, 167, 242, 287, 24),
    ("Down", 239, 167, 241, 339, 24),
    ("Right", 288, 167, 270, 313, 24),
    ("X", 525, 167, 542, 311, 20),
    ("Y", 573, 167, 573, 285, 20),
    ("A", 623, 167, 574, 342, 20),
    ("B", 672, 167, 606, 314, 20),
    ("LS", 222, 700, 329, 345, 35),
    ("L pad", 314, 700, 304, 451, 69),
    ("Quick", 406, 700, 408, 451, 27),
    ("R pad", 498, 700, 511, 451, 69),
    ("RS", 590, 700, 487, 345, 35),
    ("R1 back", 868, 124, 878, 240, 41),
    ("R2", 935, 124, 876, 263, 41),
    ("L2", 1150, 124, 1214, 263, 41),
    ("L1 back", 1217, 124, 1212, 240, 41),
    ("R grip", 812, 700, 802, 492, 73),
    ("R5", 904, 700, 871, 528, 33),
    ("R4", 996, 700, 893, 448, 35),
    ("L4", 1088, 700, 1197, 448, 35),
    ("L5", 1180, 700, 1219, 528, 33),
    ("L grip", 1272, 700, 1288, 492, 73),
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
        home = round(780 * scale), round(30 * scale)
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

    # The white hover rim is distinct from a coral selection. Both have
    # the same coral lead. Check the native BGRA surface before conversion.
    tx, ty, r = round(cx * scale), round(cy * scale), round(radius * scale)

    def white(i):
        return min(sample[i : i + 3]) > 196 and sample[i] > bare[i] + 32

    require(
        any(
            white(4 * (j * w + k))
            for j in range(ty - r, ty + r)
            for k in range(tx - r, tx + r)
        ),
        f"{name} hover rim is missing",
    )

    # Flood from one visible pixel of the outline to the edge of the key.
    # Include antialiased pixels but exclude the photograph and label text.
    def marked(n):
        i = 4 * n
        if i < 0 or i >= len(sample):
            return False
        # The Steam line crosses a white LED. On saturated pixels only
        # the green and blue channels change under a coral stroke.
        return (
            sample[i + 2] - sample[i + 1] > bare[i + 2] - bare[i + 1] + 14
            or sample[i] > bare[i] + 14
        )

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

    edge = round((y + (18 if y < cy else -18)) * scale)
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


def check_targets(app, bare, control):
    name, x, y, cx, cy, _ = control
    # A pressed label can change its own shade. It must never change
    # the opacity of the line or highlight on the controller itself.
    stride = app.dimensions[0] * 4
    artwork = slice(stride * app.px(192), stride * app.px(676))
    expected = None
    for px, py in ((x, y), (cx, cy)):
        with highlight(app.app, app.px(px), app.px(py), app.scale):
            for retry in range(5):
                try:
                    frame = app.app.snapshot()
                    connected(frame, bare, app.scale, control)
                    if expected is None:
                        expected = frame[artwork]
                    else:
                        require(
                            memoryview(frame)[artwork] == expected,
                            f"{name} label and photo highlights differ",
                        )
                    break
                except AssertionError:
                    if retry == 4:
                        raise
                    time.sleep(0.06)


def front(app):
    app.click(1254, 785)
    app.park()
    time.sleep(0.65)
    neutral = app.frame()
    # The single-face Steam link comes from the right-hand column. A
    # direct path would run through the names stamped on X and B.
    with highlight(app.app, app.px(1309), app.px(262), app.scale):
        steam = app.frame()
        require(
            app.region(steam, 697, 255, 54, 54)
            != app.region(neutral, 697, 255, 54, 54),
            "Steam did not highlight",
        )
        for point in [(876, 282), (947, 284), (910, 250), (911, 316), (832, 243)]:
            x, y = point
            box = (x - 14, y - 12, 28, 24)
            require(
                app.region(steam, *box) == app.region(neutral, *box),
                f"Steam wire obscures button at {point}",
            )


def motion(app):
    # Test > Front > Movement is available without a controller or driver.
    # Read the native client surface after the simulated mapper has settled.
    app.open("test")
    app.click(1254, 785)  # Front
    app.click(1184, 141)  # Movement
    app.park()
    time.sleep(0.45)
    neutral = app.frame()
    art = (235, 205, 625, 455)
    for dx, dy in [(-1, -1), (1, 1), (-1, 0), (0, 1)]:
        app.click(1078 + dx * 46, 224 + dy * 46)
        app.park()
        shot = app.frame()

        def ink(n, shot=shot):
            i = 3 * n
            return 0 <= i < len(shot) and shot[i + 1] - shot[i] > 22

        # Measure the left and right rim from a known point on the cap.
        # The cap centre must follow the drag. The wire should track it
        # and start just beyond the longer line of the side label.
        name = f"LS {dx},{dy}"
        cx = 454 + dx * (14 if dy else 20)
        cy = 328 + dy * (13 if dx else 18)
        line = app.px(cy) * app.dimensions[0] + app.px(cx)
        offsets = [i for i in range(-app.px(46), app.px(46) + 1) if ink(line + i)]
        for sign in [-1, 1]:
            require(
                any(app.px(27) <= sign * i <= app.px(41) for i in offsets),
                f"{name} rim did not move",
            )
        require(
            all(abs(i) > app.px(22) for i in offsets), f"{name} has a filled centre"
        )
        follow(name, app.scale, ink, (cx, cy, 46), 360, app.px(682), 7)
        require(
            app.region(shot, 596, 286, 84, 84) == app.region(neutral, 596, 286, 84, 84),
            "Moving LS changed RS",
        )
    app.click(1244, 262)  # Release
    app.park()
    require(
        app.region(app.frame(), *art) == app.region(neutral, *art),
        "Stick failed to return to the unmarked photo",
    )


def levers(app):
    # Base controls > Test > Both. The two stages of each trigger must
    # share a face. Pulling farther moves the lip, not the top seam.
    app.click(1074, 141)  # Buttons
    app.click(1195, 785)  # Both

    def capture():
        app.park()
        return app.frame()

    # Returning from the front-only view requests a new image size. Allow
    # the HD worker to replace the preview before comparing exact pixels.
    time.sleep(1.4)
    neutral = capture()
    for soft in (True, False):
        r2 = 740 if soft else 669
        l2 = 882 if soft else 811
        app.click(r2, 124)
        app.click(l2, 124)
        if soft:
            app.click(811, 700)
            app.click(669, 700)
        else:
            app.click(740, 700)
            app.click(882, 700)
        shot = capture()

        def ink(n, shot=shot):
            i = 3 * n
            return 0 <= i < len(shot) and shot[i + 1] - shot[i] > 18

        def span(x):
            return [
                y
                for y in range(app.px(290), app.px(336))
                if ink(y * app.dimensions[0] + app.px(x))
            ]

        rt = span(655)
        lt = span(898)
        require(
            lt and rt and abs(lt[0] - rt[0]) <= app.px(2),
            "Trigger seam moved or missing",
        )
        travel = (lt[-1] - rt[-1]) * (1 if soft else -1)
        require(
            app.px(2) <= travel <= app.px(7),
            f"Partial and full travel differ by {travel} pixels",
        )
        for name, lx, sy, cx, cy in [
            ("R2", r2, 142, 655, 309),
            ("L2", l2, 142, 898, 309),
            ("L4", 811, 682, 884, 443) if soft else ("R4", 740, 682, 667, 443),
            ("R5", 669, 682, 650, 499) if soft else ("L5", 882, 682, 901, 499),
        ]:
            center = app.dimensions[0] * app.px(cy) + app.px(cx)
            for dy in range(-app.px(4), app.px(4) + 1):
                for dx in range(-app.px(4), app.px(4) + 1):
                    require(
                        not ink(center + app.dimensions[0] * dy + dx),
                        f"{name} marked inside",
                    )
            follow(name, app.scale, ink, (cx, cy, 31), lx, app.px(sy), 33)
        app.click(1182, 385)  # Release all on an unmodified Base layout
        crop = (562, 270, 430, 310)
        require(
            app.region(capture(), *crop) == app.region(neutral, *crop),
            "Release left an imprint on the rear photo",
        )


def buttons(app):
    # After the lever test the split map is back at rest. Sink a stick
    # without tilting it, a trackpad without touching it and adjacent
    # shoulder, D-pad and face buttons. The contact surfaces should move
    # while the printed artwork retains its original colors.
    neutral = app.frame()
    for point in [(147, 124), (177, 167), (147, 700), (232, 700), (458, 167)]:
        app.click(*point)
    app.park()
    shot = app.frame()

    def ink(n):
        i = n * 3
        return 0 <= i < len(shot) and shot[i + 1] > shot[i] + 18

    for name, cx, cy, radius, inside, lx, edge in [
        ("LS", 261, 368, 29, 11, 147, 682),
        ("L pad", 243, 444, 49, 23, 232, 682),
        ("Up", 198, 326, 15, 4, 177, 186),
        ("A", 438, 366, 16, 4, 458, 186),
    ]:
        follow(name, app.scale, ink, (cx, cy, radius), lx, app.px(edge), 35)
        box = (cx - inside, cy - inside, inside * 2, inside * 2)
        cap = app.region(shot, *box)
        require(cap != app.region(neutral, *box), f"{name} cap did not move")
        require(
            all(cap[i + 1] < cap[i] + 16 for i in range(0, len(cap), 3)),
            f"{name} has ink inside the rim",
        )
    for box in [(193, 340, 10, 10), (347, 343, 54, 50)]:
        require(
            app.region(shot, *box) == app.region(neutral, *box),
            f"A press changed the rocker hub or resting stick at {box}",
        )
    app.click(1182, 410)  # Release all
    app.park()
    crop = (115, 290, 405, 285)
    require(
        app.region(app.frame(), *crop) == app.region(neutral, *crop),
        "Release left a depressed control on the front photo",
    )


def slider_drag(app):
    app.click(1184, 141)
    # A click alone misses rebuilt controls that release the pointer or
    # keyboard focus as soon as the bound value changes. Check the track
    # on each side of the thumb during the same uninterrupted drag.
    for name, y in (("L2", 302), ("R2", 338)):

        def check(x, y=y, name=name):
            shot = app.frame()
            for at, expected in ((x - 24, True), (x + 24, False)):
                if 1064 <= at <= 1278:
                    r, g, _ = app.region(shot, at, y, 1, 1)[:3]
                    require(
                        (r - g > 65) == expected,
                        f"{name} stopped following at {x},{y}: {at} is {r},{g}",
                    )

        app.app.drag(app.px(1105), app.px(y), "press")
        try:
            check(1105)
            for x in (1232, 1130, 1184):
                app.app.drag(app.px(x), app.px(y), "move")
                check(x)
        finally:
            app.app.drag(app.px(1184), app.px(y), "release")
        for key, x in (("End", 1280), ("Home", 1062)):
            app.app.key(key)
            check(x)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument(
        "--scale", type=float, choices=(1, 1.25, 1.5, 1.75, 2, 2.25, 2.5, 3), default=1
    )
    options = parser.parse_args()
    options.output = None
    with tempfile.TemporaryDirectory(prefix="padrelay-photo-") as home:
        win = Window(options.exe, home, options.scale)
        try:
            app = Editor(win, options)
            win.start()
            app.size(1360, 810)
            if sys.platform == "win32":
                win.center_map()
            app.park()
            time.sleep(1)
            bare = win.snapshot()
            errors = []
            for control in CONTROLS:
                try:
                    check_targets(app, bare, control)
                except AssertionError as error:
                    errors.append(str(error))
            require(not errors, " / ".join(errors))
            front(app)
            motion(app)
            levers(app)
            buttons(app)
            slider_drag(app)
            print(
                f"All {len(CONTROLS)} label and photo pairs, live sticks, triggers, paddles, presses, lines, release and slider drags passed at {options.scale:g}x"
            )
        finally:
            win.finish()


if __name__ == "__main__":
    main()
