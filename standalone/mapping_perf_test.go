package standalone

import (
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/sdl"
)

func timedMapping() profile {
	p := newProfile("")
	p.Bindings["r4"] = binding{Output: "x", Also: "key-32", Mode: modeRapidHeld, Rate: 10}
	p.Bindings["l4"] = binding{Output: "y", Also: "mouse-right", Mode: modeDouble, Delay: 120}
	p.Bindings["l5"] = binding{Output: "rb", Mode: modeLong, Delay: 100}
	p.Bindings["r5"] = binding{Output: "a", Mode: modeTap, Delay: 120}
	return p
}

// Several actions share deadlines. The report can be empty between pulses
// while a rapid press, a second pulse and a long press are all pending.
func TestMappedSimultaneousDeadlines(t *testing.T) {
	p := timedMapping()
	if err := p.validate(); err != nil {
		t.Fatal(err)
	}
	e := newEngine(p)
	start := time.Now()
	at := func(ms int) time.Time { return start.Add(time.Duration(ms) * time.Millisecond) }
	check := func(ms int, buttons uint32, nextMS int) {
		t.Helper()
		got, next := e.output(at(ms))
		var want report
		want.pad.Buttons = buttons
		if buttons&xbox360.ButtonX != 0 {
			want.keys[0] = 1 << 32
		}
		if buttons&xbox360.ButtonY != 0 {
			want.mouse = 1 << 1
		}
		var deadline time.Time
		if nextMS != 0 {
			deadline = at(nextMS)
		}
		if got != want || !next.Equal(deadline) {
			t.Fatalf("at %dms got %+v, next %v, want %+v, next %v", ms, got, next, want, deadline)
		}
	}
	const x, y, a, rb = xbox360.ButtonX, xbox360.ButtonY, xbox360.ButtonA, xbox360.ButtonRShoulder
	for _, id := range []string{"r4", "l4", "l5", "r5"} {
		e.setButton(sourceIndex[id], true, start)
	}
	check(0, x|y, 40)
	e.setButton(sourceIndex["l4"], false, at(10))
	e.setButton(sourceIndex["r5"], false, at(10))
	check(10, x|y|a, 40)
	check(40, x|a, 50)
	check(50, 0, 100)
	check(100, x|rb, 120)
	check(120, x|rb|y, 150)
	check(150, rb|y, 160)
	check(160, rb, 200)
	e.setButton(sourceIndex["r4"], false, at(170))
	e.setButton(sourceIndex["l5"], false, at(170))
	check(170, 0, 0)
}

func TestMappedStickReturnToCenter(t *testing.T) {
	p := newProfile("")
	p.Axes["left-stick"] = axisOptions{Target: targetDPad, Sensitivity: 100, Curve: curveLinear}
	p.Axes["right-stick"] = axisOptions{Target: targetMouse, Sensitivity: 100, Curve: curveLinear}
	p.Bindings["ls-right"] = binding{Output: "lt", Mode: modeHeld}
	p.Bindings["ls-up"] = binding{Output: "x", Mode: modeRelease}
	e, now := newEngine(p), time.Now()
	e.setAxis(sdl.GamepadAxisLeftX, 32767, now)
	e.setAxis(sdl.GamepadAxisLeftY, -32768, now)
	e.setAxis(sdl.GamepadAxisRightX, 32767, now)
	out, next := e.output(now)
	if out.pad.LT != 255 || out.pad.Buttons != 0 || next.Sub(now) != 8*time.Millisecond {
		t.Fatalf("held diagonal and mouse motion: %+v, next %v", out, next)
	}
	e.output(next)
	if dx, dy := e.takeMotion(); dx != 8 || dy != 0 {
		t.Fatalf("unexpected mouse motion: %d, %d", dx, dy)
	}
	now = next.Add(time.Millisecond)
	e.setAxis(sdl.GamepadAxisLeftX, 0, now)
	e.setAxis(sdl.GamepadAxisLeftY, 0, now)
	e.setAxis(sdl.GamepadAxisRightX, 0, now)
	out, next = e.output(now)
	if out.pad.LT != 0 || out.pad.Buttons != xbox360.ButtonX || next.Sub(now) != 40*time.Millisecond {
		t.Fatalf("centering should release LT, pulse X and stop the mouse: %+v, next %v", out, next)
	}
	if out, next = e.output(next); out != (report{}) || !next.IsZero() {
		t.Fatalf("unexpected output after release: %+v, next %v", out, next)
	}
}

// Complements BenchmarkMappedReport's trigger updates with fresh button
// edges, pending timers and moving axes. No device or transport is involved.
func BenchmarkMappedInteractions(b *testing.B) {
	b.Run("ButtonEdges", func(b *testing.B) {
		e, now := newEngine(newProfile("")), time.Now()
		i, down := sourceIndex["a"], false
		b.ReportAllocs()
		for b.Loop() {
			now = now.Add(time.Millisecond)
			down = !down
			e.setButton(i, down, now)
			e.output(now)
		}
	})
	b.Run("TimedActions", func(b *testing.B) {
		e, now := newEngine(timedMapping()), time.Now()
		r4, l4, l5, r5 := sourceIndex["r4"], sourceIndex["l4"], sourceIndex["l5"], sourceIndex["r5"]
		var tick uint8
		b.ReportAllocs()
		for b.Loop() {
			now = now.Add(time.Millisecond)
			switch tick {
			case 0:
				e.setButton(r4, true, now)
				e.setButton(l4, true, now)
				e.setButton(l5, true, now)
				e.setButton(r5, true, now)
			case 10:
				e.setButton(l4, false, now)
				e.setButton(r5, false, now)
			case 240:
				e.setButton(r4, false, now)
				e.setButton(l5, false, now)
			}
			tick++
			e.output(now)
		}
	})
	b.Run("SticksAndGyro", func(b *testing.B) {
		p := newProfile("")
		p.Axes["gyro"] = axisOptions{Target: targetRightStick, Sensitivity: 90, Curve: curvePrecision, Activation: "lb"}
		e, now := newEngine(p), time.Now()
		e.setButton(sourceIndex["lb"], true, now)
		for i, v := range [...]int16{-12000, 9000, 16500, -1500, 17000, 24000} {
			e.setAxis(sdl.GamepadAxis(i), v, now)
		}
		var stamp uint64
		b.ReportAllocs()
		for b.Loop() {
			now = now.Add(time.Millisecond)
			stamp += uint64(time.Millisecond)
			e.setGyro(vector{x: 0.7, y: -1.2}, stamp, now)
			e.output(now)
		}
	})
}
