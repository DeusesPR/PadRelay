"""Native GTK3 + Cairo Steam Controller artwork view for PadRelay Linux.

Provides ``ControllerView(Gtk.Box)`` mirroring the Windows PadRelay editor's
Both / Front / Back views with HiDPI artwork rendering, vector hardware
contour highlights, clickable callout keycaps, hover/selection/live-press
connectors, remap indicators, and responsive sizing from 640x380 to 4K.
"""

from __future__ import annotations

import math
import os
from dataclasses import dataclass
from typing import Callable, Iterable

import cairo
import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
gi.require_version("Pango", "1.0")
gi.require_version("PangoCairo", "1.0")

from gi.repository import Gdk, Gtk, Pango, PangoCairo

# ---------------------------------------------------------------------------
# Artwork coordinate system (front.png / rear.png are 2720x1530, 16:9 == 800x450)
# ---------------------------------------------------------------------------
ART_WIDTH = 800.0
ART_HEIGHT = 450.0

# ---------------------------------------------------------------------------
# Palette (exact PadRelay Linux dark theme tokens + semantic accents)
# ---------------------------------------------------------------------------
COLOR_BASE = (0x10 / 255.0, 0x11 / 255.0, 0x15 / 255.0)       # #101115
COLOR_PANEL = (0x19 / 255.0, 0x1A / 255.0, 0x20 / 255.0)      # #191a20
COLOR_FIELD = (0x23 / 255.0, 0x25 / 255.0, 0x2D / 255.0)      # #23252d
COLOR_FIELD_HOVER = (0x2C / 255.0, 0x2F / 255.0, 0x3A / 255.0)
COLOR_BORDER = (0x35 / 255.0, 0x37 / 255.0, 0x40 / 255.0)     # #353740
COLOR_TEXT = (0xF6 / 255.0, 0xF7 / 255.0, 0xFA / 255.0)       # #f6f7fa
COLOR_SECONDARY = (0xB3 / 255.0, 0xB8 / 255.0, 0xC8 / 255.0)  # #b3b8c8
COLOR_ACCENT = (0xFF / 255.0, 0x70 / 255.0, 0x5F / 255.0)     # #ff705f
COLOR_LIVE = (0x68 / 255.0, 0xE7 / 255.0, 0xBC / 255.0)       # #68e7bc
COLOR_CHANGED_BORDER = (0x8E / 255.0, 0x52 / 255.0, 0x50 / 255.0)
COLOR_PHOTO_HOVER = (0xF8 / 255.0, 0xF2 / 255.0, 0xED / 255.0)

FACE_COLORS: dict[str, tuple[float, float, float]] = {
    "a": COLOR_LIVE,
    "b": (0xFF / 255.0, 0x83 / 255.0, 0x7A / 255.0),
    "x": (0x77 / 255.0, 0xB5 / 255.0, 0xFF / 255.0),
    "y": (0xFA / 255.0, 0xD3 / 255.0, 0x73 / 255.0),
}

# ---------------------------------------------------------------------------
# Smooth contour definitions in 800x450 artwork coordinates (mirrored for right)
# ---------------------------------------------------------------------------
_REAR_BUMPER_PTS = (
    (187.0, 60.0), (192.0, 47.0), (201.0, 38.0), (217.0, 30.0),
    (236.0, 26.0), (255.0, 25.0), (269.0, 26.0), (275.0, 30.0),
    (276.0, 42.0), (271.0, 47.0), (257.0, 46.0), (238.0, 46.0),
    (218.0, 49.0), (201.0, 54.0),
)
_REAR_TRIGGER_PTS = (
    (185.5, 84.0), (184.4, 83.1), (184.2, 80.5), (185.0, 72.0),
    (189.0, 61.0), (201.0, 54.0), (217.0, 50.0), (238.0, 47.0),
    (258.0, 47.0), (271.0, 49.0), (274.0, 54.0), (272.0, 64.0),
    (265.0, 67.0), (250.0, 67.0), (228.0, 68.0), (209.0, 72.0),
    (194.0, 80.0), (188.0, 83.3),
)
_UPPER_PADDLE_PTS = (
    (232.0, 247.0), (235.0, 233.0), (242.0, 222.0), (250.0, 217.0),
    (260.0, 220.0), (268.0, 230.0), (271.0, 242.0), (268.0, 252.0),
    (260.0, 262.0), (249.0, 272.0), (241.0, 275.0), (235.0, 271.0),
    (232.0, 260.0),
)
_LOWER_PADDLE_PTS = (
    (213.0, 323.0), (217.0, 310.0), (224.0, 300.0), (232.0, 296.0),
    (239.0, 300.0), (243.0, 311.0), (243.0, 328.0), (239.0, 343.0),
    (232.0, 352.0), (224.0, 354.0), (217.0, 349.0), (213.0, 338.0),
)
_FRONT_BUMPER_PTS = (
    (202.0, 62.0), (210.0, 54.0), (226.0, 46.0), (246.0, 41.0),
    (265.0, 40.0), (274.0, 41.0), (277.0, 43.0), (264.0, 45.0),
    (245.0, 48.0), (226.0, 52.0), (212.0, 58.0),
)


def _bezier_control(
    prev_pt: tuple[float, float],
    pt: tuple[float, float],
    next_pt: tuple[float, float],
    dist: float,
) -> tuple[float, float]:
    dx = next_pt[0] - prev_pt[0]
    dy = next_pt[1] - prev_pt[1]
    length = math.hypot(dx, dy)
    if length < 1e-6:
        return pt
    return (pt[0] + dx / length * dist, pt[1] + dy / length * dist)


def _bezier_segments(
    points: tuple[tuple[float, float], ...],
    mirror: bool = False,
) -> list[tuple[tuple[float, float], tuple[float, float], tuple[float, float], tuple[float, float]]]:
    pts = [(ART_WIDTH - x, y) if mirror else (x, y) for x, y in points]
    n = len(pts)
    segs = []
    for i, start in enumerate(pts):
        prev_pt = pts[(i - 1) % n]
        end = pts[(i + 1) % n]
        foll = pts[(i + 2) % n]
        length = math.hypot(end[0] - start[0], end[1] - start[1])
        c1 = _bezier_control(prev_pt, start, end, length / 3.0)
        c2 = _bezier_control(foll, end, start, length / 3.0)
        segs.append((start, c1, c2, end))
    return segs


def _sample_contour(
    points: tuple[tuple[float, float], ...],
    mirror: bool = False,
) -> list[tuple[float, float]]:
    poly: list[tuple[float, float]] = []
    for start, c1, c2, end in _bezier_segments(points, mirror=mirror):
        length = math.hypot(end[0] - start[0], end[1] - start[1])
        steps = max(3, int(math.ceil(length / 5.0)))
        for j in range(steps):
            t = j / steps
            u = 1.0 - t
            x = (
                u * u * u * start[0]
                + 3.0 * u * u * t * c1[0]
                + 3.0 * u * t * t * c2[0]
                + t * t * t * end[0]
            )
            y = (
                u * u * u * start[1]
                + 3.0 * u * u * t * c1[1]
                + 3.0 * u * t * t * c2[1]
                + t * t * t * end[1]
            )
            poly.append((x, y))
    return poly


def _polygon_signed_distance(
    poly: list[tuple[float, float]],
    x: float,
    y: float,
) -> float:
    inside = False
    min_d2 = float("inf")
    ax, ay = poly[-1]
    for bx, by in poly:
        if (ay > y) != (by > y):
            if x < ax + (y - ay) * (bx - ax) / (by - ay):
                inside = not inside
        dx = bx - ax
        dy = by - ay
        denom = dx * dx + dy * dy
        if denom > 1e-9:
            t = max(0.0, min(1.0, ((x - ax) * dx + (y - ay) * dy) / denom))
            ux = x - (ax + t * dx)
            uy = y - (ay + t * dy)
            d2 = ux * ux + uy * uy
        else:
            d2 = (x - ax) ** 2 + (y - ay) ** 2
        if d2 < min_d2:
            min_d2 = d2
        ax, ay = bx, by
    dist = math.sqrt(min_d2)
    return -dist if inside else dist


# ---------------------------------------------------------------------------
# Control specification (canonical linux/src/controls.cpp source names)
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class ControlSpec:
    """Physical control metadata, geometry, and callout placement."""

    source: str                 # Exact linux/src/controls.cpp source name emitted on_pick
    aliases: tuple[str, ...]    # All controls.cpp names that map to this physical control
    display_name: str           # Human-readable name shown in callouts / hover readout
    cap_label: str              # Label on single-view keycap
    paired_label: str           # Label on Both-view compact keycap
    # Photo hit-test / highlight geometry in 800x450 coordinates
    x: float
    y: float
    rx: float
    ry: float
    radius: float               # 0.0 -> oval, >0 -> rounded rectangle
    rotation: float             # degrees
    contour_kind: str = ""      # "", "front_bumper", "rear_bumper", "rear_trigger", "upper_paddle", "lower_paddle", "stick", "dpad"
    mirror_contour: bool = False
    # Single-view callout column placement (side 0=left, 1=right) & photo anchor
    single_anchor: tuple[float, float] = (0.0, 0.0)
    # Paired (Both) view keycap placement: (x_percent, row_slot, anchor_x, anchor_y)
    # row_slot: 0 = top row 1, 1 = top row 2, 2 = bottom row
    paired_x_pct: float = 50.0
    paired_row: int = 0
    paired_anchor: tuple[float, float] = (0.0, 0.0)
    round_cap: bool = False     # Circular keycap badge (A/B/X/Y/LS/RS)
    wide_cap: str = ""          # "", "medium" (View/Menu), "wide" (Steam/Quick/L pad/R pad)

    def distance(self, ax: float, ay: float, contour_poly: list[tuple[float, float]] | None) -> float:
        if contour_poly is not None:
            return _polygon_signed_distance(contour_poly, ax, ay)
        dx = ax - self.x
        dy = ay - self.y
        if self.rotation:
            rad = math.radians(self.rotation)
            c, s = math.cos(rad), math.sin(rad)
            dx, dy = c * dx + s * dy, -s * dx + c * dy
        if self.radius == 0.0:
            nx = dx / self.rx
            ny = dy / self.ry
            return (math.hypot(nx, ny) - 1.0) * min(self.rx, self.ry)
        qx = abs(dx) - self.rx + self.radius
        qy = abs(dy) - self.ry + self.radius
        return math.hypot(max(qx, 0.0), max(qy, 0.0)) + min(max(qx, qy), 0.0) - self.radius


_CONTOUR_DEFS: dict[str, tuple[tuple[float, float], ...]] = {
    "front_bumper": _FRONT_BUMPER_PTS,
    "rear_bumper": _REAR_BUMPER_PTS,
    "rear_trigger": _REAR_TRIGGER_PTS,
    "upper_paddle": _UPPER_PADDLE_PTS,
    "lower_paddle": _LOWER_PADDLE_PTS,
}

# Precomputed bezier segments and sampled polygons for each (kind, mirror)
_CONTOUR_SEGMENTS: dict[tuple[str, bool], list] = {
    (kind, mirror): _bezier_segments(pts, mirror=mirror)
    for kind, pts in _CONTOUR_DEFS.items()
    for mirror in (False, True)
}
_CONTOUR_POLYS: dict[tuple[str, bool], list[tuple[float, float]]] = {
    (kind, mirror): _sample_contour(pts, mirror=mirror)
    for kind, pts in _CONTOUR_DEFS.items()
    for mirror in (False, True)
}

# Front controls ordered in Windows single-view column order (side 0 = left, side 1 = right)
FRONT_LEFT_CONTROLS: tuple[ControlSpec, ...] = (
    ControlSpec(
        source="guide", aliases=("guide",), display_name="Steam",
        cap_label="Steam", paired_label="Steam",
        x=400, y=110, rx=18, ry=18, radius=0, rotation=0,
        single_anchor=(399, 91), paired_x_pct=50.0, paired_row=0, paired_anchor=(400, 90),
        wide_cap="wide",
    ),
    ControlSpec(
        source="back", aliases=("back",), display_name="View",
        cap_label="View", paired_label="View",
        x=304, y=75, rx=18, ry=8, radius=8, rotation=0,
        single_anchor=(304, 65), paired_x_pct=31.0, paired_row=0, paired_anchor=(304, 64),
        wide_cap="medium",
    ),
    ControlSpec(
        source="lb", aliases=("lb",), display_name="Left bumper",
        cap_label="L1", paired_label="L1",
        x=239, y=46, rx=34, ry=6, radius=6, rotation=-11,
        contour_kind="front_bumper", mirror_contour=False,
        single_anchor=(215, 51), paired_x_pct=13.0, paired_row=0, paired_anchor=(220, 39),
    ),
    ControlSpec(
        source="up", aliases=("up",), display_name="D-pad up",
        cap_label="↑", paired_label="↑",
        x=234, y=86, rx=15, ry=14, radius=6, rotation=0,
        contour_kind="dpad",
        single_anchor=(220, 85), paired_x_pct=19.5, paired_row=1, paired_anchor=(228, 71),
    ),
    ControlSpec(
        source="left", aliases=("left",), display_name="D-pad left",
        cap_label="←", paired_label="←",
        x=205, y=114, rx=16, ry=15, radius=7, rotation=-3,
        contour_kind="dpad",
        single_anchor=(190, 113), paired_x_pct=9.5, paired_row=1, paired_anchor=(190, 105),
    ),
    ControlSpec(
        source="down", aliases=("down",), display_name="D-pad down",
        cap_label="↓", paired_label="↓",
        x=233, y=138, rx=15, ry=14, radius=6, rotation=0,
        contour_kind="dpad",
        single_anchor=(221, 144), paired_x_pct=29.5, paired_row=1, paired_anchor=(245, 124),
    ),
    ControlSpec(
        source="right", aliases=("right",), display_name="D-pad right",
        cap_label="→", paired_label="→",
        x=262, y=112, rx=15, ry=15, radius=6, rotation=-3,
        contour_kind="dpad",
        single_anchor=(261, 127), paired_x_pct=39.5, paired_row=1, paired_anchor=(274, 100),
    ),
    ControlSpec(
        source="left-stick", aliases=("left-stick", "ls", "ls-touch", "ls-left", "ls-right", "ls-up", "ls-down"), display_name="Left stick",
        cap_label="LS", paired_label="LS",
        x=321, y=143, rx=32, ry=32, radius=0, rotation=0,
        contour_kind="stick",
        single_anchor=(295, 145), paired_x_pct=12.0, paired_row=2, paired_anchor=(295, 145),
        round_cap=True,
    ),
    ControlSpec(
        source="left-pad",
        aliases=("left-pad", "lpad-click", "lpad-touch", "lpad-up", "lpad-down", "lpad-left", "lpad-right"),
        display_name="Left trackpad",
        cap_label="L pad", paired_label="L pad",
        x=296, y=250, rx=58, ry=57, radius=19, rotation=9,
        single_anchor=(252, 279), paired_x_pct=31.0, paired_row=2, paired_anchor=(287, 309),
        wide_cap="wide",
    ),
)

FRONT_RIGHT_CONTROLS: tuple[ControlSpec, ...] = (
    ControlSpec(
        source="start", aliases=("start",), display_name="Menu",
        cap_label="Menu", paired_label="Menu",
        x=496, y=75, rx=18, ry=8, radius=8, rotation=0,
        single_anchor=(497, 65), paired_x_pct=69.0, paired_row=0, paired_anchor=(496, 64),
        wide_cap="medium",
    ),
    ControlSpec(
        source="rb", aliases=("rb",), display_name="Right bumper",
        cap_label="R1", paired_label="R1",
        x=560, y=46, rx=34, ry=6, radius=6, rotation=11,
        contour_kind="front_bumper", mirror_contour=True,
        single_anchor=(570, 44), paired_x_pct=87.0, paired_row=0, paired_anchor=(580, 39),
    ),
    ControlSpec(
        source="y", aliases=("y",), display_name="Y",
        cap_label="Y", paired_label="Y",
        x=566, y=83, rx=17, ry=16, radius=0, rotation=0,
        single_anchor=(581, 78), paired_x_pct=70.5, paired_row=1, paired_anchor=(565, 65),
        round_cap=True,
    ),
    ControlSpec(
        source="b", aliases=("b",), display_name="B",
        cap_label="B", paired_label="B",
        x=598, y=113, rx=17, ry=16, radius=0, rotation=0,
        single_anchor=(614, 111), paired_x_pct=90.5, paired_row=1, paired_anchor=(614, 103),
        round_cap=True,
    ),
    ControlSpec(
        source="a", aliases=("a",), display_name="A",
        cap_label="A", paired_label="A",
        x=567, y=141, rx=17, ry=16, radius=0, rotation=0,
        single_anchor=(580, 151), paired_x_pct=80.5, paired_row=1, paired_anchor=(583, 132),
        round_cap=True,
    ),
    ControlSpec(
        source="x", aliases=("x",), display_name="X",
        cap_label="X", paired_label="X",
        x=535, y=110, rx=17, ry=16, radius=0, rotation=0,
        single_anchor=(527, 126), paired_x_pct=60.5, paired_row=1, paired_anchor=(530, 92),
        round_cap=True,
    ),
    ControlSpec(
        source="right-stick", aliases=("right-stick", "rs", "rs-touch", "rs-left", "rs-right", "rs-up", "rs-down"), display_name="Right stick",
        cap_label="RS", paired_label="RS",
        x=479, y=143, rx=32, ry=32, radius=0, rotation=0,
        contour_kind="stick",
        single_anchor=(505, 145), paired_x_pct=88.0, paired_row=2, paired_anchor=(505, 145),
        round_cap=True,
    ),
    ControlSpec(
        source="right-pad",
        aliases=("right-pad", "rpad-click", "rpad-touch", "rpad-up", "rpad-down", "rpad-left", "rpad-right"),
        display_name="Right trackpad",
        cap_label="R pad", paired_label="R pad",
        x=503, y=250, rx=58, ry=57, radius=19, rotation=-9,
        single_anchor=(546, 276), paired_x_pct=69.0, paired_row=2, paired_anchor=(513, 309),
        wide_cap="wide",
    ),
    ControlSpec(
        source="quick", aliases=("quick",), display_name="Quick access",
        cap_label="Quick", paired_label="Quick",
        x=400, y=250, rx=24, ry=10, radius=10, rotation=0,
        single_anchor=(400, 263), paired_x_pct=50.0, paired_row=2, paired_anchor=(400, 263),
        wide_cap="wide",
    ),
)

# Rear controls (viewer's left = physical right side of controller)
REAR_LEFT_CONTROLS: tuple[ControlSpec, ...] = (
    ControlSpec(
        source="rb", aliases=("rb",), display_name="Right bumper",
        cap_label="R1", paired_label="R1",
        x=233, y=36, rx=42, ry=12, radius=10, rotation=-11,
        contour_kind="rear_bumper", mirror_contour=False,
        single_anchor=(213, 37), paired_x_pct=17.0, paired_row=0, paired_anchor=(211, 28),
    ),
    ControlSpec(
        source="right-trigger", aliases=("right-trigger", "rt", "rt-soft"), display_name="Right trigger",
        cap_label="R2", paired_label="R2",
        x=231, y=62, rx=43, ry=12, radius=10, rotation=-10,
        contour_kind="rear_trigger", mirror_contour=False,
        single_anchor=(201, 70), paired_x_pct=31.0, paired_row=0, paired_anchor=(269, 59),
    ),
    ControlSpec(
        source="r4", aliases=("r4",), display_name="R4",
        cap_label="R4", paired_label="R4",
        x=248, y=246, rx=23, ry=31, radius=0, rotation=12,
        contour_kind="upper_paddle", mirror_contour=False,
        single_anchor=(225, 243), paired_x_pct=36.0, paired_row=2, paired_anchor=(259, 273),
    ),
    ControlSpec(
        source="rg-touch", aliases=("rg-touch",), display_name="Right grip",
        cap_label="R grip", paired_label="R grip", wide_cap="wide",
        x=159, y=285, rx=21, ry=57, radius=16, rotation=13,
        single_anchor=(159, 285), paired_x_pct=9.0, paired_row=2, paired_anchor=(159, 337),
    ),
    ControlSpec(
        source="r5", aliases=("r5",), display_name="R5",
        cap_label="R5", paired_label="R5",
        x=227, y=325, rx=17, ry=31, radius=0, rotation=13,
        contour_kind="lower_paddle", mirror_contour=False,
        single_anchor=(210, 323), paired_x_pct=24.0, paired_row=2, paired_anchor=(229, 356),
    ),
)

REAR_RIGHT_CONTROLS: tuple[ControlSpec, ...] = (
    ControlSpec(
        source="lb", aliases=("lb",), display_name="Left bumper",
        cap_label="L1", paired_label="L1",
        x=567, y=36, rx=42, ry=12, radius=10, rotation=11,
        contour_kind="rear_bumper", mirror_contour=True,
        single_anchor=(587, 37), paired_x_pct=83.0, paired_row=0, paired_anchor=(589, 28),
    ),
    ControlSpec(
        source="left-trigger", aliases=("left-trigger", "lt", "lt-soft"), display_name="Left trigger",
        cap_label="L2", paired_label="L2",
        x=569, y=62, rx=43, ry=12, radius=10, rotation=10,
        contour_kind="rear_trigger", mirror_contour=True,
        single_anchor=(599, 70), paired_x_pct=69.0, paired_row=0, paired_anchor=(531, 59),
    ),
    ControlSpec(
        source="l4", aliases=("l4",), display_name="L4",
        cap_label="L4", paired_label="L4",
        x=552, y=246, rx=23, ry=31, radius=0, rotation=-12,
        contour_kind="upper_paddle", mirror_contour=True,
        single_anchor=(575, 243), paired_x_pct=64.0, paired_row=2, paired_anchor=(541, 274),
    ),
    ControlSpec(
        source="lg-touch", aliases=("lg-touch",), display_name="Left grip",
        cap_label="L grip", paired_label="L grip", wide_cap="wide",
        x=641, y=285, rx=21, ry=57, radius=16, rotation=-13,
        single_anchor=(641, 285), paired_x_pct=91.0, paired_row=2, paired_anchor=(641, 337),
    ),
    ControlSpec(
        source="l5", aliases=("l5",), display_name="L5",
        cap_label="L5", paired_label="L5",
        x=573, y=325, rx=17, ry=31, radius=0, rotation=-13,
        contour_kind="lower_paddle", mirror_contour=True,
        single_anchor=(590, 323), paired_x_pct=76.0, paired_row=2, paired_anchor=(571, 356),
    ),
)

FRONT_ROWS: tuple[tuple[ControlSpec, ...], tuple[ControlSpec, ...]] = (
    FRONT_LEFT_CONTROLS,
    FRONT_RIGHT_CONTROLS,
)
REAR_ROWS: tuple[tuple[ControlSpec, ...], tuple[ControlSpec, ...]] = (
    REAR_LEFT_CONTROLS,
    REAR_RIGHT_CONTROLS,
)

ALL_CONTROLLER_SOURCES: frozenset[str] = frozenset(
    c.source
    for rows in (FRONT_ROWS, REAR_ROWS)
    for col in rows
    for c in col
)

# Canonical short names for idle summary readouts
_SHORT_NAMES: dict[str, str] = {
    "guide": "Steam",
    "back": "View",
    "start": "Menu",
    "quick": "Quick",
    "lb": "L1",
    "rb": "R1",
    "left-trigger": "L2",
    "right-trigger": "R2",
    "left-stick": "LS",
    "right-stick": "RS",
    "left-pad": "L pad",
    "right-pad": "R pad",
    "up": "Up",
    "down": "Down",
    "left": "Left",
    "right": "Right",
}


def _short_name(source: str) -> str:
    return _SHORT_NAMES.get(source, source.upper())


# ---------------------------------------------------------------------------
# Cairo vector drawing primitives
# ---------------------------------------------------------------------------
def _rounded_rect_path(
    cr: cairo.Context,
    x: float,
    y: float,
    w: float,
    h: float,
    radius: float,
) -> None:
    r = max(0.0, min(radius, w * 0.5, h * 0.5))
    cr.new_sub_path()
    cr.arc(x + w - r, y + r, r, -math.pi * 0.5, 0.0)
    cr.arc(x + w - r, y + h - r, r, 0.0, math.pi * 0.5)
    cr.arc(x + r, y + h - r, r, math.pi * 0.5, math.pi)
    cr.arc(x + r, y + r, r, math.pi, math.pi * 1.5)
    cr.close_path()


def _draw_arrow_glyph(
    cr: cairo.Context,
    direction: str,
    cx: float,
    cy: float,
    size: float,
    color: tuple[float, float, float],
    line_width: float,
) -> None:
    """Draw a crisp geometric arrow inside a D-pad keycap (font-independent)."""
    cr.save()
    cr.translate(cx, cy)
    angles = {"right": 0.0, "down": math.pi * 0.5, "left": math.pi, "up": -math.pi * 0.5}
    cr.rotate(angles.get(direction, 0.0))
    half = size * 0.44
    head = size * 0.28
    cr.set_source_rgb(*color)
    cr.set_line_width(line_width)
    cr.set_line_cap(cairo.LINE_CAP_ROUND)
    cr.set_line_join(cairo.LINE_JOIN_ROUND)
    # Shaft
    cr.move_to(-half, 0.0)
    cr.line_to(half, 0.0)
    # Chevron head
    cr.move_to(half - head, -head)
    cr.line_to(half, 0.0)
    cr.line_to(half - head, head)
    cr.stroke()
    cr.restore()


def _draw_trackpad_glyph(
    cr: cairo.Context,
    is_right: bool,
    cx: float,
    cy: float,
    size: float,
    color: tuple[float, float, float],
    line_width: float,
) -> None:
    """Draw the tilted trackpad square + touch dot badge for zoomed single view."""
    cr.save()
    cr.translate(cx, cy)
    cr.rotate(math.radians(-8.0 if is_right else 8.0))
    half = size * 0.42
    _rounded_rect_path(cr, -half, -half, half * 2.0, half * 2.0, half * 0.34)
    cr.set_source_rgb(*color)
    cr.set_line_width(line_width)
    cr.stroke()
    cr.arc(0.0, 0.0, max(1.4, size * 0.12), 0.0, math.tau)
    cr.fill()
    cr.restore()


def _measure_pango_width(
    cr: cairo.Context,
    text: str,
    font_px: float,
    weight: Pango.Weight,
    max_w: float,
) -> float:
    if not text or max_w <= 2.0:
        return 0.0
    layout = PangoCairo.create_layout(cr)
    desc = Pango.FontDescription()
    desc.set_family("Sans")
    desc.set_weight(weight)
    desc.set_absolute_size(max(6.0, font_px) * Pango.SCALE)
    layout.set_font_description(desc)
    layout.set_width(int(max_w * Pango.SCALE))
    layout.set_ellipsize(Pango.EllipsizeMode.END)
    layout.set_text(text, -1)
    _, logical = layout.get_pixel_extents()
    return min(max_w, float(logical.width))


def _draw_pango_text(
    cr: cairo.Context,
    text: str,
    x: float,
    y: float,
    w: float,
    h: float,
    font_px: float,
    weight: Pango.Weight,
    color: tuple[float, float, float],
    align: Pango.Alignment = Pango.Alignment.CENTER,
    ellipsize: bool = True,
) -> None:
    if not text or w <= 2.0 or h <= 2.0:
        return
    layout = PangoCairo.create_layout(cr)
    desc = Pango.FontDescription()
    desc.set_family("Sans")
    desc.set_weight(weight)
    desc.set_absolute_size(max(6.0, font_px) * Pango.SCALE)
    layout.set_font_description(desc)
    layout.set_alignment(align)
    layout.set_width(int(max(1.0, w) * Pango.SCALE))
    if ellipsize:
        layout.set_ellipsize(Pango.EllipsizeMode.END)
    layout.set_text(text, -1)
    _, logical = layout.get_pixel_extents()
    ty = y + (h - logical.height) * 0.5 - logical.y
    cr.save()
    cr.rectangle(x, y, w, h)
    cr.clip()
    cr.set_source_rgb(*color)
    cr.move_to(x, ty)
    PangoCairo.show_layout(cr, layout)
    cr.restore()


# ---------------------------------------------------------------------------
# Single-side interactive canvas (Front or Back)
# ---------------------------------------------------------------------------
class _ControllerCanvas(Gtk.DrawingArea):
    """HiDPI Cairo canvas rendering one side of the Steam Controller."""

    def __init__(
        self,
        rear: bool,
        art_surface: cairo.ImageSurface | None,
        on_pick: Callable[[str], None] | None,
    ) -> None:
        super().__init__()
        self._rear = rear
        self._art_surface = art_surface
        self._on_pick = on_pick
        self._paired = True

        self._rows = REAR_ROWS if rear else FRONT_ROWS
        self._controls: tuple[ControlSpec, ...] = tuple(
            c for col in self._rows for c in col
        )

        # Shared state snapshot from ControllerView.update_state
        self._labels: dict[str, str] = {}
        self._changed: frozenset[str] = frozenset()
        self._selected: str = ""
        self._pressed: frozenset[str] = frozenset()

        self._hovered: str = ""
        self._cursor_hand: bool = False

        # Cached HiDPI stage (backdrop + spotlight + dots + scaled controller PNG)
        self._stage_surface: cairo.ImageSurface | None = None
        self._stage_key: tuple[int, int, int, bool] | None = None

        self.set_size_request(240, 260)
        self.set_hexpand(True)
        self.set_vexpand(True)
        self.set_no_show_all(True)

        self.add_events(
            Gdk.EventMask.POINTER_MOTION_MASK
            | Gdk.EventMask.LEAVE_NOTIFY_MASK
            | Gdk.EventMask.BUTTON_PRESS_MASK
            | Gdk.EventMask.BUTTON_RELEASE_MASK
        )
        self.connect("draw", self._on_draw)
        self.connect("motion-notify-event", self._on_motion)
        self.connect("leave-notify-event", self._on_leave)
        self.connect("button-press-event", self._on_button_press)

    # -- Configuration & state updates -------------------------------------

    def set_paired(self, paired: bool) -> None:
        if self._paired != paired:
            self._paired = paired
            self._hovered = ""
            self._stage_surface = None
            self._stage_key = None
            self.queue_draw()

    def set_state(
        self,
        labels: dict[str, str],
        changed: frozenset[str],
        selected: str,
        pressed: frozenset[str],
    ) -> bool:
        """Apply new state; return True if this pane visually changed."""
        # Project to only the keys relevant to this side so unrelated updates
        # do not trigger redundant repaints on the other pane.
        relevant_labels: dict[str, str] = {}
        relevant_changed: set[str] = set()
        relevant_pressed: set[str] = set()
        relevant_selected = ""

        for ctrl in self._controls:
            lbl = self._resolve_label(ctrl, labels)
            if lbl:
                relevant_labels[ctrl.source] = lbl
            if any(a in changed for a in ctrl.aliases):
                relevant_changed.add(ctrl.source)
            if any(a in pressed for a in ctrl.aliases):
                relevant_pressed.add(ctrl.source)
            if selected in ctrl.aliases:
                relevant_selected = ctrl.source

        new_changed = frozenset(relevant_changed)
        new_pressed = frozenset(relevant_pressed)
        if (
            relevant_labels == self._labels
            and new_changed == self._changed
            and relevant_selected == self._selected
            and new_pressed == self._pressed
        ):
            return False

        self._labels = relevant_labels
        self._changed = new_changed
        self._selected = relevant_selected
        self._pressed = new_pressed
        self.queue_draw()
        return True

    @staticmethod
    def _resolve_label(ctrl: ControlSpec, labels: dict[str, str]) -> str:
        val = labels.get(ctrl.source, "")
        if val:
            return val
        for alias in ctrl.aliases:
            if alias != ctrl.source:
                v = labels.get(alias, "")
                if v:
                    return v
        return ""

    def clear_hover(self) -> None:
        if self._hovered:
            self._hovered = ""
            self._update_cursor(False)
            self.queue_draw()

    # -- Responsive geometry -----------------------------------------------

    def _alloc_size(self) -> tuple[int, int]:
        alloc = self.get_allocation()
        return max(1, int(alloc.width)), max(1, int(alloc.height))

    def _ui_scale(self, width: float, height: float) -> float:
        if self._paired:
            u = min(width / 460.0, height / 440.0)
            return max(0.56, min(3.2, u))
        u = min(width / 960.0, height / 560.0)
        return max(0.62, min(3.2, u))

    def _compute_layout(self, width: float, height: float) -> dict:
        u = self._ui_scale(width, height)
        if self._paired:
            heading_y = 8.0 * u
            heading_h = 24.0 * u
            pill_r = max(8.5, 13.5 * u)
            if self._rear:
                top_row0_y = heading_y + heading_h + 22.0 * u
                top_row1_y = top_row0_y
                photo_zone_top = top_row0_y + pill_r + 10.0 * u
            else:
                top_row0_y = heading_y + heading_h + 15.0 * u
                top_row1_y = top_row0_y + pill_r * 2.0 + 9.0 * u
                photo_zone_top = top_row1_y + pill_r + 10.0 * u

            status_h = max(16.0, 24.0 * u)
            status_y = height - status_h - 6.0 * u
            bottom_row_y = status_y - pill_r - 10.0 * u
            photo_zone_bottom = bottom_row_y - pill_r - 10.0 * u

            avail_h = max(40.0, photo_zone_bottom - photo_zone_top)
            avail_w = max(60.0, width * 0.86)

            # Shell fills ~71% of art width (133..666 front, 118..682 rear) and
            # ~88% of art height (40..420 front, 24..426 rear).
            shell_w_ratio = 0.72 if self._rear else 0.68
            shell_h_ratio = 0.90 if self._rear else 0.86

            photo_h_from_w = (avail_w / shell_w_ratio) * (ART_HEIGHT / ART_WIDTH)
            photo_h_from_h = avail_h / shell_h_ratio
            photo_h = max(24.0, min(photo_h_from_w, photo_h_from_h))
            photo_w = photo_h * (ART_WIDTH / ART_HEIGHT)

            photo_x = (width - photo_w) * 0.5
            # Center the visible shell vertically inside photo_zone
            shell_center_norm = 0.50 if self._rear else 0.51
            zone_mid = (photo_zone_top + photo_zone_bottom) * 0.5
            photo_y = zone_mid - photo_h * shell_center_norm

            return {
                "u": u,
                "heading_y": heading_y,
                "heading_h": heading_h,
                "pill_r": pill_r,
                "row_y": (top_row0_y, top_row1_y, bottom_row_y),
                "status_rect": (12.0 * u, status_y, max(20.0, width - 24.0 * u), status_h),
                "photo": (photo_x, photo_y, photo_w, photo_h),
            }

        # Single zoomed view ('front' or 'back') with full side callout columns
        col_margin = max(8.0, width * 0.022)
        col_w = max(108.0, min(width * 0.225, 380.0 * u))
        center_avail_w = max(80.0, width - 2.0 * (col_margin + col_w) - 16.0 * u)
        center_avail_h = max(80.0, height * 0.92)

        shell_w_ratio = 0.72 if self._rear else 0.68
        photo_h_from_w = (center_avail_w / shell_w_ratio) * (ART_HEIGHT / ART_WIDTH)
        photo_h_from_h = center_avail_h / 0.90
        photo_h = max(32.0, min(photo_h_from_w, photo_h_from_h))
        photo_w = photo_h * (ART_WIDTH / ART_HEIGHT)
        photo_x = (width - photo_w) * 0.5
        photo_y = (height - photo_h) * 0.5

        return {
            "u": u,
            "col_margin": col_margin,
            "col_w": col_w,
            "photo": (photo_x, photo_y, photo_w, photo_h),
        }

    def _paired_cap_half_width(self, ctrl: ControlSpec, u: float, width: float) -> float:
        base_r = max(8.5, 13.5 * u)
        if ctrl.wide_cap == "wide":
            hw = 25.0 * u
        elif ctrl.wide_cap == "medium":
            hw = 22.0 * u
        else:
            hw = base_r
        # Guarantee zero horizontal overlap even at narrow 640px (320px/pane)
        if ctrl.paired_row == 1:
            max_hw = width * 0.044
        else:
            max_hw = width * 0.086
        return max(base_r, min(hw, max_hw))

    def _callout_rects(
        self, width: float, height: float, layout: dict | None = None
    ) -> dict[str, tuple[float, float, float, float, int]]:
        """Return {source: (x, y, w, h, side)} in widget coordinates."""
        if layout is None:
            layout = self._compute_layout(width, height)
        u = layout["u"]
        rects: dict[str, tuple[float, float, float, float, int]] = {}

        if self._paired:
            pill_r = layout["pill_r"]
            row_y = layout["row_y"]
            for side, col in enumerate(self._rows):
                for ctrl in col:
                    cx = width * (ctrl.paired_x_pct / 100.0)
                    cy = row_y[ctrl.paired_row]
                    hw = self._paired_cap_half_width(ctrl, u, width)
                    rects[ctrl.source] = (cx - hw, cy - pill_r, hw * 2.0, pill_r * 2.0, side)
            return rects

        col_margin = layout["col_margin"]
        col_w = layout["col_w"]
        v_margin = max(8.0, height * 0.028)
        for side, col in enumerate(self._rows):
            count = len(col)
            step = (height - 2.0 * v_margin) / max(1, count)
            half_h = min(step * 0.45, max(14.0, 26.0 * u))
            x = col_margin if side == 0 else width - col_margin - col_w
            for idx, ctrl in enumerate(col):
                cy = v_margin + (idx + 0.5) * step
                rects[ctrl.source] = (x, cy - half_h, col_w, half_h * 2.0, side)
        return rects

    # -- Public geometry / hit-testing helpers -----------------------------

    def photo_rect(self) -> tuple[float, float, float, float]:
        w, h = self._alloc_size()
        return self._compute_layout(w, h)["photo"]

    def art_to_widget(self, ax: float, ay: float) -> tuple[float, float]:
        px, py, pw, ph = self.photo_rect()
        return (px + ax * pw / ART_WIDTH, py + ay * ph / ART_HEIGHT)

    def callout_rect(self, source: str) -> tuple[float, float, float, float] | None:
        w, h = self._alloc_size()
        rects = self._callout_rects(w, h)
        r = rects.get(source)
        if r is None:
            return None
        return (r[0], r[1], r[2], r[3])

    def control_at(self, x: float, y: float) -> str:
        """Return exact controls.cpp source name at widget coordinates, or ''."""
        w, h = self._alloc_size()
        layout = self._compute_layout(w, h)
        u = layout["u"]
        pad = 3.5 * u if self._paired else 0.0

        # 1. Hit-test callout keycaps / rows first
        rects = self._callout_rects(w, h, layout)
        for ctrl in self._controls:
            rx, ry, rw, rh, _ = rects[ctrl.source]
            if (rx - pad) <= x <= (rx + rw + pad) and (ry - pad) <= y <= (ry + rh + pad):
                return ctrl.source

        # 2. Hit-test hardware targets on the controller artwork
        px, py, pw, ph = layout["photo"]
        if pw <= 1.0 or ph <= 1.0:
            return ""
        if not (px <= x <= px + pw and py <= y <= py + ph):
            return ""
        ax = (x - px) * ART_WIDTH / pw
        ay = (y - py) * ART_HEIGHT / ph

        best_source = ""
        best_dist = 3.5  # Slight forgiving margin around small buttons
        for ctrl in self._controls:
            poly = (
                _CONTOUR_POLYS.get((ctrl.contour_kind, ctrl.mirror_contour))
                if ctrl.contour_kind in _CONTOUR_DEFS
                else None
            )
            dist = ctrl.distance(ax, ay, poly)
            if dist < best_dist:
                best_dist = dist
                best_source = ctrl.source
        return best_source

    # -- Input events ------------------------------------------------------

    def _update_cursor(self, hand: bool) -> None:
        if hand == self._cursor_hand:
            return
        self._cursor_hand = hand
        win = self.get_window()
        if win is None:
            return
        try:
            display = win.get_display()
            cursor = (
                Gdk.Cursor.new_from_name(display, "pointer") if hand else None
            )
            win.set_cursor(cursor)
        except Exception:
            pass

    def _on_motion(self, _widget: Gtk.Widget, event: Gdk.EventMotion) -> bool:
        hit = self.control_at(float(event.x), float(event.y))
        self._update_cursor(bool(hit))
        if hit != self._hovered:
            self._hovered = hit
            self.queue_draw()
        return False

    def _on_leave(self, _widget: Gtk.Widget, _event: Gdk.EventCrossing) -> bool:
        self.clear_hover()
        return False

    def _on_button_press(self, _widget: Gtk.Widget, event: Gdk.EventButton) -> bool:
        if event.type != Gdk.EventType.BUTTON_PRESS:
            return False
        ok, button = event.get_button()
        if not ok or button != 1:
            return False
        hit = self.control_at(float(event.x), float(event.y))
        if hit:
            if hit != self._hovered:
                self._hovered = hit
                self.queue_draw()
            if self._on_pick is not None:
                self._on_pick(hit)
            return True
        return False

    # -- Stage caching (HiDPI studio backdrop + resampled controller PNG) --

    def _ensure_stage(self, width: int, height: int, scale: int, layout: dict) -> cairo.ImageSurface:
        key = (width, height, scale, self._paired)
        if self._stage_surface is not None and self._stage_key == key:
            return self._stage_surface

        phys_w = max(1, int(width * scale))
        phys_h = max(1, int(height * scale))
        surf = cairo.ImageSurface(cairo.FORMAT_ARGB32, phys_w, phys_h)
        surf.set_device_scale(float(scale), float(scale))
        cr = cairo.Context(surf)

        # 1. Base dark fill
        cr.set_source_rgb(*COLOR_BASE)
        cr.paint()

        # 2. Soft studio radial spotlight behind the controller
        px, py, pw, ph = layout["photo"]
        cx = px + pw * 0.5
        cy = py + ph * 0.48
        rad = max(width, height) * 0.65
        pat = cairo.RadialGradient(cx, cy, rad * 0.04, cx, cy, rad)
        pat.add_color_stop_rgba(0.0, 0x24 / 255.0, 0x26 / 255.0, 0x32 / 255.0, 0.55)
        pat.add_color_stop_rgba(0.55, 0x16 / 255.0, 0x18 / 255.0, 0x20 / 255.0, 0.28)
        pat.add_color_stop_rgba(1.0, COLOR_BASE[0], COLOR_BASE[1], COLOR_BASE[2], 0.0)
        cr.set_source(pat)
        cr.paint()

        # 3. Subtle studio micro dot-grid fading out from the spotlight center
        spacing = max(14, int(round(min(width, height) / 24.0)))
        dot_r = max(0.7, min(1.2, layout["u"] * 0.85))
        max_rx = max(1.0, width * 0.48)
        max_ry = max(1.0, height * 0.48)
        ox = int(width * 0.5) % spacing
        oy = int(height * 0.5) % spacing
        for gy in range(oy, height, spacing):
            vy = (gy - cy) / max_ry
            vy2 = vy * vy * 0.85
            if vy2 >= 1.0:
                continue
            for gx in range(ox, width, spacing):
                vx = (gx - cx) / max_rx
                falloff = 1.0 - vx * vx * 1.15 - vy2
                if falloff <= 0.0:
                    continue
                alpha = min(0.11, falloff * falloff * 0.14)
                cr.set_source_rgba(0xA8 / 255.0, 0xB2 / 255.0, 0xCC / 255.0, alpha)
                cr.arc(gx, gy, dot_r, 0.0, math.tau)
                cr.fill()

        # 4. Soft grounding contact shadow under the controller grips
        sx = px + pw * 0.5
        sy = py + ph * (418.0 / ART_HEIGHT)
        srx = pw * (260.0 / ART_WIDTH)
        sry = max(4.0, ph * (28.0 / ART_HEIGHT))
        cr.save()
        cr.translate(sx, sy)
        cr.scale(1.0, sry / max(1.0, srx))
        shad = cairo.RadialGradient(0.0, 0.0, 0.0, 0.0, 0.0, srx)
        shad.add_color_stop_rgba(0.0, 0.0, 0.0, 0.0, 0.42)
        shad.add_color_stop_rgba(0.65, 0.0, 0.0, 0.0, 0.16)
        shad.add_color_stop_rgba(1.0, 0.0, 0.0, 0.0, 0.0)
        cr.set_source(shad)
        cr.arc(0.0, 0.0, srx, 0.0, math.tau)
        cr.fill()
        cr.restore()

        # 5. High-quality HiDPI controller artwork composite
        if self._art_surface is not None and pw > 1.0 and ph > 1.0:
            src_w = self._art_surface.get_width()
            src_h = self._art_surface.get_height()
            if src_w > 0 and src_h > 0:
                cr.save()
                cr.translate(px, py)
                cr.scale(pw / src_w, ph / src_h)
                pattern = cairo.SurfacePattern(self._art_surface)
                pattern.set_filter(cairo.FILTER_BEST)
                cr.set_source(pattern)
                cr.paint()
                cr.restore()
        else:
            # Graceful fallback silhouette if PNG assets were unavailable
            self._draw_fallback_shell(cr, px, py, pw, ph)

        # 6. Center divider line between Front and Back panes in 'both' mode
        if self._paired and self._rear:
            pad_y = max(12.0, 20.0 * layout["u"])
            cr.set_source_rgb(*COLOR_BORDER)
            cr.set_line_width(1.0)
            cr.move_to(0.5, pad_y)
            cr.line_to(0.5, max(pad_y, height - pad_y))
            cr.stroke()

        self._stage_surface = surf
        self._stage_key = key
        return surf

    def _draw_fallback_shell(
        self, cr: cairo.Context, px: float, py: float, pw: float, ph: float
    ) -> None:
        sx = pw / ART_WIDTH
        sy = ph / ART_HEIGHT
        _rounded_rect_path(
            cr,
            px + 140.0 * sx,
            py + 45.0 * sy,
            520.0 * sx,
            350.0 * sy,
            48.0 * min(sx, sy),
        )
        cr.set_source_rgb(*COLOR_PANEL)
        cr.fill_preserve()
        cr.set_source_rgb(*COLOR_BORDER)
        cr.set_line_width(1.5)
        cr.stroke()

    # -- Vector hardware contour highlights on the controller photo --------

    def _trace_control_path(
        self,
        cr: cairo.Context,
        ctrl: ControlSpec,
        px: float,
        py: float,
        pw: float,
        ph: float,
    ) -> None:
        sx = pw / ART_WIDTH
        sy = ph / ART_HEIGHT

        if ctrl.contour_kind in _CONTOUR_DEFS:
            segs = _CONTOUR_SEGMENTS[(ctrl.contour_kind, ctrl.mirror_contour)]
            cr.new_path()
            start0 = segs[0][0]
            cr.move_to(px + start0[0] * sx, py + start0[1] * sy)
            for _, c1, c2, end in segs:
                cr.curve_to(
                    px + c1[0] * sx, py + c1[1] * sy,
                    px + c2[0] * sx, py + c2[1] * sy,
                    px + end[0] * sx, py + end[1] * sy,
                )
            cr.close_path()
            return

        if ctrl.contour_kind == "stick":
            # Match thumbstick metal cup rim in front.png (thumbY=138.55)
            cx = px + ctrl.x * sx
            cy = py + 138.55 * sy
            rx = 25.5 * sx
            ry = 23.8 * sy
            cr.save()
            cr.translate(cx, cy)
            cr.scale(rx, ry)
            cr.new_sub_path()
            cr.arc(0.0, 0.0, 1.0, 0.0, math.tau)
            cr.restore()
            return

        if ctrl.contour_kind == "dpad":
            # Open U-shaped rocker arm (leaves central hub clean)
            cr.new_path()
            r = 5.5 * min(sx, sy)
            if ctrl.source == "up":
                x0, x1 = px + 218.2 * sx, px + 249.6 * sx
                y0, y1 = py + 73.5 * sy, py + 98.0 * sy
                cr.move_to(x0, y1)
                cr.line_to(x0, y0 + r)
                cr.arc(x0 + r, y0 + r, r, math.pi, math.pi * 1.5)
                cr.line_to(x1 - r, y0)
                cr.arc(x1 - r, y0 + r, r, -math.pi * 0.5, 0.0)
                cr.line_to(x1, y1)
            elif ctrl.source == "down":
                x0, x1 = px + 217.3 * sx, px + 248.7 * sx
                y0, y1 = py + 127.5 * sy, py + 152.0 * sy
                cr.move_to(x0, y0)
                cr.line_to(x0, y1 - r)
                cr.arc(x0 + r, y1 - r, r, math.pi, math.pi * 0.5)
                cr.line_to(x1 - r, y1)
                cr.arc(x1 - r, y1 - r, r, math.pi * 0.5, 0.0)
                cr.line_to(x1, y0)
            elif ctrl.source == "left":
                x0, x1 = px + 191.0 * sx, px + 218.5 * sx
                y0, y1 = py + 98.2 * sy, py + 128.8 * sy
                cr.move_to(x1, y0)
                cr.line_to(x0 + r, y0)
                cr.arc(x0 + r, y0 + r, r, -math.pi * 0.5, -math.pi)
                cr.line_to(x0, y1 - r)
                cr.arc(x0 + r, y1 - r, r, math.pi, math.pi * 0.5)
                cr.line_to(x1, y1)
            else:  # right
                x0, x1 = px + 248.5 * sx, px + 276.0 * sx
                y0, y1 = py + 96.7 * sy, py + 127.3 * sy
                cr.move_to(x0, y0)
                cr.line_to(x1 - r, y0)
                cr.arc(x1 - r, y0 + r, r, -math.pi * 0.5, 0.0)
                cr.line_to(x1, y1 - r)
                cr.arc(x1 - r, y1 - r, r, 0.0, math.pi * 0.5)
                cr.line_to(x0, y1)
            return

        cx = px + ctrl.x * sx
        cy = py + ctrl.y * sy
        rx = ctrl.rx * sx
        ry = ctrl.ry * sy

        cr.save()
        cr.translate(cx, cy)
        if ctrl.rotation:
            cr.rotate(math.radians(ctrl.rotation))
        if ctrl.radius == 0.0:
            cr.scale(rx, ry)
            cr.new_sub_path()
            cr.arc(0.0, 0.0, 1.0, 0.0, math.tau)
        else:
            _rounded_rect_path(cr, -rx, -ry, rx * 2.0, ry * 2.0, ctrl.radius * min(sx, sy))
        cr.restore()

    def _draw_photo_highlights(self, cr: cairo.Context, layout: dict) -> None:
        px, py, pw, ph = layout["photo"]
        sx = pw / ART_WIDTH
        line_w = max(1.3, min(3.2, sx * 2.1))

        for ctrl in self._controls:
            is_live = ctrl.source in self._pressed
            is_selected = ctrl.source == self._selected
            is_hovered = ctrl.source == self._hovered
            if not (is_live or is_selected or is_hovered):
                continue

            if is_live:
                color = COLOR_LIVE
            elif is_selected:
                color = COLOR_ACCENT
            else:
                color = COLOR_PHOTO_HOVER

            cr.save()
            self._trace_control_path(cr, ctrl, px, py, pw, ph)
            cr.set_line_cap(cairo.LINE_CAP_ROUND)
            cr.set_line_join(cairo.LINE_JOIN_ROUND)

            # Soft outer glow for live press or active selection
            if is_live or is_selected:
                glow_alpha = 0.24 if is_live else 0.16
                cr.set_source_rgba(color[0], color[1], color[2], glow_alpha)
                cr.set_line_width(line_w * 3.6)
                cr.stroke_preserve()
                if is_live and ctrl.contour_kind != "dpad":
                    cr.set_source_rgba(color[0], color[1], color[2], 0.12)
                    cr.fill_preserve()

            # Subtle dark shadow rim for contrast on glossy caps
            cr.set_source_rgba(0.04, 0.04, 0.06, 0.55)
            cr.set_line_width(line_w + 1.4)
            cr.stroke_preserve()

            # Crisp bright contour stroke
            cr.set_source_rgba(color[0], color[1], color[2], 0.96)
            cr.set_line_width(line_w)
            cr.stroke()
            cr.restore()

            # Live touch dot on active trackpads (matches four-players.png)
            if is_live and ctrl.source in ("left-pad", "right-pad"):
                dot_x = px + ctrl.x * (pw / ART_WIDTH)
                dot_y = py + (ctrl.y - 8.0) * (ph / ART_HEIGHT)
                dot_r = max(3.2, min(7.0, sx * 5.2))
                cr.save()
                cr.set_source_rgba(COLOR_LIVE[0], COLOR_LIVE[1], COLOR_LIVE[2], 0.30)
                cr.arc(dot_x, dot_y, dot_r * 1.9, 0.0, math.tau)
                cr.fill()
                cr.set_source_rgb(*COLOR_LIVE)
                cr.arc(dot_x, dot_y, dot_r, 0.0, math.tau)
                cr.fill()
                cr.restore()

    # -- Connector wires ---------------------------------------------------

    def _draw_connector(
        self,
        cr: cairo.Context,
        ctrl: ControlSpec,
        rect: tuple[float, float, float, float, int],
        layout: dict,
        color: tuple[float, float, float],
        single_from_x: float | None = None,
    ) -> None:
        rx, ry, rw, rh, side = rect
        px, py, pw, ph = layout["photo"]
        u = layout["u"]
        mid_y = ry + rh * 0.5

        if self._paired:
            ax, ay = ctrl.paired_anchor
            tx = px + ax * pw / ART_WIDTH
            ty = py + ay * ph / ART_HEIGHT
            from_x = rx + rw * 0.5
            if mid_y < ty:
                from_y = ry + rh
                bend_y = py + 4.0 * u
            else:
                from_y = ry
                bend_y = py + ph - 6.0 * u
            pts = [(from_x, from_y), (from_x, bend_y), (tx, ty)]
            if ctrl.source == "x":
                pts[1] = (tx, bend_y)
            elif ctrl.source in ("left-stick", "right-stick"):
                # Clean L-bend up outside the trackpad and right/left into the stick
                pts[1] = (from_x, py + ph * (162.0 / ART_HEIGHT))
        else:
            ax, ay = ctrl.single_anchor
            tx = px + ax * pw / ART_WIDTH
            ty = py + ay * ph / ART_HEIGHT
            if single_from_x is not None:
                from_x = single_from_x
            else:
                from_x = (rx + rw) if side == 0 else rx
            elbow = from_x + (tx - from_x) / 3.0
            pts = [(from_x, mid_y), (elbow, mid_y), (tx, ty)]
            if ctrl.source in ("left-stick", "right-stick"):
                outside = 211.0 if ctrl.source == "left-stick" else (ART_WIDTH - 211.0)
                ox = px + outside * pw / ART_WIDTH
                oy = py + 210.0 * ph / ART_HEIGHT
                pts = [
                    (from_x, mid_y),
                    (from_x + (ox - from_x) / 3.0, mid_y),
                    (ox, oy),
                    (ox + (tx - ox) * 0.5, ty),
                    (tx, ty),
                ]
            elif ctrl.source in ("guide", "start"):
                pts = [
                    (from_x, mid_y),
                    (from_x + (tx - from_x) * 0.15, mid_y),
                    (tx, mid_y),
                    (tx, ty),
                ]
            elif ctrl.source == "back":
                top_y = py + ph / 16.0
                pts = [
                    (from_x, mid_y),
                    (from_x + 10.0 * u, mid_y),
                    (from_x + 48.0 * u, top_y),
                    (tx, top_y),
                    (tx, ty),
                ]
            elif ctrl.source == "quick":
                bot_y = py + ph * 0.81
                pts = [
                    (from_x, mid_y),
                    (from_x - 12.0 * u, mid_y),
                    (elbow, bot_y),
                    (tx, bot_y),
                    (tx, ty),
                ]

        cr.save()
        cr.set_line_width(max(1.15, min(2.4, 1.35 * u)))
        cr.set_line_cap(cairo.LINE_CAP_ROUND)
        cr.set_line_join(cairo.LINE_JOIN_ROUND)
        cr.set_source_rgba(color[0], color[1], color[2], 0.92)
        cr.move_to(pts[0][0], pts[0][1])
        for ptx, pty in pts[1:]:
            cr.line_to(ptx, pty)
        cr.stroke()

        # Endpoint marker dot with dark base halo
        halo_r = max(2.8, 3.6 * u)
        dot_r = max(1.8, 2.3 * u)
        cr.set_source_rgb(*COLOR_BASE)
        cr.arc(tx, ty, halo_r, 0.0, math.tau)
        cr.fill()
        cr.set_source_rgb(*color)
        cr.arc(tx, ty, dot_r, 0.0, math.tau)
        cr.fill()
        cr.restore()

    # -- Callout keycaps, remap badges, headings, and hover readout --------

    def _draw_remap_dot(
        self,
        cr: cairo.Context,
        cap_x: float,
        cap_y: float,
        cap_w: float,
        corner: float,
        u: float,
        live: bool,
    ) -> None:
        inset = corner * 0.293
        dx = cap_x + cap_w - inset
        dy = cap_y + inset
        dot_r = max(2.2, 3.0 * u)
        halo_r = max(dot_r + 1.2, 4.3 * u)
        cr.save()
        cr.set_source_rgb(*COLOR_BASE)
        cr.arc(dx, dy, halo_r, 0.0, math.tau)
        cr.fill()
        cr.set_source_rgb(*(COLOR_LIVE if live else COLOR_ACCENT))
        cr.arc(dx, dy, dot_r, 0.0, math.tau)
        cr.fill()
        cr.restore()

    def _single_connector_x(
        self,
        cr: cairo.Context,
        ctrl: ControlSpec,
        rect: tuple[float, float, float, float, int],
        u: float,
    ) -> float:
        """Compute clean wire start X just past the rendered callout text."""
        rx, ry, rw, rh, side = rect
        cap_h = min(rh, max(20.0, 28.0 * u))
        if ctrl.wide_cap == "wide":
            cap_w = min(rw * 0.40, max(36.0, 48.0 * u))
        elif ctrl.wide_cap == "medium":
            cap_w = min(rw * 0.36, max(32.0, 42.0 * u))
        else:
            cap_w = cap_h
        gap = max(6.0, 9.0 * u)
        max_tw = max(4.0, rw - cap_w - gap)
        mapping = self._labels.get(ctrl.source, "")
        title_px = max(9.0, min(13.5 * u, rh * 0.42))
        sub_px = max(8.0, min(11.5 * u, rh * 0.36))

        if len(ctrl.source) == 1 and mapping:
            text_w = _measure_pango_width(
                cr, mapping.replace("\n", " · "), title_px, Pango.Weight.SEMIBOLD, max_tw
            )
        elif mapping and rh >= 26.0:
            w1 = _measure_pango_width(cr, ctrl.display_name, title_px, Pango.Weight.SEMIBOLD, max_tw)
            w2 = _measure_pango_width(cr, mapping.replace("\n", " · "), sub_px, Pango.Weight.NORMAL, max_tw)
            text_w = max(w1, w2)
        else:
            lbl = f"{ctrl.display_name} · {mapping}" if mapping else ctrl.display_name
            text_w = _measure_pango_width(cr, lbl, title_px, Pango.Weight.SEMIBOLD, max_tw)

        pad = max(8.0, 12.0 * u)
        span = min(rw, cap_w + gap + text_w + pad)
        return (rx + span) if side == 0 else (rx + rw - span)

    def _draw_callouts(
        self, cr: cairo.Context, width: float, height: float, layout: dict
    ) -> None:
        u = layout["u"]
        rects = self._callout_rects(width, height, layout)

        # Draw active connectors first so keycap pills sit cleanly on top
        for ctrl in self._controls:
            is_live = ctrl.source in self._pressed
            is_selected = ctrl.source == self._selected
            is_hovered = ctrl.source == self._hovered
            if is_live or is_selected or is_hovered:
                wire_color = COLOR_LIVE if is_live else COLOR_ACCENT
                from_x = (
                    None
                    if self._paired
                    else self._single_connector_x(cr, ctrl, rects[ctrl.source], u)
                )
                self._draw_connector(
                    cr, ctrl, rects[ctrl.source], layout, wire_color, single_from_x=from_x
                )

        # Draw keycaps and (in single view) mapping labels
        for ctrl in self._controls:
            rx, ry, rw, rh, side = rects[ctrl.source]
            is_live = ctrl.source in self._pressed
            is_selected = ctrl.source == self._selected
            is_hovered = ctrl.source == self._hovered
            is_changed = ctrl.source in self._changed
            active = is_live or is_selected or is_hovered

            if self._paired:
                cap_x, cap_y, cap_w, cap_h = rx, ry, rw, rh
            else:
                cap_h = min(rh, max(20.0, 28.0 * u))
                if ctrl.wide_cap == "wide":
                    cap_w = min(rw * 0.40, max(36.0, 48.0 * u))
                elif ctrl.wide_cap == "medium":
                    cap_w = min(rw * 0.36, max(32.0, 42.0 * u))
                else:
                    cap_w = cap_h
                cap_y = ry + (rh - cap_h) * 0.5
                cap_x = rx if side == 0 else (rx + rw - cap_w)

            corner = (cap_h * 0.5) if ctrl.round_cap else min(cap_h * 0.5, max(5.0, 8.5 * u))

            # Fill & border colors
            if is_live:
                fill_color = (0x1B / 255.0, 0x2F / 255.0, 0x2B / 255.0)
                border_color = COLOR_LIVE
                fg_color = COLOR_LIVE
                sub_color = COLOR_LIVE
            elif is_selected:
                fill_color = (0x33 / 255.0, 0x22 / 255.0, 0x25 / 255.0)
                border_color = COLOR_ACCENT
                fg_color = COLOR_ACCENT
                sub_color = COLOR_TEXT
            elif is_hovered:
                fill_color = COLOR_FIELD_HOVER
                border_color = COLOR_ACCENT
                fg_color = COLOR_ACCENT
                sub_color = COLOR_TEXT
            else:
                fill_color = COLOR_FIELD
                border_color = COLOR_CHANGED_BORDER if is_changed else COLOR_BORDER
                fg_color = FACE_COLORS.get(ctrl.source, COLOR_TEXT)
                sub_color = COLOR_SECONDARY

            # Draw keycap badge
            cr.save()
            _rounded_rect_path(cr, cap_x + 0.5, cap_y + 0.5, cap_w - 1.0, cap_h - 1.0, corner)
            cr.set_source_rgb(*fill_color)
            cr.fill_preserve()
            cr.set_source_rgb(*border_color)
            cr.set_line_width(max(1.0, min(2.0, (1.4 if active else 1.0) * u)))
            cr.stroke()
            cr.restore()

            # Draw keycap glyph or label
            if ctrl.source in ("up", "down", "left", "right"):
                _draw_arrow_glyph(
                    cr,
                    ctrl.source,
                    cap_x + cap_w * 0.5,
                    cap_y + cap_h * 0.5,
                    min(cap_w, cap_h) * 0.54,
                    fg_color,
                    max(1.2, 1.55 * u),
                )
            elif not self._paired and ctrl.source in ("left-pad", "right-pad"):
                _draw_trackpad_glyph(
                    cr,
                    is_right=(ctrl.source == "right-pad"),
                    cx=cap_x + cap_w * 0.5,
                    cy=cap_y + cap_h * 0.5,
                    size=min(cap_w, cap_h) * 0.62,
                    color=fg_color,
                    line_width=max(1.15, 1.4 * u),
                )
            else:
                cap_text = ctrl.paired_label if self._paired else ctrl.cap_label
                is_single_letter = len(ctrl.source) == 1
                font_px = (12.5 if is_single_letter else 10.8) * u
                font_px = max(8.0, min(font_px, cap_h * 0.58))
                _draw_pango_text(
                    cr,
                    cap_text,
                    cap_x + 2.0,
                    cap_y,
                    max(2.0, cap_w - 4.0),
                    cap_h,
                    font_px,
                    Pango.Weight.SEMIBOLD,
                    fg_color,
                    Pango.Alignment.CENTER,
                    ellipsize=False,
                )

            # Remap indicator dot on top-right corner of the keycap
            if is_changed:
                self._draw_remap_dot(cr, cap_x, cap_y, cap_w, corner, u, is_live)

            # In single ('front' / 'back') view, draw full control name + mapping label
            if not self._paired:
                gap = max(6.0, 9.0 * u)
                if side == 0:
                    tx = cap_x + cap_w + gap
                    tw = max(4.0, (rx + rw) - tx)
                    align = Pango.Alignment.LEFT
                else:
                    tx = rx
                    tw = max(4.0, cap_x - gap - rx)
                    align = Pango.Alignment.RIGHT

                mapping = self._labels.get(ctrl.source, "")
                title_fg = COLOR_LIVE if is_live else (COLOR_ACCENT if active else COLOR_TEXT)
                title_px = max(9.0, min(13.5 * u, rh * 0.42))
                sub_px = max(8.0, min(11.5 * u, rh * 0.36))

                if len(ctrl.source) == 1 and mapping:
                    # Single-letter face buttons (A/B/X/Y): show mapping directly
                    _draw_pango_text(
                        cr,
                        mapping.replace("\n", " · "),
                        tx,
                        ry,
                        tw,
                        rh,
                        title_px,
                        Pango.Weight.SEMIBOLD,
                        title_fg,
                        align,
                    )
                elif mapping and rh >= 26.0:
                    # Two-line layout: control name + mapped output
                    half = rh * 0.5
                    _draw_pango_text(
                        cr,
                        ctrl.display_name,
                        tx,
                        ry,
                        tw,
                        half,
                        title_px,
                        Pango.Weight.SEMIBOLD,
                        title_fg,
                        align,
                    )
                    _draw_pango_text(
                        cr,
                        mapping.replace("\n", " · "),
                        tx,
                        ry + half,
                        tw,
                        half,
                        sub_px,
                        Pango.Weight.NORMAL,
                        sub_color,
                        align,
                    )
                else:
                    label_text = ctrl.display_name
                    if mapping:
                        label_text = f"{ctrl.display_name} · {mapping}"
                    _draw_pango_text(
                        cr,
                        label_text,
                        tx,
                        ry,
                        tw,
                        rh,
                        title_px,
                        Pango.Weight.SEMIBOLD,
                        title_fg,
                        align,
                    )

    def _draw_paired_chrome(
        self, cr: cairo.Context, width: float, height: float, layout: dict
    ) -> None:
        """Draw Front/Back title heading and bottom hover/status readout in Both mode."""
        u = layout["u"]
        title = "Back" if self._rear else "Front"
        _draw_pango_text(
            cr,
            title,
            0.0,
            layout["heading_y"],
            width,
            layout["heading_h"],
            max(11.5, 16.5 * u),
            Pango.Weight.SEMIBOLD,
            COLOR_TEXT,
            Pango.Alignment.CENTER,
            ellipsize=False,
        )

        # Pick active readout subject: hovered > pressed > selected > idle summary
        focus_source = self._hovered
        if not focus_source and self._pressed:
            for ctrl in self._controls:
                if ctrl.source in self._pressed:
                    focus_source = ctrl.source
                    break
        if not focus_source and self._selected:
            focus_source = self._selected

        sx, sy, sw, sh = layout["status_rect"]
        if focus_source:
            ctrl = next((c for c in self._controls if c.source == focus_source), None)
            if ctrl is not None:
                mapping = self._labels.get(ctrl.source, "")
                if mapping:
                    readout = f"{ctrl.display_name}   →   {mapping.replace(chr(10), ' · ')}"
                else:
                    readout = ctrl.display_name
                if ctrl.source in self._pressed:
                    fg = COLOR_LIVE
                elif ctrl.source == self._hovered:
                    fg = COLOR_TEXT
                else:
                    fg = COLOR_ACCENT
                _draw_pango_text(
                    cr,
                    readout,
                    sx,
                    sy,
                    sw,
                    sh,
                    max(9.5, 13.0 * u),
                    Pango.Weight.SEMIBOLD,
                    fg,
                    Pango.Alignment.CENTER,
                )
                return

        # Idle summary
        changed_names = [
            _short_name(c.source)
            for c in self._controls
            if c.source in self._changed
        ]
        if changed_names:
            shown = ", ".join(changed_names[:3])
            if len(changed_names) > 3:
                shown = f"{shown}, +{len(changed_names) - 3}"
            summary = f"● {len(changed_names)} remapped ({shown})"
        elif self._rear:
            summary = "Use New set to switch controls with a hold or a tap"
        else:
            summary = "Click any control to change what it does"

        _draw_pango_text(
            cr,
            summary,
            sx,
            sy,
            sw,
            sh,
            max(8.5, 11.8 * u),
            Pango.Weight.NORMAL,
            COLOR_SECONDARY,
            Pango.Alignment.CENTER,
        )

    # -- Main GTK3 draw callback -------------------------------------------

    def _on_draw(self, _widget: Gtk.Widget, cr: cairo.Context) -> bool:
        width, height = self._alloc_size()
        if width <= 1 or height <= 1:
            return False

        scale = max(1, int(self.get_scale_factor()))
        layout = self._compute_layout(float(width), float(height))

        # 1. Blit cached HiDPI stage surface
        stage = self._ensure_stage(width, height, scale, layout)
        cr.set_source_surface(stage, 0.0, 0.0)
        cr.paint()

        # 2. Vector hardware contour highlights on controller artwork
        self._draw_photo_highlights(cr, layout)

        # 3. Callout connectors, keycaps, remap indicators, and labels
        self._draw_callouts(cr, float(width), float(height), layout)

        # 4. Front/Back heading & live hover readout in Both mode
        if self._paired:
            self._draw_paired_chrome(cr, float(width), float(height), layout)

        return False


# ---------------------------------------------------------------------------
# Public ControllerView container
# ---------------------------------------------------------------------------
class ControllerView(Gtk.Box):
    """Interactive Steam Controller view supporting 'both', 'front', and 'back' modes.

    Args:
        art_dir: Directory containing ``front.png`` and ``rear.png``.
        on_pick: Callback invoked with the exact ``linux/src/controls.cpp``
            source name (including axis sources such as ``'left-stick'``,
            ``'right-stick'``, ``'left-pad'``, ``'right-pad'``,
            ``'left-trigger'``, ``'right-trigger'``) when the user clicks a
            control or callout button.
    """

    def __init__(
        self,
        art_dir: str,
        on_pick: Callable[[str], None] | None = None,
    ) -> None:
        super().__init__(orientation=Gtk.Orientation.HORIZONTAL, spacing=0)
        self.set_homogeneous(True)
        self.set_hexpand(True)
        self.set_vexpand(True)

        self._art_dir = os.fspath(art_dir)
        self._on_pick = on_pick
        self._view_mode: str = "both"

        front_surface = self._load_png(os.path.join(self._art_dir, "front.png"))
        rear_surface = self._load_png(os.path.join(self._art_dir, "rear.png"))

        self.front_canvas = _ControllerCanvas(
            rear=False,
            art_surface=front_surface,
            on_pick=self._handle_pick,
        )
        self.back_canvas = _ControllerCanvas(
            rear=True,
            art_surface=rear_surface,
            on_pick=self._handle_pick,
        )

        self.pack_start(self.front_canvas, True, True, 0)
        self.pack_start(self.back_canvas, True, True, 0)

        self._apply_view_mode("both")

    @staticmethod
    def _load_png(path: str) -> cairo.ImageSurface | None:
        if not path or not os.path.isfile(path):
            return None
        try:
            return cairo.ImageSurface.create_from_png(path)
        except (cairo.Error, OSError):
            return None

    def _handle_pick(self, source: str) -> None:
        if self._on_pick is not None:
            self._on_pick(source)

    @property
    def view_mode(self) -> str:
        """Return the active view mode: 'both', 'front', or 'back'."""
        return self._view_mode

    def _apply_view_mode(self, mode: str) -> None:
        self._view_mode = mode
        paired = mode == "both"
        self.front_canvas.set_paired(paired)
        self.back_canvas.set_paired(paired)
        self.front_canvas.clear_hover()
        self.back_canvas.clear_hover()

        if mode == "both":
            self.set_homogeneous(True)
            self.front_canvas.show()
            self.back_canvas.show()
        elif mode == "front":
            self.set_homogeneous(False)
            self.front_canvas.show()
            self.back_canvas.hide()
        else:  # 'back'
            self.set_homogeneous(False)
            self.front_canvas.hide()
            self.back_canvas.show()

    def set_view(self, mode: str) -> None:
        """Switch controller view between ``'both'``, ``'front'``, and ``'back'``."""
        normalized = (mode or "").strip().lower()
        if normalized not in ("both", "front", "back"):
            raise ValueError(f"Unsupported view mode {mode!r}; expected 'both', 'front', or 'back'")
        if normalized != self._view_mode:
            self._apply_view_mode(normalized)

    def update_state(
        self,
        labels: dict[str, str],
        changed: Iterable[str],
        selected: str,
        pressed: Iterable[str],
    ) -> None:
        """Update mapping labels, remapped controls, selection, and live presses."""
        clean_labels = dict(labels) if labels else {}
        clean_changed = frozenset(changed) if changed else frozenset()
        clean_selected = selected or ""
        clean_pressed = frozenset(pressed) if pressed else frozenset()

        self.front_canvas.set_state(clean_labels, clean_changed, clean_selected, clean_pressed)
        self.back_canvas.set_state(clean_labels, clean_changed, clean_selected, clean_pressed)
