"""Time virtual SDL input through the polling relay to simulated game readers."""

import argparse
import csv
import os
import statistics
import subprocess
import sys
from pathlib import Path

import virtual_input


def measure(library, seconds):
    test = "relay::performance::polling::paced_polling"
    output = subprocess.check_output(
        [
            "cargo",
            "test",
            "--release",
            "--locked",
            "--offline",
            "--no-default-features",
            "--lib",
            test,
            "--",
            "--ignored",
            "--exact",
            "--nocapture",
        ],
        cwd=virtual_input.RUST,
        env={
            **os.environ,
            "PADRELAY_VIRTUAL_SDL": str(library),
            "PADRELAY_MEASURE_SECONDS": str(seconds),
        },
        text=True,
    )
    _, header, data = output.partition("players,workload,wall_ms,")
    if not header:
        raise RuntimeError("No polling results. Use Windows or Linux.")
    expected = {(p, name) for p in (1, 2, 4) for name in ("idle", "active")}
    rows = []
    for row in csv.DictReader((header + data).splitlines()):
        if not row["players"].isdigit():
            continue
        players = int(row["players"])
        expected.remove((players, row["workload"]))
        expected_edges = 250 * seconds * players if row["workload"] == "active" else 0
        if int(row["edges"]) != expected_edges or int(row["polls"]) < 2:
            raise RuntimeError(f"Incorrect sample count for {row}")
        rows.append(row)
    if expected:
        raise RuntimeError(f"Missing runs for {expected}")
    return rows


def summary(paths):
    groups = {}
    for path in paths:
        with path.open(encoding="utf-8-sig", newline="") as source:
            reader = csv.DictReader(source)
            labels = {
                "poller_cycles": "Windows USB/IP",
                "poller_cpu_ns": "Linux socket",
            }
            names = [
                name
                for field, name in labels.items()
                if field in (reader.fieldnames or ())
            ]
            if len(names) != 1:
                raise ValueError(f"Unknown polling CSV in {path}")
            for row in reader:
                key = names[0], int(row["players"])
                groups.setdefault(key, {}).setdefault(row["workload"], []).append(row)
    print(
        "| Reader | Pads | Idle CPU | Active CPU | Changes | p50 | p95 | p99 | Slowest | 4 ms or more |"
    )
    print("|---|---:|---:|---:|---:|---:|---:|---:|---:|---:|")
    for (kind, pads), workloads in groups.items():
        active = workloads["active"]

        def cpu(rows):
            return statistics.median(float(row["core_pct"]) for row in rows)

        def time(p):
            return (
                statistics.median(int(row[f"delivery{p}_ns"]) for row in active) / 1e6
            )

        peak = max(int(row["max_ns"]) for row in active) / 1e6
        changes = sum(int(row["edges"]) for row in active)
        spikes = sum(int(row["ge4ms"]) for row in active)
        print(
            f"| {kind} | {pads} | {cpu(workloads['idle']):.2f}% | {cpu(active):.2f}% | {changes:,} | "
            f"{time(50):.3f} | {time(95):.3f} | {time(99):.3f} | {peak:.3f} | {spikes} |"
        )


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jobs", type=int, default=4, help="SDL build parallelism")
    parser.add_argument("--seconds", type=int, default=2, help="seconds per scenario")
    parser.add_argument("--runs", type=int, default=1, help="repeat all six scenarios")
    parser.add_argument(
        "--summary",
        type=Path,
        nargs="+",
        metavar="CSV",
        help="summarize saved measurements",
    )
    args = parser.parse_args()
    if args.summary:
        summary(args.summary)
        return
    if not 1 <= args.seconds <= 60 or not 1 <= args.runs <= 20 or args.jobs < 1:
        parser.error("Use 1–60 seconds, 1–20 runs and a positive number of jobs.")
    library = virtual_input.build(args.jobs)
    writer = csv.writer(sys.stdout, lineterminator="\n")
    for run in range(1, args.runs + 1):
        print(f"Run {run} of {args.runs}", file=sys.stderr)
        rows = measure(library, args.seconds)
        if run == 1:
            writer.writerow(["run", *rows[0]])
        for row in rows:
            writer.writerow([run, *row.values()])
        sys.stdout.flush()


if __name__ == "__main__":
    main()
