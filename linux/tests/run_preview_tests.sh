#!/usr/bin/env bash
# End-to-end verification for `padrelay preview --profile PATH` over real stdin/stdout pipes.
set -euo pipefail

BIN="${1:?Usage: run_preview_tests.sh /path/to/padrelay}"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "${TMP_DIR}"' EXIT

PROFILE="${TMP_DIR}/secret-user-path-profile.conf"
cat > "${PROFILE}" <<'EOF'
[general]
name = preview-test
rumble_scale = 100

[buttons]
l4 = a
r4 = b,rapid,12

[set.shift]
trigger = l5
toggle = false
a = y
EOF

python3 - "${BIN}" "${PROFILE}" <<'PY'
import json
import os
import select
import subprocess
import sys
import time

bin_path, profile_path = sys.argv[1], sys.argv[2]

def assert_schema(obj):
    expected_keys = {"players", "player", "battery", "pressed", "outputs", "set", "axes", "rapid", "count"}
    assert set(obj.keys()) == expected_keys, f"Unexpected keys: {obj.keys()}"
    assert isinstance(obj["players"], int) and 0 <= obj["players"] <= 4
    assert isinstance(obj["player"], int) and 1 <= obj["player"] <= 4
    assert isinstance(obj["battery"], int) and (obj["battery"] == -1 or 0 <= obj["battery"] <= 100)
    assert isinstance(obj["pressed"], list) and all(isinstance(x, str) for x in obj["pressed"])
    assert isinstance(obj["outputs"], list) and all(isinstance(x, str) for x in obj["outputs"])
    assert isinstance(obj["set"], str)
    assert isinstance(obj["axes"], list) and len(obj["axes"]) == 6 and all(isinstance(x, int) for x in obj["axes"])
    assert isinstance(obj["rapid"], int) and obj["rapid"] >= 0
    assert isinstance(obj["count"], int) and obj["count"] >= 0

def read_line(proc, timeout=1.5):
    r, _, _ = select.select([proc.stdout], [], [], timeout)
    assert r, f"Timed out waiting for JSONL line from preview"
    line = proc.stdout.readline()
    assert line, "Unexpected EOF on preview stdout"
    assert profile_path not in line, f"User path leaked in JSON: {line}"
    assert "/tmp/" not in line, f"Temp path leaked in JSON: {line}"
    obj = json.loads(line)
    assert_schema(obj)
    return obj

def read_until(proc, pred, timeout=1.5):
    deadline = time.monotonic() + timeout
    last = None
    while time.monotonic() < deadline:
        rem = max(0.01, deadline - time.monotonic())
        obj = read_line(proc, timeout=rem)
        last = obj
        if pred(obj):
            return obj
    raise AssertionError(f"Condition not met within {timeout}s; last={last}")

# 1. Fast clean quit on immediate stdin EOF
t0 = time.monotonic()
res = subprocess.run(
    [bin_path, "preview", "--profile", profile_path],
    input="",
    capture_output=True,
    text=True,
    timeout=2.0,
)
dt = time.monotonic() - t0
assert res.returncode == 0, f"EOF exit failed: rc={res.returncode} stderr={res.stderr}"
assert dt < 0.8, f"EOF exit too slow: {dt:.3f}s"
lines = [l for l in res.stdout.splitlines() if l.strip()]
assert len(lines) >= 1, "Expected initial JSONL snapshot before EOF exit"
init_obj = json.loads(lines[0])
assert_schema(init_obj)
assert init_obj["set"] == "Base controls"
assert init_obj["player"] == 1
assert init_obj["battery"] == -1
assert profile_path not in res.stdout

# 2. Interactive nonblocking pipe test
proc = subprocess.Popen(
    [bin_path, "preview", "--profile", profile_path],
    stdin=subprocess.PIPE,
    stdout=subprocess.PIPE,
    stderr=subprocess.PIPE,
    text=True,
    bufsize=1,
)
try:
    # Startup snapshot
    s0 = read_line(proc, timeout=1.0)
    assert s0 == {
        "players": 0,
        "player": 1,
        "battery": -1,
        "pressed": [],
        "outputs": [],
        "set": "Base controls",
        "axes": [0, 0, 0, 0, 0, 0],
        "rapid": 0,
        "count": 0,
    }, f"Unexpected startup snapshot: {s0}"

    # Button down / up
    proc.stdin.write("down a\n")
    proc.stdin.flush()
    s = read_until(proc, lambda o: o["pressed"] == ["a"] and o["outputs"] == ["Xbox A"])

    proc.stdin.write("up a\n")
    proc.stdin.flush()
    read_until(proc, lambda o: o["pressed"] == [] and o["outputs"] == [])

    # Trigger down / up
    proc.stdin.write("down left-trigger\n")
    proc.stdin.flush()
    s = read_until(proc, lambda o: "left-trigger" in o["pressed"] and o["axes"][4] == 32767)
    assert "Xbox LT" in s["outputs"], f"Expected Xbox LT in {s}"

    proc.stdin.write("up left-trigger\n")
    proc.stdin.flush()
    read_until(proc, lambda o: o["axes"][4] == 0 and o["pressed"] == [])

    # Stick down / up
    proc.stdin.write("down left-stick\n")
    proc.stdin.flush()
    s = read_until(proc, lambda o: "left-stick" in o["pressed"] and o["axes"][0] == 32767)
    assert "Xbox Left Stick" in s["outputs"], f"Expected Xbox Left Stick in {s}"

    proc.stdin.write("up left-stick\n")
    proc.stdin.flush()
    read_until(proc, lambda o: o["axes"][0] == 0 and o["pressed"] == [])

    # Action set switching offline
    proc.stdin.write("down l5\ndown a\n")
    proc.stdin.flush()
    s = read_until(proc, lambda o: o["set"] == "shift" and "Xbox Y" in o["outputs"])
    assert "Xbox A" not in s["outputs"]

    proc.stdin.write("up l5\nup a\n")
    proc.stdin.flush()
    read_until(proc, lambda o: o["set"] == "Base controls" and o["outputs"] == [])

    # Rapid fire steady Hz and incrementing count
    proc.stdin.write("down r4\n")
    proc.stdin.flush()
    s_first = read_until(proc, lambda o: o["rapid"] == 12 and o["count"] >= 1)
    s_later = read_until(proc, lambda o: o["rapid"] == 12 and o["count"] >= s_first["count"] + 2, timeout=1.0)
    assert s_later["rapid"] == 12

    proc.stdin.write("up r4\n")
    proc.stdin.flush()
    read_until(proc, lambda o: o["rapid"] == 0 and o["count"] == 0 and o["outputs"] == [])

    # Player selection 1..4
    proc.stdin.write("player 3\n")
    proc.stdin.flush()
    read_until(proc, lambda o: o["player"] == 3)
    proc.stdin.write("player 1\n")
    proc.stdin.flush()
    read_until(proc, lambda o: o["player"] == 1)

    # Profile live reload
    with open(profile_path, "w", encoding="utf-8") as f:
        f.write("[general]\nname = reloaded\n[buttons]\nl4 = x\n")
    proc.stdin.write("reload\ndown l4\n")
    proc.stdin.flush()
    read_until(proc, lambda o: "l4" in o["pressed"] and "Xbox X" in o["outputs"])
    proc.stdin.write("up l4\n")
    proc.stdin.flush()
    read_until(proc, lambda o: o["pressed"] == [] and o["outputs"] == [])

    # Heartbeat at least once/sec when idle
    t_hb = time.monotonic()
    hb = read_line(proc, timeout=1.35)
    hb_dt = time.monotonic() - t_hb
    assert hb_dt <= 1.3, f"Heartbeat too slow: {hb_dt:.3f}s"

    # Explicit quit
    t_quit = time.monotonic()
    proc.stdin.write("quit\n")
    proc.stdin.flush()
    rc = proc.wait(timeout=1.0)
    assert rc == 0, f"Expected clean quit exit 0, got {rc}"
    assert (time.monotonic() - t_quit) < 0.5
finally:
    if proc.poll() is None:
        proc.kill()
        proc.wait()

print("PASS: all PadRelay Linux preview end-to-end tests succeeded.")
PY
