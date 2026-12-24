#!/usr/bin/env python3
"""Drive a real editor in a disposable desktop, compare rendered controls and verify disk state."""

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
BASE = bytes.fromhex("0f1116")
RAISED = bytes.fromhex("272b36")  # buttons, lists and the open page in the rail
DISABLED = bytes.fromhex("1c1f28")
SEGMENT = bytes.fromhex("343a48")  # the active part of Both / Front / Back
SELECTED = bytes.fromhex("3b262c")  # a chosen control or action
CORAL = bytes.fromhex("ff7767")
MINT = bytes.fromhex("6ce7bf")
PAGES = ("controls", "test", "layouts", "games", "tools", "settings", "guide")


def bgra(color):
    return color[::-1]


def coral(area):
    """Count the pixels of a primary button. Its face is a gradient around CORAL."""
    return sum(
        r > 245 and 95 < g < 150 and 90 < b < 130
        for r, g, b in zip(area[::3], area[1::3], area[2::3])
    )


def require(condition, message):
    if not condition:
        raise AssertionError(message)


def read_change(path, previous, action):
    # A stable frame can be the old paint while Save is still syncing the
    # file. Check the first committed change after one click. Never retry it.
    deadline = time.monotonic() + 5
    while time.monotonic() < deadline:
        if path.is_file():
            saved = json.loads(path.read_bytes())
            if saved != previous:
                return saved
        time.sleep(0.05)
    raise AssertionError(f"{action} did not save a change to {path.name}")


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
    def __init__(self, app, options):
        self.app = app
        self.output = options.output
        self.scale = options.scale
        self.dimensions = None
        self.file = app.home / "PadRelay-Next" / "preferences.json"
        self.hashes = {}
        self.controller_art = None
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

    def rail(self, page):
        """Center of a page in the rail on the left, as laid out by Rail in shell.slint."""
        w, h = (v / self.scale for v in self.dimensions)
        row, top, bottom = (64, 72, 10) if h >= 600 else (min(48, (h - 52) / 7), 46, 2)
        i = PAGES.index(page)
        return (
            33 if w < 1000 else 44,
            top + row * (i + 0.5) if i < 5 else h - bottom - row * (6.5 - i),
        )

    def open(self, page):
        self.click(*self.rail(page))

    def park(self):
        """Move the pointer off every control, so nothing is drawn as hovered."""
        self.app.hover(self.px(3), self.px(3))

    def frame(self, name=None, *, page=None):
        w, h = self.app.size()
        require((w, h) == self.dimensions, f"Window changed size at {name}")
        # Wait for a stable paint. In debug builds the full resolution controller
        # photographs sometimes arrive a few frames after the initial thumbnails.
        if name in (
            "controls",
            "practice",
            "practice-complete",
            "practice-small",
            "steam-button",
            "compact",
            "controller-input",
            "binding",
            "laptop-press",
            "scaled-desktop",
            "scaled-notebook",
            "laptop",
            "laptop-back",
            "laptop-test",
            "laptop-guide",
            "laptop-edit",
            "resized",
            "oled",
        ):
            time.sleep(1.4)
        # The controller back is unchanged between these full-width views.
        # After a restart or a switch from the inspector, don't mistake two
        # frames of the same scaled preview for the finished artwork.
        same_map = name in ("profile-selected", "reassigned", "layout-draft")
        last = None
        for _ in range(32):
            time.sleep(0.16)
            raw = self.app.snapshot()
            if raw == last:
                # A slow repaint can leave the previous view on screen for
                # several samples. Require the open page in the rail or a
                # disabled Save button before comparing the unmodified frame.
                if page:
                    _, y = self.rail(page)
                    if bgra(RAISED) not in self.region(raw, 8, y - 4, 3, 8, channels=4):
                        continue
                if name in ("saved", "reassigned"):
                    x = 876 if name == "saved" else 1142
                    face = self.region(raw, x, 13, 15, 4, channels=4)
                    if not self.file.is_file() or bgra(DISABLED) not in face:
                        continue
                if name == "controls" or same_map:
                    art = self.region(raw, 940, 330, 200, 140, channels=4)
                    if same_map and art != self.controller_art:
                        continue
                    self.controller_art = art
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
            print(f"{name:15} {w}x{h}  {digest[:12]}", flush=True)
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

    def practice(self, home):
        """Real control geometry, lesson mapper and exit, without saving."""
        # The lesson must also open while Test is on.
        self.open("test")
        self.open("guide")
        self.click(660, 550)  # Try a remap
        self.park()
        initial = self.frame("practice")
        body = (950, 270, 390, 290)
        self.click(685, 452)  # L4 in the photo
        self.park()
        choosing = self.frame("practice-button")
        require(
            self.region(choosing, *body) != self.region(initial, *body),
            "Practice did not recognize the L4 paddle",
        )
        self.click(1003, 472)  # Xbox A
        self.click(554, 700)  # L4 label must exercise that mapping
        self.park()
        complete = self.frame("practice-complete")
        require(
            self.region(complete, 950, 270, 390, 100).count(MINT) > 900,
            "Practice did not return Xbox A",
        )
        self.size(800, 400)
        small = self.region(self.frame("practice-small"), 500, 262, 270, 4)
        require(
            all(small[i] > 240 and small[i + 1] < 160 for i in range(0, len(small), 3)),
            "Practice lost the Edit button at minimum size",
        )
        self.size(1360, 810)
        self.click(1144, 478)  # Edit L4 for real
        self.park()
        opened = self.frame()
        require(
            SELECTED in self.region(opened, 780, 682, 62, 36)
            and SELECTED not in self.region(opened, 1022, 283, 320, 150),
            "Opening the lesson paddle did not leave it unassigned",
        )
        self.click(1297, 100)  # Done
        self.click(406, 124)  # Steam defaults to Guide and warns about Game Bar.
        self.park()
        self.frame("steam-button")
        self.click(1297, 100)
        self.park()
        closed = self.frame()
        save = (1080, 8, 270, 44)
        require(
            self.region(closed, *save) == self.region(home, *save) and not self.file.exists(),
            "Practice dirtied or saved the real layout",
        )

    def verify(self):
        self.app.start()
        self.size(1360, 810)
        start = self.frame("controls")
        self.practice(start)
        # View -> Use as a set shortcut -> Edit buttons -> L4 -> Xbox X -> Rapid
        for point in [
            (314, 124),
            (1182, 150),
            (1222, 542),
            (1088, 700),
            (1222, 300),
            (1222, 470),
        ]:
            self.click(*point)
        self.park()
        rapid = self.frame("binding")
        rear_photo = (690, 300, 160, 140)
        rear_detail = self.region(rapid, *rear_photo)
        # The line ends at the rim. Even the dim stamped L4 inside must
        # match the untouched photo, with no tint or dot in Edit or Test.
        stamp = (879, 433, 12, 16)
        self.click(740, 700)  # R4, same size artwork
        bare_paddle = self.region(self.frame(), *stamp)
        require(
            self.region(rapid, *stamp) == bare_paddle,
            "The L4 connector or highlight covers the paddle",
        )
        self.click(885, 441)  # Pick L4 itself through the transparent center.
        # An already selected paddle should remain identical after a hover.
        paddle = (862, 414, 44, 54)
        rim = self.region(rapid, *paddle)
        require(
            sum(rim[i] > rim[i + 1] + 80 for i in range(0, len(rim), 3)) > 50,
            "L4 did not get the coral selection outline",
        )
        for x, y in [(811, 700), (912, 392), (1060, 690)]:
            self.app.hover(self.px(x), self.px(y))
            require(
                self.region(self.frame(), *paddle) == rim,
                "The L4 highlight changed after repaint",
            )
        set_name = (456, 16, 80, 28)
        require(
            self.region(start, *set_name) != self.region(rapid, *set_name),
            "Button set to edit still displays Base after creating Custom",
        )
        self.press_settings()
        # Common effective sizes on laptops using display scaling. A
        # resize must not shift a Rapid binding to a different Xbox tile.
        self.size(1280, 642)
        self.park()
        desktop = self.frame("scaled-desktop")
        require(
            SELECTED in self.region(desktop, 1108, 216, 68, 26)
            and SELECTED in self.region(desktop, 1108, 384, 68, 26),
            "Xbox X or Rapid moved out of view in the four-row inspector",
        )
        # Both outer labels need space for their remap and shortcut markers.
        for x in (91, 493, 509, 911):
            strip = self.region(desktop, x, 108 if x < 506 else 523, 10, 24)
            require(max(strip) < min(RAISED), "No inset around the map")
        # Save and play must stay inside a full toolbar.
        for w, h in ((1280, 642), (1020, 640), (800, 400)):
            self.size(w, h)
            bar = self.region(self.frame(), w - 6, 12, 5, 24)
            require(bar == bar[:3] * (len(bar) // 3), "Save & play left the window")
        self.size(1092, 540)
        compact = self.frame("scaled-notebook")
        require(
            SELECTED in self.region(compact, 934, 330, 64, 24)
            and SELECTED in self.region(compact, 881, 200, 40, 26)
            and SEGMENT in self.region(compact, 1022, 508, 8, 8),
            "Compact inspector lost Rapid, Xbox X or the active controller face",
        )
        self.size(1360, 810)
        self.open("test")
        self.park()
        testing = self.frame("test")
        require(
            self.region(testing, 1020, 195, 310, 450)
            != self.region(rapid, 1020, 195, 310, 450),
            "Test did not replace the mapping inspector",
        )
        # Exercise the same L4 that we just mapped. The Rapid counter keeps
        # changing, so sample the steady mint label instead of hashing it.
        self.click(811, 700)
        self.park()
        for _ in range(25):
            time.sleep(0.08)
            live = self.app.snapshot()
            if bgra(MINT) in self.region(live, 1019, 488, 201, 20, channels=4):
                break
        else:
            raise AssertionError("L4 did not use Rapid in the selected test set")
        test_paddle = self.region(testing, *stamp)
        require(
            test_paddle == bare_paddle
            and self.region(testing, *rear_photo) == rear_detail,
            "Switching to Test moved the controller photo",
        )
        pressed = self.region(live, *stamp, channels=4)
        require(
            all(pressed[2 - c :: 4] == test_paddle[c::3] for c in range(3)),
            "Live highlights cover the paddle in Test",
        )
        self.click(811, 700)
        self.open("controls")
        self.size(1020, 640)
        self.park()
        self.frame("compact")
        self.open("tools")
        self.park()
        tools = self.frame("tools", page="tools")
        self.check_setup()
        self.check_settings()
        self.open("tools")
        self.click(550, 409)
        self.park()
        controller_input = self.frame("controller-input")
        require(
            self.region(tools, 447, 79, 547, 420)
            != self.region(controller_input, 447, 79, 547, 420),
            "Controller input did not open",
        )
        self.input_setup(controller_input)
        self.open("tools")
        self.click(250, 513)  # Restore a backup
        self.click(920, 116)  # Undo all
        self.park()
        reverted = self.frame("revert")
        self.click(843, 30)
        self.park()
        recovered = self.frame("undo")
        # Only a set has a Shortcut button. The lists beside it change width.
        shortcut = (528, 12, 48, 4)
        require(
            RAISED not in self.region(reverted, *shortcut),
            "Undo all left the new set selected",
        )
        require(
            RAISED in self.region(recovered, *shortcut),
            "Undo did not restore the selected set",
        )
        require(not self.file.exists(), "Unsaved draft reached disk")
        self.click(873, 30)
        self.frame("saved")
        saved = json.loads(self.file.read_bytes())
        sets = saved["default"]["sets"]
        require(
            len(sets) == 1
            and sets[0]["name"] == "Custom"
            and sets[0]["hold"] == "back",
            "Wrong or missing shortcut",
        )
        require(
            sets[0]["changes"]["l4"]
            == {"output": "x", "mode": "rapid-held", "rate": 10},
            "Rapid edit did not survive Undo all",
        )
        require(not saved.get("games"), "Unexpected game profile")

        self.app.stop()
        self.app.start()
        self.size(1360, 810)
        self.click(504, 30)  # Set
        self.click(504, 120)
        self.park()
        reopened = self.frame()
        require(
            self.region(reopened, *set_name) == self.region(rapid, *set_name),
            "Saved set could not be reselected after restart",
        )
        if sys.platform == "linux":
            self.keyboard()
        require(
            saved == json.loads(self.file.read_bytes()),
            "Browsing controls modified the saved profile",
        )
        self.move_shortcut(saved)
        self.handoff(saved, start)
        self.laptop()
        # Restoring Both must request the full-size image for the previously
        # hidden face too. A thumbnail stretched to this size is very blurry.
        self.size(1360, 810)
        # A busy computer shows the preview for a moment longer.
        for _ in range(4):
            if self.region(resized := self.frame("resized"), *rear_photo) == rear_detail:
                break
        require(
            self.region(resized, *rear_photo) == rear_detail,
            "The rear photo did not return to full resolution",
        )
        self.display_options()
        self.arrows()
        self.game_profiles()
        if self.output:
            (self.output / "frames.json").write_text(
                json.dumps(self.hashes, indent=2) + "\n", encoding="utf-8"
            )

    def display_options(self):
        before = self.file.read_bytes()
        path = self.file.with_name("padrelay-next-display.json")
        maximized, motion_switch = (1076, 584), (1076, 641)
        self.open("settings")
        self.frame(page="settings")
        previous = json.loads(path.read_bytes()) if path.exists() else None
        self.click(*maximized)
        value = read_change(path, previous, "Open maximized")
        self.frame()
        require(value["open_maximized"] is True, "Open maximized did not turn on")
        fixed = sys.platform == "win32" and self.app.desktop_reduces_motion()
        self.click(*motion_switch)
        self.frame()
        motion = (
            json.loads(path.read_bytes())
            if fixed else read_change(path, value, "Reduce motion")
        )
        require(
            motion == {**value, "reduce_motion": not fixed},
            "Reduce motion did not respect desktop settings or changed another preference",
        )
        self.click(*motion_switch)
        self.frame()
        restored = (
            json.loads(path.read_bytes())
            if fixed else read_change(path, motion, "Reset motion")
        )
        require(restored == value, "Reduce motion did not reset")
        if sys.platform == "win32":
            self.app.stop()
            self.app.start()
            self.app.check_maximized()
            self.app.stop()
            # Keep keyboard and popup interaction off the user's desktop.
            path.write_text(
                '{"contrast":true,"open_maximized":false}', encoding="utf-8"
            )
        else:
            # The private Xvfb server has no window manager to maximize with.
            self.click(*maximized)
            normal = read_change(path, value, "Restore window size")
            self.frame()
            self.click(1075, 533)
            self.frame()
            value = read_change(path, normal, "OLED")
            require(
                value["contrast"] is True and value["open_maximized"] is False,
                "OLED and Open maximized are not independent",
            )
            self.app.stop()
        self.app.start()
        self.size(1360, 810)
        # X11 retains the pointer position from the popup across a restart.
        self.park()
        oled = self.frame("oled")
        # The empty part of the rail turns fully black.
        require(
            not any(self.region(oled, 10, 420, 60, 200)),
            "OLED selection was lost after restarting",
        )
        require(
            self.file.read_bytes() == before,
            "Display options changed a saved player profile",
        )

    def arrows(self):
        """The D-pad sends arrow keys, Return and Escape. Use only those."""
        path = self.file.with_name("padrelay-next-display.json")
        before = json.loads(path.read_bytes())
        controls = self.frame()
        # Down the rail to Settings, then across to the closest switch.
        for key in ("Down",) * 6 + ("Return", "Right", "Up", "Up", "Up"):
            self.app.key(key)
        self.frame("arrows")
        self.app.key("Return")
        off = read_change(path, before, "Pick a switch with the arrow keys")
        # The file can leave out settings that still have their default.
        require(
            off["play_on_switch"] is False and off.items() >= before.items(),
            "The arrow keys reached a different switch",
        )
        self.app.key("Return")
        require(
            read_change(path, off, "Pick the switch again") == {**off, "play_on_switch": True},
            "The switch did not return",
        )
        self.app.key("Escape")
        # Back on the map, open a control and leave it again.
        for key in ("Left", "Return"):
            self.app.key(key)
        picked = self.frame("arrows-control")
        require(
            self.region(picked, 1030, 100, 300, 300)
            != self.region(controls, 1030, 100, 300, 300),
            "The arrow keys did not open a control",
        )
        self.app.key("Escape")
        require(
            self.region(self.frame(), 1030, 100, 300, 300)
            == self.region(controls, 1030, 100, 300, 300),
            "Escape did not return to the map",
        )
        # The focus goes along into the panel and back to the same control.
        self.app.key("Return")
        require(
            self.region(self.frame(), 1030, 60, 300, 600)
            == self.region(picked, 1030, 60, 300, 600),
            "The focus did not come back to the control",
        )
        self.app.key("Down")
        require(
            self.region(self.frame(), 1030, 60, 300, 600)
            != self.region(picked, 1030, 60, 300, 600),
            "The focus did not go into the panel",
        )
        self.app.key("Escape")
        self.frame()

    def check_settings(self):
        self.open("settings")
        self.size(800, 450)
        self.park()
        top = self.frame(page="settings")
        # The scroll bar has a strip of its own. Nothing may reach under it.
        gutter = self.region(top, 782, 64, 8, 330)
        require(
            gutter == BASE * (len(gutter) // 3),
            "The scroll bar overlaps the settings",
        )
        require(
            self.region(top, 716, 330, 50, 28).count(MINT) > 500,
            "Play when I switch to a saved game is not on by default",
        )
        self.app.hover(self.px(400), self.px(200))
        self.app.scroll(30)
        self.park()
        end = self.frame()
        require(
            bytes.fromhex("ff9dab") in self.region(end, 640, 300, 140, 100),
            "Quit cannot be reached by scrolling",
        )
        self.size(1020, 640)

    def check_setup(self):
        self.click(250, 409)
        # Reports contain platform-specific driver/access results, so do not
        # store or compare this frame. Check that both actions and the first
        # result are drawn even when the clipboard text spans several lines.
        for _ in range(8):
            result = self.frame()
            if all(
                max(self.region(result, *area)) > 180
                for area in [
                    (728, 88, 104, 22),
                    (902, 88, 88, 22),
                    (168, 148, 650, 58),
                ]
            ):
                break
        else:
            raise AssertionError("Check setup header or results did not fit")
        if sys.platform == "linux":
            # Only the private Xvfb display has an isolated clipboard.
            self.click(780, 99)
            summary = self.app.copied_summary()
            require(
                summary.startswith("PadRelay Setup Check\n")
                and "Offline preview" in summary,
                "Copy summary did not copy a full setup report",
            )

    def move_shortcut(self, saved):
        self.open("controls")  # Return to the map.

        def choose_existing():
            self.click(996, 700)  # R4
            self.click(1182, 150)  # Use as a set shortcut
            self.click(1182, 162)
            self.click(1182, 252)  # Custom, formerly assigned to View
            self.click(1305, 494)  # Keep tap at 250 ms
            self.click(1326, 450)  # One step more, 260 ms

        choose_existing()
        self.click(1059, 542)  # Cancel
        self.click(1184, 30)  # Save would be enabled if the draft changed.
        require(
            json.loads(self.file.read_bytes()) == saved,
            "Canceling a shortcut edit changed the saved set",
        )
        self.open("controls")
        choose_existing()
        self.click(1222, 542)  # Edit buttons
        self.app.relaunch()
        require(
            json.loads(self.file.read_bytes()) == saved,
            "Moving a shortcut bypassed Save",
        )
        self.click(1152, 30)
        self.frame("reassigned")
        saved["default"]["sets"][0].update(hold="r4", delay=260)
        require(
            json.loads(self.file.read_bytes()) == saved,
            "Moving a shortcut changed its set, mappings or feedback",
        )

    def handoff(self, saved, initial):
        """The terminal's editor action preserves its game or reviews a file."""
        self.app.stop()
        game = {
            "name": "Harbor racing",
            "executables": [str(self.app.home / "Library" / "Harbor.exe")],
            "profile": saved["default"],
        }
        saved["games"] = [game]
        self.file.write_text(json.dumps(saved), encoding="utf-8")
        self.app.start(handoff=("--edit-profile", "1"))
        self.size(1360, 810)
        selected = self.frame("profile-selected")
        active = (200, 14, 130, 32)
        require(
            self.region(initial, *active) != self.region(selected, *active),
            "Opening a saved game fell back to Default",
        )
        self.app.stop()
        path = self.app.home / "Harbor controls.json"
        sample = {
            "format": "padrelay-layout-1",
            "Title": "Harbor controls",
            "Profile": {"bindings": {"a": {"output": "x", "mode": "held"}}},
        }
        path.write_text(json.dumps(sample), encoding="utf-8")
        original = path.read_bytes()
        self.app.start(handoff=("--review-layout", str(path)))
        self.size(1360, 810)
        changes = self.frame("layout-changes")
        self.click(1186, 182)
        controls = self.frame("layout-controls")
        self.click(1099, 182)
        self.park()
        again = self.frame()
        report = (588, 218, 648, 420)
        require(
            self.region(changes, *report) != self.region(controls, *report)
            and self.region(changes, *report) == self.region(again, *report),
            "Could not switch between changes and all controls",
        )
        # Keep a friend's layout before trying it, and ensure that a second
        # copy cannot replace a file of the same name.
        copy = self.file.parent / "layouts" / "Harbor controls.json"
        prefs = self.file.read_bytes()
        self.click(370, 712)
        self.click(370, 304)  # Cancel
        self.frame()
        require(not copy.exists(), "Cancel wrote a layout")
        self.click(370, 712)
        self.click(370, 246)  # Save to My layouts
        self.frame("layout-saved")
        require(copy.is_file(), "Save a copy skipped the imported file")
        portable = json.loads(copy.read_bytes())
        require(
            portable["format"] == sample["format"]
            and portable["Title"] == sample["Title"]
            and portable["Profile"]["bindings"]["a"]["output"] == "x"
            and not ({"executable", "aliases"} & portable["Profile"].keys())
            and self.file.read_bytes() == prefs
            and path.read_bytes() == original,
            "A local copy changed the source or the player's preferences",
        )
        self.click(370, 712)
        self.click(370, 246)
        self.frame()
        require(
            json.loads(copy.read_bytes()) == portable
            and self.file.read_bytes() == prefs,
            "Duplicate save changed a layout or preferences",
        )
        self.click(370, 252)  # Cancel after the duplicate-name error.
        self.click(355, 108)  # Open My layouts and check the preview again.
        self.park()
        local = self.frame("layout-copy")
        require(
            self.region(local, *report) == self.region(changes, *report),
            "Local copy could not reproduce the imported control changes",
        )
        self.click(1166, 691)
        self.park()
        self.frame("layout-draft")
        require(
            json.loads(self.file.read_bytes()) == saved,
            "Review or Use in editor wrote an unconfirmed draft",
        )
        self.click(1152, 30)
        self.frame()
        after = json.loads(self.file.read_bytes())
        require(
            after["default"]["base"]["a"]["output"] == "x"
            and not after["default"]["sets"]
            and after["games"] == saved["games"]
            and path.read_bytes() == original,
            "Saving the reviewed controls changed the wrong profile or source file",
        )

    def laptop(self):
        """Exercise every edge of the map at the smallest supported size."""
        self.open("controls")
        self.size(800, 400)
        self.park()
        before = self.file.read_bytes()
        controls = self.frame("laptop")
        targets = [
            (745, 16, 30, 16),
            (100, 80, 30, 14),
            (740, 80, 30, 14),
            (85, 317, 50, 14),
            (745, 317, 45, 14),
        ]
        for area in targets:
            require(
                max(self.region(controls, *area)) > 114,
                f"Missing map or toolbar at {area}",
            )
        # A was remapped to Xbox X by the preceding import. A click in Test
        # must reveal the input and the output without scrolling the sidebar.
        self.open("test")
        self.park()
        idle = self.frame()
        self.click(408, 118)
        self.park()
        held = self.frame("laptop-test")
        for area in [(588, 143, 120, 18), (588, 166, 120, 20)]:
            require(
                self.region(idle, *area) != self.region(held, *area),
                f"Test readout did not change at {area}",
            )
        self.open("guide")
        self.park()
        guide = self.frame("laptop-guide")
        require(
            max(self.region(guide, 90, 66, 135, 18)) > 170,
            "Guide actions are below the fold",
        )
        self.open("tools")
        self.park()
        tools = self.frame("laptop-tools", page="tools")
        require(
            max(self.region(tools, 134, 262, 118, 18)) > 190,
            "Last Tools row did not fit",
        )
        self.click(667, 210)
        self.park()
        initial = self.frame("laptop-players")
        fields = [(505, 108 + 60 * i, 200, 20) for i in range(4)]
        for area in fields:
            require(max(self.region(initial, *area)) > 175, "Missing player profile")
        self.click(640, 118)
        self.click(640, 206)  # Pin the first pad to the shared controls
        self.park()
        pinned = self.frame()
        changes = [
            self.region(initial, *area) != self.region(pinned, *area) for area in fields
        ]
        require(changes == [True, False, False, False], "Wrong pad changed")
        self.click(514, 24)  # All automatic
        self.park()
        auto = self.frame()
        for area in fields:
            require(
                self.region(initial, *area) == self.region(auto, *area),
                "Could not reset player profiles in the small window",
            )
        require(
            before == self.file.read_bytes(), "A session override changed the library"
        )
        self.open("games")
        managed = self.frame()  # Contains the test desktop’s local game path.
        require(
            max(self.region(managed, 340, 66, 90, 26)) > 188,
            "Games not visible at minimum height",
        )
        self.open("controls")

        # The inspector focuses on the selected face at this width. Two faces
        # would push it off the edge, so Both waits for Done, which restores
        # the full-map preference.
        def selected(image, x):
            return SEGMENT in self.region(image, x, 372, 6, 16)

        both, front, back = 625, 681, 736
        self.click(587, 324)
        self.park()
        rear = self.frame("laptop-back")
        require(selected(rear, back), "R4 did not reveal Back")
        require(
            max(self.region(rear, 622, 372, 50, 18)) < 60,
            "Both was offered without room for it",
        )
        self.click(745, 80)
        require(selected(self.frame(), both), "Done did not restore the full map")
        self.click(378, 118)
        self.click(661, 209)
        edit = self.frame("laptop-edit")
        require(selected(edit, front), "A did not reveal Front")
        require(
            max(self.region(edit, 755, 280, 24, 14)) > 185,
            "The last Xbox tile is below the fold",
        )
        require(
            self.file.read_bytes() == before,
            "Changing a button saved before confirmation",
        )
        self.click(661, 24)
        self.frame()
        updated = read_change(self.file, json.loads(before), "Compact save")
        require(
            updated["default"]["base"]["a"]["output"] == "y",
            "Save was unreachable at the minimum size",
        )
        require(
            updated["games"] == json.loads(before)["games"],
            "Compact editing changed a different profile",
        )

    def game_profiles(self):
        # Absolute executable paths and the desktop key driver differ by
        # platform. Compare private draft data here, never save the paths
        # to a frame or publish a screenshot of a user's library.
        self.app.stop()
        self.file.with_name("padrelay-next-display.json").write_text(
            '{"contrast":false,"open_maximized":false}', encoding="utf-8"
        )
        prefs = json.loads(self.file.read_bytes())
        files = [
            self.app.home / "Games" / game
            for game in ("Circuit.exe", "Circuit Copy.exe", "Polar.exe")
        ]
        for file in files:
            file.parent.mkdir(exist_ok=True)
            file.write_bytes(b"game fixture")
        prefs["games"] = [
            {
                "name": "Circuit",
                "executables": [str(files[0]), str(files[1])],
                "profile": prefs["default"],
            },
            {
                "name": "Polar",
                "executables": [str(files[2])],
                "profile": prefs["default"],
            },
        ]
        self.file.write_text(json.dumps(prefs), encoding="utf-8")
        self.app.start()
        self.size(1360, 810)
        self.open("games")
        self.park()
        initial = self.frame(page="games")
        field = (550, 150, 200, 24)
        self.click(1205, 261)
        self.park()
        removed = self.frame()
        require(
            self.region(initial, *field) != self.region(removed, *field),
            "Unlink did not update the linked file count",
        )
        require(
            prefs == json.loads(self.file.read_bytes()),
            "Unlink saved without confirmation",
        )
        self.click(1075, 30)
        self.park()
        undone = self.frame()
        require(
            self.region(initial, *field) == self.region(undone, *field),
            "Undo did not return to the managed profile",
        )
        self.click(1205, 261)
        self.park()
        require(
            self.region(removed, *field) == self.region(self.frame(), *field),
            "Unlink after Undo did not restore the draft file count",
        )
        if sys.platform == "linux":
            self.click(1206, 108)
            self.frame()
            for key in "renamed":
                self.app.key(key)
            self.app.key("Return")
            self.frame()
        require(
            prefs == json.loads(self.file.read_bytes()), "Game change escaped the draft"
        )
        self.click(1152, 30)
        saved = read_change(self.file, prefs, "Game profile")
        expected = prefs["games"]
        expected[0]["executables"] = [str(files[1])]
        if sys.platform == "linux":
            expected[0]["name"] = "renamed"
        require(
            saved["games"] == expected,
            "Saving links changed the wrong file, layout or game",
        )
        require(
            all(f.read_bytes() == b"game fixture" for f in files),
            "Editing a link modified a game file",
        )

    def press_settings(self):
        # Both fields must fit above the footer without scrolling. Changing
        # the rate on the smallest surface must survive a round trip to Actions.
        self.click(1303, 470)
        self.park()
        press = self.frame("press")
        require(
            all(RAISED in self.region(press, 1180, y, 18, 5) for y in (225, 420)),
            "Press style or Also press missing from the desktop inspector",
        )
        self.size(800, 400)
        self.park()
        tiny = self.frame("laptop-press")
        require(
            all(RAISED in self.region(tiny, 699, y, 18, 5) for y in (155, 257)),
            "Press style or Also press missing at minimum height",
        )
        rate = (764, 197, 26, 15)
        self.click(774, 231)
        changed = self.region(self.frame(), *rate)
        require(changed != self.region(tiny, *rate), "Rate + did not increase Rapid")
        self.click(530, 127)
        grid = self.frame()
        require(
            SELECTED in self.region(grid, 590, 196, 36, 26),
            "Actions did not return to Xbox X",
        )
        self.click(602, 126)
        require(self.region(self.frame(), *rate) == changed, "Rapid lost its new rate")
        self.click(495, 231)
        require(
            self.region(self.frame(), *rate) == self.region(tiny, *rate),
            "Rate - did not restore Rapid",
        )
        if sys.platform == "win32":
            self.click(530, 127)
        else:
            self.app.key("Escape")

    def input_setup(self, overview):
        # Exercise setup without Steam or a controller.
        existing = self.file.read_bytes() if self.file.exists() else None
        page = (447, 79, 547, 420)
        self.click(908, 368)  # Fix double input
        self.park()
        game_launch = self.frame("double-input")
        # This is an app preference. A game must never be able to switch it
        # off by supplying a layout. Existing display settings must survive.
        path = self.file.with_name("padrelay-next-display.json")
        before = json.loads(path.read_bytes()) if path.exists() else {
            "contrast": None, "open_maximized": False, "reduce_motion": False, "play_on_switch": True
        }
        require(
            self.region(game_launch, 926, 112, 50, 28).count(MINT) > 500,
            "Automatic double input protection is not on by default",
        )
        self.click(951, 126)
        off = read_change(path, before, "Disable automatic protection")
        require(off == {**before, "protect_input": False}, "Disabling protection changed other options")
        self.frame("double-input-off")
        self.click(951, 126)
        on = read_change(path, off, "Enable automatic protection")
        require(on == {k: v for k, v in off.items() if k != "protect_input"}, "Restoring automatic protection changed other options")
        self.frame()
        require(
            self.region(game_launch, *page) != self.region(overview, *page),
            "The game launch options did not open",
        )
        self.size(800, 400)
        compact = self.frame("double-input-compact")
        for x in (100, 456):
            face = self.region(compact, x, 326, 20, 8)
            require(
                RAISED in face or DISABLED in face,
                "Launch buttons should fit at 800 × 400 without scrolling",
            )
        self.size(1020, 640)
        self.click(125, 30)  # Back
        self.park()
        require(
            self.region(self.frame(), *page) == self.region(overview, *page),
            "Back from Fix double input did not restore Controller input",
        )
        self.click(914, 454)  # Advanced
        self.park()
        advanced = self.frame("advanced-input")
        sources = (107, 120, 423, 330)
        require(
            self.region(advanced, *sources) != self.region(overview, *sources),
            "Advanced input did not open separately",
        )
        self.click(896, 115)  # Watch setup
        self.park()
        time.sleep(0.35)
        self.app.key("End")
        end = self.frame("setup-last")
        # A full track and a stable replay button mean the timer stopped.
        require(
            self.region(end, 36, 535, 820, 24).count(CORAL) > 1500,
            "Could not reach the end of the Steam lesson",
        )
        self.app.key("Home")
        start = self.frame("setup-first")
        require(
            self.region(start, 32, 145, 394, 216)
            != self.region(end, 32, 145, 394, 216),
            "Home did not rewind the tutorial",
        )
        self.size(800, 400)
        self.app.key("Right")
        menu = self.frame("setup-compact")
        self.click(349, 372)  # Next
        self.app.hover(self.px(9), self.px(51))
        browse = self.frame()
        caption = (67, 107, 272, 187)
        require(
            self.region(menu, *caption) != self.region(browse, *caption),
            "Next did not change the step",
        )
        self.click(101, 372)  # Previous
        self.app.hover(self.px(9), self.px(51))
        require(self.frame() == menu, "Previous did not reproduce the same frame")
        self.click(682, 372)  # Back to input
        self.size(1020, 640)
        self.park()
        paused = self.frame()
        require(
            self.region(advanced, *sources) == self.region(paused, *sources),
            "Watching setup changed the input source",
        )
        require(
            self.region(advanced, 818, 98, 158, 34)
            != self.region(paused, 818, 98, 158, 34),
            "A partially watched lesson should offer Resume setup",
        )
        self.click(896, 115)
        self.park()
        time.sleep(0.3)
        self.app.key("End")
        require(self.frame() == end, "Resuming the lesson broke keyboard navigation")
        self.click(920, 594)  # Back to input
        self.park()
        require(self.frame() == advanced, "Completing setup did not reset the lesson")
        self.click(125, 30)  # Back to Controller input
        time.sleep(0.48)
        self.park()
        require(
            self.region(self.frame(), *page) == self.region(overview, *page),
            "Back did not restore the normal controller page",
        )
        after = self.file.read_bytes() if self.file.exists() else None
        require(existing == after, "Setup wrote profile data")
        print("Controller input, Advanced, playback, seeking, resume and return passed")

    def keyboard(self):
        # XTEST is confined to this script's own Xvfb server. The Windows
        # backend never sends keyboard input to the user's session.
        def search(query, down=False):
            self.app.key("f", ctrl=True)
            for char in query:
                self.app.key(char)
            if down:
                self.app.key("Down")
            self.app.key("Return")
            return self.frame()

        l4 = search("rapid")
        gyro = search("gyro")
        rear = search("rear", down=True)
        panel = (1022, 80, 320, 440)
        require(
            self.region(gyro, *panel) != self.region(l4, *panel),
            "Second Ctrl+F missed after selecting a search result",
        )
        require(
            self.region(rear, *panel) == self.region(l4, *panel),
            "Down then Enter did not reopen L4",
        )
        self.app.key("Escape")
        self.app.key("t", ctrl=True)
        self.app.key("t", ctrl=True)
        print("Keyboard search, exact result selection and repeated shortcuts passed")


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
                changed = sorted(
                    k
                    for k in expected.keys() | test.hashes.keys()
                    if expected.get(k) != test.hashes.get(k)
                )
                require(not changed, f"Rendered frames differ: {changed}")
                print("All RGB checksums match")
        finally:
            win.finish()
    print("PadRelay editor checks passed")


if __name__ == "__main__":
    main()
