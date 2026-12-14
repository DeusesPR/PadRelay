package standalone

import (
	"context"
	"strings"
	"testing"
	"time"

	"padrelay.local/padrelay/sdl"
)

func TestCalibrationDialogLayoutFitAndUniqueIDs(t *testing.T) {
	d := calLayout()
	ids := map[uint16]bool{}
	for _, c := range d.controls {
		if c.id == 0 || ids[c.id] {
			t.Fatalf("duplicated or zero control id %d", c.id)
		}
		ids[c.id] = true
		if c.x+c.w > d.width || c.y+c.h > d.height+160 {
			// Combo dropdowns extend height past dialog bottom for their popup list.
			if c.class != 0x85 {
				t.Fatalf("control %d (%q) exceeds dialog bounds (%d,%d %dx%d in %dx%d)",
					c.id, c.title, c.x, c.y, c.w, c.h, d.width, d.height)
			}
		}
	}
	for _, size := range [][3]int32{{3840, 2080, 144}, {1920, 1020, 120}, {1366, 720, 96}, {1280, 670, 120}, {768, 1024, 192}, {5120, 2880, 240}} {
		area := editorRect{right: size[0], bottom: size[1]}
		w, h := d.fit(area, size[2], false)
		x, y := d.fit(area, size[2], true)
		if w > x || h > y || x > size[0] || y > size[1] || w < 1 || h < 1 {
			t.Errorf("%v fit %d,%d / %d,%d", size, w, h, x, y)
		}
	}
}

func TestSignalMeterDiagnosticsStats(t *testing.T) {
	prevMeter := editorMeter.Load()
	prevOut := liveOutput.Load()
	t.Cleanup(func() {
		editorMeter.Store(prevMeter)
		liveOutput.Store(prevOut)
		publishLive(0)
	})

	m := &signalMeter{product: 0x1304, threshold: 15, deviceName: "Steam Controller", hasGyro: true, gyroRateHz: 250}
	m.setBattery(batteryReading{state: sdl.PowerStateOnBattery, percent: 76})
	m.dbm.Store(-48)
	m.recordRSSI(-48, false)
	m.recordRSSI(-54, false)
	m.recordRSSI(-44, false)
	m.recordRSSI(0, true) // 1 timeout after samples arrived

	editorMeter.Store(m)
	liveOutput.Store(outputReady)
	publishSample(liveConnected, 0, 0)

	link := readLinkSnapshot()
	if !link.Connected || link.Product != 0x1304 || link.DBM != -48 || link.MinDBM != -54 || link.MaxDBM != -44 || link.RSSISamples != 3 || link.RSSIDrops != 1 {
		t.Fatalf("unexpected link snapshot: %+v", link)
	}
	if link.Battery.percent != 76 || !link.HasGyro || link.GyroRateHz != 250 {
		t.Fatalf("unexpected battery/gyro snapshot: %+v", link)
	}
	if !strings.Contains(link.signalSummary(), "-48 dBm") || !strings.Contains(link.signalSummary(), "-54 to -44 dBm") {
		t.Fatalf("unexpected signal summary: %q", link.signalSummary())
	}

	report := formatDiagnosticReport("Default profile", link, inputDiagSnapshot{RateHz: 250, AvgInterval: 4 * time.Millisecond, PeakInterval: 5 * time.Millisecond, GapThreshold: 25 * time.Millisecond}, deviceCalibration{}, newProfile(""))
	for _, want := range []string{"Wireless puck", "-48 dBm", "76%", "250 Hz", "Gyro sensor: present (250 Hz)"} {
		if !strings.Contains(report, want) {
			t.Errorf("report missing %q:\n%s", want, report)
		}
	}

	m.resetDiagStats()
	if m.rssiSamples.Load() != 0 || m.rssiDrops.Load() != 0 || m.minDBM.Load() != -48 || m.maxDBM.Load() != -48 {
		t.Fatalf("resetDiagStats did not clear counters: samples=%d drops=%d min=%d max=%d",
			m.rssiSamples.Load(), m.rssiDrops.Load(), m.minDBM.Load(), m.maxDBM.Load())
	}
}

func TestCalibrationDialogSyntheticFlowAndAccessibility(t *testing.T) {
	prevMeter := editorMeter.Load()
	prevOut := liveOutput.Load()
	t.Cleanup(func() {
		stopCalibrationSession()
		editorMeter.Store(prevMeter)
		liveOutput.Store(prevOut)
		publishLive(0)
	})

	// Seed synthetic connected controller with puck signal, battery, gyro, and input rate.
	m := &signalMeter{product: 0x1304, threshold: 20, deviceName: "Steam Controller", hasGyro: true, gyroRateHz: 250}
	m.setBattery(batteryReading{state: sdl.PowerStateOnBattery, percent: 82})
	m.dbm.Store(-52)
	m.recordRSSI(-52, false)
	editorMeter.Store(m)
	liveOutput.Store(outputReady)
	publishSample(liveConnected, 0, 0)

	startCalibrationSession(true)
	baseNS := uint64(500_000_000_000)
	now := time.Now()
	for i := range 30 {
		recordInputTimestamp(baseNS + uint64(i)*uint64(4*time.Millisecond))
	}
	recordInputTimestamp(baseNS + 30*uint64(4*time.Millisecond) + uint64(38*time.Millisecond)) // 1 gap

	p := newProfile("")
	f := &calibrationForm{
		draft:     p.clone(),
		nowFunc:   func() time.Time { return now },
		ticksFunc: func() uint64 { return baseNS + 30*uint64(4*time.Millisecond) + uint64(40*time.Millisecond) },
	}
	f.ctx = context.Background()
	hiddenDialog(t, f, calTemplate(), calDialogProc)
	if !f.timerActive {
		t.Fatal("calibration refresh timer did not start")
	}

	// 1. Sticks tab: measure synthetic drift and apply recommended calibration.
	f.handleCommand(calStickMeasure)
	for i := range 12 {
		jitter := int16((i%3 - 1) * 220)
		publishRawAxes([6]int16{2300 + jitter, -1400 - jitter, 100, -80, 0, 0})
		now = now.Add(150 * time.Millisecond)
		f.pollTelemetry(false)
	}
	if !f.hasStickRes || f.stickResults[0].Moved {
		t.Fatalf("stick measurement did not finish cleanly: has=%v res=%+v", f.hasStickRes, f.stickResults)
	}
	f.handleCommand(calStickApply)
	if f.cal.Sticks[0].isZero() || f.draft.axis(leftStick).Deadzone == 0 {
		t.Fatalf("apply recommended did not update left stick calibration: cal=%+v axis=%+v", f.cal.Sticks[0], f.draft.axis(leftStick))
	}
	stickText := windowText(f.style.control(calStickCanvas))
	if !strings.Contains(stickText, "Left stick") || !strings.Contains(stickText, "deadzone") {
		t.Fatalf("missing accessible stick canvas text: %q", stickText)
	}
	_ = dialogPixels(t, f.style) // verify offscreen render of Sticks tab

	// 2. Triggers tab: calibrate L2 range and verify accessible text + rendering.
	f.handleCommand(calTabTriggers)
	f.handleCommand(calTrigMeasure)
	publishRawAxes([6]int16{0, 0, 0, 0, 1500, 0})
	f.pollTelemetry(false)
	publishRawAxes([6]int16{0, 0, 0, 0, 29500, 0})
	f.pollTelemetry(false)
	f.handleCommand(calTrigMeasure) // finish
	if f.cal.Triggers[0].Min == 0 || f.cal.Triggers[0].Max >= 100 {
		t.Fatalf("trigger range calibration failed: %+v", f.cal.Triggers[0])
	}
	trigText := windowText(f.style.control(calTriggerCanvas))
	if !strings.Contains(trigText, "Left trigger") || !strings.Contains(trigText, "range") {
		t.Fatalf("missing accessible trigger canvas text: %q", trigText)
	}
	_ = dialogPixels(t, f.style) // verify offscreen render of Triggers tab

	// 3. Gyro tab: calibrate stationary bias and select Fast preset.
	f.handleCommand(calTabGyro)
	f.handleCommand(calGyroMeasure)
	for i := range 25 {
		publishLiveGyro(0.05, -0.07, 0.01, baseNS+uint64(i)*uint64(4*time.Millisecond))
	}
	now = now.Add(1600 * time.Millisecond)
	f.pollTelemetry(false)
	if f.cal.Gyro.isZero() {
		t.Fatalf("gyro bias calibration did not store bias: %+v res=%+v", f.cal.Gyro, f.gyroResult)
	}
	f.handleCommand(calGyroPreset2) // Fast (165%)
	if got := matchingGyroPreset(f.draft.axis(gyro)); got != 2 {
		t.Fatalf("expected Fast preset (2), got %d (%+v)", got, f.draft.axis(gyro))
	}
	gyroText := windowText(f.style.control(calGyroCanvas))
	if !strings.Contains(gyroText, "Gyroscope") || !strings.Contains(gyroText, "165%") {
		t.Fatalf("missing accessible gyro canvas text: %q", gyroText)
	}
	_ = dialogPixels(t, f.style) // verify offscreen render of Gyro tab

	// 4. Diagnostics tab: verify real battery, signal, rate, gaps & reset.
	f.handleCommand(calTabDiag)
	f.pollTelemetry(true)
	diagText := windowText(f.style.control(calDiagCanvas))
	for _, want := range []string{"Wireless puck", "-52 dBm", "82%", "gaps 1"} {
		if !strings.Contains(diagText, want) {
			t.Errorf("diagnostics accessible text missing %q: %q", want, diagText)
		}
	}
	_ = dialogPixels(t, f.style) // verify offscreen render of Diagnostics tab

	f.handleCommand(calDiagReset)
	if f.diag.TotalGaps != 0 || f.diag.TotalReports != 0 {
		t.Fatalf("reset counters did not clear diagnostics: %+v", f.diag)
	}

	// 5. Verify applying calibration draft back to an editor updates profile & calibration.
	ed := hiddenEditor(t, profileSet{Default: newProfile("")})
	ed.applyCalibrationDraft(f.draft, f.cal)
	if ed.profiles.Default.axis(leftStick).Deadzone != f.draft.axis(leftStick).Deadzone {
		t.Fatal("editor did not receive updated left stick deadzone")
	}
	if ed.profiles.Default.axis(gyro).Sensitivity != 165 {
		t.Fatal("editor did not receive updated gyro preset")
	}
	if ed.profiles.Calibration[ed.calibrationSlot()] != f.cal {
		t.Fatalf("editor profile calibration slot %d was not updated: got %+v, want %+v",
			ed.calibrationSlot(), ed.profiles.Calibration[ed.calibrationSlot()], f.cal)
	}
	// Verify per-slot isolation for multi-controller setups.
	ed.players = &playerList{selected: 1, count: 2}
	slot1Cal := deviceCalibration{Gyro: gyroBias{X: 0.03, Y: -0.02}}
	ed.applyCalibrationDraft(f.draft, slot1Cal)
	if ed.profiles.Calibration[1] != slot1Cal || ed.profiles.Calibration[0] != f.cal {
		t.Fatal("calibration leaked across player slots")
	}
}

func TestCalibrationPreview(t *testing.T) {
	dir := previewDirectory(t)
	f := &calibrationForm{draft: newProfile("")}
	f.ctx = t.Context()
	hiddenDialog(t, f, calTemplate(), calDialogProc)
	for i, key := range []int{calTabSticks, calTabTriggers, calTabGyro, calTabDiag} {
		f.handleCommand(key)
		captureDialog(t, dir, []string{"calibration", "travel", "bias", "connection"}[i], f.style)
	}
}
