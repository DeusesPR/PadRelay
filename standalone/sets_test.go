package standalone

import (
	"path/filepath"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/sdl"
)

func momentarySet() actionSet {
	axis := (profile{}).axis(leftTrigger)
	axis.Target, axis.Soft, axis.Threshold = targetOff, 20, 75
	return actionSet{Name: "Alternate", Hold: "r5", Axes: map[string]axisOptions{"left-trigger": axis}, Bindings: map[string]binding{
		"lt-soft": {Output: "y", Mode: modeHeld},
		"lt":      {Output: "a", Mode: modeRapidHeld, Rate: 20},
	}}
}

func TestMomentaryTriggerStages(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{momentarySet()}
	file := filepath.Join(t.TempDir(), "sets.json")
	if err := (profileSet{Default: p}).save(file); err != nil {
		t.Fatal(err)
	}
	saved, err := loadProfiles(file)
	if err != nil {
		t.Fatal(err)
	}
	e := newEngine(saved.Default)
	now := time.Now()
	pull := func(v int16) { e.setAxis(sdl.GamepadAxisLeftTrigger, v, now) }
	modifier := func(down bool) { e.setButton(sourceIndex["r5"], down, now) }
	check := func(ms int, analog uint8, buttons uint32) {
		t.Helper()
		now = now.Add(time.Duration(ms) * time.Millisecond)
		r, _ := e.output(now)
		if r.pad.LT != analog || r.pad.Buttons != buttons {
			t.Fatalf("got %+v want LT %d buttons %x in set %d", r.pad, analog, buttons, e.activeSet)
		}
	}
	pull(16384)
	check(0, 128, 0)
	modifier(true)
	check(0, 0, xbox360.ButtonY)
	pull(32000)
	check(0, 0, xbox360.ButtonA)
	check(25, 0, 0)
	check(25, 0, xbox360.ButtonA)
	pull(17000)
	check(0, 0, 0)
	pull(0)
	pull(14000)
	check(0, 0, xbox360.ButtonY)
	modifier(false)
	check(0, 109, 0)
	pull(32767)
	modifier(true)
	check(25, 0, 0)
	modifier(false)
	check(0, 255, 0)
	pull(0)
	check(0, 0, 0)
}

func TestTriggerTapAndLong(t *testing.T) {
	for _, mode := range []buttonMode{modeTap, modeLong} {
		p := newProfile("")
		s := momentarySet()
		s.Bindings["lt-soft"] = binding{Output: "key-32", Mode: mode, Delay: 250}
		p.Sets = []actionSet{s}
		e := newEngine(p)
		now := time.Now()
		e.setButton(sourceIndex["r5"], true, now)
		pull := func(v int16) { e.setAxis(sdl.GamepadAxisLeftTrigger, v, now) }
		check := func(ms int, pressed bool) {
			t.Helper()
			now = now.Add(time.Duration(ms) * time.Millisecond)
			r, _ := e.output(now)
			if (r.keys[0] != 0) != pressed {
				t.Fatalf("%s keys=%v expected pressed=%v", mode, r.keys, pressed)
			}
		}
		pull(9000)
		check(100, false)
		pull(0)
		check(0, mode == modeTap)
		check(50, false)
		pull(9000)
		check(249, false)
		check(1, mode == modeLong)
		pull(30000)
		check(0, false)
		pull(0)
		check(0, false)
		pull(10000)
		check(10, false)
		pull(32000)
		pull(12000)
		pull(0)
		check(0, false)
	}
}

func TestLayerIsolation(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{momentarySet(), {Name: "Alt", Hold: "l4", Bindings: map[string]binding{"a": {Output: "mouse-right", Mode: modeHeld}}}}
	p.Bindings["a"] = binding{Output: "key-32", Mode: modeHeld}
	e := newEngine(p)
	now := time.Now()
	for _, step := range []struct {
		id         string
		down       bool
		set        int
		key, mouse bool
	}{
		{"a", true, 0, true, false}, {"r5", true, 1, true, false}, {"l4", true, 2, false, true}, {"l4", false, 1, true, false}, {"r5", false, 0, true, false}, {"a", false, 0, false, false},
	} {
		e.setButton(sourceIndex[step.id], step.down, now)
		r, _ := e.output(now)
		if e.activeSet != step.set || (r.keys[0] != 0) != step.key || (r.mouse != 0) != step.mouse {
			t.Fatalf("step %+v got %+v", step, r)
		}
	}
	p.Sets[1].Hold = "r5"
	if p.validate() == nil {
		t.Error("duplicate modifier accepted")
	}
}

func TestPadPositionAndClick(t *testing.T) {
	if sources[sdlSource[sdl.GamepadButtonTouchpad]].id != "lpad-click" || sources[sdlSource[sdl.GamepadButtonMisc2]].id != "rpad-click" {
		t.Fatal("Triton click mapping reversed")
	}
	defer publishLive(0)
	var l liveState
	l.setPad(0, true, .25, .75)
	l.setPad(1, true, .9, .8)
	l.publish()
	x, y := touchPercent(livePosition.Load(), 0)
	if x != 25 || y != 75 {
		t.Fatal(x, y)
	}
	l.setPad(0, false, 0, 0)
	l.publish()
	x, y = touchPercent(livePosition.Load(), 1)
	if x != 90 || y != 80 {
		t.Fatal(x, y)
	}
}

func TestLatchSingleTapAndLongHold(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Camera", Hold: "y", Latch: true, HoldMS: 300}}
	e := newEngine(p)
	now := time.Now()
	modifier := func(down bool) { e.setButton(sourceIndex["y"], down, now) }
	check := func(ms, set int, tap bool) {
		t.Helper()
		now = now.Add(time.Duration(ms) * time.Millisecond)
		r, _ := e.output(now)
		if e.activeSet != set || (r.pad.Buttons != 0) != tap {
			t.Fatalf("got set %d output %v", e.activeSet, r.pad)
		}
	}
	modifier(true)
	check(100, 0, false)
	modifier(false)
	check(0, 0, true)
	check(45, 0, false)
	modifier(true)
	check(299, 0, false)
	check(1, 1, false)
	check(2300, 1, false)
	modifier(false)
	check(0, 1, false)
	modifier(true)
	check(300, 0, false)
	modifier(false)
	check(0, 0, false)
}

func TestCombinationAndDoubleOutput(t *testing.T) {
	// Test both chord orders and verify no duplicate output on release.
	for _, reverse := range []bool{true, false} {
		p := newProfile("")
		p.Sets = []actionSet{{Name: "Test", Hold: "lt", Second: "y", Latch: true, HoldMS: 200, Bindings: map[string]binding{
			"x": {Output: "key-32", Also: "mouse-left", Mode: modeDouble, Delay: 120},
		}}}
		if err := p.validate(); err != nil {
			t.Fatal(err)
		}
		now := time.Now()
		e := newEngine(p)
		press := func(first, down bool) {
			if first == reverse {
				e.setButton(sourceIndex["y"], down, now)
				return
			}
			v := int16(0)
			if down {
				v = 30000
			}
			e.setAxis(sdl.GamepadAxisLeftTrigger, v, now)
		}
		press(true, true)
		press(false, true)
		now = now.Add(200 * time.Millisecond)
		r, _ := e.output(now)
		if e.activeSet != 1 || r.pad.LT != 0 || r.pad.Buttons != 0 {
			t.Fatal(e.activeSet, r)
		}
		press(false, false)
		press(true, false)
		e.setButton(sourceIndex["x"], true, now)
		for _, step := range []struct {
			ms int
			on bool
		}{{0, true}, {40, false}, {80, true}, {40, false}, {500, false}} {
			now = now.Add(time.Duration(step.ms) * time.Millisecond)
			r, _ := e.output(now)
			if (r.keys[0] != 0) != step.on || (r.mouse == 1) != step.on || r.pad.Buttons != 0 {
				t.Fatalf("%+v got %+v", step, r)
			}
		}
	}
}
