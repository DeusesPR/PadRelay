package standalone

import (
	"math"
	"testing"
	"time"

	"padrelay.local/padrelay/sdl"
)

func TestCalibrationValidation(t *testing.T) {
	var zero deviceCalibration
	if !zero.isZero() || zero.validate() != nil {
		t.Fatal("zero calibration should be valid and identity")
	}
	valid := deviceCalibration{
		Sticks:   [2]stickOffset{{X: 0.08, Y: -0.04}, {X: -0.02, Y: 0.03}},
		Triggers: [2]triggerCal{{Min: 4, Max: 92}, {Min: 0, Max: 100}},
		Gyro:     gyroBias{X: 0.12, Y: -0.08, Z: 0.03},
	}
	if valid.isZero() || valid.validate() != nil {
		t.Fatalf("expected valid calibration, got %v", valid.validate())
	}

	invalid := []deviceCalibration{
		{Sticks: [2]stickOffset{{X: 0.5}}},
		{Sticks: [2]stickOffset{{Y: math.NaN()}}},
		{Sticks: [2]stickOffset{{}, {X: math.Inf(1)}}},
		{Triggers: [2]triggerCal{{Min: -1, Max: 100}}},
		{Triggers: [2]triggerCal{{Min: 60, Max: 100}}},
		{Triggers: [2]triggerCal{{Min: 10, Max: 10}}},
		{Triggers: [2]triggerCal{{Min: 0, Max: 15}}},
		{Triggers: [2]triggerCal{{Min: 0, Max: 105}}},
		{Gyro: gyroBias{X: 3.0}},
		{Gyro: gyroBias{Y: math.NaN()}},
		{Gyro: gyroBias{Z: math.Inf(-1)}},
	}
	for i, c := range invalid {
		if c.validate() == nil {
			t.Errorf("case %d accepted invalid calibration %+v", i, c)
		}
	}
}

func TestStickDriftSamplingAndEngineCompensation(t *testing.T) {
	now := time.Now()
	var sampler stickDriftSampler
	sampler.start(now, 1000*time.Millisecond)

	// Left stick rests near (+0.08, -0.05) with +/-0.01 jitter.
	// Right stick rests centered with tiny noise.
	offsets := [][2]int16{{2620, -1640}, {2880, -1420}, {2400, -1820}, {2700, -1580}, {2550, -1720}}
	for i := range 25 {
		o := offsets[i%len(offsets)]
		sampler.add([4]int16{o[0], o[1], int16((i%3 - 1) * 80), int16(((i+1)%3 - 1) * 60)})
	}
	if sampler.done(now.Add(500 * time.Millisecond)) {
		t.Fatal("finished early")
	}
	if !sampler.done(now.Add(1000 * time.Millisecond)) {
		t.Fatal("should be done at window end")
	}
	res := sampler.finish()
	if res[0].Moved || res[1].Moved {
		t.Fatalf("rest samples flagged as moved: %+v", res)
	}
	if math.Abs(res[0].Center.X-0.08) > 0.01 || math.Abs(res[0].Center.Y+0.05) > 0.01 {
		t.Fatalf("unexpected left center %+v", res[0].Center)
	}
	if res[0].RecommendedDeadzone < 3 || res[0].RecommendedDeadzone > 8 {
		t.Fatalf("unexpected left recommended deadzone %d%% (jitter %.3f)", res[0].RecommendedDeadzone, res[0].PeakJitter)
	}
	if res[0].DeadzoneWithoutBias <= res[0].RecommendedDeadzone {
		t.Fatalf("expected raw deadzone (%d%%) > center-compensated deadzone (%d%%)", res[0].DeadzoneWithoutBias, res[0].RecommendedDeadzone)
	}
	if !res[1].Center.isZero() || res[1].RecommendedDeadzone != 0 {
		t.Fatalf("centered right stick should need no offset/deadzone: %+v", res[1])
	}

	// Verify motion rejection if stick is held far off center during measurement.
	sampler.start(now, 500*time.Millisecond)
	for range 10 {
		sampler.add([4]int16{22000, 0, 0, 0})
	}
	movedRes := sampler.finish()
	if !movedRes[0].Moved || movedRes[1].Moved {
		t.Fatalf("expected left moved=true, right moved=false, got %+v", movedRes)
	}

	// Apply center offset and recommended deadzone to engine and verify drift disappears
	// while full physical extremes still reach full +/-32767/-32768 output.
	p := newProfile("")
	ls := p.axis(leftStick)
	ls.Deadzone = res[0].RecommendedDeadzone
	p.Axes["left-stick"] = ls

	cal := deviceCalibration{Sticks: [2]stickOffset{res[0].Center, {}}}
	e := newEngineWithCalibration(p, cal)

	// Resting drifting sample -> output must be cleanly centered (0, 0).
	e.setAxis(sdl.GamepadAxisLeftX, 2650, now)
	e.setAxis(sdl.GamepadAxisLeftY, -1620, now)
	out, _ := e.output(now)
	if out.pad.LX != 0 || out.pad.LY != 0 {
		t.Fatalf("resting drift leaked through calibration: LX=%d LY=%d", out.pad.LX, out.pad.LY)
	}

	// Full positive & negative physical throw -> full Xbox stick saturation.
	e.setAxis(sdl.GamepadAxisLeftX, math.MaxInt16, now)
	e.setAxis(sdl.GamepadAxisLeftY, math.MinInt16, now)
	out, _ = e.output(now)
	if out.pad.LX != math.MaxInt16 || out.pad.LY != math.MaxInt16 {
		t.Fatalf("full throw failed to saturate: LX=%d LY=%d", out.pad.LX, out.pad.LY)
	}
	e.setAxis(sdl.GamepadAxisLeftX, math.MinInt16, now)
	e.setAxis(sdl.GamepadAxisLeftY, math.MaxInt16, now)
	out, _ = e.output(now)
	if out.pad.LX != math.MinInt16 || out.pad.LY != math.MinInt16 {
		t.Fatalf("negative throw failed to saturate: LX=%d LY=%d", out.pad.LX, out.pad.LY)
	}
}

func TestTriggerCalibrationAndEngineMapping(t *testing.T) {
	now := time.Now()
	var tc triggerCalibrator
	tc.start(now)
	// L2 rests at ~5% (1640) and maxes at ~89% (29160). R2 untouched.
	for range 5 {
		tc.add([2]int16{1640, 0}, now)
	}
	for _, v := range []int16{12000, 22000, 29160, 25000, 1640} {
		tc.add([2]int16{v, 0}, now)
	}
	res := tc.finish()
	if !res[0].Calibrated || res[1].Calibrated {
		t.Fatalf("expected only L2 calibrated, got %+v", res)
	}
	if res[0].Cal.Min != 6 || res[0].Cal.Max != 88 {
		t.Fatalf("unexpected L2 calibration %+v", res[0].Cal)
	}

	p := newProfile("")
	p.Bindings["lt-soft"] = binding{Output: "a", Mode: modeHeld}
	p.Bindings["lt"] = binding{Output: "b", Mode: modeHeld}
	cal := deviceCalibration{Triggers: [2]triggerCal{res[0].Cal, {}}}
	e := newEngineWithCalibration(p, cal)

	// Resting noise at 5% must map to 0 and not trigger soft pull.
	e.setAxis(sdl.GamepadAxisLeftTrigger, 1640, now)
	out, _ := e.output(now)
	if out.pad.LT != 0 || out.pad.Buttons != 0 {
		t.Fatalf("resting trigger noise leaked: %+v", out.pad)
	}

	// Full worn squeeze at 89% must saturate to LT=255 and trigger full pull (B).
	e.setAxis(sdl.GamepadAxisLeftTrigger, 29160, now)
	out, _ = e.output(now)
	if out.pad.LT != 255 || out.pad.Buttons == 0 {
		t.Fatalf("calibrated full squeeze did not saturate: %+v", out.pad)
	}
}

func TestGyroBiasCalibrationAndPresets(t *testing.T) {
	now := time.Now()
	var gc gyroCalibrator
	gc.start(now, 1000*time.Millisecond, 0)

	// Constant resting bias: Data0=+0.06, Data1=-0.09, Data2=+0.02 rad/s
	// with tiny +/-0.005 rad/s sensor noise.
	for i := range 30 {
		jitter := float32((i%3 - 1)) * 0.004
		gc.addSample(0.06+jitter, -0.09-jitter, 0.02+jitter)
	}
	res := gc.finish()
	if res.Moved || res.Insufficient {
		t.Fatalf("unexpected gyro calibration failure: %+v", res)
	}
	if math.Abs(res.Bias.X-0.09) > 0.002 || math.Abs(res.Bias.Y+0.06) > 0.002 || math.Abs(res.Bias.Z-0.02) > 0.002 {
		t.Fatalf("unexpected gyro bias: %+v", res.Bias)
	}
	if res.RecommendedDeadzone < 2 || res.RecommendedDeadzone > 6 {
		t.Fatalf("unexpected recommended gyro deadzone: %d", res.RecommendedDeadzone)
	}

	// Verify motion rejection.
	gc.start(now, 1000*time.Millisecond, 0)
	for i := range 20 {
		gc.addSample(float32(i)*0.05, 0, 0)
	}
	if moved := gc.finish(); !moved.Moved {
		t.Fatalf("expected motion rejection, got %+v", moved)
	}

	// Verify insufficient sample rejection.
	gc.start(now, 1000*time.Millisecond, 0)
	gc.addSample(0, 0, 0)
	if ins := gc.finish(); !ins.Insufficient {
		t.Fatalf("expected insufficient rejection, got %+v", ins)
	}

	// Verify engine subtracts gyro bias in setGyro.
	p := newProfile("")
	p.Axes["gyro"] = applyGyroPreset(axisOptions{Target: targetMouse}, 1)
	e := newEngineWithCalibration(p, deviceCalibration{Gyro: res.Bias})
	var ts uint64 = 1_000_000
	for range 10 {
		ts += uint64(4 * time.Millisecond)
		// Feed the exact resting biased rate (-Data1 = +0.09, -Data0 = -0.06).
		e.setGyro(vector{x: 0.09, y: -0.06}, ts, now)
	}
	if dx, dy := e.takeMotion(); dx != 0 || dy != 0 {
		t.Fatalf("resting gyro bias caused cursor drift: dx=%d dy=%d", dx, dy)
	}
	// Real motion above bias should move cursor.
	ts += uint64(4 * time.Millisecond)
	e.setGyro(vector{x: 1.59, y: -0.06}, ts, now)
	ts += uint64(4 * time.Millisecond)
	e.setGyro(vector{x: 1.59, y: -0.06}, ts, now)
	if dx, _ := e.takeMotion(); dx <= 0 {
		t.Fatalf("real gyro rotation did not produce cursor motion: dx=%d", dx)
	}

	// Verify all presets validate and round-trip.
	for i := range gyroPresets {
		ax := applyGyroPreset(p.axis(gyro), i)
		p.Axes["gyro"] = ax
		if err := p.validate(); err != nil {
			t.Fatalf("preset %d failed profile validation: %v", i, err)
		}
		if got := matchingGyroPreset(ax); got != i {
			t.Fatalf("preset %d matched %d", i, got)
		}
	}
}

func TestInputDiagTrackerRateGapsAndDedup(t *testing.T) {
	var tr inputDiagTracker
	const ms = uint64(time.Millisecond)
	ts := uint64(10_000) * ms

	// Steady 250 Hz (4 ms interval) with duplicate timestamps per HID report.
	for range 50 {
		ts += 4 * ms
		tr.add(ts)
		tr.add(ts) // duplicate axis in same report must be ignored
	}
	snap := tr.snapshot(ts + 2*ms)
	if snap.TotalReports != 50 || snap.TotalGaps != 0 || !snap.Streaming {
		t.Fatalf("steady 250Hz snap = %+v", snap)
	}
	if snap.RateHz < 240 || snap.RateHz > 260 {
		t.Fatalf("expected ~250 Hz, got %.1f Hz", snap.RateHz)
	}
	if snap.AvgInterval != 4*time.Millisecond {
		t.Fatalf("expected 4ms avg interval, got %v", snap.AvgInterval)
	}

	// Inject two 35ms stalls during active streaming.
	ts += 35 * ms
	tr.add(ts)
	ts += 4 * ms
	tr.add(ts)
	ts += 42 * ms
	tr.add(ts)
	snap = tr.snapshot(ts + ms)
	if snap.TotalGaps != 2 || snap.MaxGap != 42*time.Millisecond || snap.WindowGaps != 2 {
		t.Fatalf("expected 2 gaps (max 42ms), got %+v", snap)
	}

	// Idle pause (> 500 ms) must NOT count as a dropped packet/gap.
	ts += 1200 * ms
	tr.add(ts)
	snap = tr.snapshot(ts + 600*ms)
	if snap.TotalGaps != 2 || !snap.Idle || snap.Streaming {
		t.Fatalf("idle pause miscounted as gap or streaming: %+v", snap)
	}

	// 60 Hz Bluetooth stream (~16.7ms nominal with 22ms jitter) must not false-alarm,
	// while a real 70ms drop must register.
	tr.reset()
	ts = 100_000 * ms
	for i := range 30 {
		step := uint64(17) * ms
		if i%5 == 0 {
			step = 22 * ms
		}
		ts += step
		tr.add(ts)
	}
	btSnap := tr.snapshot(ts + 5*ms)
	if btSnap.TotalGaps != 0 {
		t.Fatalf("normal Bluetooth jitter triggered false gap: %+v", btSnap)
	}
	ts += 70 * ms
	tr.add(ts)
	btSnap = tr.snapshot(ts + 5*ms)
	if btSnap.TotalGaps != 1 || btSnap.MaxGap != 70*time.Millisecond {
		t.Fatalf("70ms Bluetooth stall missed: %+v", btSnap)
	}
}

func TestLiveRawTelemetryAndReportDedup(t *testing.T) {
	t.Cleanup(func() {
		stopCalibrationSession()
		publishLive(0)
	})
	startCalibrationSession(true)

	// Sub-threshold stick drift (600 < 1200) must still publish raw axes
	// without disturbing liveSticks (which stays 0 to avoid photo repaints).
	var l liveState
	l.setAxis(sdl.GamepadAxisLeftX, 600)
	l.setAxis(sdl.GamepadAxisLeftY, -450)
	l.setAxis(sdl.GamepadAxisRightTrigger, 16384)
	l.publish()

	if liveSticks.Load() != 0 {
		t.Fatalf("sub-threshold drift unexpectedly changed liveSticks: %x", liveSticks.Load())
	}
	rawS := readRawSticks()
	rawT := readRawTriggers()
	if rawS[0] != 600 || rawS[1] != -450 || rawT[1] != 16384 {
		t.Fatalf("raw telemetry mismatch: sticks=%v triggers=%v", rawS, rawT)
	}

	// Multiple events from one hardware report share a timestamp.
	resetInputDiagnostics()
	base := uint64(50_000_000_000)
	recordInputTimestamp(base)
	recordInputTimestamp(base)
	recordInputTimestamp(base + 4_000_000)
	snap := readInputDiagnostics(base + 5_000_000)
	if snap.TotalReports != 2 {
		t.Fatalf("tracker double-counted hardware events: total=%d", snap.TotalReports)
	}

	publishLive(0)
	if readRawSticks() != ([4]int16{}) || readRawTriggers() != ([2]int16{}) {
		t.Fatal("disconnect did not clear raw telemetry")
	}
}

func BenchmarkCalibrationHotPath(b *testing.B) {
	b.Run("RecordTimestampInactive", func(b *testing.B) {
		calibrationActive.Store(false)
		b.ReportAllocs()
		var ts uint64 = 1_000_000
		for b.Loop() {
			ts += 4_000_000
			recordInputTimestamp(ts)
		}
	})
	b.Run("PublishGyroInactive", func(b *testing.B) {
		calibrationActive.Store(false)
		b.ReportAllocs()
		var ts uint64 = 1_000_000
		for b.Loop() {
			ts += 4_000_000
			publishLiveGyro(0.05, -0.02, 0.01, ts)
		}
	})
	b.Run("CalibratedSticksAndGyro", func(b *testing.B) {
		p := newProfile("")
		p.Axes["gyro"] = axisOptions{Target: targetMouse, Sensitivity: 100, Curve: curveLinear, Deadzone: 4}
		cal := deviceCalibration{
			Sticks:   [2]stickOffset{{X: 0.04, Y: -0.03}, {X: -0.02, Y: 0.01}},
			Triggers: [2]triggerCal{{Min: 3, Max: 95}, {Min: 2, Max: 96}},
			Gyro:     gyroBias{X: 0.05, Y: -0.04},
		}
		e := newEngineWithCalibration(p, cal)
		now := time.Now()
		var stamp uint64
		b.ReportAllocs()
		for b.Loop() {
			now = now.Add(time.Millisecond)
			stamp += uint64(time.Millisecond)
			e.setAxis(sdl.GamepadAxisLeftX, 12000, now)
			e.setAxis(sdl.GamepadAxisRightTrigger, 18000, now)
			e.setGyro(vector{x: 0.5, y: -0.3}, stamp, now)
			e.output(now)
		}
	})
}
