package standalone

import (
	"math"
	"strings"
	"time"

	"padrelay.local/padrelay/sdl"
)

// On-screen presses run in a separate copy of the same mapper. A mouse
// click cannot become a modifier for a real button or change a real latch.
func (t *draftTester) tap(id string) {
	t.press(id)
	t.release()
}

// Draw exactly the gesture that is driving the simulated mapper. Never
// publish its coordinates into the physical controller's live state.
func (t *draftTester) simulationPose() (mask, pos uint64, sticks uint32, ok bool) {
	if t == nil || t.sim == nil || t.pressed == "" && !t.sim.shortcutDown || requestedTest.Load() != t {
		return 0, 0, 0, false
	}
	l := liveState{buttons: t.sim.held}
	for i, v := range t.sim.raw {
		l.setAxis(sdl.GamepadAxis(i), v)
	}
	for side, p := range t.sim.pads {
		if p.touching {
			l.setPad(side, true, float32((p.position.x+1)/2), float32((p.position.y+1)/2))
		}
		// A deliberately simulated soft stage can be below the physical
		// input display's anti-jitter threshold. It still merits a ring.
		if t.sim.raw[4+side] > 0 {
			l.motion |= 1 << triggerInputs[side][1]
		}
	}
	mask, pos, sticks = l.pose()
	return mask, pos, sticks, true
}

func (t *draftTester) press(id string) {
	t.pressAt(id, time.Now())
}

// A mouse can only hold one control. Pre-hold the selected shortcut for
// on-screen tests. A real controller always starts with the normal rules.
func (t *draftTester) chooseExample(index int) {
	if index < 0 || index > len(t.draft.Sets) {
		return
	}
	if t.sim != nil && t.sim.trace.set != 0 {
		t.switchFeedback(t.sim.trace.set, 0)
	}
	t.sim, t.pressed, t.exampleSet = nil, "", index
}

// A mouse can keep one or two switch buttons down while the player
// clicks other controls. Run the real delay, tap and latch rules.
func (t *draftTester) tryShortcut(now time.Time) {
	if t == nil || requestedTest.Load() != t || t.exampleSet == 0 {
		return
	}
	t.releaseAt(now)
	set := t.draft.Sets[t.exampleSet-1]
	if t.sim == nil || !t.sim.manual {
		if t.sim != nil && t.sim.activeSet != 0 {
			t.switchFeedback(t.sim.activeSet, 0)
		}
		t.sim = &testRun{engine: newEngine(t.draft), simulator: t, manual: true}
	}
	r := t.sim
	r.advance(now)
	r.shortcutDown = !r.shortcutDown
	r.gesture(set.Hold, r.shortcutDown, now)
	if set.Second != "" {
		r.gesture(set.Second, r.shortcutDown, now)
	}
	r.render(now)
	if !r.shortcutDown {
		t.released = now
	}
}

func (t *draftTester) startExample(now time.Time) {
	r := &testRun{engine: newEngine(t.draft), simulator: t}
	t.sim = r
	if t.exampleSet == 0 {
		return
	}
	set := t.draft.Sets[t.exampleSet-1]
	start := now.Add(-time.Duration(set.HoldMS) * time.Millisecond)
	r.gesture(set.Hold, true, start)
	if set.Second != "" {
		r.gesture(set.Second, true, start)
	}
	r.updateSwitches(now)
	if set.Latch {
		r.gesture(set.Hold, false, now)
		if set.Second != "" {
			r.gesture(set.Second, false, now)
		}
	} else {
		r.assisted = set.mask()
	}
}

func (t *draftTester) pressAt(id string, now time.Time) {
	if t == nil || requestedTest.Load() != t {
		return
	}
	t.releaseAt(now)
	if t.sim == nil {
		t.startExample(now)
	}
	t.sim.advance(now)
	t.pressed = id
	t.sim.gesture(id, true, now)
	t.sim.render(now)
}

func (t *draftTester) release() {
	t.releaseAt(time.Now())
}

func (t *draftTester) releaseAt(now time.Time) {
	if t == nil || t.sim == nil || t.pressed == "" {
		return
	}
	t.sim.advance(now)
	t.sim.gesture(t.pressed, false, now)
	t.sim.render(now)
	t.pressed, t.released = "", now
}

// Repeated presses can be faster than repaints. Replay the mapper's
// intermediate deadlines so that a tap, double press or threshold crossed
// between two frames is still recorded. Bound the work after a PC wakes
// from sleep or the editor has been blocked by a modal dialog.
func (r *testRun) advance(now time.Time) {
	for n := 0; !r.deadline.IsZero() && !now.Before(r.deadline); n++ {
		if n == 256 {
			r.render(now)
			return
		}
		r.render(r.deadline)
	}
}

func (r *testRun) pending(now time.Time) bool {
	return r.activeSet != 0 || !r.deadline.IsZero() || r.trace.output != (testOutput{}) &&
		(r.trace.quiet.IsZero() || now.Sub(r.trace.quiet) < recentTest)
}

func (r *testRun) gesture(id string, down bool, now time.Time) {
	side := 0
	if strings.HasPrefix(id, "r") {
		side = 1
	}
	switch id {
	case "lt", "rt", "lt-soft", "rt-soft", "left-trigger", "right-trigger":
		var v int16
		if down {
			v = math.MaxInt16
			if strings.HasSuffix(id, "-soft") {
				a := r.axis[leftTrigger+side]
				// Aim between the soft and full thresholds. Round up so a
				// one-percent band still trips the soft threshold.
				v = int16(((a.softThreshold()+a.Threshold-1)/2*math.MaxInt16 + 99) / 100)
			}
		}
		r.setAxis(sdl.GamepadAxis(4+side), v, now)
	case "left-stick", "right-stick", "ls-up", "ls-down", "ls-left", "ls-right", "rs-up", "rs-down", "rs-left", "rs-right":
		p := examplePosition(id, down)
		r.setAxis(sdl.GamepadAxis(2*side), stickValue(p.x), now)
		r.setAxis(sdl.GamepadAxis(2*side+1), stickValue(p.y), now)
	case "left-pad", "right-pad", "lpad-touch", "rpad-touch", "lpad-click", "rpad-click",
		"lpad-up", "lpad-down", "lpad-left", "lpad-right", "rpad-up", "rpad-down", "rpad-left", "rpad-right":
		if down {
			r.setPad(side, true, vector{}, now)
		}
		click, touch := strings.HasSuffix(id, "-click"), strings.HasSuffix(id, "-touch")
		if click || !touch && r.axis[leftPad+side].Target == targetClickPad {
			r.setButton(livePadClick[side], down, now)
		}
		if !down || !touch && !click {
			r.setPad(side, down, examplePosition(id, down), now)
		}
	case "gyro":
		r.simGyro = down
		if down {
			r.setGyro(vector{}, 1, now)
			r.setGyro(vector{x: 2.8}, 1+uint64(20*time.Millisecond), now)
		} else {
			r.setGyro(vector{}, 1+uint64(40*time.Millisecond), now)
		}
	default:
		if i, ok := sourceIndex[id]; ok {
			r.setButton(i, down, now)
		}
	}
}

func examplePosition(id string, down bool) vector {
	if !down {
		return vector{}
	}
	switch {
	case strings.HasSuffix(id, "-up"):
		return vector{y: -1}
	case strings.HasSuffix(id, "-down"):
		return vector{y: 1}
	case strings.HasSuffix(id, "-left"):
		return vector{x: -1}
	default:
		return vector{x: 1}
	}
}
