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

    def frame(self, name=None, *, wait_for_tools=False):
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
            "contrast",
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
                # several samples. Require the selected tab or disabled Save
                # button before comparing the full, unmodified frame.
                if name == "tools" or wait_for_tools:
                    tab = self.region(raw, 25, h / self.scale - 42, 33, 20, channels=4)
                    if bytes.fromhex("2e2c49") not in tab:  # selected Tools, BGRA
                        continue
                if name in ("saved", "reassigned"):
                    x, y = (846, 618) if name == "saved" else (1194, 785)
                    face = self.region(raw, x, y, 15, 5, channels=4)
                    disabled = bytes.fromhex("28201d")  # BGRA on the test surface
                    if not self.file.is_file() or disabled not in face:
                        continue
                if name == "controls" or same_map:
                    art = self.region(raw, 916, 396, 216, 108, channels=4)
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
        self.click(615, 119)  # How to remap
        self.app.hover(self.px(100), self.px(15))
        initial = self.frame("practice")
        body = (935, 320, 380, 275)
        self.click(612, 512)  # L4 in the photo
        self.app.hover(self.px(100), self.px(15))
        choosing = self.frame("practice-button")
        require(
            self.region(choosing, *body) != self.region(initial, *body),
            "Practice did not recognize the L4 paddle",
        )
        self.click(979, 529)  # Xbox A
        self.click(495, 750)  # L4 label must exercise that mapping
        self.app.hover(self.px(100), self.px(15))
        complete = self.frame("practice-complete")
        mint = bytes.fromhex("6ce7bf")
        require(
            self.region(complete, 930, 320, 400, 93).count(mint) > 150,
            "Practice did not return Xbox A",
        )
        self.size(800, 400)
        small = self.frame("practice-small")
        require(
            self.region(small, 488, 260, 296, 60).count(bytes.fromhex("ff7767")) > 750,
            "Practice lost the Edit button at minimum size",
        )
        self.size(1360, 810)
        self.click(1125, 520)  # Open L4 in Edit
        self.app.hover(self.px(100), self.px(15))
        opened = self.frame()
        require(
            bytes.fromhex("492c2e") in self.region(opened, 760, 661, 72, 32)
            and bytes.fromhex("492c2e") not in self.region(opened, 1024, 370, 69, 24),
            "Opening the lesson paddle did not leave it unassigned",
        )
        self.click(1300, 190)  # Done
        self.click(337, 216)   # Steam defaults to Guide and warns about Game Bar.
        self.app.hover(self.px(100), self.px(15))
        self.frame("steam-button")
        self.click(1300, 190)
        self.app.hover(self.px(100), self.px(15))
        closed = self.frame()
        save = (1100, 755, 230, 35)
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
            (252, 217),
            (1185, 237),
            (1242, 609),
            (1064, 678),
            (1225, 385),
            (1227, 542),
        ]:
            self.click(*point)
        rapid = self.frame("binding")
        rear_photo = (668, 353, 150, 146)
        rear_detail = self.region(rapid, *rear_photo)
        # The line ends at the rim. Even the dim stamped L4 inside must
        # match the untouched photo, with no tint or dot in Edit or Test.
        self.click(710, 678)  # R4, same size artwork
        bare_paddle = self.region(self.frame(), 865, 469, 13, 17)
        require(
            self.region(rapid, 865, 469, 13, 17) == bare_paddle,
            "The L4 connector or highlight covers the paddle",
        )
        self.click(873, 479)  # Pick L4 itself through the transparent center.
        # An already selected paddle should remain identical after a hover.
        rim = self.region(rapid, 850, 449, 44, 61)
        require(
            sum(rim[i] > rim[i + 1] + 80 for i in range(0, len(rim), 3)) > 50,
            "L4 did not get the coral selection outline",
        )
        for x, y in [(793, 678), (889, 418), (1044, 700)]:
            self.app.hover(self.px(x), self.px(y))
            region = (850, 449, 44, 61)
            require(
                self.region(self.frame(), *region) == rim,
                "The L4 highlight changed after repaint",
            )
        require(
            self.region(start, 396, 108, 112, 23)
            != self.region(rapid, 396, 108, 112, 23),
            "Button set to edit still displays Base after creating Custom",
        )
        self.press_settings()
        # Common effective sizes on laptops using display scaling. A
        # resize must not shift a Rapid binding to a different Xbox tile.
        self.size(1280, 642)
        self.app.hover(self.px(714), self.px(25))
        desktop = self.frame("scaled-desktop")
        selected = bytes.fromhex("492c2e")
        require(
            selected in self.region(desktop, 1111, 282, 57, 20)
            and selected in self.region(desktop, 1111, 442, 57, 16),
            "Xbox X or Rapid moved out of view in the four-row inspector",
        )
        # Both outer labels need space for their remap and shortcut markers.
        base = bytes.fromhex("101116")
        for x in (0, 445, 465, 907):
            strip = self.region(desktop, x, 218 if x < 462 else 520, 14, 16)
            require(strip == base * (len(strip) // 3), "No inset around the map")
        self.size(1092, 540)
        compact = self.frame("scaled-notebook")
        require(
            selected in self.region(compact, 942, 383, 57, 16)
            and selected in self.region(compact, 876, 261, 41, 20)
            and selected in self.region(compact, 916, 82, 36, 22),
            "Compact inspector lost Rapid, Xbox X or the active controller face",
        )
        self.size(1360, 810)
        self.click(342, 28)
        testing = self.frame("test")
        require(
            self.region(testing, 1020, 195, 310, 450)
            != self.region(rapid, 1020, 195, 310, 450),
            "Test did not replace the mapping inspector",
        )
        # Exercise the same L4 that we just mapped. The Rapid counter keeps
        # changing, so sample the steady mint label instead of hashing it.
        self.click(793, 678)
        self.app.hover(self.px(714), self.px(25))
        mint = bytes.fromhex("bfe76c")  # BGRA
        for _ in range(25):
            time.sleep(0.08)
            live = self.app.snapshot()
            if mint in self.region(live, 1019, 556, 201, 39, channels=4):
                break
        else:
            raise AssertionError("L4 did not use Rapid in the selected test set")
        test_paddle = self.region(testing, 865, 469, 13, 17)
        require(
            test_paddle == bare_paddle
            and self.region(testing, *rear_photo) == rear_detail,
            "Switching to Test moved the controller photo",
        )
        pressed = self.region(live, 865, 469, 13, 17, channels=4)
        require(
            all(pressed[2 - c :: 4] == test_paddle[c::3] for c in range(3)),
            "Live highlights cover the paddle in Test",
        )
        self.click(793, 678)
        self.click(253, 29)
        self.size(1020, 640)
        small = self.frame("compact")
        self.click(55, 610)
        tools = self.frame("tools")
        self.check_updates()
        self.check_setup()
        self.click(218, 369)
        controller_input = self.frame("controller-input")
        require(
            self.region(tools, 520, 144, 320, 225)
            != self.region(controller_input, 520, 144, 320, 225),
            "Controller input did not open",
        )
        self.input_setup(controller_input)
        self.click(55, 610)
        self.click(646, 90)
        reverted = self.frame("revert")
        self.click(776, 610)
        recovered = self.frame("undo")
        label = (318, 92, 107, 24)
        require(
            self.region(reverted, *label) != self.region(small, *label),
            "Undo all left the new set selected",
        )
        require(
            self.region(recovered, *label) == self.region(small, *label),
            "Undo did not restore the selected set",
        )
        require(not self.file.exists(), "Unsaved draft reached disk")
        self.click(820, 611)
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
        self.click(550, 118)
        self.click(454, 158)
        reopened = self.frame()
        require(
            self.region(reopened, 396, 108, 112, 23)
            == self.region(rapid, 396, 108, 112, 23),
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
        require(
            self.region(self.frame("resized"), *rear_photo) == rear_detail,
            "The rear photo did not return to full resolution",
        )
        self.display_options()
        self.game_profiles()
        if self.output:
            (self.output / "frames.json").write_text(
                json.dumps(self.hashes, indent=2) + "\n", encoding="utf-8"
            )

    def display_options(self):
        before = self.file.read_bytes()
        path = self.file.with_name("padrelay-next-display.json")
        self.click(57, 773)
        self.frame(wait_for_tools=True)
        previous = json.loads(path.read_bytes()) if path.exists() else None
        self.click(445, 510)
        value = read_change(path, previous, "Open maximized")
        self.frame()
        require(value["open_maximized"] is True, "Open maximized did not turn on")
        fixed = sys.platform == "win32" and self.app.desktop_reduces_motion()
        self.click(607, 510)
        self.frame()
        motion = (
            json.loads(path.read_bytes())
            if fixed else read_change(path, value, "Reduce motion")
        )
        require(
            motion == {**value, "reduce_motion": not fixed},
            "Reduce motion did not respect desktop settings or changed another preference",
        )
        self.click(607, 510)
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
            self.click(445, 510)
            normal = read_change(path, value, "Restore window size")
            self.frame()
            self.click(404, 514)
            for key in ("Down", "Down", "Return"):
                self.app.key(key)
            self.frame()
            value = read_change(path, normal, "High contrast")
            require(
                value["contrast"] is True and value["open_maximized"] is False,
                "Contrast and Open maximized are not independent",
            )
            self.app.stop()
        self.app.start()
        self.size(1360, 810)
        # X11 retains the pointer position from the popup across a restart.
        self.app.hover(self.px(12), self.px(5))
        contrast = self.frame("contrast")
        require(
            self.region(contrast, 1034, 100, 62, 40).count(bytes.fromhex("ffed65"))
            > 200,
            "High contrast selection was lost after restarting",
        )
        require(
            self.file.read_bytes() == before,
            "Display options changed a saved player profile",
        )

    def check_updates(self):
        self.click(629, 296)  # Updates & startup, in the offline editor
        self.size(1360, 790)
        wide = self.frame()
        # Quit must be fully in view without scrolling. Check the top half
        # of the label without actually closing the editor.
        require(
            max(self.region(wide, 1040, 660, 144, 14)) > 180,
            "Updates & startup clipped the Quit button",
        )
        self.size(800, 450)
        compact = self.frame()
        # The scrollbar overlays the viewport. Leave a strip of background
        # between the right edge of Check now and the scrollbar hit area.
        require(
            self.region(compact, 778, 116, 4, 10)
            == self.region(compact, 2, 116, 4, 10),
            "The scrollbar overlaps the Check now button",
        )
        self.size(1020, 640)
        self.click(55, 610)
        self.frame(wait_for_tools=True)

    def check_setup(self):
        self.click(629, 224)
        # Reports contain platform-specific driver/access results, so do not
        # store or compare this frame. Check that both actions and the first
        # result are drawn even when the clipboard text spans several lines.
        for _ in range(8):
            result = self.frame()
            if all(
                max(self.region(result, *area)) > 180
                for area in [
                    (727, 124, 118, 28),
                    (890, 124, 108, 28),
                    (32, 181, 700, 65),
                ]
            ):
                break
        else:
            raise AssertionError("Check setup header or results did not fit")
        if sys.platform == "linux":
            # Only the private Xvfb display has an isolated clipboard.
            self.click(777, 138)
            summary = self.app.copied_summary()
            require(
                summary.startswith("PadRelay Setup Check\n")
                and "Offline preview" in summary,
                "Copy summary did not copy a full setup report",
            )
        self.click(55, 610)

    def move_shortcut(self, saved):
        self.click(253, 29)  # Return to the map.

        def choose_existing():
            self.click(974, 678)  # R4
            self.click(1185, 237)  # Use as a set shortcut
            self.click(1328, 244)
            self.click(1177, 290)  # Custom, formerly assigned to View
            self.click(1310, 525)  # Keep tap at 250 ms
            self.click(1218, 525)  # Exact 251 ms

        choose_existing()
        self.click(1084, 599)  # Cancel
        self.click(1125, 774)  # Save would be enabled if the draft changed.
        require(
            json.loads(self.file.read_bytes()) == saved,
            "Canceling a shortcut edit changed the saved set",
        )
        choose_existing()
        self.click(1244, 599)  # Edit buttons
        self.app.relaunch()
        require(
            json.loads(self.file.read_bytes()) == saved,
            "Moving a shortcut bypassed Save",
        )
        self.click(1125, 774)
        self.frame("reassigned")
        saved["default"]["sets"][0].update(hold="r4", delay=251)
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
        active = (36, 105, 155, 25)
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
        self.click(1130, 240)
        controls = self.frame("layout-controls")
        self.click(1030, 240)
        again = self.frame()
        report = (552, 285, 582, 206)
        require(
            self.region(changes, *report) != self.region(controls, *report)
            and self.region(changes, *report) == self.region(again, *report),
            "Could not switch between changes and all controls",
        )
        # Keep a friend's layout before trying it, and ensure that a second
        # copy cannot replace a file of the same name.
        copy = self.file.parent / "layouts" / "Harbor controls.json"
        prefs = self.file.read_bytes()
        self.click(263, 691)
        self.click(291, 352)
        self.frame()
        require(not copy.exists(), "Cancel wrote a layout")
        self.click(263, 691)
        self.click(291, 298)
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
        self.click(263, 691)
        self.click(291, 298)
        self.frame()
        require(
            json.loads(copy.read_bytes()) == portable
            and self.file.read_bytes() == prefs,
            "Duplicate save changed a layout or preferences",
        )
        self.click(291, 352)  # Cancel after the duplicate-name error.
        self.click(310, 166)  # Open My layouts and check the preview again.
        local = self.frame("layout-copy")
        require(
            self.region(local, *report) == self.region(changes, *report),
            "Local copy could not reproduce the imported control changes",
        )
        self.click(1108, 671)
        self.frame("layout-draft")
        require(
            json.loads(self.file.read_bytes()) == saved,
            "Review or Use in editor wrote an unconfirmed draft",
        )
        self.click(1125, 774)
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
        self.click(253, 29)
        self.size(800, 400)
        before = self.file.read_bytes()
        controls = self.frame("laptop")
        targets = [
            (745, 65, 35, 16),
            (44, 186, 25, 17),
            (721, 299, 65, 17),
            (18, 366, 28, 15),
            (714, 366, 68, 15),
        ]
        for area in targets:
            require(
                max(self.region(controls, *area)) > 114,
                f"Missing map or toolbar at {area}",
            )
        # A was remapped to Xbox X by the preceding import. A click in Test
        # must reveal the input and the output without scrolling the sidebar.
        self.click(154, 22)
        idle = self.frame()
        self.click(405, 253)
        held = self.frame("laptop-test")
        for area in [(588, 188, 120, 18), (588, 212, 120, 20)]:
            require(
                self.region(idle, *area) != self.region(held, *area),
                f"Test readout did not change at {area}",
            )
        self.click(413, 23)
        guide = self.frame("laptop-guide")
        require(
            max(self.region(guide, 95, 300, 135, 18)) > 190,
            "Guide actions are below the fold",
        )
        self.click(92, 22)
        self.click(36, 376)
        tools = self.frame("laptop-tools")
        require(
            max(self.region(tools, 470, 267, 140, 17)) > 190,
            "Last Tools row did not fit",
        )
        self.click(158, 125)
        # Park between Guide and the connection status, clear of the Pad picker.
        self.app.hover(self.px(492), self.px(22))
        initial = self.frame("laptop-players")
        fields = [(433, 145 + 52 * i, 174, 20) for i in range(4)]
        for area in fields:
            require(max(self.region(initial, *area)) > 175, "Missing player profile")
        self.click(604, 155)
        self.click(536, 196)  # Pin the first pad to Default
        self.app.hover(self.px(492), self.px(22))
        pinned = self.frame()
        changes = [
            self.region(initial, *area) != self.region(pinned, *area) for area in fields
        ]
        require(changes == [True, False, False, False], "Wrong pad changed")
        self.click(683, 76)  # All automatic
        self.app.hover(self.px(492), self.px(22))
        auto = self.frame()
        for area in fields:
            require(
                self.region(initial, *area) == self.region(auto, *area),
                "Could not reset player profiles in the small window",
            )
        require(
            before == self.file.read_bytes(), "A session override changed the library"
        )
        self.click(36, 376)
        self.click(730, 317)
        managed = self.frame()  # Contains the test desktop’s local game path.
        require(
            max(self.region(managed, 280, 106, 240, 24)) > 188,
            "Manage games not visible at minimum height",
        )
        self.click(92, 22)

        # The inspector focuses on the selected face at this width. Both
        # remains available and Done restores the full-map preference.
        def selected(image, x):
            return bytes.fromhex("492c2e") in self.region(image, x, 61, 30, 20)

        self.click(568, 307)
        require(selected(self.frame("laptop-back"), 684), "R4 did not reveal Back")
        self.click(601, 73)
        require(selected(self.frame(), 585), "Both was unavailable while editing")
        self.click(747, 130)
        require(selected(self.frame(), 585), "Done did not restore the full map")
        self.click(344, 258)
        self.click(660, 255)
        edit = self.frame("laptop-edit")
        require(selected(edit, 635), "A did not reveal Front")
        require(
            max(self.region(edit, 752, 318, 32, 21)) > 185,
            "The last Xbox tile is below the fold",
        )
        require(
            self.file.read_bytes() == before,
            "Changing a button saved before confirmation",
        )
        self.click(644, 374)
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
        self.click(59, 770)
        self.frame(wait_for_tools=True)
        self.click(1110, 512)
        self.app.hover(self.px(712), self.px(23))
        initial = self.frame()
        field = (520, 201, 175, 37)
        self.click(1150, 322)
        removed = self.frame()
        require(
            self.region(initial, *field) != self.region(removed, *field),
            "Unlink did not update the linked file count",
        )
        require(
            prefs == json.loads(self.file.read_bytes()),
            "Unlink saved without confirmation",
        )
        self.click(1004, 773)
        undone = self.frame()
        require(
            self.region(initial, *field) == self.region(undone, *field),
            "Undo did not return to the managed profile",
        )
        self.click(1150, 322)
        require(
            self.region(removed, *field) == self.region(self.frame(), *field),
            "Unlink after Undo did not restore the draft file count",
        )
        if sys.platform == "linux":
            self.click(1155, 165)
            self.frame()
            for key in "renamed":
                self.app.key(key)
            self.app.key("Return")
            self.frame()
        require(
            prefs == json.loads(self.file.read_bytes()), "Game change escaped the draft"
        )
        self.click(1132, 772)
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
        field = bytes.fromhex("26282f")
        self.click(1309, 545)
        self.app.hover(self.px(714), self.px(25))
        press = self.frame("press")
        require(
            all(field in self.region(press, 1180, y, 18, 5) for y in (324, 517)),
            "Press style or Also press missing from the desktop inspector",
        )
        self.size(800, 400)
        self.app.hover(self.px(466), self.px(25))
        tiny = self.frame("laptop-press")
        require(
            all(field in self.region(tiny, 699, y, 18, 5) for y in (218, 315)),
            "Press style or Also press missing at minimum height",
        )
        rate = (766, 236, 24, 15)
        self.click(774, 270)
        changed = self.region(self.frame(), *rate)
        require(changed != self.region(tiny, *rate), "Rate + did not increase Rapid")
        self.click(524, 178)
        grid = self.frame()
        require(
            bytes.fromhex("492c2e") in self.region(grid, 590, 250, 34, 14),
            "Actions did not return to Xbox X",
        )
        self.click(612, 175)
        require(self.region(self.frame(), *rate) == changed, "Rapid lost its new rate")
        self.click(495, 270)
        require(
            self.region(self.frame(), *rate) == self.region(tiny, *rate),
            "Rate - did not restore Rapid",
        )
        if sys.platform == "win32":
            self.click(524, 178)
        else:
            self.app.key("Escape")

    def input_setup(self, overview):
        # The normal view should have the shared coral preference and no
        # active Steam controls. Exercise setup without Steam or a controller.
        check = self.region(overview, 442, 338, 26, 100)
        require(
            check.count(bytes.fromhex("ff7767")) > 70,
            "Play when I switch to a saved game is missing from Controller input",
        )
        existing = self.file.read_bytes() if self.file.exists() else None
        self.click(661, 89)  # Fix double input
        self.app.hover(self.px(12), self.px(55))
        game_launch = self.frame("double-input")
        # This is an app preference. A game must never be able to switch it
        # off by supplying a layout. Existing display settings must survive.
        path = self.file.with_name("padrelay-next-display.json")
        before = json.loads(path.read_bytes()) if path.exists() else {
            "contrast": None, "open_maximized": False, "reduce_motion": False, "play_on_switch": True
        }
        require(
            self.region(game_launch, 15, 164, 23, 58).count(bytes.fromhex("ff7767")) > 70,
            "Automatic double input protection is not on by default",
        )
        self.click(25, 197)
        off = read_change(path, before, "Disable automatic protection")
        require(off == {**before, "protect_input": False}, "Disabling protection changed other options")
        self.frame("double-input-off")
        self.click(25, 200)
        on = read_change(path, off, "Enable automatic protection")
        require(on == {k: v for k, v in off.items() if k != "protect_input"}, "Restoring automatic protection changed other options")
        self.frame()
        require(
            self.region(game_launch, 62, 205, 778, 255)
            != self.region(overview, 62, 205, 778, 255),
            "The game launch options did not open",
        )
        self.size(800, 400)
        compact = self.frame("double-input-compact")
        for x in (15, 420):
            require(
                bytes.fromhex("393d48") in self.region(compact, x, 260, 116, 77)
                or bytes.fromhex("323540") in self.region(compact, x, 260, 116, 77),
                "Launch buttons should fit at 800 × 400 without scrolling",
            )
        self.size(1020, 640)
        self.click(963, 88)  # Back
        self.app.hover(self.px(12), self.px(55))
        require(
            self.region(self.frame(), 425, 238, 540, 196)
            == self.region(overview, 425, 238, 540, 196),
            "Back from Fix double input did not restore Controller input",
        )
        self.click(836, 89)  # Advanced
        self.app.hover(self.px(12), self.px(55))
        advanced = self.frame("advanced-input")
        sources = (20, 160, 460, 307)
        require(
            self.region(advanced, *sources) != self.region(overview, *sources),
            "Advanced input did not open separately",
        )
        self.click(896, 139)  # Watch setup
        self.app.hover(self.px(12), self.px(55))
        time.sleep(0.35)
        self.app.key("End")
        end = self.frame("setup-last")
        # A full track and a stable replay button mean the timer stopped.
        require(
            self.region(end, 36, 543, 805, 15).count(bytes.fromhex("ff7767")) > 1500,
            "Could not reach the end of the Steam lesson",
        )
        self.app.key("Home")
        start = self.frame("setup-first")
        require(
            self.region(start, 32, 168, 394, 216)
            != self.region(end, 32, 168, 394, 216),
            "Home did not rewind the tutorial",
        )
        self.size(800, 400)
        self.app.key("Right")
        menu = self.frame("setup-compact")
        self.click(337, 371)  # Next
        self.app.hover(self.px(9), self.px(51))
        browse = self.frame()
        caption = (67, 107, 272, 187)
        require(
            self.region(menu, *caption) != self.region(browse, *caption),
            "Next did not change the step",
        )
        self.click(90, 371)  # Previous
        self.app.hover(self.px(9), self.px(51))
        require(self.frame() == menu, "Previous did not reproduce the same frame")
        self.click(696, 371)  # Back to input
        self.size(1020, 640)
        self.app.hover(self.px(12), self.px(55))
        paused = self.frame()
        require(
            self.region(advanced, *sources) == self.region(paused, *sources),
            "Watching setup changed the input source",
        )
        require(
            self.region(advanced, 832, 123, 149, 30)
            != self.region(paused, 832, 123, 149, 30),
            "A partially watched lesson should offer Resume setup",
        )
        self.click(896, 139)
        self.app.hover(self.px(12), self.px(55))
        time.sleep(0.3)
        self.app.key("End")
        require(self.frame() == end, "Resuming the lesson broke keyboard navigation")
        self.click(911, 594)  # Back to input
        self.app.hover(self.px(12), self.px(55))
        require(self.frame() == advanced, "Completing setup did not reset the lesson")
        self.click(963, 88)  # Back to Controller input
        time.sleep(0.48)
        self.app.hover(self.px(12), self.px(55))
        require(
            self.region(self.frame(), 425, 238, 540, 196)
            == self.region(overview, 425, 238, 540, 196),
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
        panel = (1025, 306, 299, 319)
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
