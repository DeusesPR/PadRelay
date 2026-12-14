#!/usr/bin/env bash
# End-to-end CLI and simulated mapping verification for the compiled padrelay binary.
set -euo pipefail

BIN="${1:?Usage: run_sim_tests.sh /path/to/padrelay}"
TMP_DIR="$(mktemp -d)"
trap 'rm -rf "${TMP_DIR}"' EXIT

PROFILE="${TMP_DIR}/test-profile.conf"

echo "[sim-test] checking version and help output"
"${BIN}" version | grep -F "PadRelay" >/dev/null
"${BIN}" help | grep -F "padrelay configure" >/dev/null

echo "[sim-test] resetting and remapping profile via CLI"
"${BIN}" reset --profile "${PROFILE}"
"${BIN}" map l4 a --profile "${PROFILE}"
"${BIN}" map r4 b --mode rapid --rate 10 --profile "${PROFILE}"
"${BIN}" map l5 lb --mode toggle --profile "${PROFILE}"
"${BIN}" map r5 rt --profile "${PROFILE}"
"${BIN}" axis left-stick --deadzone 15 --curve precision --profile "${PROFILE}"
"${BIN}" axis left-pad --target d-pad --profile "${PROFILE}"
"${BIN}" axis gyro --target right-stick --activation lt --sensitivity 100 --profile "${PROFILE}"
"${BIN}" rumble 80 --profile "${PROFILE}"
"${BIN}" show --profile "${PROFILE}" | grep -F "rumble_scale = 80" >/dev/null

echo "[sim-test] running built-in offline simulation"
"${BIN}" simulate --profile "${PROFILE}" | grep -F "press l4 -> buttons=[A]" >/dev/null

echo "[sim-test] running scripted deterministic mapping verification"
"${BIN}" simulate --profile "${PROFILE}" --script - <<'EOF'
# 1. Rear paddle L4 -> Xbox A
press l4
expect_btn a 1
release l4
expect_btn a 0

# 2. Rear paddle R4 -> Rapid Xbox B at 10 Hz (50ms half-period)
press r4
expect_btn b 1
advance 50
expect_btn b 0
advance 50
expect_btn b 1
release r4
expect_btn b 0

# 3. Rear paddle L5 -> Toggle Xbox LB
press l5
expect_btn lb 1
release l5
expect_btn lb 1
press l5
expect_btn lb 0
release l5
expect_btn lb 0

# 4. Rear paddle R5 -> Full Xbox RT
press r5
expect_btn rt 1
expect_axis rt 255 255
release r5
expect_axis rt 0 0

# 5. Left stick deadzone (15%): small deflection ignored, full deflection passes
axis lx 3000
expect_axis lx 0 0
axis lx 32767
expect_axis lx 32700 32767
axis lx 0
expect_axis lx 0 0

# 6. Left trackpad D-pad mode
pad left down 0.1 0.5
expect_axis hat_x -1 -1
pad left up
expect_axis hat_x 0 0

# 7. Gyro-to-right-stick gated by LT
gyro 0.0 -1.75 0.0
axis lt 0
expect_axis rx 0 0
axis lt 32767
expect_axis rx 14000 18000
axis lt 0
gyro 0.0 0.0 0.0
expect_axis rx 0 0
EOF

echo "PASS: all CLI and simulated mapping tests succeeded."
