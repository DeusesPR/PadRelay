"""Per-player hardware calibration and input timing diagnostics for PadRelay Linux.

Provides ``show(parent, config_dir: Path) -> bool``, a modal GTK3 + Cairo dialog
mirroring Windows PadRelay's Calibration & Diagnostics workflow:
  * Per-player (1..4) stick resting center offset measurement & rescaling
  * Trigger rest-floor / full-pull range calibration
  * Stationary gyroscope bias calibration (rad/s)
  * Live input timing diagnostics (interval_us, mapping_us, rate Hz, gaps, battery)

Saves validated per-player calibration files to ``config_dir / 'calibrationN.txt'``
(where N is 1..4) consumed by C++ ``padrelay::Calibration``.
"""

from __future__ import annotations

from collections import deque
from dataclasses import dataclass, field, replace
import math
import os
from pathlib import Path
import stat
import statistics
import time
from typing import Callable

import cairo
import gi

gi.require_version("Gdk", "3.0")
gi.require_version("Gtk", "3.0")
gi.require_version("Pango", "1.0")
gi.require_version("PangoCairo", "1.0")

from gi.repository import Gdk, GLib, Gtk, Pango, PangoCairo

try:
    from profile_model import atomic
    from tools_dialog import output_ready
    from widgets import box, button, combo, label, put, short, style
except ImportError:  # pragma: no cover
    from .profile_model import atomic
    from .tools_dialog import output_ready
    from .widgets import box, button, combo, label, put, short, style

# ---------------------------------------------------------------------------
# Safe bounds & constants (matched 1:1 with linux/src/calibration.hpp)
# ---------------------------------------------------------------------------
MIN_PLAYER = 1
MAX_PLAYER = 4
MAX_CALIBRATION_BYTES = 4096

RAD_TO_DEG = 180.0 / math.pi
GYRO_FULL_SCALE_RAD = 3.5

MAX_STICK_OFFSET = 0.35
MAX_STICK_SAMPLE_JITTER = 0.25

MIN_TRIGGER_FLOOR = 0
MAX_TRIGGER_FLOOR = 50
MIN_TRIGGER_CEILING = 20
MAX_TRIGGER_CEILING = 100

MAX_GYRO_BIAS_RAD = 2.0
MAX_GYRO_SAMPLE_SPREAD = 0.35
MAX_GYRO_REST_MAGNITUDE = 1.0

DIAG_IDLE_CUTOFF_US = 500_000.0
DIAG_MIN_GAP_US = 25_000.0
DIAG_MAX_GAP_US = 60_000.0
DIAG_IDLE_AGE_S = 0.5

DEFAULT_SAMPLE_WINDOW_S = 1.5
TIMER_INTERVAL_MS = 33

TAB_STICKS = 0
TAB_TRIGGERS = 1
TAB_GYRO = 2
TAB_DIAG = 3

# PadRelay dark palette (matching linux/gui/theme.css & controller.py)
COLOR_BASE = (0x10 / 255.0, 0x11 / 255.0, 0x15 / 255.0)       # #101115
COLOR_CARD = (0x1B / 255.0, 0x1D / 255.0, 0x24 / 255.0)       # #1b1d24
COLOR_FIELD = (0x25 / 255.0, 0x27 / 255.0, 0x30 / 255.0)      # #252730
COLOR_HOVER = (0x35 / 255.0, 0x38 / 255.0, 0x44 / 255.0)      # #353844
COLOR_BORDER = (0x35 / 255.0, 0x37 / 255.0, 0x40 / 255.0)     # #353740
COLOR_TAB_FILL = (0x36 / 255.0, 0x22 / 255.0, 0x24 / 255.0)   # #362224
COLOR_TEXT = (0xF6 / 255.0, 0xF7 / 255.0, 0xFA / 255.0)       # #f6f7fa
COLOR_SECONDARY = (0xB8 / 255.0, 0xBD / 255.0, 0xCC / 255.0)  # #b8bdcc
COLOR_ACCENT = (0xFF / 255.0, 0x70 / 255.0, 0x5F / 255.0)     # #ff705f
COLOR_LIVE = (0x60 / 255.0, 0xE3 / 255.0, 0xBA / 255.0)       # #60e3ba


class CalibrationError(ValueError):
    """Raised when calibration data or file paths violate safety bounds."""


def _is_int(value: object) -> bool:
    return isinstance(value, int) and not isinstance(value, bool)


def _clean_zero(value: float) -> float:
    if not math.isfinite(value) or abs(value) < 1e-12:
        return 0.0
    return float(value)


def _round4(value: float) -> float:
    return _clean_zero(round(float(value), 4))


# ---------------------------------------------------------------------------
# Calibration data model & math (matching padrelay::Calibration)
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class StickOffset:
    x: float = 0.0
    y: float = 0.0

    def is_zero(self) -> bool:
        return self.x == 0.0 and self.y == 0.0

    def validate(self, name: str = "stick") -> None:
        if (
            isinstance(self.x, bool)
            or isinstance(self.y, bool)
            or not isinstance(self.x, (int, float))
            or not isinstance(self.y, (int, float))
            or not math.isfinite(self.x)
            or not math.isfinite(self.y)
            or abs(self.x) > MAX_STICK_OFFSET
            or abs(self.y) > MAX_STICK_OFFSET
        ):
            raise CalibrationError(
                f"{name} center offset must stay within ±{MAX_STICK_OFFSET * 100:.0f}%"
            )


@dataclass(frozen=True)
class TriggerRange:
    min: int = 0
    max: int = 100

    def effective_max(self) -> int:
        return 100 if self.max == 0 else self.max

    def is_zero(self) -> bool:
        return self.min == 0 and (self.max == 0 or self.max == 100)

    def validate(self, name: str = "trigger") -> None:
        if not _is_int(self.min) or not _is_int(self.max):
            raise CalibrationError(f"{name} range bounds must be integers")
        if self.min < MIN_TRIGGER_FLOOR or self.min > MAX_TRIGGER_FLOOR:
            raise CalibrationError(
                f"{name} rest floor must be between {MIN_TRIGGER_FLOOR}% and {MAX_TRIGGER_FLOOR}%"
            )
        if self.max != 0 and (self.max < MIN_TRIGGER_CEILING or self.max > MAX_TRIGGER_CEILING):
            raise CalibrationError(
                f"{name} maximum pull must be between {MIN_TRIGGER_CEILING}% and {MAX_TRIGGER_CEILING}%"
            )
        if self.min >= self.effective_max():
            raise CalibrationError(f"{name} rest floor must stay below maximum pull")


@dataclass(frozen=True)
class GyroBias:
    x: float = 0.0  # RawControllerFrame.gyro_x (pitch, rad/s)
    y: float = 0.0  # RawControllerFrame.gyro_y (yaw, rad/s)
    z: float = 0.0  # RawControllerFrame.gyro_z (roll, rad/s)

    def is_zero(self) -> bool:
        return self.x == 0.0 and self.y == 0.0 and self.z == 0.0

    def validate(self) -> None:
        for v in (self.x, self.y, self.z):
            if (
                isinstance(v, bool)
                or not isinstance(v, (int, float))
                or not math.isfinite(v)
                or abs(v) > MAX_GYRO_BIAS_RAD
            ):
                raise CalibrationError(
                    f"gyro bias values must stay within ±{MAX_GYRO_BIAS_RAD:.1f} rad/s"
                )


@dataclass
class PlayerCalibration:
    left_stick: StickOffset = field(default_factory=StickOffset)
    right_stick: StickOffset = field(default_factory=StickOffset)
    left_trigger: TriggerRange = field(default_factory=TriggerRange)
    right_trigger: TriggerRange = field(default_factory=TriggerRange)
    gyro: GyroBias = field(default_factory=GyroBias)

    def clone(self) -> PlayerCalibration:
        return PlayerCalibration(
            left_stick=replace(self.left_stick),
            right_stick=replace(self.right_stick),
            left_trigger=replace(self.left_trigger),
            right_trigger=replace(self.right_trigger),
            gyro=replace(self.gyro),
        )

    def is_identity(self) -> bool:
        return (
            self.left_stick.is_zero()
            and self.right_stick.is_zero()
            and self.left_trigger.is_zero()
            and self.right_trigger.is_zero()
            and self.gyro.is_zero()
        )

    def validate(self) -> None:
        self.left_stick.validate("left stick")
        self.right_stick.validate("right stick")
        self.left_trigger.validate("left trigger")
        self.right_trigger.validate("right trigger")
        self.gyro.validate()

    def apply_axes(self, axes: list[int] | tuple[int, ...]) -> tuple[int, int, int, int, int, int]:
        lx = recalibrate_stick_i16(axes[0], self.left_stick.x)
        ly = recalibrate_stick_i16(axes[1], self.left_stick.y)
        rx = recalibrate_stick_i16(axes[2], self.right_stick.x)
        ry = recalibrate_stick_i16(axes[3], self.right_stick.y)
        lt = calibrate_trigger_i16(axes[4], self.left_trigger)
        rt = calibrate_trigger_i16(axes[5], self.right_trigger)
        return (lx, ly, rx, ry, lt, rt)

    def apply_gyro(self, gyro: tuple[float, float, float]) -> tuple[float, float, float]:
        return (
            calibrate_gyro_axis(gyro[0], self.gyro.x),
            calibrate_gyro_axis(gyro[1], self.gyro.y),
            calibrate_gyro_axis(gyro[2], self.gyro.z),
        )


def normalize_stick_i16(raw: int) -> float:
    raw = max(-32768, min(32767, int(raw)))
    if raw < 0:
        return raw / 32768.0
    return raw / 32767.0


def recalibrate_stick_axis(v: float, center: float) -> float:
    if not math.isfinite(center) or center == 0.0:
        return max(-1.0, min(1.0, v))
    c = max(-MAX_STICK_OFFSET, min(MAX_STICK_OFFSET, center))
    if c == 0.0:
        return max(-1.0, min(1.0, v))
    d = v - c
    if d >= 0.0:
        return min(1.0, d / (1.0 - c))
    return max(-1.0, d / (1.0 + c))


def recalibrate_stick_i16(raw: int, center: float) -> int:
    raw_i = max(-32768, min(32767, int(raw)))
    if not math.isfinite(center) or center == 0.0:
        return raw_i
    c = max(-MAX_STICK_OFFSET, min(MAX_STICK_OFFSET, center))
    if c == 0.0:
        return raw_i
    scaled = recalibrate_stick_axis(normalize_stick_i16(raw_i), c)
    if scaled < 0.0:
        return max(-32768, min(32767, int(round(scaled * 32768.0))))
    return max(-32768, min(32767, int(round(scaled * 32767.0))))


def trigger_raw_percent(raw: int) -> int:
    if raw <= 0:
        return 0
    return min(100, (int(raw) * 100 + 32767 // 2) // 32767)


def calibrate_trigger_i16(raw: int, tr: TriggerRange) -> int:
    if raw <= 0:
        return 0
    raw_i = min(32767, int(raw))
    min_pct = max(MIN_TRIGGER_FLOOR, min(MAX_TRIGGER_FLOOR, int(tr.min)))
    max_pct = (
        100
        if tr.max == 0
        else max(MIN_TRIGGER_CEILING, min(MAX_TRIGGER_CEILING, int(tr.max)))
    )
    if min_pct == 0 and max_pct == 100:
        return raw_i
    if max_pct <= min_pct:
        return raw_i
    lo = (min_pct * 32767) // 100
    hi = (max_pct * 32767) // 100 if max_pct < 100 else 32767
    if hi <= lo or raw_i <= lo:
        return 0
    if raw_i >= hi:
        return 32767
    return ((raw_i - lo) * 32767) // (hi - lo)


def calibrate_gyro_axis(raw: float, bias: float) -> float:
    if not math.isfinite(raw):
        return 0.0
    if not math.isfinite(bias) or bias == 0.0:
        return float(raw)
    b = max(-MAX_GYRO_BIAS_RAD, min(MAX_GYRO_BIAS_RAD, float(bias)))
    return float(raw) - b


# ---------------------------------------------------------------------------
# File serialization & safe I/O (`config_dir / 'calibrationN.txt'`)
# ---------------------------------------------------------------------------
def validate_player(player: int) -> int:
    if not _is_int(player) or player < MIN_PLAYER or player > MAX_PLAYER:
        raise CalibrationError(f"player must be an integer between {MIN_PLAYER} and {MAX_PLAYER}")
    return player


def calibration_path(config_dir: Path | str, player: int) -> Path:
    validate_player(player)
    return Path(config_dir) / f"calibration{player}.txt"


def _parse_strict_int(token: str, key: str) -> int:
    s = token.strip()
    if not s:
        raise CalibrationError(f"empty integer value for {key}")
    digits = s[1:] if s[0] in "+-" else s
    if not digits or not digits.isdigit():
        raise CalibrationError(f"invalid integer '{token}' for {key}")
    return int(s)


def _parse_strict_float(token: str, key: str) -> float:
    s = token.strip()
    if not s:
        raise CalibrationError(f"empty numeric value for {key}")
    try:
        val = float(s)
    except ValueError as exc:
        raise CalibrationError(f"invalid float '{token}' for {key}") from exc
    if not math.isfinite(val):
        raise CalibrationError(f"non-finite float '{token}' for {key}")
    return _clean_zero(val)


def parse_calibration_text(text: str) -> PlayerCalibration:
    if not isinstance(text, str):
        raise CalibrationError("calibration text must be a string")
    if len(text.encode("utf-8")) > MAX_CALIBRATION_BYTES:
        raise CalibrationError("calibration file exceeds maximum size limit (4 KiB)")
    if "\x00" in text:
        raise CalibrationError("calibration file contains NUL bytes")

    lx = ly = rx = ry = 0.0
    lt_min, lt_max = 0, 100
    rt_min, rt_max = 0, 100
    gx = gy = gz = 0.0

    for line_no, raw_line in enumerate(text.splitlines(), start=1):
        for comment_char in ("#", ";"):
            idx = raw_line.find(comment_char)
            if idx != -1:
                raw_line = raw_line[:idx]
        line = raw_line.strip()
        if not line:
            continue
        if line.startswith("[") and line.endswith("]"):
            hdr = line[1:-1].strip().lower().replace("-", "_")
            if hdr != "calibration":
                raise CalibrationError(f"line {line_no}: unknown section [{hdr}]")
            continue
        if "=" not in line:
            raise CalibrationError(f"line {line_no}: expected key = value")
        raw_key, raw_val = line.split("=", 1)
        key = raw_key.strip().lower().replace("-", "_")
        val = raw_val.strip()
        if not key or not val:
            raise CalibrationError(f"line {line_no}: empty key or value")

        if key == "left_x":
            lx = _parse_strict_float(val, key)
        elif key == "left_y":
            ly = _parse_strict_float(val, key)
        elif key == "right_x":
            rx = _parse_strict_float(val, key)
        elif key == "right_y":
            ry = _parse_strict_float(val, key)
        elif key == "left_trigger_min":
            lt_min = _parse_strict_int(val, key)
        elif key == "left_trigger_max":
            lt_max = _parse_strict_int(val, key)
        elif key == "right_trigger_min":
            rt_min = _parse_strict_int(val, key)
        elif key == "right_trigger_max":
            rt_max = _parse_strict_int(val, key)
        elif key == "gyro_x":
            gx = _parse_strict_float(val, key)
        elif key == "gyro_y":
            gy = _parse_strict_float(val, key)
        elif key == "gyro_z":
            gz = _parse_strict_float(val, key)
        else:
            raise CalibrationError(f"line {line_no}: unknown calibration key '{raw_key.strip()}'")

    cal = PlayerCalibration(
        left_stick=StickOffset(lx, ly),
        right_stick=StickOffset(rx, ry),
        left_trigger=TriggerRange(lt_min, 100 if lt_max == 0 else lt_max),
        right_trigger=TriggerRange(rt_min, 100 if rt_max == 0 else rt_max),
        gyro=GyroBias(gx, gy, gz),
    )
    # Validate raw lt_max/rt_max before 0->100 normalization so negative/too-low values fail
    TriggerRange(lt_min, lt_max).validate("left trigger")
    TriggerRange(rt_min, rt_max).validate("right trigger")
    cal.validate()
    return cal


def serialize_calibration_text(cal: PlayerCalibration) -> str:
    cal.validate()
    return (
        "# PadRelay per-player hardware calibration\n"
        f"left_x = {_clean_zero(cal.left_stick.x):.6f}\n"
        f"left_y = {_clean_zero(cal.left_stick.y):.6f}\n"
        f"right_x = {_clean_zero(cal.right_stick.x):.6f}\n"
        f"right_y = {_clean_zero(cal.right_stick.y):.6f}\n"
        f"left_trigger_min = {cal.left_trigger.min}\n"
        f"left_trigger_max = {cal.left_trigger.effective_max()}\n"
        f"right_trigger_min = {cal.right_trigger.min}\n"
        f"right_trigger_max = {cal.right_trigger.effective_max()}\n"
        f"gyro_x = {_clean_zero(cal.gyro.x):.6f}\n"
        f"gyro_y = {_clean_zero(cal.gyro.y):.6f}\n"
        f"gyro_z = {_clean_zero(cal.gyro.z):.6f}\n"
    )


def load_calibration(config_dir: Path | str, player: int) -> PlayerCalibration:
    path = calibration_path(config_dir, player)
    try:
        st = os.lstat(path)
    except FileNotFoundError:
        return PlayerCalibration()
    except OSError as exc:
        raise CalibrationError(f"could not inspect {path.name}: {exc}") from exc

    if stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode):
        raise CalibrationError(f"refusing to read non-regular calibration file {path.name}")
    if st.st_size > MAX_CALIBRATION_BYTES:
        raise CalibrationError(f"{path.name} exceeds maximum size limit (4 KiB)")

    flags = os.O_RDONLY | getattr(os, "O_NOFOLLOW", 0)
    try:
        fd = os.open(path, flags)
        try:
            fst = os.fstat(fd)
            if not stat.S_ISREG(fst.st_mode):
                raise CalibrationError(f"refusing to read non-regular calibration file {path.name}")
            raw = os.read(fd, MAX_CALIBRATION_BYTES + 1)
        finally:
            os.close(fd)
    except CalibrationError:
        raise
    except OSError as exc:
        raise CalibrationError(f"could not read {path.name}: {exc}") from exc

    if len(raw) > MAX_CALIBRATION_BYTES:
        raise CalibrationError(f"{path.name} exceeds maximum size limit (4 KiB)")
    try:
        text = raw.decode("utf-8")
    except UnicodeDecodeError as exc:
        raise CalibrationError(f"{path.name} is not valid UTF-8") from exc
    return parse_calibration_text(text)


def save_calibration(config_dir: Path | str, player: int, cal: PlayerCalibration) -> Path:
    path = calibration_path(config_dir, player)
    content = serialize_calibration_text(cal)

    parent_dir = path.parent
    if parent_dir.exists():
        pst = os.lstat(parent_dir)
        if stat.S_ISLNK(pst.st_mode) or not stat.S_ISDIR(pst.st_mode):
            raise CalibrationError("refusing to write into symlinked or non-directory config_dir")

    try:
        st = os.lstat(path)
    except FileNotFoundError:
        st = None
    if st is not None and (stat.S_ISLNK(st.st_mode) or not stat.S_ISREG(st.st_mode)):
        raise CalibrationError(f"refusing to overwrite non-regular file {path.name}")

    atomic(path, content)
    return path


# ---------------------------------------------------------------------------
# Interactive samplers (Windows-parity algorithms & motion rejection)
# ---------------------------------------------------------------------------
def recommended_stick_deadzone(peak: float) -> int:
    if peak < 0.005:
        return 0
    pct = int(math.ceil(peak * 100.0)) + 3
    return min(40, max(2, pct))


@dataclass(frozen=True)
class StickDriftResult:
    samples: int = 0
    center: StickOffset = field(default_factory=StickOffset)
    peak_drift: float = 0.0
    peak_jitter: float = 0.0
    recommended_deadzone: int = 0
    deadzone_without_bias: int = 0
    moved: bool = False


class _StickSideAccum:
    def __init__(self) -> None:
        self.samples = 0
        self.sum_x = 0.0
        self.sum_y = 0.0
        self.min_x = 0.0
        self.max_x = 0.0
        self.min_y = 0.0
        self.max_y = 0.0
        self.peak_raw = 0.0
        self.points: list[tuple[float, float]] = []


class StickDriftSampler:
    def __init__(self) -> None:
        self.active = False
        self.started = 0.0
        self.window = DEFAULT_SAMPLE_WINDOW_S
        self.sides = (_StickSideAccum(), _StickSideAccum())

    def start(self, now_s: float, window_s: float = DEFAULT_SAMPLE_WINDOW_S) -> None:
        self.active = True
        self.started = float(now_s)
        self.window = window_s if window_s > 0.0 else DEFAULT_SAMPLE_WINDOW_S
        self.sides = (_StickSideAccum(), _StickSideAccum())

    def cancel(self) -> None:
        self.active = False

    def add(self, raw_sticks: tuple[int, int, int, int] | list[int]) -> None:
        if not self.active:
            return
        for side in range(2):
            x = normalize_stick_i16(raw_sticks[side * 2])
            y = normalize_stick_i16(raw_sticks[side * 2 + 1])
            d = self.sides[side]
            if d.samples == 0:
                d.min_x = d.max_x = x
                d.min_y = d.max_y = y
            else:
                d.min_x = min(d.min_x, x)
                d.max_x = max(d.max_x, x)
                d.min_y = min(d.min_y, y)
                d.max_y = max(d.max_y, y)
            d.sum_x += x
            d.sum_y += y
            d.samples += 1
            d.peak_raw = max(d.peak_raw, math.hypot(x, y))
            if len(d.points) < 256:
                d.points.append((x, y))

    def progress(self, now_s: float) -> float:
        if not self.active or self.window <= 0.0:
            return 0.0
        return min(1.0, max(0.0, (now_s - self.started) / self.window))

    def done(self, now_s: float) -> bool:
        return self.active and (now_s - self.started) >= self.window

    def finish(self) -> tuple[StickDriftResult, StickDriftResult]:
        self.active = False
        results: list[StickDriftResult] = []
        for side in range(2):
            d = self.sides[side]
            if d.samples == 0:
                results.append(StickDriftResult())
                continue
            mx = d.sum_x / d.samples
            my = d.sum_y / d.samples
            if d.points:
                peak_jitter = max(math.hypot(px - mx, py - my) for px, py in d.points)
            else:
                peak_jitter = math.hypot(d.max_x - d.min_x, d.max_y - d.min_y) * 0.5
            center_mag = math.hypot(mx, my)
            moved = peak_jitter > MAX_STICK_SAMPLE_JITTER or center_mag > MAX_STICK_OFFSET
            center = StickOffset()
            if not moved and center_mag >= 0.01:
                center = StickOffset(_round4(mx), _round4(my))
            rec_bias = recommended_stick_deadzone(peak_jitter)
            rec_raw = recommended_stick_deadzone(d.peak_raw)
            if not center.is_zero():
                rec_bias = max(3, rec_bias)
            else:
                rec_bias = rec_raw
            results.append(
                StickDriftResult(
                    samples=d.samples,
                    center=center,
                    peak_drift=d.peak_raw,
                    peak_jitter=peak_jitter,
                    recommended_deadzone=rec_bias,
                    deadzone_without_bias=rec_raw,
                    moved=moved,
                )
            )
        return (results[0], results[1])


@dataclass(frozen=True)
class TriggerCalResult:
    calibrated: bool = False
    rest_floor: int = 0
    peak_pull: int = 0
    cal: TriggerRange = field(default_factory=TriggerRange)


class _TriggerSideAccum:
    def __init__(self) -> None:
        self.samples = 0
        self.rest_max = 0
        self.peak = 0
        self.saw_release = False
        self.pulled = False


class TriggerRangeCalibrator:
    def __init__(self) -> None:
        self.active = False
        self.started = 0.0
        self.sides = (_TriggerSideAccum(), _TriggerSideAccum())

    def start(self, now_s: float = 0.0) -> None:
        self.active = True
        self.started = float(now_s)
        self.sides = (_TriggerSideAccum(), _TriggerSideAccum())

    def cancel(self) -> None:
        self.active = False

    def add(self, raw_triggers: tuple[int, int] | list[int]) -> None:
        if not self.active:
            return
        for side in range(2):
            pct = trigger_raw_percent(raw_triggers[side])
            s = self.sides[side]
            s.samples += 1
            if pct <= 20 and not s.pulled:
                s.saw_release = True
                s.rest_max = max(s.rest_max, pct)
            if pct >= 30:
                s.pulled = True
            s.peak = max(s.peak, pct)

    def finish(self) -> tuple[TriggerCalResult, TriggerCalResult]:
        self.active = False
        out: list[TriggerCalResult] = []
        for side in range(2):
            s = self.sides[side]
            if s.samples > 0 and s.pulled and s.peak >= s.rest_max + 20:
                min_pct = min(40, s.rest_max + 1) if s.rest_max > 0 else 0
                max_pct = 100
                if s.peak < 99:
                    max_pct = max(min_pct + 15, min(100, s.peak - 1))
                out.append(
                    TriggerCalResult(
                        calibrated=True,
                        rest_floor=s.rest_max,
                        peak_pull=s.peak,
                        cal=TriggerRange(min=min_pct, max=max_pct),
                    )
                )
            else:
                out.append(TriggerCalResult(calibrated=False, rest_floor=s.rest_max, peak_pull=s.peak))
        return (out[0], out[1])


@dataclass(frozen=True)
class GyroBiasResult:
    samples: int = 0
    bias: GyroBias = field(default_factory=GyroBias)
    peak_jitter_rad: float = 0.0
    recommended_deadzone: int = 0
    moved: bool = False
    insufficient: bool = False


class GyroBiasSampler:
    def __init__(self) -> None:
        self.active = False
        self.started = 0.0
        self.window = DEFAULT_SAMPLE_WINDOW_S
        self.samples = 0
        self.sum_x = self.sum_y = self.sum_z = 0.0
        self.min_x = self.max_x = 0.0
        self.min_y = self.max_y = 0.0
        self.min_z = self.max_z = 0.0

    def start(self, now_s: float, window_s: float = DEFAULT_SAMPLE_WINDOW_S) -> None:
        self.active = True
        self.started = float(now_s)
        self.window = window_s if window_s > 0.0 else DEFAULT_SAMPLE_WINDOW_S
        self.samples = 0
        self.sum_x = self.sum_y = self.sum_z = 0.0
        self.min_x = self.max_x = 0.0
        self.min_y = self.max_y = 0.0
        self.min_z = self.max_z = 0.0

    def cancel(self) -> None:
        self.active = False

    def add_sample(self, gx: float, gy: float, gz: float) -> None:
        if not self.active:
            return
        if not (math.isfinite(gx) and math.isfinite(gy) and math.isfinite(gz)):
            return
        if self.samples == 0:
            self.min_x = self.max_x = gx
            self.min_y = self.max_y = gy
            self.min_z = self.max_z = gz
        else:
            self.min_x = min(self.min_x, gx)
            self.max_x = max(self.max_x, gx)
            self.min_y = min(self.min_y, gy)
            self.max_y = max(self.max_y, gy)
            self.min_z = min(self.min_z, gz)
            self.max_z = max(self.max_z, gz)
        self.sum_x += gx
        self.sum_y += gy
        self.sum_z += gz
        self.samples += 1

    def progress(self, now_s: float) -> float:
        if not self.active or self.window <= 0.0:
            return 0.0
        return min(1.0, max(0.0, (now_s - self.started) / self.window))

    def done(self, now_s: float) -> bool:
        return self.active and (now_s - self.started) >= self.window

    def finish(self) -> GyroBiasResult:
        self.active = False
        if self.samples < 8:
            return GyroBiasResult(samples=self.samples, insufficient=True)
        n = float(self.samples)
        mx, my, mz = self.sum_x / n, self.sum_y / n, self.sum_z / n
        spread = max(self.max_x - self.min_x, self.max_y - self.min_y, self.max_z - self.min_z)
        mag = math.sqrt(mx * mx + my * my + mz * mz)
        if spread > MAX_GYRO_SAMPLE_SPREAD or mag > MAX_GYRO_REST_MAGNITUDE:
            return GyroBiasResult(samples=self.samples, moved=True, peak_jitter_rad=spread * 0.5)
        # 2D aim plane (pitch=x, yaw=y) peak deviation drives recommended deadzone
        dx = max(abs(self.max_x - mx), abs(self.min_x - mx))
        dy = max(abs(self.max_y - my), abs(self.min_y - my))
        jitter = math.hypot(dx, dy)
        rec_dz = min(20, max(2, int(math.ceil((jitter / GYRO_FULL_SCALE_RAD) * 100.0)) + 2))
        return GyroBiasResult(
            samples=self.samples,
            bias=GyroBias(_round4(mx), _round4(my), _round4(mz)),
            peak_jitter_rad=jitter,
            recommended_deadzone=rec_dz,
        )


# ---------------------------------------------------------------------------
# Input timing diagnostics (`interval_us` & `mapping_us` microseconds)
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class InputTimingSnapshot:
    total_reports: int = 0
    rate_hz: float = 0.0
    last_interval_us: float = 0.0
    avg_interval_us: float = 0.0
    peak_interval_us: float = 0.0
    jitter_us: float = 0.0
    gap_threshold_us: float = DIAG_MIN_GAP_US
    total_gaps: int = 0
    max_gap_us: float = 0.0
    last_mapping_us: float = 0.0
    avg_mapping_us: float = 0.0
    peak_mapping_us: float = 0.0
    streaming: bool = False
    idle: bool = True
    recent_intervals_us: tuple[float, ...] = ()


class InputTimingTracker:
    """Computes live preview sample rate, adaptive input gaps, and mapping latency."""

    def __init__(self) -> None:
        self.reset()

    def reset(self) -> None:
        self._intervals: deque[float] = deque(maxlen=64)
        self._mappings: deque[float] = deque(maxlen=64)
        self._total_reports = 0
        self._total_gaps = 0
        self._max_gap_us = 0.0
        self._last_interval_us = 0.0
        self._last_mapping_us = 0.0
        self._peak_mapping_us = 0.0
        self._last_active_s: float | None = None

    def gap_threshold_us(self) -> float:
        if len(self._intervals) < 8:
            return DIAG_MIN_GAP_US
        recent = list(self._intervals)[-16:]
        med = float(statistics.median(recent))
        if med <= 0.0:
            return DIAG_MIN_GAP_US
        return max(DIAG_MIN_GAP_US, min(DIAG_MAX_GAP_US, med * 3.0))

    def add_sample(
        self,
        interval_us: float,
        mapping_us: float,
        now_s: float | None = None,
    ) -> None:
        if now_s is None:
            now_s = time.monotonic()

        has_valid = False
        if math.isfinite(mapping_us) and mapping_us >= 0.0:
            self._last_mapping_us = float(mapping_us)
            self._mappings.append(self._last_mapping_us)
            self._peak_mapping_us = max(self._peak_mapping_us, self._last_mapping_us)
            has_valid = True

        if math.isfinite(interval_us) and interval_us > 0.0:
            dt = float(interval_us)
            self._last_interval_us = dt
            has_valid = True
            if dt < DIAG_IDLE_CUTOFF_US:
                threshold = self.gap_threshold_us()
                self._intervals.append(dt)
                self._last_active_s = float(now_s)
                if dt >= threshold:
                    self._total_gaps += 1
                    self._max_gap_us = max(self._max_gap_us, dt)

        if has_valid:
            self._total_reports += 1

    def snapshot(self, now_s: float | None = None) -> InputTimingSnapshot:
        if now_s is None:
            now_s = time.monotonic()
        threshold = self.gap_threshold_us()
        if self._intervals:
            avg_int = sum(self._intervals) / len(self._intervals)
            peak_int = max(self._intervals)
            min_int = min(self._intervals)
            jitter = max(0.0, peak_int - min_int)
            rate_hz = (1_000_000.0 / avg_int) if avg_int > 0.0 else 0.0
            recent = tuple(list(self._intervals)[-32:])
        else:
            avg_int = peak_int = jitter = rate_hz = 0.0
            recent = ()

        if self._mappings:
            avg_map = sum(self._mappings) / len(self._mappings)
        else:
            avg_map = 0.0

        streaming = (
            self._last_active_s is not None
            and (float(now_s) - self._last_active_s) < DIAG_IDLE_AGE_S
            and len(self._intervals) > 0
        )
        return InputTimingSnapshot(
            total_reports=self._total_reports,
            rate_hz=rate_hz,
            last_interval_us=self._last_interval_us,
            avg_interval_us=avg_int,
            peak_interval_us=peak_int,
            jitter_us=jitter,
            gap_threshold_us=threshold,
            total_gaps=self._total_gaps,
            max_gap_us=self._max_gap_us,
            last_mapping_us=self._last_mapping_us,
            avg_mapping_us=avg_map,
            peak_mapping_us=self._peak_mapping_us,
            streaming=streaming,
            idle=not streaming,
            recent_intervals_us=recent,
        )


# ---------------------------------------------------------------------------
# Telemetry extraction & diagnostic formatting
# ---------------------------------------------------------------------------
@dataclass(frozen=True)
class LiveTelemetry:
    player: int = 1
    players: int = 0
    connected_flag: bool | None = None
    battery: int = -1
    rssi: int = 0
    axes: tuple[int, int, int, int, int, int] = (0, 0, 0, 0, 0, 0)
    gyro: tuple[float, float, float] = (0.0, 0.0, 0.0)
    mapping_us: float = 0.0
    interval_us: float = 0.0

    @property
    def connected(self) -> bool:
        if self.connected_flag is not None:
            return self.connected_flag
        return self.players > 0


def extract_telemetry(state: object) -> LiveTelemetry:
    if not isinstance(state, dict):
        return LiveTelemetry()

    raw_players = state.get("players", 0)
    players = max(0, int(raw_players)) if _is_int(raw_players) else 0

    raw_player = state.get("player", 1)
    player = max(MIN_PLAYER, min(MAX_PLAYER, int(raw_player))) if _is_int(raw_player) else 1

    raw_conn = state.get("connected")
    if isinstance(raw_conn, bool):
        connected_flag: bool | None = raw_conn
    elif any(k in state for k in ("gyro", "mapping_us", "interval_us")):
        connected_flag = players > 0
    else:
        connected_flag = players > 0 and player <= players

    raw_battery = state.get("battery", -1)
    if _is_int(raw_battery) and raw_battery >= 0:
        battery = min(100, int(raw_battery))
    else:
        battery = -1

    raw_rssi = state.get("rssi", 0)
    rssi = int(raw_rssi) if _is_int(raw_rssi) and -127 <= raw_rssi < 0 else 0

    raw_axes = state.get("axes")
    axes_out = [0, 0, 0, 0, 0, 0]
    if isinstance(raw_axes, (list, tuple)):
        for i in range(min(6, len(raw_axes))):
            v = raw_axes[i]
            if isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v):
                lo = -32768 if i < 4 else 0
                axes_out[i] = max(lo, min(32767, int(round(v))))

    raw_gyro = state.get("gyro")
    gyro_out = [0.0, 0.0, 0.0]
    if isinstance(raw_gyro, (list, tuple)):
        for i in range(min(3, len(raw_gyro))):
            v = raw_gyro[i]
            if isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v):
                gyro_out[i] = float(v)

    def _safe_us(key: str) -> float:
        v = state.get(key, 0.0)
        if isinstance(v, (int, float)) and not isinstance(v, bool) and math.isfinite(v) and v >= 0.0:
            return float(v)
        return 0.0

    return LiveTelemetry(
        player=player,
        players=players,
        connected_flag=connected_flag,
        battery=battery,
        rssi=rssi,
        axes=(axes_out[0], axes_out[1], axes_out[2], axes_out[3], axes_out[4], axes_out[5]),
        gyro=(gyro_out[0], gyro_out[1], gyro_out[2]),
        mapping_us=_safe_us("mapping_us"),
        interval_us=_safe_us("interval_us"),
    )


def battery_summary(tel: LiveTelemetry) -> str:
    if not tel.connected:
        return "Unavailable"
    if tel.battery >= 0:
        return f"{tel.battery}%"
    return "Wired / unknown"


def diag_health_summary(tel: LiveTelemetry, diag: InputTimingSnapshot) -> str:
    if not tel.connected:
        return "Connect a controller to view live battery, preview sample rate, interval, and mapping latency."
    if diag.total_gaps > 0:
        return (
            f"{diag.total_gaps} input gap(s) >= {diag.gap_threshold_us / 1000.0:.0f} ms detected "
            f"(max {diag.max_gap_us / 1000.0:.1f} ms). Check cable or wireless interference."
        )
    if diag.streaming and diag.rate_hz > 0.0:
        return (
            f"Steady input stream at {diag.rate_hz:.0f} Hz "
            f"(avg {diag.avg_interval_us / 1000.0:.2f} ms, mapping {diag.avg_mapping_us:.1f} µs)."
        )
    if diag.total_reports > 0:
        return "Controller idle. Move a stick, pull a trigger, or tilt the controller to measure live timing."
    return "Move a stick, pull a trigger, or press a button to measure live input rate and latency."


def format_diagnostic_report(
    player: int,
    tel: LiveTelemetry,
    diag: InputTimingSnapshot,
    cal: PlayerCalibration,
    uinput_ok: bool | None = None,
) -> str:
    if uinput_ok is None:
        uinput_ok = output_ready()
    out_label = "Xbox output ready (/dev/uinput)" if uinput_ok else "Preview only (/dev/uinput unavailable)"
    conn_label = f"{tel.players} connected" if tel.connected else "Disconnected"
    lines = [
        "PadRelay Linux Calibration & Diagnostics",
        f"Player slot: Pad {player}",
        f"Connection: {conn_label} ({out_label})",
        f"Battery: {battery_summary(tel)}",
    ]
    if tel.connected and tel.rssi < 0:
        lines.append(f"Wireless signal: {tel.rssi} dBm")
    if diag.rate_hz > 0.0:
        lines.append(
            f"Preview sample rate: {diag.rate_hz:.0f} Hz "
            f"(avg {diag.avg_interval_us / 1000.0:.2f} ms, peak {diag.peak_interval_us / 1000.0:.2f} ms)"
        )
    else:
        lines.append(f"Preview sample rate: idle ({diag.total_reports} samples seen)")
    lines.append(
        f"Preview sample gaps (>= {diag.gap_threshold_us / 1000.0:.0f} ms): "
        f"{diag.total_gaps} total (max {diag.max_gap_us / 1000.0:.1f} ms)"
    )
    lines.append(
        f"Mapping latency: last {diag.last_mapping_us:.1f} µs, "
        f"avg {diag.avg_mapping_us:.1f} µs, peak {diag.peak_mapping_us:.1f} µs"
    )
    lines.append(
        f"Left stick offset: ({cal.left_stick.x * 100.0:+.2f}%, {cal.left_stick.y * 100.0:+.2f}%)"
    )
    lines.append(
        f"Right stick offset: ({cal.right_stick.x * 100.0:+.2f}%, {cal.right_stick.y * 100.0:+.2f}%)"
    )
    lines.append(
        f"Left trigger range: {cal.left_trigger.min}%-{cal.left_trigger.effective_max()}%"
    )
    lines.append(
        f"Right trigger range: {cal.right_trigger.min}%-{cal.right_trigger.effective_max()}%"
    )
    yaw_deg = -cal.gyro.y * RAD_TO_DEG
    pitch_deg = -cal.gyro.x * RAD_TO_DEG
    roll_deg = cal.gyro.z * RAD_TO_DEG
    lines.append(
        f"Gyro bias: yaw {yaw_deg:+.2f} deg/s, pitch {pitch_deg:+.2f} deg/s, roll {roll_deg:+.2f} deg/s "
        f"({cal.gyro.x:+.4f}, {cal.gyro.y:+.4f}, {cal.gyro.z:+.4f} rad/s)"
    )
    return "\n".join(lines) + "\n"


# ---------------------------------------------------------------------------
# Cairo vector drawing helpers
# ---------------------------------------------------------------------------
def _rounded_rect(
    cr: cairo.Context,
    x: float,
    y: float,
    w: float,
    h: float,
    radius: float,
) -> None:
    if w <= 0.0 or h <= 0.0:
        return
    r = max(0.0, min(radius, w * 0.5, h * 0.5))
    cr.new_sub_path()
    cr.arc(x + w - r, y + r, r, -math.pi * 0.5, 0.0)
    cr.arc(x + w - r, y + h - r, r, 0.0, math.pi * 0.5)
    cr.arc(x + r, y + h - r, r, math.pi * 0.5, math.pi)
    cr.arc(x + r, y + r, r, math.pi, math.pi * 1.5)
    cr.close_path()


def _fill_stroke_card(
    cr: cairo.Context,
    x: float,
    y: float,
    w: float,
    h: float,
    radius: float,
    fill_rgb: tuple[float, float, float],
    border_rgb: tuple[float, float, float] | None = COLOR_BORDER,
    line_w: float = 1.0,
) -> None:
    _rounded_rect(cr, x, y, w, h, radius)
    cr.set_source_rgb(*fill_rgb)
    if border_rgb is None:
        cr.fill()
    else:
        cr.fill_preserve()
        cr.set_source_rgb(*border_rgb)
        cr.set_line_width(line_w)
        cr.stroke()


def _draw_text(
    cr: cairo.Context,
    text: str,
    x: float,
    y: float,
    w: float,
    h: float,
    size_px: float,
    color: tuple[float, float, float],
    bold: bool = False,
    align: Pango.Alignment = Pango.Alignment.LEFT,
) -> None:
    if not text or w <= 2.0 or h <= 2.0:
        return
    layout = PangoCairo.create_layout(cr)
    desc = Pango.FontDescription()
    desc.set_family("Sans")
    desc.set_weight(Pango.Weight.SEMIBOLD if bold else Pango.Weight.NORMAL)
    desc.set_absolute_size(max(7.0, size_px) * Pango.SCALE)
    layout.set_font_description(desc)
    layout.set_alignment(align)
    layout.set_width(int(max(1.0, w) * Pango.SCALE))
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


class _StickTrail:
    def __init__(self) -> None:
        self.points: deque[tuple[float, float]] = deque(maxlen=24)

    def push(self, x: float, y: float) -> None:
        if self.points:
            lx, ly = self.points[-1]
            if abs(lx - x) < 0.002 and abs(ly - y) < 0.002:
                return
        self.points.append((x, y))

    def clear(self) -> None:
        self.points.clear()


# ---------------------------------------------------------------------------
# Modal GTK3 Calibration & Diagnostics Dialog
# ---------------------------------------------------------------------------
class CalibrationDialog(Gtk.Dialog):
    """Windows-like per-player Calibration & Diagnostics modal dialog."""

    def __init__(
        self,
        parent: object,
        config_dir: Path | str,
        now_fn: Callable[[], float] = time.monotonic,
        start_timer: bool = True,
    ) -> None:
        transient = parent if isinstance(parent, Gtk.Window) else None
        super().__init__(
            title="PadRelay  •  Calibration & diagnostics",
            transient_for=transient,
            modal=True,
        )
        self.set_default_size(680, 500)
        self.set_position(Gtk.WindowPosition.CENTER_ON_PARENT if transient else Gtk.WindowPosition.CENTER)

        self._parent_ref = parent
        self.config_dir = Path(config_dir)
        self._now_fn = now_fn
        self._updating_controls = False
        self._user_chose_player = False
        self._timer_id = 0
        self.saved = False

        initial_tel = extract_telemetry(getattr(parent, "state", None))
        self.player: int = initial_tel.player
        self.tab: int = TAB_STICKS

        # Load per-player calibration drafts (slots 1..4)
        self.calibrations: dict[int, PlayerCalibration] = {}
        self._load_warnings: list[str] = []
        for slot in range(MIN_PLAYER, MAX_PLAYER + 1):
            try:
                self.calibrations[slot] = load_calibration(self.config_dir, slot)
            except CalibrationError as exc:
                self.calibrations[slot] = PlayerCalibration()
                self._load_warnings.append(f"Pad {slot}: {exc}")
        self.dirty_players: set[int] = set()

        # Live telemetry & interactive sampling state
        self.telemetry: LiveTelemetry = initial_tel
        self._last_state_obj: object = None
        self._last_tel_sig: tuple | None = None
        self.trails = (_StickTrail(), _StickTrail())
        self.timing = InputTimingTracker()

        self.stick_sampler = StickDriftSampler()
        self.stick_results: tuple[StickDriftResult, StickDriftResult] = (
            StickDriftResult(),
            StickDriftResult(),
        )
        self.has_stick_results = False

        self.trig_calibrator = TriggerRangeCalibrator()
        self.trig_results: tuple[TriggerCalResult, TriggerCalResult] = (
            TriggerCalResult(),
            TriggerCalResult(),
        )
        self.has_trig_results = False

        self.gyro_sampler = GyroBiasSampler()
        self.gyro_result = GyroBiasResult()
        self.has_gyro_result = False

        self._build_ui()
        self._sync_spinbuttons_from_cal()
        self.select_tab(TAB_STICKS)
        self.poll_telemetry(force=True)
        if self._load_warnings:
            self.status_label.set_text("Reset unreadable calibration: " + "; ".join(self._load_warnings))

        self.connect("destroy", self._on_destroy)
        if start_timer:
            self._timer_id = GLib.timeout_add(TIMER_INTERVAL_MS, self._on_timer)

    @property
    def cal(self) -> PlayerCalibration:
        return self.calibrations[self.player]

    @cal.setter
    def cal(self, value: PlayerCalibration) -> None:
        self.calibrations[self.player] = value
        self.dirty_players.add(self.player)

    def _now(self) -> float:
        return float(self._now_fn())

    # -- UI construction ---------------------------------------------------

    def _build_ui(self) -> None:
        root = put(self.get_content_area(), box(True, 10, 16))
        root.set_hexpand(True)
        root.set_vexpand(True)

        # Header row: Title + Player selector (Pad 1..4) + Live connection badge
        hdr = put(root, box(gap=10))
        put(hdr, label("Calibration & diagnostics", "title"), True)
        put(hdr, label("Player", "small dim-label"))
        self.player_combo = put(
            hdr,
            combo(
                {str(i): f"Pad {i}" for i in range(MIN_PLAYER, MAX_PLAYER + 1)},
                str(self.player),
                self._on_player_combo_changed,
                width=8,
            ),
        )
        self.header_status = put(hdr, short("Offline", 28, "small dim-label"))

        # Windows-like 4-tab bar
        tab_bar = put(root, box(gap=6))
        tab_bar.set_homogeneous(True)
        self.tab_buttons: list[Gtk.Button] = []
        for idx, title in enumerate(("Sticks", "Triggers", "Gyro", "Diagnostics")):
            btn = put(tab_bar, button(title, lambda i=idx: self.select_tab(i)), True)
            self.tab_buttons.append(btn)

        # Tab pages
        self.pages: list[Gtk.Box] = []
        self.canvases: list[Gtk.DrawingArea] = []

        self._build_sticks_page(root)
        self._build_triggers_page(root)
        self._build_gyro_page(root)
        self._build_diagnostics_page(root)

        put(root, Gtk.Separator())

        # Footer row
        foot = put(root, box(gap=10))
        self.status_label = put(
            foot,
            short("Per-player calibration saves to calibration1.txt–calibration4.txt.", 58, "small dim-label"),
            True,
        )
        self.cancel_btn = put(foot, button("Cancel", lambda: self.response(Gtk.ResponseType.CANCEL)))
        self.save_btn = put(foot, button("Use settings", self._on_save_clicked, "suggested-action"))

        self.show_all()

    def _make_canvas(self, min_h: int, draw_cb: Callable[[Gtk.DrawingArea, cairo.Context], bool]) -> Gtk.DrawingArea:
        area = style(Gtk.DrawingArea(), "canvas")
        area.set_size_request(580, min_h)
        area.set_hexpand(True)
        area.set_vexpand(True)
        area.connect("draw", draw_cb)
        return area

    def _make_spin(
        self,
        low: float,
        high: float,
        step: float,
        digits: int,
        on_change: Callable[[float], None],
    ) -> Gtk.SpinButton:
        adj = Gtk.Adjustment(value=0.0, lower=low, upper=high, step_increment=step, page_increment=step * 5.0)
        spin = Gtk.SpinButton(adjustment=adj, climb_rate=step, digits=digits)
        spin.set_numeric(True)
        spin.set_width_chars(7)
        spin.connect("value-changed", lambda w: None if self._updating_controls else on_change(w.get_value()))
        return spin

    def _build_sticks_page(self, root: Gtk.Box) -> None:
        page = put(root, box(True, 8), True)
        canvas = put(page, self._make_canvas(176, self._draw_sticks_canvas), True)

        # Manual safe-bounded center offset spinbuttons (-35% .. +35%)
        offs_row = put(page, box(gap=8))
        put(offs_row, label("Left offset (%)", "small dim-label"))
        self.lx_spin = put(offs_row, self._make_spin(-35.0, 35.0, 0.5, 2, lambda v: self._set_stick_offset(0, x_pct=v)))
        self.ly_spin = put(offs_row, self._make_spin(-35.0, 35.0, 0.5, 2, lambda v: self._set_stick_offset(0, y_pct=v)))
        put(offs_row, box(), True)
        put(offs_row, label("Right offset (%)", "small dim-label"))
        self.rx_spin = put(offs_row, self._make_spin(-35.0, 35.0, 0.5, 2, lambda v: self._set_stick_offset(1, x_pct=v)))
        self.ry_spin = put(offs_row, self._make_spin(-35.0, 35.0, 0.5, 2, lambda v: self._set_stick_offset(1, y_pct=v)))

        act_row = put(page, box(gap=8))
        self.stick_measure_btn = put(act_row, button("Measure stick drift", self.toggle_stick_measurement))
        self.stick_apply_btn = put(act_row, button("Apply recommended", self.apply_stick_measurement))
        put(act_row, box(), True)
        self.stick_reset_btn = put(act_row, button("Reset sticks", self.reset_sticks))

        self.stick_hint = put(page, label("", "small dim-label", False))
        self.stick_hint.set_ellipsize(Pango.EllipsizeMode.END)

        page.show_all()
        page.hide()
        page.set_no_show_all(True)
        self.pages.append(page)
        self.canvases.append(canvas)

    def _build_triggers_page(self, root: Gtk.Box) -> None:
        page = put(root, box(True, 8), True)
        canvas = put(page, self._make_canvas(164, self._draw_triggers_canvas), True)

        l_row = put(page, box(gap=8))
        put(l_row, short("Left (L2)", 12))
        put(l_row, label("Rest floor (%)", "small dim-label"))
        self.lt_min_spin = put(
            l_row,
            self._make_spin(MIN_TRIGGER_FLOOR, MAX_TRIGGER_FLOOR, 1.0, 0, lambda v: self._set_trigger_bound(0, min_pct=int(round(v)))),
        )
        put(l_row, label("Max pull (%)", "small dim-label"))
        self.lt_max_spin = put(
            l_row,
            self._make_spin(MIN_TRIGGER_CEILING, MAX_TRIGGER_CEILING, 1.0, 0, lambda v: self._set_trigger_bound(0, max_pct=int(round(v)))),
        )

        r_row = put(page, box(gap=8))
        put(r_row, short("Right (R2)", 12))
        put(r_row, label("Rest floor (%)", "small dim-label"))
        self.rt_min_spin = put(
            r_row,
            self._make_spin(MIN_TRIGGER_FLOOR, MAX_TRIGGER_FLOOR, 1.0, 0, lambda v: self._set_trigger_bound(1, min_pct=int(round(v)))),
        )
        put(r_row, label("Max pull (%)", "small dim-label"))
        self.rt_max_spin = put(
            r_row,
            self._make_spin(MIN_TRIGGER_CEILING, MAX_TRIGGER_CEILING, 1.0, 0, lambda v: self._set_trigger_bound(1, max_pct=int(round(v)))),
        )

        act_row = put(page, box(gap=8))
        self.trig_measure_btn = put(act_row, button("Calibrate range", self.toggle_trigger_calibration))
        self.trig_reset_btn = put(act_row, button("Reset triggers", self.reset_triggers))
        self.trig_hint = put(act_row, short("", 52, "small dim-label"), True)

        page.show_all()
        page.hide()
        page.set_no_show_all(True)
        self.pages.append(page)
        self.canvases.append(canvas)

    def _build_gyro_page(self, root: Gtk.Box) -> None:
        page = put(root, box(True, 8), True)
        canvas = put(page, self._make_canvas(172, self._draw_gyro_canvas), True)

        bias_row = put(page, box(gap=8))
        put(bias_row, label("Bias (rad/s)  Pitch X", "small dim-label"))
        self.gx_spin = put(
            bias_row,
            self._make_spin(-MAX_GYRO_BIAS_RAD, MAX_GYRO_BIAS_RAD, 0.005, 4, lambda v: self._set_gyro_bias(gx=v)),
        )
        put(bias_row, label("Yaw Y", "small dim-label"))
        self.gy_spin = put(
            bias_row,
            self._make_spin(-MAX_GYRO_BIAS_RAD, MAX_GYRO_BIAS_RAD, 0.005, 4, lambda v: self._set_gyro_bias(gy=v)),
        )
        put(bias_row, label("Roll Z", "small dim-label"))
        self.gz_spin = put(
            bias_row,
            self._make_spin(-MAX_GYRO_BIAS_RAD, MAX_GYRO_BIAS_RAD, 0.005, 4, lambda v: self._set_gyro_bias(gz=v)),
        )

        act_row = put(page, box(gap=8))
        self.gyro_measure_btn = put(act_row, button("Calibrate gyro bias", self.toggle_gyro_calibration))
        self.gyro_reset_btn = put(act_row, button("Reset bias", self.reset_gyro))

        self.gyro_hint = put(page, label("", "small dim-label", False))
        self.gyro_hint.set_ellipsize(Pango.EllipsizeMode.END)

        page.show_all()
        page.hide()
        page.set_no_show_all(True)
        self.pages.append(page)
        self.canvases.append(canvas)

    def _build_diagnostics_page(self, root: Gtk.Box) -> None:
        page = put(root, box(True, 8), True)
        canvas = put(page, self._make_canvas(216, self._draw_diagnostics_canvas), True)

        act_row = put(page, box(gap=8))
        self.diag_reset_btn = put(act_row, button("Reset counters", self.reset_diagnostics))
        self.diag_copy_btn = put(act_row, button("Copy diagnostics", self.copy_diagnostics))
        self.diag_hint = put(act_row, short("Real-time telemetry from preview.", 48, "small dim-label"), True)

        page.show_all()
        page.hide()
        page.set_no_show_all(True)
        self.pages.append(page)
        self.canvases.append(canvas)

    # -- Tab & player selection --------------------------------------------

    def select_tab(self, tab: int) -> None:
        if tab < TAB_STICKS or tab > TAB_DIAG:
            tab = TAB_STICKS
        self.tab = tab
        for idx, page in enumerate(self.pages):
            if idx == tab:
                page.show()
            else:
                page.hide()
        for idx, btn in enumerate(self.tab_buttons):
            ctx = btn.get_style_context()
            (ctx.add_class if idx == tab else ctx.remove_class)("chosen")
        self._update_hints()
        self._sync_accessible_text()
        self.canvases[self.tab].queue_draw()

    def _on_player_combo_changed(self, active_id: str | None) -> None:
        if self._updating_controls or not active_id:
            return
        try:
            slot = int(active_id)
        except ValueError:
            return
        self.select_player(slot, user_initiated=True)

    def select_player(self, player: int, user_initiated: bool = True) -> None:
        validate_player(player)
        if user_initiated:
            self._user_chose_player = True
        changed = player != self.player
        self.player = player
        self._updating_controls = True
        try:
            self.player_combo.set_active_id(str(player))
        finally:
            self._updating_controls = False

        if user_initiated:
            send_fn = getattr(self._parent_ref, "send", None)
            if callable(send_fn):
                send_fn(f"player {player}")

        if changed:
            self._cancel_active_sessions()
            self.has_stick_results = False
            self.has_trig_results = False
            self.has_gyro_result = False
            self.trails[0].clear()
            self.trails[1].clear()
            self.timing.reset()
            self._last_state_obj = None
            self._last_tel_sig = None
            self._sync_spinbuttons_from_cal()
            self.status_label.set_text(f"Editing Pad {player} calibration.")
            self.poll_telemetry(force=True)

    def _cancel_active_sessions(self) -> None:
        self.stick_sampler.cancel()
        self.trig_calibrator.cancel()
        self.gyro_sampler.cancel()
        self.stick_measure_btn.set_label("Measure stick drift")
        self.trig_measure_btn.set_label("Calibrate range")
        self.gyro_measure_btn.set_label("Calibrate gyro bias")

    # -- Manual spinbutton handlers (strictly bounded) ---------------------

    def _sync_spinbuttons_from_cal(self) -> None:
        c = self.cal
        self._updating_controls = True
        try:
            self.lx_spin.set_value(c.left_stick.x * 100.0)
            self.ly_spin.set_value(c.left_stick.y * 100.0)
            self.rx_spin.set_value(c.right_stick.x * 100.0)
            self.ry_spin.set_value(c.right_stick.y * 100.0)

            self.lt_min_spin.set_value(float(c.left_trigger.min))
            self.lt_max_spin.set_value(float(c.left_trigger.effective_max()))
            self.rt_min_spin.set_value(float(c.right_trigger.min))
            self.rt_max_spin.set_value(float(c.right_trigger.effective_max()))

            self.gx_spin.set_value(c.gyro.x)
            self.gy_spin.set_value(c.gyro.y)
            self.gz_spin.set_value(c.gyro.z)
        finally:
            self._updating_controls = False

    def _set_stick_offset(
        self,
        side: int,
        x_pct: float | None = None,
        y_pct: float | None = None,
    ) -> None:
        cur = self.cal.left_stick if side == 0 else self.cal.right_stick
        nx = cur.x if x_pct is None else _round4(max(-MAX_STICK_OFFSET, min(MAX_STICK_OFFSET, x_pct / 100.0)))
        ny = cur.y if y_pct is None else _round4(max(-MAX_STICK_OFFSET, min(MAX_STICK_OFFSET, y_pct / 100.0)))
        updated = StickOffset(nx, ny)
        c = self.cal.clone()
        if side == 0:
            c.left_stick = updated
        else:
            c.right_stick = updated
        self.cal = c
        self._update_hints()
        self._sync_accessible_text()
        self.canvases[self.tab].queue_draw()

    def _set_trigger_bound(
        self,
        side: int,
        min_pct: int | None = None,
        max_pct: int | None = None,
    ) -> None:
        cur = self.cal.left_trigger if side == 0 else self.cal.right_trigger
        lo = cur.min if min_pct is None else max(MIN_TRIGGER_FLOOR, min(MAX_TRIGGER_FLOOR, int(min_pct)))
        hi = cur.effective_max() if max_pct is None else max(MIN_TRIGGER_CEILING, min(MAX_TRIGGER_CEILING, int(max_pct)))
        if lo >= hi:
            if min_pct is not None:
                hi = min(MAX_TRIGGER_CEILING, max(MIN_TRIGGER_CEILING, lo + 1))
                lo = min(lo, hi - 1)
            else:
                lo = max(MIN_TRIGGER_FLOOR, min(MAX_TRIGGER_FLOOR, hi - 1))
        updated = TriggerRange(lo, hi)
        c = self.cal.clone()
        if side == 0:
            c.left_trigger = updated
        else:
            c.right_trigger = updated
        self.cal = c
        self._sync_spinbuttons_from_cal()
        self._update_hints()
        self._sync_accessible_text()
        self.canvases[self.tab].queue_draw()

    def _set_gyro_bias(
        self,
        gx: float | None = None,
        gy: float | None = None,
        gz: float | None = None,
    ) -> None:
        cur = self.cal.gyro
        nx = cur.x if gx is None else _round4(max(-MAX_GYRO_BIAS_RAD, min(MAX_GYRO_BIAS_RAD, gx)))
        ny = cur.y if gy is None else _round4(max(-MAX_GYRO_BIAS_RAD, min(MAX_GYRO_BIAS_RAD, gy)))
        nz = cur.z if gz is None else _round4(max(-MAX_GYRO_BIAS_RAD, min(MAX_GYRO_BIAS_RAD, gz)))
        c = self.cal.clone()
        c.gyro = GyroBias(nx, ny, nz)
        self.cal = c
        self._update_hints()
        self._sync_accessible_text()
        self.canvases[self.tab].queue_draw()

    # -- Interactive actions -----------------------------------------------

    def toggle_stick_measurement(self) -> None:
        if self.stick_sampler.active:
            self.stick_sampler.cancel()
            self.stick_measure_btn.set_label("Measure stick drift")
            self.status_label.set_text("Stick drift measurement canceled.")
        elif self.telemetry.connected:
            self.stick_sampler.start(self._now(), DEFAULT_SAMPLE_WINDOW_S)
            self.has_stick_results = False
            self.stick_measure_btn.set_label("Cancel measurement")
            self.status_label.set_text("Measuring stick drift… keep hands off both sticks.")
        self._refresh_action_sensitivity()
        self._update_hints()
        self.canvases[self.tab].queue_draw()

    def apply_stick_measurement(self) -> None:
        if not self.has_stick_results:
            return
        c = self.cal.clone()
        applied: list[str] = []
        for side, name_str in ((0, "Left"), (1, "Right")):
            res = self.stick_results[side]
            if res.moved or res.samples == 0:
                continue
            if side == 0:
                c.left_stick = res.center
            else:
                c.right_stick = res.center
            applied.append(
                f"{name_str} ({res.center.x * 100.0:+.1f}%, {res.center.y * 100.0:+.1f}%; rec DZ {res.recommended_deadzone}%)"
            )
        if applied:
            self.cal = c
            self._sync_spinbuttons_from_cal()
            self.status_label.set_text("Applied stick calibration: " + ", ".join(applied) + ".")
        self._update_hints()
        self._sync_accessible_text()
        self.canvases[self.tab].queue_draw()

    def reset_sticks(self) -> None:
        self.stick_sampler.cancel()
        self.has_stick_results = False
        self.stick_measure_btn.set_label("Measure stick drift")
        c = self.cal.clone()
        c.left_stick = StickOffset()
        c.right_stick = StickOffset()
        self.cal = c
        self._sync_spinbuttons_from_cal()
        self.status_label.set_text(f"Pad {self.player} stick center offsets reset.")
        self._refresh_action_sensitivity()
        self._update_hints()
        self._sync_accessible_text()
        self.canvases[self.tab].queue_draw()

    def toggle_trigger_calibration(self) -> None:
        if self.trig_calibrator.active:
            self.trig_results = self.trig_calibrator.finish()
            self.has_trig_results = True
            self.trig_measure_btn.set_label("Calibrate range")
            c = self.cal.clone()
            done_parts: list[str] = []
            for side, label_str in ((0, "L2"), (1, "R2")):
                res = self.trig_results[side]
                if res.calibrated:
                    if side == 0:
                        c.left_trigger = res.cal
                    else:
                        c.right_trigger = res.cal
                    done_parts.append(f"{label_str} {res.cal.min}%–{res.cal.effective_max()}%")
            if done_parts:
                self.cal = c
                self._sync_spinbuttons_from_cal()
                self.status_label.set_text("Trigger range calibrated: " + ", ".join(done_parts) + ".")
            else:
                self.status_label.set_text("Squeeze at least one trigger past 30% before finishing calibration.")
        elif self.telemetry.connected:
            self.trig_calibrator.start(self._now())
            self.has_trig_results = False
            self.trig_measure_btn.set_label("Finish calibration")
            self.status_label.set_text("Release both triggers, squeeze each fully, then choose Finish calibration.")
        self._refresh_action_sensitivity()
        self._update_hints()
        self._sync_accessible_text()
        self.canvases[self.tab].queue_draw()

    def reset_triggers(self) -> None:
        self.trig_calibrator.cancel()
        self.has_trig_results = False
        self.trig_measure_btn.set_label("Calibrate range")
        c = self.cal.clone()
        c.left_trigger = TriggerRange()
        c.right_trigger = TriggerRange()
        self.cal = c
        self._sync_spinbuttons_from_cal()
        self.status_label.set_text(f"Pad {self.player} trigger ranges reset to 0%–100%.")
        self._refresh_action_sensitivity()
        self._update_hints()
        self._sync_accessible_text()
        self.canvases[self.tab].queue_draw()

    def toggle_gyro_calibration(self) -> None:
        if self.gyro_sampler.active:
            self.gyro_sampler.cancel()
            self.gyro_measure_btn.set_label("Calibrate gyro bias")
            self.status_label.set_text("Gyro bias calibration canceled.")
        elif self.telemetry.connected:
            self.gyro_sampler.start(self._now(), DEFAULT_SAMPLE_WINDOW_S)
            self.has_gyro_result = False
            self.gyro_measure_btn.set_label("Cancel calibration")
            self.status_label.set_text("Place controller on a flat surface… measuring gyro bias.")
        self._refresh_action_sensitivity()
        self._update_hints()
        self.canvases[self.tab].queue_draw()

    def reset_gyro(self) -> None:
        self.gyro_sampler.cancel()
        self.has_gyro_result = False
        self.gyro_measure_btn.set_label("Calibrate gyro bias")
        c = self.cal.clone()
        c.gyro = GyroBias()
        self.cal = c
        self._sync_spinbuttons_from_cal()
        self.status_label.set_text(f"Pad {self.player} gyro bias cleared.")
        self._refresh_action_sensitivity()
        self._update_hints()
        self._sync_accessible_text()
        self.canvases[self.tab].queue_draw()

    def reset_diagnostics(self) -> None:
        self.timing.reset()
        self.status_label.set_text("Diagnostic timing, rate, and gap counters reset.")
        self._sync_accessible_text()
        self.canvases[self.tab].queue_draw()

    def diagnostic_report_text(self) -> str:
        return format_diagnostic_report(
            self.player,
            self.telemetry,
            self.timing.snapshot(self._now()),
            self.cal,
        )

    def copy_diagnostics(self) -> str:
        report = self.diagnostic_report_text()
        copied = False
        try:
            display = self.get_display()
            if display is not None:
                clip = Gtk.Clipboard.get_for_display(display, Gdk.SELECTION_CLIPBOARD)
                clip.set_text(report, -1)
                copied = True
        except Exception:
            copied = False
        self.status_label.set_text(
            "Diagnostic report copied to clipboard."
            if copied
            else "Diagnostic report generated (clipboard unavailable)."
        )
        return report

    # -- Live GTK timer polling --------------------------------------------

    def _on_timer(self) -> bool:
        if not self.get_visible():
            return True
        self.poll_telemetry(force=False)
        return True

    def poll_telemetry(self, force: bool = False) -> None:
        now_s = self._now()
        raw_state = getattr(self._parent_ref, "state", None)
        tel = extract_telemetry(raw_state)

        # Adopt initial preview player before user touches selector
        if (
            not self._user_chose_player
            and isinstance(raw_state, dict)
            and "player" in raw_state
            and tel.player != self.player
        ):
            self.select_player(tel.player, user_initiated=False)

        self.telemetry = tel

        # Detect fresh preview JSON snapshot (or in-place state dict mutation)
        tel_sig = (
            tel.player,
            tel.players,
            tel.connected,
            tel.battery,
            tel.rssi,
            tel.axes,
            tel.gyro,
            tel.mapping_us,
            tel.interval_us,
        )
        is_new_report = isinstance(raw_state, dict) and bool(raw_state) and (
            raw_state is not self._last_state_obj or tel_sig != self._last_tel_sig
        )
        self._last_state_obj = raw_state
        self._last_tel_sig = tel_sig

        if tel.connected:
            if is_new_report:
                self.timing.add_sample(tel.interval_us, tel.mapping_us, now_s=now_s)
            self.trails[0].push(normalize_stick_i16(tel.axes[0]), normalize_stick_i16(tel.axes[1]))
            self.trails[1].push(normalize_stick_i16(tel.axes[2]), normalize_stick_i16(tel.axes[3]))
        else:
            self.trails[0].clear()
            self.trails[1].clear()

        # Header status text
        hdr = f"Pad {self.player}  ·  " + (f"{tel.players} connected" if tel.connected else "Offline")
        if tel.connected and tel.battery >= 0:
            hdr += f"  ·  {tel.battery}%"
        if hdr != self.header_status.get_text() or force:
            self.header_status.set_text(hdr)

        # 1. Active stick drift measurement
        if self.stick_sampler.active:
            if not tel.connected:
                self.stick_sampler.cancel()
                self.stick_measure_btn.set_label("Measure stick drift")
                self.status_label.set_text("Controller disconnected during stick drift measurement.")
            else:
                self.stick_sampler.add(tel.axes[:4])
                if self.stick_sampler.done(now_s):
                    self.stick_results = self.stick_sampler.finish()
                    self.has_stick_results = True
                    self.stick_measure_btn.set_label("Measure stick drift")
                    self._describe_stick_measurement()

        # 2. Active trigger range calibration
        if self.trig_calibrator.active:
            if not tel.connected:
                self.trig_calibrator.cancel()
                self.trig_measure_btn.set_label("Calibrate range")
                self.status_label.set_text("Controller disconnected during trigger calibration.")
            else:
                self.trig_calibrator.add(tel.axes[4:6])

        # 3. Active gyro bias calibration
        if self.gyro_sampler.active:
            if not tel.connected:
                self.gyro_sampler.cancel()
                self.gyro_measure_btn.set_label("Calibrate gyro bias")
                self.status_label.set_text("Controller disconnected during gyro calibration.")
            else:
                self.gyro_sampler.add_sample(*tel.gyro)
                if self.gyro_sampler.done(now_s):
                    res = self.gyro_sampler.finish()
                    self.gyro_result = res
                    self.has_gyro_result = True
                    self.gyro_measure_btn.set_label("Calibrate gyro bias")
                    if res.insufficient:
                        self.status_label.set_text(
                            "Insufficient gyroscope samples. Keep the controller connected and steady."
                        )
                    elif res.moved:
                        self.status_label.set_text(
                            "Controller moved during calibration. Place it on a flat surface and try again."
                        )
                    else:
                        c = self.cal.clone()
                        c.gyro = res.bias
                        self.cal = c
                        self._sync_spinbuttons_from_cal()
                        yaw_deg = -res.bias.y * RAD_TO_DEG
                        pitch_deg = -res.bias.x * RAD_TO_DEG
                        self.status_label.set_text(
                            f"Gyro bias calibrated (yaw {yaw_deg:+.1f}°/s, pitch {pitch_deg:+.1f}°/s). "
                            f"Suggested deadzone {res.recommended_deadzone}%."
                        )

        self._refresh_action_sensitivity()
        self._update_hints()
        self._sync_accessible_text()
        self.canvases[self.tab].queue_draw()

    def _describe_stick_measurement(self) -> None:
        l_res, r_res = self.stick_results
        if l_res.moved and r_res.moved:
            self.status_label.set_text("Both sticks moved during measurement. Release both sticks and try again.")
        elif l_res.moved:
            self.status_label.set_text(
                f"Left stick moved; right stick drift {r_res.peak_drift * 100.0:.1f}% "
                f"(rec. deadzone {r_res.recommended_deadzone}%)."
            )
        elif r_res.moved:
            self.status_label.set_text(
                f"Right stick moved; left stick drift {l_res.peak_drift * 100.0:.1f}% "
                f"(rec. deadzone {l_res.recommended_deadzone}%)."
            )
        else:
            self.status_label.set_text(
                f"Measured drift: L {l_res.peak_drift * 100.0:.1f}% (rec. DZ {l_res.recommended_deadzone}%), "
                f"R {r_res.peak_drift * 100.0:.1f}% (rec. DZ {r_res.recommended_deadzone}%). Choose Apply recommended."
            )

    def _refresh_action_sensitivity(self) -> None:
        conn = self.telemetry.connected
        self.stick_measure_btn.set_sensitive(conn or self.stick_sampler.active)
        self.stick_apply_btn.set_sensitive(
            self.has_stick_results and (not self.stick_results[0].moved or not self.stick_results[1].moved)
        )
        self.trig_measure_btn.set_sensitive(conn or self.trig_calibrator.active)
        self.gyro_measure_btn.set_sensitive(conn or self.gyro_sampler.active)

    def _update_hints(self) -> None:
        now_s = self._now()
        conn = self.telemetry.connected
        c = self.cal
        if self.tab == TAB_STICKS:
            if self.stick_sampler.active:
                self.stick_hint.set_text(
                    f"Keep hands off both sticks… {self.stick_sampler.progress(now_s) * 100.0:.0f}%"
                )
            elif not conn:
                self.stick_hint.set_text(
                    "Offline mode: adjust center offsets within ±35%, or connect a controller to measure live drift."
                )
            elif self.has_stick_results:
                self.stick_hint.set_text(
                    f"Measured L peak {self.stick_results[0].peak_drift * 100.0:.1f}% "
                    f"(rec DZ {self.stick_results[0].recommended_deadzone}%) · "
                    f"R peak {self.stick_results[1].peak_drift * 100.0:.1f}% "
                    f"(rec DZ {self.stick_results[1].recommended_deadzone}%)."
                )
            else:
                self.stick_hint.set_text(
                    "Release both sticks and choose Measure stick drift to detect resting center offset."
                )
        elif self.tab == TAB_TRIGGERS:
            if self.trig_calibrator.active:
                self.trig_hint.set_text("Release triggers, squeeze both fully, then choose Finish calibration.")
            else:
                self.trig_hint.set_text(
                    f"Active range: L2 {c.left_trigger.min}%–{c.left_trigger.effective_max()}% · "
                    f"R2 {c.right_trigger.min}%–{c.right_trigger.effective_max()}%."
                )
        elif self.tab == TAB_GYRO:
            if self.gyro_sampler.active:
                self.gyro_hint.set_text(
                    f"Hold controller still on a flat surface… {self.gyro_sampler.progress(now_s) * 100.0:.0f}% "
                    f"({self.gyro_sampler.samples} samples)"
                )
            elif c.gyro.is_zero():
                self.gyro_hint.set_text(
                    "Place the controller on a flat surface and choose Calibrate gyro bias to eliminate drift."
                )
            else:
                self.gyro_hint.set_text(
                    f"Stored bias: yaw {-c.gyro.y * RAD_TO_DEG:+.2f}°/s, "
                    f"pitch {-c.gyro.x * RAD_TO_DEG:+.2f}°/s, roll {c.gyro.z * RAD_TO_DEG:+.2f}°/s."
                )
        elif self.tab == TAB_DIAG:
            snap = self.timing.snapshot(now_s)
            self.diag_hint.set_text(diag_health_summary(self.telemetry, snap))

    def accessible_canvas_text(self, tab: int | None = None) -> str:
        if tab is None:
            tab = self.tab
        tel = self.telemetry
        c = self.cal
        if tab == TAB_STICKS:
            if not tel.connected:
                return (
                    f"Pad {self.player} offline. Left offset ({c.left_stick.x * 100.0:+.1f}%, {c.left_stick.y * 100.0:+.1f}%). "
                    f"Right offset ({c.right_stick.x * 100.0:+.1f}%, {c.right_stick.y * 100.0:+.1f}%)."
                )
            cal_axes = c.apply_axes(tel.axes)
            lx, ly = normalize_stick_i16(tel.axes[0]), normalize_stick_i16(tel.axes[1])
            rx, ry = normalize_stick_i16(tel.axes[2]), normalize_stick_i16(tel.axes[3])
            clx, cly = normalize_stick_i16(cal_axes[0]), normalize_stick_i16(cal_axes[1])
            crx, cry = normalize_stick_i16(cal_axes[2]), normalize_stick_i16(cal_axes[3])
            return (
                f"Left stick raw ({lx * 100.0:+.1f}%, {ly * 100.0:+.1f}%), calibrated ({clx * 100.0:+.1f}%, {cly * 100.0:+.1f}%). "
                f"Right stick raw ({rx * 100.0:+.1f}%, {ry * 100.0:+.1f}%), calibrated ({crx * 100.0:+.1f}%, {cry * 100.0:+.1f}%)."
            )
        if tab == TAB_TRIGGERS:
            cal_axes = c.apply_axes(tel.axes)
            l_raw, r_raw = trigger_raw_percent(tel.axes[4]), trigger_raw_percent(tel.axes[5])
            l_out, r_out = trigger_raw_percent(cal_axes[4]), trigger_raw_percent(cal_axes[5])
            return (
                f"Left trigger raw {l_raw}%, calibrated {l_out}%, range {c.left_trigger.min}% to {c.left_trigger.effective_max()}%. "
                f"Right trigger raw {r_raw}%, calibrated {r_out}%, range {c.right_trigger.min}% to {c.right_trigger.effective_max()}%."
            )
        if tab == TAB_GYRO:
            cgx, cgy, cgz = c.apply_gyro(tel.gyro)
            return (
                f"Gyroscope raw yaw {-tel.gyro[1] * RAD_TO_DEG:+.1f} deg/s, pitch {-tel.gyro[0] * RAD_TO_DEG:+.1f} deg/s, "
                f"roll {tel.gyro[2] * RAD_TO_DEG:+.1f} deg/s. "
                f"Calibrated yaw {-cgy * RAD_TO_DEG:+.1f} deg/s, pitch {-cgx * RAD_TO_DEG:+.1f} deg/s, "
                f"roll {cgz * RAD_TO_DEG:+.1f} deg/s."
            )
        snap = self.timing.snapshot(self._now())
        return (
            f"Pad {self.player}, {tel.players} connected, battery {battery_summary(tel)}. "
            f"Preview sample rate {snap.rate_hz:.0f} Hz, interval {snap.avg_interval_us / 1000.0:.2f} ms, "
            f"mapping {snap.avg_mapping_us:.1f} us, gaps {snap.total_gaps}."
        )

    def _sync_accessible_text(self) -> None:
        txt = self.accessible_canvas_text(self.tab)
        canvas = self.canvases[self.tab]
        if canvas.get_tooltip_text() != txt:
            canvas.set_tooltip_text(txt)
        atk = canvas.get_accessible()
        if atk is not None:
            atk.set_name("Calibration visualization")
            atk.set_description(txt)

    # -- Saving & lifecycle ------------------------------------------------

    def save_all(self) -> list[Path]:
        for slot in range(MIN_PLAYER, MAX_PLAYER + 1):
            self.calibrations[slot].validate()

        targets = sorted(self.dirty_players | {self.player})
        written: list[Path] = []
        for slot in targets:
            written.append(save_calibration(self.config_dir, slot, self.calibrations[slot]))
        self.saved = True
        return written

    def _on_save_clicked(self) -> None:
        try:
            self.save_all()
        except (CalibrationError, OSError) as exc:
            self.status_label.set_text(f"Cannot save calibration: {exc}")
            return
        self.response(Gtk.ResponseType.OK)

    def _stop_timer(self) -> None:
        if self._timer_id:
            GLib.source_remove(self._timer_id)
            self._timer_id = 0

    def _on_destroy(self, *_args: object) -> None:
        self._stop_timer()

    # -- Cairo visualizations (Windows-like canvases) ----------------------

    def _draw_sticks_canvas(self, area: Gtk.DrawingArea, cr: cairo.Context) -> bool:
        alloc = area.get_allocation()
        w, h = float(max(1, alloc.width)), float(max(1, alloc.height))
        cr.set_source_rgb(*COLOR_BASE)
        cr.paint()

        gap = 12.0
        card_w = (w - gap) * 0.5
        titles = ("Left stick", "Right stick")
        tel = self.telemetry
        cal_axes = self.cal.apply_axes(tel.axes)
        offsets = (self.cal.left_stick, self.cal.right_stick)

        for side in range(2):
            cx_left = side * (card_w + gap)
            _fill_stroke_card(cr, cx_left, 0.0, card_w, h, 10.0, COLOR_CARD)

            pad = 14.0
            _draw_text(cr, titles[side], cx_left + pad, 8.0, card_w - pad * 2.0, 22.0, 14.0, COLOR_TEXT, bold=True)

            raw_x = normalize_stick_i16(tel.axes[side * 2])
            raw_y = normalize_stick_i16(tel.axes[side * 2 + 1])
            cal_x = normalize_stick_i16(cal_axes[side * 2])
            cal_y = normalize_stick_i16(cal_axes[side * 2 + 1])

            plot_diam = min(h - 44.0, card_w * 0.46)
            plot_rad = max(26.0, plot_diam * 0.5 - 2.0)
            px = cx_left + pad + plot_rad + 2.0
            py = 34.0 + (h - 42.0) * 0.5

            # Radar disc
            cr.arc(px, py, plot_rad, 0.0, math.tau)
            cr.set_source_rgb(*COLOR_BASE)
            cr.fill()

            # Recommended deadzone ring if available
            if (
                self.has_stick_results
                and not self.stick_results[side].moved
                and self.stick_results[side].recommended_deadzone > 0
            ):
                rec_r = max(3.0, plot_rad * self.stick_results[side].recommended_deadzone / 100.0)
                cr.arc(px, py, rec_r, 0.0, math.tau)
                cr.set_source_rgb(*COLOR_TAB_FILL)
                cr.fill_preserve()
                cr.set_source_rgb(*COLOR_LIVE)
                cr.set_line_width(1.1)
                cr.stroke()

            # 50% & 100% rings + crosshair
            cr.arc(px, py, plot_rad * 0.5, 0.0, math.tau)
            cr.set_source_rgb(*COLOR_FIELD)
            cr.set_line_width(1.0)
            cr.stroke()

            cr.arc(px, py, plot_rad, 0.0, math.tau)
            cr.set_source_rgb(*COLOR_BORDER)
            cr.set_line_width(1.3)
            cr.stroke()

            cr.set_line_width(1.0)
            cr.move_to(px - plot_rad, py)
            cr.line_to(px + plot_rad, py)
            cr.move_to(px, py - plot_rad)
            cr.line_to(px, py + plot_rad)
            cr.stroke()

            # Stored center offset marker (+)
            off = offsets[side]
            if not off.is_zero():
                ox = px + off.x * plot_rad
                oy = py + off.y * plot_rad
                cr.set_source_rgb(*COLOR_ACCENT)
                cr.set_line_width(1.6)
                cr.move_to(ox - 4.5, oy)
                cr.line_to(ox + 4.5, oy)
                cr.move_to(ox, oy - 4.5)
                cr.line_to(ox, oy + 4.5)
                cr.stroke()

            if tel.connected:
                for tx, ty in self.trails[side].points:
                    cr.arc(
                        px + max(-1.0, min(1.0, tx)) * plot_rad,
                        py + max(-1.0, min(1.0, ty)) * plot_rad,
                        2.0,
                        0.0,
                        math.tau,
                    )
                    cr.set_source_rgb(*COLOR_HOVER)
                    cr.fill()

                # Raw dot (accent coral) & calibrated dot (live mint)
                cr.arc(px + raw_x * plot_rad, py + raw_y * plot_rad, 4.0, 0.0, math.tau)
                cr.set_source_rgb(*COLOR_ACCENT)
                cr.fill()

                cr.arc(px + cal_x * plot_rad, py + cal_y * plot_rad, 3.8, 0.0, math.tau)
                cr.set_source_rgb(*COLOR_LIVE)
                cr.fill()

            # Right-column numeric readouts
            info_x = px + plot_rad + 14.0
            info_w = max(10.0, cx_left + card_w - pad - info_x)
            ry_pos = 34.0

            def _row(k: str, v: str, col: tuple[float, float, float]) -> None:
                nonlocal ry_pos
                _draw_text(cr, k, info_x, ry_pos, info_w, 16.0, 11.5, COLOR_SECONDARY)
                ry_pos += 15.0
                _draw_text(cr, v, info_x, ry_pos, info_w, 19.0, 13.0, col, bold=True)
                ry_pos += 23.0

            if tel.connected:
                _row("Raw position", f"{raw_x * 100.0:+.1f}%, {raw_y * 100.0:+.1f}%", COLOR_TEXT)
                cal_mag = math.hypot(cal_x, cal_y)
                _row(
                    "Calibrated",
                    f"{cal_x * 100.0:+.1f}%, {cal_y * 100.0:+.1f}%",
                    COLOR_LIVE if cal_mag > 0.005 else COLOR_SECONDARY,
                )
            else:
                _row("Status", "No controller", COLOR_SECONDARY)

            if not off.is_zero():
                _row("Center offset", f"{off.x * 100.0:+.1f}%, {off.y * 100.0:+.1f}%", COLOR_ACCENT)
            elif self.has_stick_results and not self.stick_results[side].moved:
                res = self.stick_results[side]
                _row("Measured drift", f"Peak {res.peak_drift * 100.0:.1f}% · DZ {res.recommended_deadzone}%", COLOR_LIVE)
            else:
                _row("Center offset", "0.0%, 0.0%", COLOR_SECONDARY)

        return False

    def _draw_triggers_canvas(self, area: Gtk.DrawingArea, cr: cairo.Context) -> bool:
        alloc = area.get_allocation()
        w, h = float(max(1, alloc.width)), float(max(1, alloc.height))
        cr.set_source_rgb(*COLOR_BASE)
        cr.paint()

        gap = 10.0
        card_h = (h - gap) * 0.5
        titles = ("Left trigger (L2)", "Right trigger (R2)")
        ranges = (self.cal.left_trigger, self.cal.right_trigger)
        tel = self.telemetry
        cal_axes = self.cal.apply_axes(tel.axes)

        for side in range(2):
            top = side * (card_h + gap)
            _fill_stroke_card(cr, 0.0, top, w, card_h, 10.0, COLOR_CARD)

            pad = 14.0
            tr = ranges[side]
            raw_pct = trigger_raw_percent(tel.axes[4 + side])
            out_pct = trigger_raw_percent(cal_axes[4 + side])

            _draw_text(cr, titles[side], pad, top + 7.0, (w - pad * 2.0) * 0.5, 20.0, 14.0, COLOR_TEXT, bold=True)
            _draw_text(
                cr,
                f"Rest floor {tr.min}%  ·  Max pull {tr.effective_max()}%",
                pad,
                top + 7.0,
                w - pad * 2.0,
                20.0,
                12.0,
                COLOR_SECONDARY,
                align=Pango.Alignment.RIGHT,
            )

            bar_x, bar_y = pad, top + 32.0
            bar_w, bar_h = max(20.0, w - pad * 2.0), 20.0
            _fill_stroke_card(cr, bar_x, bar_y, bar_w, bar_h, 6.0, COLOR_BASE)

            inner_w = max(1.0, bar_w - 4.0)

            def _pct_x(pct: int) -> float:
                p = max(0, min(100, pct))
                return bar_x + 2.0 + (p / 100.0) * inner_w

            # Calibrated rest floor shaded band
            if tr.min > 0:
                fw = _pct_x(tr.min) - (bar_x + 2.0)
                if fw > 0.5:
                    cr.rectangle(bar_x + 2.0, bar_y + 2.0, fw, bar_h - 4.0)
                    cr.set_source_rgb(*COLOR_TAB_FILL)
                    cr.fill()

            # Raw pull fill (subtle) + calibrated output fill (live mint)
            if tel.connected and raw_pct > 0:
                rw = _pct_x(raw_pct) - (bar_x + 2.0)
                if rw > 0.5:
                    cr.rectangle(bar_x + 2.0, bar_y + 3.0, rw, bar_h - 6.0)
                    cr.set_source_rgb(*COLOR_HOVER)
                    cr.fill()
            if tel.connected and out_pct > 0:
                ow = _pct_x(out_pct) - (bar_x + 2.0)
                if ow > 0.5:
                    cr.rectangle(bar_x + 2.0, bar_y + 5.0, ow, bar_h - 10.0)
                    cr.set_source_rgb(*COLOR_LIVE)
                    cr.fill()

            # Min & Max range vertical markers
            min_x = _pct_x(tr.min)
            max_x = _pct_x(tr.effective_max())
            cr.set_source_rgb(*COLOR_SECONDARY)
            cr.rectangle(min_x, bar_y - 2.0, 2.0, bar_h + 4.0)
            cr.fill()
            cr.set_source_rgb(*COLOR_ACCENT)
            cr.rectangle(max(bar_x + 2.0, max_x - 2.0), bar_y - 2.0, 2.0, bar_h + 4.0)
            cr.fill()

            foot_y = bar_y + bar_h + 5.0
            foot_h = max(14.0, top + card_h - foot_y - 4.0)
            if tel.connected:
                _draw_text(
                    cr,
                    f"Raw pull: {raw_pct}%    Calibrated output: {out_pct}%",
                    pad,
                    foot_y,
                    w - pad * 2.0,
                    foot_h,
                    12.0,
                    COLOR_TEXT,
                )
                if self.trig_calibrator.active:
                    s = self.trig_calibrator.sides[side]
                    _draw_text(
                        cr,
                        f"Observed rest {s.rest_max}% · peak {s.peak}%",
                        pad,
                        foot_y,
                        w - pad * 2.0,
                        foot_h,
                        12.0,
                        COLOR_LIVE,
                        align=Pango.Alignment.RIGHT,
                    )
            else:
                _draw_text(
                    cr,
                    "Connect a controller to view live trigger travel.",
                    pad,
                    foot_y,
                    w - pad * 2.0,
                    foot_h,
                    12.0,
                    COLOR_SECONDARY,
                )

        return False

    def _draw_gyro_canvas(self, area: Gtk.DrawingArea, cr: cairo.Context) -> bool:
        alloc = area.get_allocation()
        w, h = float(max(1, alloc.width)), float(max(1, alloc.height))
        cr.set_source_rgb(*COLOR_BASE)
        cr.paint()
        _fill_stroke_card(cr, 0.0, 0.0, w, h, 10.0, COLOR_CARD)

        pad = 14.0
        tel = self.telemetry
        gx, gy, gz = tel.gyro
        cgx, cgy, cgz = self.cal.apply_gyro(tel.gyro)

        # Engine aim plane: yaw = -gyro_y, pitch = -gyro_x, roll = +gyro_z
        raw_yaw, raw_pitch, raw_roll = -gy, -gx, gz
        cal_yaw, cal_pitch, cal_roll = -cgy, -cgx, cgz

        plot_rad = max(32.0, (h - 32.0) * 0.5)
        cx = pad + plot_rad + 8.0
        cy = h * 0.5

        cr.arc(cx, cy, plot_rad, 0.0, math.tau)
        cr.set_source_rgb(*COLOR_BASE)
        cr.fill()

        cr.arc(cx, cy, plot_rad * 0.5, 0.0, math.tau)
        cr.set_source_rgb(*COLOR_FIELD)
        cr.set_line_width(1.0)
        cr.stroke()

        cr.arc(cx, cy, plot_rad, 0.0, math.tau)
        cr.set_source_rgb(*COLOR_BORDER)
        cr.set_line_width(1.3)
        cr.stroke()

        cr.set_line_width(1.0)
        cr.move_to(cx - plot_rad, cy)
        cr.line_to(cx + plot_rad, cy)
        cr.move_to(cx, cy - plot_rad)
        cr.line_to(cx, cy + plot_rad)
        cr.stroke()

        if tel.connected:
            def _clamp_rate(v: float) -> float:
                return max(-1.0, min(1.0, v / GYRO_FULL_SCALE_RAD))

            cr.arc(cx + _clamp_rate(raw_yaw) * plot_rad, cy + _clamp_rate(raw_pitch) * plot_rad, 4.0, 0.0, math.tau)
            cr.set_source_rgb(*COLOR_ACCENT)
            cr.fill()

            cr.arc(cx + _clamp_rate(cal_yaw) * plot_rad, cy + _clamp_rate(cal_pitch) * plot_rad, 3.8, 0.0, math.tau)
            cr.set_source_rgb(*COLOR_LIVE)
            cr.fill()

        info_x = cx + plot_rad + 20.0
        info_w = max(20.0, w - pad - info_x)
        y = 12.0
        _draw_text(cr, "Gyroscope live angular rate & resting bias", info_x, y, info_w, 22.0, 14.0, COLOR_TEXT, bold=True)
        y += 26.0

        def _pair(k: str, v: str, col: tuple[float, float, float]) -> None:
            nonlocal y
            _draw_text(cr, k, info_x, y, 96.0, 20.0, 12.0, COLOR_SECONDARY)
            _draw_text(cr, v, info_x + 98.0, y, max(10.0, info_w - 98.0), 20.0, 12.5, col, bold=True)
            y += 22.0

        if not tel.connected:
            _pair("Sensor", "No controller connected", COLOR_SECONDARY)
        else:
            _pair(
                "Raw rate",
                f"Yaw {raw_yaw * RAD_TO_DEG:+.1f} · Pitch {raw_pitch * RAD_TO_DEG:+.1f} · Roll {raw_roll * RAD_TO_DEG:+.1f} °/s",
                COLOR_TEXT,
            )
            _pair(
                "Calibrated",
                f"Yaw {cal_yaw * RAD_TO_DEG:+.1f} · Pitch {cal_pitch * RAD_TO_DEG:+.1f} · Roll {cal_roll * RAD_TO_DEG:+.1f} °/s",
                COLOR_LIVE,
            )

        if self.cal.gyro.is_zero():
            _pair("Stored bias", "Uncalibrated (0.00, 0.00, 0.00 °/s)", COLOR_SECONDARY)
        else:
            _pair(
                "Stored bias",
                f"Yaw {-self.cal.gyro.y * RAD_TO_DEG:+.2f} · Pitch {-self.cal.gyro.x * RAD_TO_DEG:+.2f} · "
                f"Roll {self.cal.gyro.z * RAD_TO_DEG:+.2f} °/s",
                COLOR_ACCENT,
            )

        if self.gyro_sampler.active:
            prog = self.gyro_sampler.progress(self._now())
            bx, by, bw, bh = info_x, y + 4.0, info_w, 12.0
            _fill_stroke_card(cr, bx, by, bw, bh, 4.0, COLOR_BASE)
            fw = max(0.0, (bw - 4.0) * prog)
            if fw > 0.5:
                cr.rectangle(bx + 2.0, by + 2.0, fw, bh - 4.0)
                cr.set_source_rgb(*COLOR_LIVE)
                cr.fill()
            _draw_text(
                cr,
                f"Sampling flat-surface bias… {prog * 100.0:.0f}% ({self.gyro_sampler.samples} samples)",
                info_x,
                by + bh + 3.0,
                info_w,
                18.0,
                11.5,
                COLOR_LIVE,
            )
        elif self.has_gyro_result and not self.gyro_result.moved and not self.gyro_result.insufficient:
            _pair(
                "Last check",
                f"Noise {self.gyro_result.peak_jitter_rad * RAD_TO_DEG:.2f} °/s · "
                f"Rec DZ {self.gyro_result.recommended_deadzone}% ({self.gyro_result.samples} samples)",
                COLOR_LIVE,
            )

        return False

    def _draw_diagnostics_canvas(self, area: Gtk.DrawingArea, cr: cairo.Context) -> bool:
        alloc = area.get_allocation()
        w, h = float(max(1, alloc.width)), float(max(1, alloc.height))
        cr.set_source_rgb(*COLOR_BASE)
        cr.paint()

        gap = 10.0
        card_w = (w - gap) * 0.5
        card_h = (h - gap) * 0.5
        pad = 14.0

        tel = self.telemetry
        snap = self.timing.snapshot(self._now())
        uinput_ok = output_ready()

        def _card(col: int, row: int) -> tuple[float, float]:
            x = col * (card_w + gap)
            y = row * (card_h + gap)
            _fill_stroke_card(cr, x, y, card_w, card_h, 10.0, COLOR_CARD)
            return x, y

        # Card (0,0): Connection & Battery
        x0, y0 = _card(0, 0)
        _draw_text(cr, "CONTROLLER & BATTERY", x0 + pad, y0 + 7.0, card_w - pad * 2.0, 16.0, 10.5, COLOR_SECONDARY, bold=True)
        conn_title = f"Pad {self.player} · {tel.players} connected" if tel.connected else f"Pad {self.player} · Offline"
        _draw_text(
            cr,
            conn_title,
            x0 + pad,
            y0 + 25.0,
            card_w - pad * 2.0,
            22.0,
            15.0,
            COLOR_TEXT if tel.connected else COLOR_SECONDARY,
            bold=True,
        )

        bat_col = COLOR_SECONDARY
        if tel.connected and tel.battery >= 0:
            bat_col = COLOR_ACCENT if tel.battery <= 20 else COLOR_LIVE
        bat_line = f"Battery: {battery_summary(tel)}"
        if tel.connected and tel.rssi < 0:
            bat_line += f"  ·  {tel.rssi} dBm"
        _draw_text(
            cr,
            bat_line,
            x0 + pad,
            y0 + 49.0,
            card_w - pad * 2.0,
            18.0,
            12.5,
            bat_col,
            bold=True,
        )

        gx, gy_bar, gw, gh = x0 + pad, y0 + 70.0, max(20.0, card_w - pad * 2.0), 10.0
        _fill_stroke_card(cr, gx, gy_bar, gw, gh, 4.0, COLOR_BASE)
        if tel.connected and tel.battery > 0:
            bw = max(2.0, (gw - 4.0) * (tel.battery / 100.0))
            cr.rectangle(gx + 2.0, gy_bar + 2.0, bw, gh - 4.0)
            cr.set_source_rgb(*bat_col)
            cr.fill()

        out_str = "Xbox output ready" if uinput_ok else "Preview only (/dev/uinput unavailable)"
        if card_h >= 100.0:
            _draw_text(
                cr,
                out_str,
                x0 + pad,
                y0 + card_h - 21.0,
                card_w - pad * 2.0,
                16.0,
                11.0,
                COLOR_LIVE if uinput_ok else COLOR_SECONDARY,
            )

        # Card (1,0): Mapping Latency (mapping_us)
        x1, y1 = _card(1, 0)
        _draw_text(cr, "MAPPING LATENCY", x1 + pad, y1 + 7.0, card_w - pad * 2.0, 16.0, 10.5, COLOR_SECONDARY, bold=True)
        if not tel.connected or snap.total_reports == 0:
            map_str, map_col = "—", COLOR_SECONDARY
        else:
            map_col = COLOR_ACCENT if snap.last_mapping_us > 1000.0 else COLOR_LIVE
            map_str = f"{snap.last_mapping_us:.1f} µs"
        _draw_text(cr, map_str, x1 + pad, y1 + 25.0, card_w - pad * 2.0, 22.0, 16.0, map_col, bold=True)
        _draw_text(
            cr,
            f"Avg {snap.avg_mapping_us:.1f} µs  ·  Peak {snap.peak_mapping_us:.1f} µs"
            if snap.total_reports > 0
            else "Waiting for preview frames…",
            x1 + pad,
            y1 + 50.0,
            card_w - pad * 2.0,
            18.0,
            12.0,
            COLOR_SECONDARY,
        )
        # Budget bar against 4000 us (250 Hz frame budget)
        bx1, by1, bw1, bh1 = x1 + pad, y1 + 72.0, max(20.0, card_w - pad * 2.0), 10.0
        _fill_stroke_card(cr, bx1, by1, bw1, bh1, 4.0, COLOR_BASE)
        if tel.connected and snap.avg_mapping_us > 0.0:
            budget_us = snap.avg_interval_us if snap.avg_interval_us > 0.0 else 4000.0
            ratio = min(1.0, snap.avg_mapping_us / max(100.0, budget_us))
            fw1 = max(2.0, (bw1 - 4.0) * ratio)
            cr.rectangle(bx1 + 2.0, by1 + 2.0, fw1, bh1 - 4.0)
            cr.set_source_rgb(*map_col)
            cr.fill()

        # Card (0,1): Input Rate & Interval (interval_us + sparkline)
        x2, y2 = _card(0, 1)
        _draw_text(cr, "PREVIEW SAMPLE RATE", x2 + pad, y2 + 7.0, card_w - pad * 2.0, 16.0, 10.5, COLOR_SECONDARY, bold=True)
        if not tel.connected:
            rate_str, rate_col = "—", COLOR_SECONDARY
        elif snap.streaming and snap.rate_hz > 0.0:
            rate_str, rate_col = f"{snap.rate_hz:.0f} Hz", COLOR_LIVE
        elif snap.rate_hz > 0.0:
            rate_str, rate_col = f"{snap.rate_hz:.0f} Hz (idle)", COLOR_TEXT
        else:
            rate_str, rate_col = "Idle", COLOR_SECONDARY
        _draw_text(cr, rate_str, x2 + pad, y2 + 25.0, card_w - pad * 2.0, 22.0, 16.0, rate_col, bold=True)
        int_sub = (
            f"Avg {snap.avg_interval_us / 1000.0:.2f} ms  ·  Peak {snap.peak_interval_us / 1000.0:.2f} ms"
            if snap.avg_interval_us > 0.0
            else "Waiting for controller input…"
        )
        _draw_text(cr, int_sub, x2 + pad, y2 + 49.0, card_w - pad * 2.0, 18.0, 12.0, COLOR_SECONDARY)

        sx, sy, sw, sh = x2 + pad, y2 + 70.0, max(20.0, card_w - pad * 2.0), max(16.0, card_h - 80.0)
        _fill_stroke_card(cr, sx, sy, sw, sh, 4.0, COLOR_BASE)
        if snap.recent_intervals_us:
            inner_x, inner_y = sx + 3.0, sy + 3.0
            inner_w, inner_h = max(4.0, sw - 6.0), max(4.0, sh - 6.0)
            slot_w = max(2.0, inner_w / 32.0)
            for idx, dt_us in enumerate(snap.recent_intervals_us):
                ratio = min(1.0, dt_us / max(1.0, snap.gap_threshold_us))
                bh = max(2.0, ratio * inner_h)
                bx = inner_x + idx * slot_w
                cr.set_source_rgb(*(COLOR_ACCENT if dt_us >= snap.gap_threshold_us else COLOR_LIVE))
                cr.rectangle(bx, inner_y + inner_h - bh, max(1.0, slot_w - 1.0), bh)
                cr.fill()

        # Card (1,1): Input Gaps & Jitter
        x3, y3 = _card(1, 1)
        _draw_text(cr, "PREVIEW SAMPLE GAPS", x3 + pad, y3 + 7.0, card_w - pad * 2.0, 16.0, 10.5, COLOR_SECONDARY, bold=True)
        if not tel.connected:
            gap_str, gap_col = "—", COLOR_SECONDARY
        elif snap.total_gaps > 0:
            gap_str = f"{snap.total_gaps} gap" + ("s" if snap.total_gaps != 1 else "")
            gap_col = COLOR_ACCENT
        else:
            gap_str, gap_col = "0 gaps", COLOR_LIVE
        _draw_text(cr, gap_str, x3 + pad, y3 + 25.0, card_w - pad * 2.0, 22.0, 16.0, gap_col, bold=True)

        max_gap_str = (
            f"Threshold >= {snap.gap_threshold_us / 1000.0:.0f} ms  ·  Max {snap.max_gap_us / 1000.0:.1f} ms"
            if snap.max_gap_us > 0.0
            else f"Threshold >= {snap.gap_threshold_us / 1000.0:.0f} ms  ·  Max: none"
        )
        _draw_text(cr, max_gap_str, x3 + pad, y3 + 50.0, card_w - pad * 2.0, 18.0, 12.0, COLOR_SECONDARY)
        _draw_text(
            cr,
            f"Jitter {snap.jitter_us / 1000.0:.2f} ms  ·  Reports: {snap.total_reports}",
            x3 + pad,
            y3 + 71.0,
            card_w - pad * 2.0,
            18.0,
            11.5,
            COLOR_SECONDARY,
        )

        return False


def show(parent: object, config_dir: Path) -> bool:
    """Open the modal Calibration & Diagnostics dialog and persist calibrationN.txt."""
    dialog = CalibrationDialog(parent, Path(config_dir))
    try:
        response = dialog.run()
        return response == Gtk.ResponseType.OK and dialog.saved
    finally:
        dialog._stop_timer()
        dialog.destroy()
