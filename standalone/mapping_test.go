package standalone

import (
	"math"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/sdl"
)

func TestHeldStickDirectionsDoNotRepeatOnSetChange(t *testing.T) {
	p := newProfile("")
	dpad := axisOptions{Target: targetDPad, Sensitivity: 100, Curve: curveLinear}
	p.Axes["left-stick"], p.Axes["right-stick"] = dpad, dpad
	p.Bindings["ls-right"] = binding{Output: "x", Mode: modeStart}
	p.Bindings["ls-up"] = binding{Output: "a", Mode: modeHeld}
	p.Bindings["rs-left"] = binding{Output: "y", Mode: modeStart}
	p.Sets = []actionSet{{Name: "Alternate", Hold: "r5", Bindings: map[string]binding{
		"ls-up": {Output: "b", Mode: modeHeld},
	}}}
	e, now := newEngine(p), time.Now()
	check := func(buttons uint32, delay time.Duration) {
		t.Helper()
		got, next := e.output(now)
		var deadline time.Time
		if delay > 0 {
			deadline = now.Add(delay)
		}
		if got.pad.Buttons != buttons || !next.Equal(deadline) {
			t.Fatalf("set %d got buttons %#x, deadline %v, want %#x, %v", e.activeSet, got.pad.Buttons, next, buttons, deadline)
		}
	}
	const pulse = xbox360.ButtonX | xbox360.ButtonY
	e.setAxis(sdl.GamepadAxisLeftX, 32767, now)
	e.setAxis(sdl.GamepadAxisLeftY, -32768, now)
	e.setAxis(sdl.GamepadAxisRightX, -32768, now)
	check(pulse|xbox360.ButtonA, 40*time.Millisecond)
	now = now.Add(50 * time.Millisecond)
	check(xbox360.ButtonA, 0)
	e.setButton(sourceIndex["r5"], true, now)
	check(xbox360.ButtonB, 0)
	e.setButton(sourceIndex["r5"], false, now)
	check(xbox360.ButtonA, 0)
	e.setAxis(sdl.GamepadAxisLeftX, 0, now)
	e.setAxis(sdl.GamepadAxisRightX, 0, now)
	check(xbox360.ButtonA, 0)
	e.setAxis(sdl.GamepadAxisLeftX, 32767, now)
	e.setAxis(sdl.GamepadAxisRightX, -32768, now)
	check(pulse|xbox360.ButtonA, 40*time.Millisecond)
}

func TestNewStickDirectionsStillActivateOnSetChange(t *testing.T) {
	p := newProfile("")
	dpad := axisOptions{Target: targetDPad, Sensitivity: 100, Curve: curveLinear}
	p.Axes["left-stick"] = dpad
	p.Bindings["ls-right"] = binding{Output: "b", Mode: modeRelease}
	p.Bindings["ls-left"] = binding{Output: "x", Mode: modeStart}
	p.Bindings["rs-right"] = binding{Output: "y", Mode: modeStart}
	inverted := dpad
	inverted.InvertX = true
	p.Sets = []actionSet{{Name: "Alternate", Hold: "r5", Axes: map[string]axisOptions{
		"left-stick": inverted, "right-stick": dpad,
	}}}
	e, now := newEngine(p), time.Now()
	e.setAxis(sdl.GamepadAxisLeftX, 32767, now)
	e.setAxis(sdl.GamepadAxisRightX, 32767, now)
	if out, _ := e.output(now); out.pad.Buttons != 0 || out.pad.RX != 32767 {
		t.Fatalf("unexpected starting state %+v", out.pad)
	}
	// The new directions should fire, without a release from the old layout.
	e.setButton(sourceIndex["r5"], true, now)
	out, next := e.output(now)
	if out.pad.Buttons != xbox360.ButtonX|xbox360.ButtonY || next.Sub(now) != 40*time.Millisecond {
		t.Fatalf("unexpected new directions %+v, deadline %v", out.pad, next)
	}
}

func TestRapidToggleAndDuplicateBindings(t *testing.T) {
	p := newProfile("")
	p.Bindings["r4"] = binding{Output: "a", Mode: modeRapidToggle, Rate: 10}
	e := newEngine(p)
	start := time.Now()
	turbo, regular := sourceIndex["r4"], sourceIndex["a"]

	assertA := func(elapsed time.Duration, pressed bool, next time.Duration) {
		t.Helper()
		state, deadline := e.output(start.Add(elapsed))
		if actual := state.pad.Buttons&xbox360.ButtonA != 0; actual != pressed {
			t.Fatalf("Xbox A at %s = %v, want %v", elapsed, actual, pressed)
		}
		if next == 0 && !deadline.IsZero() || next != 0 && !deadline.Equal(start.Add(next)) {
			t.Fatalf("next pulse at %s = %v, want %s after start", elapsed, deadline, next)
		}
	}

	e.setButton(turbo, true, start)
	e.setButton(turbo, false, start.Add(time.Millisecond))
	assertA(0, true, 50*time.Millisecond)
	assertA(50*time.Millisecond, false, 100*time.Millisecond)
	e.setButton(regular, true, start.Add(60*time.Millisecond))
	assertA(60*time.Millisecond, true, 100*time.Millisecond)
	e.setButton(regular, false, start.Add(70*time.Millisecond))
	assertA(70*time.Millisecond, false, 100*time.Millisecond)
	assertA(100*time.Millisecond, true, 150*time.Millisecond)
	e.setButton(turbo, true, start.Add(120*time.Millisecond))
	assertA(120*time.Millisecond, false, 0)
}

func TestRapidHeldStopsOnRelease(t *testing.T) {
	p := newProfile("")
	p.Bindings["a"] = binding{Output: "key-32", Mode: modeRapidHeld, Rate: 10}
	e := newEngine(p)
	now := time.Now()

	e.setButton(sourceIndex["a"], true, now)
	state, deadline := e.output(now)
	if state.keys[0] != 1<<32 || deadline.Sub(now) != 50*time.Millisecond {
		t.Fatalf("keyboard output or pulse deadline is wrong: keys %v, deadline %v", state.keys, deadline)
	}
	e.setButton(sourceIndex["a"], false, now.Add(30*time.Millisecond))
	state, deadline = e.output(now.Add(30 * time.Millisecond))
	if state != (report{}) || !deadline.IsZero() {
		t.Fatalf("release should clear the output and its timer: %+v %v", state, deadline)
	}
}

func TestAnalogRemapsAndTrackpadRelease(t *testing.T) {
	p := newProfile("")
	p.Axes["left-stick"] = axisOptions{Target: targetRightStick, Sensitivity: 100, Curve: curveLinear, InvertX: true}
	p.Axes["left-pad"] = axisOptions{Target: targetDPad, Deadzone: 18, Sensitivity: 100, Curve: curveLinear}
	p.Bindings["lt"] = binding{Output: "b", Mode: modeHeld, Rate: defaultRate}
	e := newEngine(p)
	now := time.Now()

	e.setAxis(sdl.GamepadAxisLeftX, math.MaxInt16, now)
	e.setAxis(sdl.GamepadAxisLeftTrigger, math.MaxInt16, now)
	e.setPad(0, true, vector{0.8, -0.9}, now)
	state, _ := e.output(now)
	want := uint32(xbox360.ButtonDPadUp | xbox360.ButtonDPadRight | xbox360.ButtonB)
	if state.pad.Buttons != want || state.pad.LT != 255 || state.pad.LX != 0 || state.pad.RX != math.MinInt16 {
		t.Fatalf("unexpected remapped state: %+v", state.pad)
	}
	e.setPad(0, false, vector{}, now)
	e.setAxis(sdl.GamepadAxisLeftTrigger, 0, now)
	state, _ = e.output(now)
	if state.pad.Buttons != 0 || state.pad.LT != 0 {
		t.Fatalf("input remains pressed after release: %+v", state.pad)
	}
}

func TestGyroFollowsModifierPressNotTapPulse(t *testing.T) {
	p := newProfile("")
	p.Axes["gyro"] = axisOptions{Target: targetRightStick, Sensitivity: 100, Curve: curveLinear, Activation: "a"}
	p.Sets = []actionSet{{Name: "Aim", Hold: "a", HoldMS: 250}}
	e := newEngine(p)
	now := time.Now()
	e.setButton(sourceIndex["a"], true, now)
	e.setGyro(vector{x: 3.5}, 1, now)
	if r, _ := e.output(now); r.pad.RX != math.MaxInt16 || r.pad.Buttons != 0 {
		t.Errorf("holding the shortcut should enable gyro immediately: %+v", r.pad)
	}
	now = now.Add(20 * time.Millisecond)
	e.setButton(sourceIndex["a"], false, now)
	e.setGyro(vector{x: 3.5}, 2, now)
	if r, _ := e.output(now); r.pad.RX != 0 || r.pad.Buttons != xbox360.ButtonA {
		t.Errorf("a short release should pulse A without gyro: %+v", r.pad)
	}
}

func TestDraftGyroFollowsTriggerWithAndWithoutShortcut(t *testing.T) {
	for _, shortcut := range []bool{false, true} {
		p := newProfile("")
		p.Axes["gyro"] = axisOptions{Target: targetRightStick, Sensitivity: 100, Curve: curveLinear, Activation: "lt"}
		wantSet := "Base"
		if shortcut {
			p.Sets = []actionSet{{Name: "Aim", Hold: "lt", Latch: true}}
			wantSet = "Aim"
		}
		d := startTestFixture(t, p)
		s := previewSession()
		now := time.Now()
		// Enter Test with the trigger already down, then move the controller.
		s.live.setAxis(sdl.GamepadAxisLeftTrigger, math.MaxInt16)
		s.previewDraft(now)
		s.handleEvent(&sdl.GamepadSensorEvent{Which: 9, Sensor: int32(sdl.SensorTypeGyroscope), Data1: -3.5, SensorTimestamp: 1})
		s.previewDraft(now)
		if sample := d.sampleAt(now); sample.set != wantSet || !strings.Contains(sample.input, "Gyro") || s.test.trace.output.pad.RX != math.MaxInt16 {
			t.Errorf("trigger held in %s: %+v", wantSet, sample)
		}
		s.handleEvent(&sdl.GamepadAxisEvent{Which: 9, Axis: uint8(sdl.GamepadAxisLeftTrigger)})
		s.previewDraft(now)
		if sample := d.sampleAt(now); sample.set != wantSet || s.test.gyroActive() {
			t.Errorf("release should stop gyro without changing the latched set: %+v", sample)
		}
		d.stop()
	}
}

func TestSaveProfilesAndSelectGameByFullPath(t *testing.T) {
	dir := t.TempDir()
	game := filepath.Join(dir, "game.exe")
	path := filepath.Join(dir, profilesFile)
	p := profileSet{Default: newProfile(""), Games: []profile{newProfile(game)}}
	p.Games[0].Bindings["r4"] = binding{Output: "mouse-left", Mode: modeToggle}
	if err := p.save(path); err != nil {
		t.Fatal(err)
	}

	loaded, err := loadProfiles(path)
	if err != nil {
		t.Fatal(err)
	}
	index := loaded.profileIndex(strings.ToUpper(game))
	if index != 1 || loaded.at(index).binding(sourceIndex["r4"]).Output != "mouse-left" {
		t.Fatalf("game-specific binding failed after save: profile %d", index)
	}
	if index := loaded.profileIndex(filepath.Join(dir, "other", "game.exe")); index != 0 {
		t.Fatalf("a different game with the same name selected profile %d", index)
	}

	loaded.Games = nil
	if err := loaded.save(path); err != nil {
		t.Fatalf("replace existing profiles: %v", err)
	}
	loaded, err = loadProfiles(path)
	if err != nil || loaded.profileIndex(game) != 0 {
		t.Fatalf("saved change did not persist: %+v, %v", loaded, err)
	}
}
