package standalone

import (
	"math"
	"testing"
	"time"

	"padrelay.local/padrelay/sdl"
)

// A profile change releases desktop inputs. A stick, trigger or finger
// already in motion must not press a new key or click in the next app.
func TestProfileSwitchWaitsForFreshInput(t *testing.T) {
	now := time.Now()
	for _, mode := range []buttonMode{modeHeld, modeStart, modeRelease, modeToggle, modeRapidToggle, modeTap, modeLong} {
		t.Run(string(mode), func(t *testing.T) {
			p := newProfile("")
			dpad := axisOptions{Target: targetDPad, Deadzone: 15, Sensitivity: 100, Curve: curveLinear}
			p.Axes["left-stick"], p.Axes["right-pad"] = dpad, dpad
			p.Axes["left-trigger"] = axisOptions{Target: targetOff, Soft: 25, Threshold: 70, Sensitivity: 100, Curve: curveLinear}
			for _, key := range []string{"ls-right", "lt", "lt-soft", "rpad-touch", "rpad-right"} {
				p.Bindings[key] = binding{Output: "key-32", Also: "mouse-left", Mode: mode, Rate: 10, Delay: 150}
			}
			e := newEngine(p)
			e.raw[0], e.raw[4] = math.MaxInt16, math.MaxInt16
			e.restoreModifiers(heldPad{}, 0, now)
			check := func() {
				t.Helper()
				if r, deadline := e.output(now); r != (report{}) || !deadline.IsZero() {
					t.Fatalf("carried an action across profiles: %+v deadline %v", r, deadline)
				}
			}
			check()
			for _, v := range []int16{30000, 22000, 14000, 7000, 0} {
				e.setAxis(sdl.GamepadAxisLeftX, v, now)
				e.setAxis(sdl.GamepadAxisLeftTrigger, v, now)
				e.setPad(1, v != 0, vector{1, 0}, now)
				check()
			}
			// Each input re-arms individually after it returns to neutral.
			e.setAxis(sdl.GamepadAxisLeftX, 30000, now)
			_, _ = e.output(now)
			e.setAxis(sdl.GamepadAxisLeftX, 0, now)
			out, _ := e.output(now)
			if mode == modeRelease && out.mouse == 0 {
				t.Fatal("fresh release suppressed")
			}
			e.setPad(1, true, vector{1, 0}, now)
			e.setAxis(sdl.GamepadAxisLeftTrigger, 30000, now)
			if mode == modeHeld && (!e.buttons[sourceIndex["lt"]].pressed || !e.buttons[sourceIndex["rpad-touch"]].pressed || !e.buttons[sourceIndex["rpad-right"]].pressed) {
				t.Fatal("fresh touch or trigger press suppressed")
			}
		})
	}
}

func TestProfileSwitchDoesNotMoveMouse(t *testing.T) {
	p := newProfile("")
	p.Axes["left-stick"] = axisOptions{Target: targetMouse, Deadzone: 12, Sensitivity: 100, Curve: curveLinear}
	p.Axes["right-pad"] = axisOptions{Target: targetMouse, Sensitivity: 100, Curve: curveLinear}
	now := time.Now()
	e := newEngine(p)
	e.raw[0] = 30000
	e.restoreModifiers(heldPad{}, 0, now)
	e.output(now)
	e.setPad(1, true, vector{.7, 0}, now)
	e.setPad(1, true, vector{.9, 0}, now)
	e.output(now.Add(20 * time.Millisecond))
	if x, y := e.takeMotion(); x != 0 || y != 0 {
		t.Fatal("old gesture moved the desktop cursor", x, y)
	}
	e.setAxis(sdl.GamepadAxisLeftX, 200, now)
	e.setPad(1, false, vector{}, now)
	e.setAxis(sdl.GamepadAxisLeftX, 30000, now)
	e.output(now.Add(30 * time.Millisecond))
	e.output(now.Add(50 * time.Millisecond))
	if x, _ := e.takeMotion(); x <= 0 {
		t.Fatal("fresh mouse movement suppressed")
	}
}
