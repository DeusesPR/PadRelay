"""Collect paced mapper, virtual Xbox output and simulated reader timings."""

import argparse
import csv
import os
import statistics
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
TEST = "relay::performance::paced_delivery"


def measure(seconds):
    result = subprocess.run(
        [
            "cargo",
            "test",
            "--locked",
            "--offline",
            "--release",
            "--no-default-features",
            "--lib",
            TEST,
            "--",
            "--ignored",
            "--exact",
            "--nocapture",
            "--test-threads=1",
        ],
        cwd=ROOT,
        env={**os.environ, "PADRELAY_MEASURE_SECONDS": str(seconds)},
        check=True,
        stdout=subprocess.PIPE,
        text=True,
    )
    # libtest can prefix the first line with the name of the test.
    _, found, table = result.stdout.partition("transport,players,")
    if not found:
        raise RuntimeError("Paced delivery did not run on this platform")
    lines = (found + table).splitlines()
    expected = {"xbox_queue", "usbip_loopback"} if os.name == "nt" else {"evdev_socket"}
    missing = {(kind, n) for kind in expected for n in (1, 2, 4)}
    rows = []
    for row in csv.DictReader(lines):
        if row["transport"] not in expected:
            continue
        players = int(row["players"])
        missing.remove((row["transport"], players))
        reports = seconds * players * 1000
        if int(row["reports"]) != reports or int(row["edges"]) * 4 != reports:
            raise RuntimeError(f"Unexpected sample count for {row}")
        rows.append(row)
    if missing:
        raise RuntimeError(f"Missing measurements for {missing}")
    return rows


def summary(paths):
    groups = {}
    for path in paths:
        with path.open(encoding="utf-8-sig", newline="") as source:
            for row in csv.DictReader(source):
                key = row["transport"], int(row["players"])
                groups.setdefault(key, []).append(row)

    print(
        "| Reader | Pads | CPU, one core | Submit p99 | Reader p99 | Slowest read | Reads of 1 ms or more | Reads of 4 ms or more |"
    )
    print("|---|---:|---:|---:|---:|---:|---:|---:|")
    for (kind, pads), group in groups.items():

        def median(field, rows=group):
            return statistics.median(float(r[field]) for r in rows)

        def count(field, rows=group):
            return sum(int(r[field]) for r in rows)

        peak = max(int(r["readmax_ns"]) for r in group)
        print(
            f"| {kind} | {pads} | {median('core_pct'):.2f}% | "
            f"{median('p99_ns') / 1000:.1f} us | {median('read99_ns') / 1000:.1f} us | "
            f"{peak / 1e6:.3f} ms | {count('read_ge_1ms')} | {count('read_ge_4ms')} |"
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--runs", type=int, default=1)
    parser.add_argument("--seconds", type=int, default=1, help="seconds per scenario")
    parser.add_argument(
        "--summary",
        type=Path,
        nargs="+",
        metavar="CSV",
        help="summarize saved measurements instead of starting a new run",
    )
    args = parser.parse_args()
    if args.summary:
        summary(args.summary)
        return
    if not 1 <= args.runs <= 20 or not 1 <= args.seconds <= 60:
        parser.error("Choose 1 to 20 runs and 1 to 60 seconds per scenario.")
    writer = csv.writer(sys.stdout, lineterminator="\n")
    for run in range(1, args.runs + 1):
        print(f"Run {run} of {args.runs}", file=sys.stderr)
        rows = measure(args.seconds)
        if run == 1:
            writer.writerow(["run", *rows[0]])
        for row in rows:
            writer.writerow([run, *row.values()])
        sys.stdout.flush()


if __name__ == "__main__":
    main()
