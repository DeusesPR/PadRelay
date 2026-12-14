"""Time virtual SDL input through the polling relay to simulated game readers."""

import argparse
import csv
import os
import subprocess
import sys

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


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--jobs", type=int, default=4, help="SDL build parallelism")
    parser.add_argument("--seconds", type=int, default=2, help="seconds per scenario")
    parser.add_argument("--runs", type=int, default=1, help="repeat all six scenarios")
    args = parser.parse_args()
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
