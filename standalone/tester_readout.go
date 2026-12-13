package standalone

import (
	"fmt"
	"math/bits"
	"strings"
	"time"
)

const recentTest = 1500 * time.Millisecond

var passiveContact = livePadTouch[0] | livePadTouch[1] | liveLeftStick.bit | liveRightStick.bit |
	1<<sourceIndex["lg-touch"] | 1<<sourceIndex["rg-touch"]

type testInput struct {
	buttons  uint64
	sticks   uint32
	triggers [2]uint8
	gyro     bool
}

type testOutput struct {
	report
	dx, dy int32
}

// Keep short taps, release pulses and the gaps between repeated presses
// readable even when they start and finish between two UI timer ticks.
// Store only numbers on the input thread. Format them on the UI thread.
type testTrace struct {
	input                  testInput
	output                 testOutput
	set                    int
	contacts               uint64
	changed                time.Time
	released, quiet        time.Time
	pulses, lastRapidCount int
	repeat                 repeatingActions
	switching, switched    bool
}

// The USB report intentionally alternates between a press and a release.
// Show a stable action name and count the rising edges separately. Work on
// the Test copy only: previewing an action never writes to a controller.
type repeatingActions struct {
	mask, down  uint64
	rate, count int
	display     report
}

func (r *testRun) observeRepeats(out report) {
	prev := r.trace.repeat
	var a repeatingActions
	for pending := r.reportButtons; pending != 0; pending &= pending - 1 {
		i := bits.TrailingZeros64(pending)
		b := &r.buttons[i]
		if !b.active || b.halfPeriod == 0 || !isRapid(b.mode) {
			continue
		}
		bit := uint64(1) << i
		rate := int(time.Second / (2 * b.halfPeriod))
		if a.mask == 0 {
			a.rate = rate
		} else if a.rate != rate {
			a.rate = 0
		}
		a.mask |= bit
		if b.pressed {
			a.down |= bit
		} else {
			out.add(b.action)
			if b.also.kind != outputNone {
				out.add(b.also)
			}
		}
	}
	if a.mask != 0 && a.mask == prev.mask && r.trace.set == r.activeSet {
		a.count = prev.count + bits.OnesCount64(a.down&^prev.down)
	} else {
		a.count = bits.OnesCount64(a.down)
	}
	if a.mask != 0 {
		a.display = out
	}
	r.trace.repeat = a
}

func (r *testRun) record(out report, x, y int32, now time.Time) {
	t, e := &r.trace, &r.engine
	transition := t.set != e.activeSet
	if transition {
		t.output, t.pulses, t.quiet = testOutput{}, 0, time.Time{}
		t.repeat = repeatingActions{}
		t.lastRapidCount = 0
	}
	t.set = e.activeSet
	in := r.inputs(x, y, now)

	// Suppress resting noise on each stick independently. A real movement
	// scaled down by the draft's sensitivity still deserves a reading.
	if stickAtRest(out.pad.LX, out.pad.LY) && !in.drives(e, targetLeftStick) {
		out.pad.LX, out.pad.LY = 0, 0
	}
	if stickAtRest(out.pad.RX, out.pad.RY) && !in.drives(e, targetRightStick) {
		out.pad.RX, out.pad.RY = 0, 0
	}
	prior := t.repeat
	r.observeRepeats(out)
	t.switching = false
	if e.held&e.modifierMask != 0 {
		for i := range e.switches {
			if e.switches[i].armed && !e.switches[i].due.IsZero() {
				t.switching = true
				break
			}
		}
	}
	if transition && (r.simulator == nil || r.simulator.exampleSet == 0 || r.manual) {
		t.switched = true
	} else if in != (testInput{}) && (in != t.input || !t.released.IsZero()) {
		t.switched = false
	}
	if in != (testInput{}) {
		if in != t.input || !t.released.IsZero() {
			t.changed = now
			t.output, t.pulses = testOutput{}, 0
		}
		t.input, t.released = in, time.Time{}
		t.lastRapidCount = 0
	} else if t.input != (testInput{}) && t.released.IsZero() {
		t.released = now
	}
	next := testOutput{out, x, y}
	if prior.mask != 0 && t.repeat.mask == 0 && in == (testInput{}) && next == (testOutput{}) {
		// Keep the same action and final count readable after release,
		// including when the last hardware report was between pulses.
		t.output = testOutput{report: prior.display}
		t.pulses, t.lastRapidCount, t.quiet = 0, prior.count, now
		return
	}
	if next != (testOutput{}) {
		t.lastRapidCount = 0
		if next != t.output {
			t.pulses = 1
		} else if !t.quiet.IsZero() {
			t.pulses++
		}
		t.output, t.quiet = next, time.Time{}
	} else if t.output != (testOutput{}) && t.quiet.IsZero() {
		t.quiet = now
	}
}

func (r *testRun) inputs(x, y int32, now time.Time) testInput {
	t, e := &r.trace, &r.engine
	in := testInput{buttons: e.held, sticks: stickPose(e.raw)}
	for i, ids := range triggerInputs {
		// Trigger stages can also be modifiers. Show their actual pull once.
		in.buttons &^= 1<<ids[0] | 1<<ids[1]
		in.triggers[i] = uint8(axisPercent(max(0, e.raw[4+i])))
		if e.pads[i].touching {
			in.buttons |= livePadTouch[i]
		}
		if in.buttons&(1<<livePadClick[i]) != 0 {
			in.buttons &^= livePadTouch[i]
		}
	}
	in.gyro = r.simGyro || e.gyroActive() && ((now.Before(e.gyroUntil) && e.gyroValue != (vector{})) ||
		(e.gyroStamp != 0 && e.axis[gyro].Target == targetMouse && (x != 0 || y != 0)))

	// Holding the controller often means both grips and a stick are being
	// touched. Unassigned contacts should neither hide a quick button tap
	// on release nor crowd out the controls that produced a result.
	t.contacts = 0
	// A pre-held shortcut should not erase the last click the moment a
	// player lets go. The readout describes their gesture and active set.
	in.buttons &^= r.assisted
	if r.assisted != 0 {
		for side, ids := range triggerInputs {
			if r.assisted&(1<<ids[0]|1<<ids[1]) != 0 {
				in.triggers[side] = 0
			}
		}
	}
	for b := in.buttons & passiveContact &^ e.modifierMask; r.owner != nil && b != 0; b &= b - 1 {
		i := bits.TrailingZeros64(b)
		bit := uint64(1) << i
		if e.buttons[i].action.kind != outputNone || sources[i].id == e.axis[gyro].Activation ||
			bit == livePadTouch[0] && e.axis[leftPad].Target != targetOff ||
			bit == livePadTouch[1] && e.axis[rightPad].Target != targetOff {
			continue
		}
		t.contacts |= bit
		in.buttons &^= bit
	}

	return in
}

func (in testInput) drives(e *engine, target axisTarget) bool {
	for i := range 2 {
		if uint16(in.sticks>>(i*16)) != 0 && e.axis[leftStick+i].Target == target ||
			e.pads[i].touching && e.axis[leftPad+i].Target == target {
			return true
		}
	}
	return in.gyro && e.axis[gyro].Target == target
}

// Cache the two rendered strings on the editor thread. Resting fingers,
// a held chord or a latched output can span thousands of UI samples.
type testLabels struct {
	input                   testInput
	output                  testOutput
	pulses                  int
	inputLabel, outputLabel string
}

func (l *testLabels) describe(t testTrace, now time.Time, s *testSample) {
	// A short pulse during a hold is shown briefly. On release, keep it
	// beside the last physical input. A latched output outlives the input.
	hold := 120 * time.Millisecond
	if !t.released.IsZero() {
		hold = recentTest
	}
	if !t.quiet.IsZero() && now.Sub(t.quiet) >= hold {
		t.output, t.pulses = testOutput{}, 0
	}
	if !t.released.IsZero() && now.Sub(t.released) >= recentTest && t.output == (testOutput{}) {
		t.input = testInput{}
	}
	s.recent = t.input != (testInput{}) && !t.released.IsZero() || t.output != (testOutput{}) && !t.quiet.IsZero()
	if t.input == (testInput{}) && t.output == (testOutput{}) {
		t.input.buttons = t.contacts
	}
	if s.recent && t.output != (testOutput{}) {
		s.lastRapidCount = t.lastRapidCount
	}
	if t.repeat.mask != 0 {
		s.rapid, s.rapidCount, s.rapidRate = true, t.repeat.count, t.repeat.rate
		t.output.report = t.repeat.display
		// A latched repeat keeps running after the physical release.
		s.recent = false
		t.pulses = 0
	}
	if t.input != l.input {
		l.input, l.inputLabel = t.input, t.input.label()
	}
	if t.output != l.output || t.pulses != l.pulses {
		l.output, l.pulses, l.outputLabel = t.output, t.pulses, t.output.label()
		if t.pulses > 1 {
			l.outputLabel += fmt.Sprintf(" ×%d", t.pulses)
		}
	}
	s.input, s.output = l.inputLabel, l.outputLabel
	if s.input != "" && s.output == "" {
		s.switching, s.switched = t.switching, t.switched
	}
}

func (in testInput) label() string {
	var names []string
	for b := in.buttons; b != 0; b &= b - 1 {
		names = append(names, sources[bits.TrailingZeros64(b)].label)
	}
	for i, v := range in.triggers {
		if v > 0 {
			names = append(names, fmt.Sprintf("%s %d%%", [2]string{"L2", "R2"}[i], v))
		}
	}
	for i := range 2 {
		if xy := in.sticks >> (16 * i); uint16(xy) != 0 {
			names = append(names, [2]string{"Left stick ", "Right stick "}[i]+motionLabel(int(int8(xy)), int(int8(xy>>8)), "%"))
		}
	}
	if in.gyro {
		names = append(names, "Gyro")
	}
	return strings.Join(names, " + ")
}

// Give each axis a direction. Players can check inversion without needing
// to know which coordinate system uses a negative Y for up.
func motionLabel(x, y int, unit string) string {
	var axes []string
	if x < 0 {
		axes = append(axes, fmt.Sprintf("← %d%s", -x, unit))
	} else if x > 0 {
		axes = append(axes, fmt.Sprintf("→ %d%s", x, unit))
	}
	if y < 0 {
		axes = append(axes, fmt.Sprintf("↑ %d%s", -y, unit))
	} else if y > 0 {
		axes = append(axes, fmt.Sprintf("↓ %d%s", y, unit))
	}
	if len(axes) == 0 {
		return "centered"
	}
	return strings.Join(axes, "  ")
}

func (o testOutput) label() string {
	if o == (testOutput{}) {
		return ""
	}
	var names []string
	for _, a := range actions {
		switch a.kind {
		case outputEditor:
			if o.editor {
				names = append(names, a.label)
			}
		case outputXboxButton:
			if o.pad.Buttons&a.code != 0 {
				names = append(names, a.label)
			}
		case outputKey:
			if o.keys[a.code/64]&(1<<(a.code%64)) != 0 {
				names = append(names, a.label)
			}
		case outputMouseButton:
			if o.mouse&(1<<a.code) != 0 {
				names = append(names, a.label)
			}
		}
	}
	for i, v := range [2]uint8{o.pad.LT, o.pad.RT} {
		if v != 0 {
			names = append(names, fmt.Sprintf("Xbox %s %d%%", [2]string{"LT", "RT"}[i], max(1, (int(v)*100+127)/255)))
		}
	}
	for i, xy := range [2][2]int16{{o.pad.LX, o.pad.LY}, {o.pad.RX, o.pad.RY}} {
		if xy != [2]int16{} {
			// Flip Xbox Y back into the physical controller's coordinates.
			names = append(names, [2]string{"Xbox left stick ", "Xbox right stick "}[i]+motionLabel(int(axisPercent(xy[0])), -int(axisPercent(xy[1])), "%"))
		}
	}
	if o.dx != 0 || o.dy != 0 {
		names = append(names, "Mouse move "+motionLabel(int(o.dx), int(o.dy), ""))
	}
	return strings.Join(names, " + ")
}
