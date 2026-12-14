#!/usr/bin/env python3
"""Measure just the offline editor process on its private desktop."""

import argparse
import json
import os
import statistics
import sys
import tempfile
import time
from pathlib import Path

from editor_ui import Window

if sys.platform == "win32":
    import ctypes as c
    from ctypes.wintypes import BOOL, DWORD, HANDLE

    from desktop_windows import func, k

    class Memory(c.Structure):
        _fields_ = [
            ("size", DWORD),
            ("faults", DWORD),
            ("peak", c.c_size_t),
            ("working", c.c_size_t),
            ("other", c.c_size_t * 6),
        ]

    ticks = c.c_uint64
    times = func(k, "GetProcessTimes", BOOL, HANDLE, *([c.POINTER(ticks)] * 4))
    memory = func(k, "K32GetProcessMemoryInfo", BOOL, HANDLE, c.POINTER(Memory), DWORD)

    cycles = func(k, "QueryProcessCycleTime", BOOL, HANDLE, c.POINTER(ticks))

    def process_cycles(win):
        total = ticks()
        if not cycles(win.proc, c.byref(total)):
            raise c.WinError(c.get_last_error())
        return total.value

    def stats(win):
        fields = [ticks() for _ in range(4)]
        m = Memory()
        m.size = c.sizeof(m)
        if not times(win.proc, *[c.byref(v) for v in fields]) or not memory(
            win.proc, c.byref(m), m.size
        ):
            raise c.WinError(c.get_last_error())
        return (fields[2].value + fields[3].value) * 1e-7, m.working, m.peak

else:

    def stats(win):
        base = Path("/proc") / str(win.app.pid)
        status = (base / "status").read_text().splitlines()

        def rss(field):
            return (
                int(next(r.split()[1] for r in status if r.startswith(field + ":")))
                * 1024
            )

        fields = (base / "stat").read_text().rsplit(")", 1)[1].split()
        return (
            (int(fields[11]) + int(fields[12])) / os.sysconf("SC_CLK_TCK"),
            rss("VmRSS"),
            rss("VmHWM"),
        )


def run(win, seconds, resize=None, sweeps=0, scale=1):
    start = time.perf_counter()
    win.start(settle=0)
    visible = time.perf_counter()
    # Do not request a screenshot during the timing window. PrintWindow
    # redraws some native windows, which would charge the app for test work.
    time.sleep(1.5)
    cpu, initial, peak = stats(win)
    begin = time.perf_counter()
    time.sleep(seconds)
    end = stats(win)[0]
    span = time.perf_counter() - begin
    result = dict(
        window_ms=(visible - start) * 1000,
        startup_cpu_ms=cpu * 1000,
        resident_mib=initial / 2**20,
        peak_mib=peak / 2**20,
        idle_cpu_ms=(end - cpu) * 1000,
        idle_core_percent=100 * (end - cpu) / span,
    )
    if resize:
        width, height = (int(part) for part in resize.split("x"))
        win.resize(width, height)
        time.sleep(1.5)
        if win.size() != (width, height):
            raise RuntimeError(f"Expected {resize} client pixels, got {win.size()}")
        resized, resident, peak = stats(win)
        result.update(
            resize_cpu_ms=(resized - end) * 1000,
            resized_mib=resident / 2**20,
            resized_peak_mib=peak / 2**20,
        )
    if sweeps:
        from photo import CONTROLS, highlight

        size = (round(1360 * scale), round(810 * scale))
        if win.size() != size:
            win.resize(*size)
            time.sleep(1.5)
        if win.size() != size:
            raise RuntimeError(f"Expected a {size} window for the hover test")
        points = [(round(x * scale), round(y * scale)) for _, x, y, *_ in CONTROLS]
        before = stats(win)[0]
        if sys.platform == "win32":
            first_cycle = process_cycles(win)
        for _ in range(sweeps):
            for point in points:
                with highlight(win, *point, scale):
                    pass
        time.sleep(0.15)
        after, _, peak = stats(win)
        if sys.platform == "win32":
            # Keep raw cycles separate from time. Short draws can fall
            # between the accounting ticks used for GetProcessTimes.
            result["highlight_cycles"] = (process_cycles(win) - first_cycle) / (
                len(points) * sweeps
            )
        result.update(
            highlight_cpu_us=(after - before) * 1e6 / (len(points) * sweeps),
            highlight_peak_mib=peak / 2**20,
        )
    win.stop()
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("exe", type=Path)
    parser.add_argument("--runs", type=int, default=3)
    parser.add_argument(
        "--idle", type=float, default=5, help="Idle measurement in seconds"
    )
    parser.add_argument("--scale", type=float, choices=(1, 1.25, 1.5, 2), default=1)
    parser.add_argument(
        "--resize",
        choices=("1360x810", "1920x1080", "2560x1440", "3840x2160"),
        help="After measuring idle, resize the client area in physical pixels",
    )
    parser.add_argument(
        "--sweeps",
        type=int,
        default=0,
        help="Move over every callout this many times and measure process CPU per target",
    )
    options = parser.parse_args()
    if options.sweeps < 0:
        parser.error("Choose a nonnegative number of sweeps")
    if options.runs < 1 or options.idle < 0.25:
        parser.error("Choose one or more runs and at least 0.25 seconds idle")
    with tempfile.TemporaryDirectory(prefix="padrelay-cost-") as home:
        win = Window(options.exe, home, options.scale)
        try:
            samples = [
                run(win, options.idle, options.resize, options.sweeps, options.scale)
                for _ in range(options.runs)
            ]
        finally:
            win.finish()
    print(
        json.dumps(
            dict(
                platform=sys.platform,
                scale=options.scale,
                idle_seconds=options.idle,
                resize=options.resize,
                sweeps=options.sweeps,
                median={
                    k: round(statistics.median(row[k] for row in samples), 3)
                    for k in samples[0]
                },
                samples=[{k: round(v, 3) for k, v in row.items()} for row in samples],
            ),
            indent=2,
        )
    )


if __name__ == "__main__":
    main()
