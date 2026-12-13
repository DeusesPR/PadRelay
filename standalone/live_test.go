package standalone

import (
	"testing"
	"time"

	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/sdl"
)

func TestLivePreviewDoesNotTriggerOutput(t *testing.T) {
	if len(sources) > 63 {
		t.Fatal("controller sources overlap the connection bit")
	}
	t.Cleanup(func() { liveSnapshot.Store(0) })
	p := newProfile("")
	p.Bindings["a"] = binding{Output: "b", Mode: modeRapidToggle, Rate: defaultRate}
	s := session{device: &input.Device{}, id: 9, editing: true, engine: newEngine(p)}
	s.live.publish()

	check := func(connected bool, ids ...string) {
		t.Helper()
		var want uint64
		for _, id := range ids {
			want |= uint64(1) << sourceIndex[id]
		}
		got, online := liveInputs()
		if got != want || online != connected {
			t.Fatalf("preview = (%#x, %v), want (%#x, %v)", got, online, want, connected)
		}
		reported, deadline := s.engine.output(time.Now())
		if reported != (report{}) || !deadline.IsZero() {
			t.Fatal("preview event changed mapped output or scheduled a repeated press")
		}
	}

	s.handleEvent(&sdl.GamepadButtonEvent{Which: 8, Button: uint8(sdl.GamepadButtonSouth), Down: true})
	check(true)
	s.handleEvent(&sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonSouth), Down: true})
	check(true, "a")
	s.handleEvent(&sdl.GamepadAxisEvent{Which: 9, Axis: uint8(sdl.GamepadAxisRightTrigger), Value: 5000})
	check(true, "a", "rt")
	s.handleEvent(&sdl.GamepadCapSenseEvent{Which: 9, Sensor: sdl.GamepadCapSenseLeftGrip, Down: true})
	s.handleEvent(&sdl.GamepadTouchpadEvent{Which: 9, Touchpad: 1, BaseEvent: sdl.BaseEvent{Type: sdl.EventTypeGamepadTouchpadDown}})
	check(true, "a", "rt", "lg-touch", "rpad-touch")
	s.handleEvent(&sdl.GamepadTouchpadEvent{Which: 9, Touchpad: 1, BaseEvent: sdl.BaseEvent{Type: sdl.EventTypeGamepadTouchpadUp}})
	s.handleEvent(&sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonSouth), Down: false})
	check(true, "rt", "lg-touch")

	// Closing or unplugging publishes a cleared state even for held inputs.
	s.profiles = profileSet{Default: p}
	s.closeDevice()
	check(false)
}

func TestLiveStickCombinesMotionAndTouch(t *testing.T) {
	t.Cleanup(func() { liveSnapshot.Store(0) })
	var state liveState
	stick := uint64(1) << sourceIndex["ls-touch"]
	check := func(want uint64) {
		t.Helper()
		state.publish()
		if got, online := liveInputs(); got != want || !online {
			t.Fatalf("preview = (%#x, %v), want (%#x, true)", got, online, want)
		}
	}
	state.setAxis(sdl.GamepadAxisLeftX, 2200)
	check(0)
	state.setAxis(sdl.GamepadAxisLeftX, -9000)
	state.setAxis(sdl.GamepadAxisLeftY, 9000)
	state.setAxis(sdl.GamepadAxisLeftX, 0)
	check(stick)
	state.setAxis(sdl.GamepadAxisLeftY, 2200)
	check(stick)
	state.capsense = stick
	state.setAxis(sdl.GamepadAxisLeftY, 0)
	check(stick)
	state.capsense = 0
	check(0)
}
