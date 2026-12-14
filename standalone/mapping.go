package standalone

import (
	"math"
	"math/bits"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/sdl"
)

type buttonState struct {
	also        action
	pulse       int
	action      action
	mode        buttonMode
	halfPeriod  time.Duration
	down        bool
	active      bool
	pressed     bool
	repeatsAxis bool
	next        time.Time
	delay       time.Duration
	started     time.Time
}

type vector struct{ x, y float64 }

type padState struct {
	touching bool
	position vector
}

type layout struct {
	buttons []buttonState
	axis    [7]axisOptions
}

type engine struct {
	layout
	layouts                []layout
	switches               []setSwitch
	modifierMask, consumed uint64
	latch                  int
	shortPulses            uint64
	pulseEnd               [64]time.Time
	held                   uint64
	reportButtons          uint64
	activeSet              int
	deep                   [2]bool
	waitForNeutral         [6]bool
	restoring              bool
	editorRequested        bool
	raw                    [6]int16
	pads                   [2]padState
	gyroValue              vector
	gyroUntil              time.Time
	gyroStamp              uint64
	mouseDelta             vector
	stickTime              time.Time
	cal                    deviceCalibration
}

type report struct {
	pad    xbox360.InputState
	keys   [4]uint64
	mouse  uint8
	editor bool
}

func newEngine(p profile) engine {
	return newEngineWithCalibration(p, deviceCalibration{})
}

func newEngineWithCalibration(p profile, cal deviceCalibration) engine {
	e := engine{layouts: make([]layout, len(p.Sets)+1), switches: make([]setSwitch, len(p.Sets)), cal: cal}
	for i := range e.layouts {
		e.layouts[i] = compileLayout(p.effective(i))
		if i > 0 {
			s := p.Sets[i-1]
			e.switches[i-1] = setSwitch{mask: s.mask(), delay: time.Duration(s.HoldMS) * time.Millisecond, latch: s.Latch}
			e.modifierMask |= s.mask()
		}
	}
	e.buttons = make([]buttonState, len(sources))
	e.switchTo(0, time.Time{})
	return e
}

func (e *engine) calibratedStick(side int) vector {
	x, y := normalize(e.raw[side*2]), normalize(e.raw[side*2+1])
	if c := e.cal.Sticks[side]; c.X != 0 || c.Y != 0 {
		x = recalibrateStickAxis(x, c.X)
		y = recalibrateStickAxis(y, c.Y)
	}
	return vector{x, y}
}

func (e *engine) calibratedTrigger(side int) int16 {
	return calibrateTriggerRaw(e.raw[4+side], e.cal.Triggers[side])
}
func compileLayout(p profile) layout {
	e := layout{buttons: make([]buttonState, len(sources))}
	for i := range e.buttons {
		b := p.binding(i)
		e.buttons[i] = buttonState{action: actions[actionIndex[b.Output]], also: actions[actionIndex[b.Also]], mode: b.Mode}
		if b.Mode == modeTap || b.Mode == modeLong || b.Mode == modeDouble {
			if b.Delay == 0 {
				b.Delay = defaultDelay
			}
			e.buttons[i].delay = time.Duration(b.Delay) * time.Millisecond
		}
		if isRapid(b.Mode) {
			e.buttons[i].halfPeriod = time.Second / time.Duration(b.Rate*2)
		}
	}
	for i := range e.axis {
		e.axis[i] = p.axis(i)
	}
	// When a trigger repeats its own analog output, a continuous analog
	// value would fill the gaps between presses. Resolve this once per
	// layout so the report loop only needs to check active stage flags.
	for side, stages := range triggerInputs {
		target := e.axis[leftTrigger+side].Target
		for _, i := range stages {
			b := &e.buttons[i]
			b.repeatsAxis = b.halfPeriod > 0 && (b.action.sendsTrigger(target) || b.also.sendsTrigger(target))
		}
	}
	return e
}

func isRapid(mode buttonMode) bool {
	return mode == modeRapidHeld || mode == modeRapidToggle
}

func (a action) sendsTrigger(target axisTarget) bool {
	return a.kind == outputXboxTrigger && (target == targetLeftTrig && a.code == 0 || target == targetRightTrig && a.code == 1)
}

func (e *engine) usesGyro() bool {
	for _, l := range e.layouts {
		if l.axis[gyro].Target != targetOff {
			return true
		}
	}
	return false
}

// Rebuild only derived state on a layer change. A held input is not a new
// press for toggles, taps, or timed actions.
func (e *engine) switchTo(index int, now time.Time) {
	prev, next := &e.layouts[e.activeSet], &e.layouts[index]
	held := (e.held &^ e.modifierMask) | e.heldStickDirections(next)
	e.activeSet = index
	e.shortPulses = 0
	e.reportButtons = 0
	copy(e.buttons, next.buttons)
	e.axis = next.axis
	e.stickTime = time.Time{}
	e.gyroStamp, e.gyroUntil, e.mouseDelta = 0, time.Time{}, vector{}
	if now.IsZero() {
		return
	}
	e.restoring = true
	for i := range sources {
		if held&(uint64(1)<<i) != 0 {
			e.drive(i, true, now)
		}
	}
	for offset := range 2 {
		soft, full := triggerInputs[offset][0], triggerInputs[offset][1]
		oldAxis, newAxis := prev.axis[leftTrigger+offset], next.axis[leftTrigger+offset]
		if oldAxis.Threshold != newAxis.Threshold || oldAxis.softThreshold() != newAxis.softThreshold() ||
			prev.buttons[soft] != next.buttons[soft] || prev.buttons[full] != next.buttons[full] {
			e.deep[offset] = false
		}
		e.setAxis(sdl.GamepadAxis(4+offset), e.raw[4+offset], now)
		pad := e.pads[offset]
		e.setPad(offset, pad.touching, pad.position, now)
	}
	e.restoring = false
}

var stickInputs = [2][4]int{
	{sourceIndex["ls-up"], sourceIndex["ls-down"], sourceIndex["ls-left"], sourceIndex["ls-right"]},
	{sourceIndex["rs-up"], sourceIndex["rs-down"], sourceIndex["rs-left"], sourceIndex["rs-right"]},
}

func stickDirections(v vector) [4]bool {
	return [4]bool{
		v.y < 0 && -v.y >= math.Abs(v.x)*0.5,
		v.y > 0 && v.y >= math.Abs(v.x)*0.5,
		v.x < 0 && -v.x >= math.Abs(v.y)*0.5,
		v.x > 0 && v.x >= math.Abs(v.y)*0.5,
	}
}

// Stick directions are derived from axes, so they never appear in e.held.
// Restore only the directions still down after the new layout shapes the axes.
func (e *engine) heldStickDirections(next *layout) uint64 {
	var held uint64
	for i := leftStick; i <= rightStick; i++ {
		if e.axis[i].Target != targetDPad || next.axis[i].Target != targetDPad {
			continue
		}
		v := shape(e.calibratedStick(i), next.axis[i])
		for j, down := range stickDirections(v) {
			id := stickInputs[i][j]
			if down && e.buttons[id].down {
				held |= uint64(1) << id
			}
		}
	}
	return held
}

func (e *engine) setButton(i int, down bool, now time.Time) {
	bit := uint64(1) << i
	if (e.held&bit != 0) == down {
		return
	}
	if e.modifierMask&bit != 0 {
		e.handleModifier(i, bit, down, now)
		return
	}
	e.held = setLiveBit(e.held, bit, down)
	e.drive(i, down, now)
	for side, id := range livePadClick {
		if i == id && !e.waitForNeutral[leftPad+side] && e.axis[leftPad+side].Target == targetClickPad {
			p := e.pads[side]
			e.setPad(side, p.touching, p.position, now)
		}
	}
}

func (e *engine) drive(i int, down bool, now time.Time) {
	b := &e.buttons[i]
	if down == b.down {
		return
	}
	b.down = down
	if b.action.kind == outputNone {
		return
	}
	// A held control carried across a set change isn't a new editor request.
	// Remember the edge even if the release arrives before the next report.
	if b.action.kind == outputEditor {
		if e.restoring {
			return
		}
		if down {
			e.editorRequested = true
		}
	}
	if e.restoring && b.mode != modeHeld && b.mode != modeRapidHeld {
		return
	}
	// A release can start a tap, and a timer can be pending between pulses.
	// Revisit each changed binding until it has neither output nor a deadline.
	e.reportButtons |= uint64(1) << i
	switch b.mode {
	case modeStart, modeRelease, modeEdges:
		if b.mode == modeEdges || (b.mode == modeStart) == down {
			b.pressed = true
			b.next = now.Add(40 * time.Millisecond)
		}
		return
	case modeDouble:
		if down {
			b.pulse = 1
			b.pressed = true
			b.next = now.Add(min(40*time.Millisecond, b.delay/2))
		}
		return
	case modeTap:
		if down {
			b.started = now
			return
		}
		if !b.started.IsZero() && now.Sub(b.started) <= b.delay {
			b.pressed = true
			b.next = now.Add(40 * time.Millisecond)
		}
		b.started = time.Time{}
		return
	case modeLong:
		b.pressed = false
		b.next = time.Time{}
		if down {
			b.next = now.Add(b.delay)
		}
		return
	case modeHeld, modeRapidHeld:
		b.active = down
	case modeToggle, modeRapidToggle:
		if !down {
			return
		}
		b.active = !b.active
	}
	b.pressed = b.active
	b.next = time.Time{}
	if b.active && b.halfPeriod > 0 {
		b.next = now.Add(b.halfPeriod)
	}
}

var triggerInputs = [2][2]int{{sourceIndex["lt-soft"], sourceIndex["lt"]}, {sourceIndex["rt-soft"], sourceIndex["rt"]}}

func (e *engine) setAxis(axis sdl.GamepadAxis, value int16, now time.Time) {
	i := int(axis)
	if i < 0 || i >= len(e.raw) {
		return
	}
	e.raw[i] = value
	if i < 4 {
		if stick := i / 2; e.waitForNeutral[stick] {
			e.waitForNeutral[stick] = !e.centered(stick)
		}
		return
	}
	side := i - 4
	calibrated := calibrateTriggerRaw(value, e.cal.Triggers[side])
	a := e.axis[leftTrigger+side]
	soft, full := triggerInputs[side][0], triggerInputs[side][1]
	crossed := func(percent int, wasDown bool) bool {
		if percent == 0 {
			return false
		}
		if wasDown {
			percent = max(1, percent-3)
		}
		return int(calibrated)*100 >= percent*math.MaxInt16
	}
	if !e.restoring && e.modifierMask != 0 {
		// Activation uses the base thresholds even if a set changes its own
		// trigger stages, so entering a set cannot cause another transition.
		original := e.layouts[0].axis[leftTrigger+side]
		for _, idx := range triggerInputs[side] {
			bit := uint64(1) << idx
			if e.modifierMask&bit == 0 {
				continue
			}
			percent := original.Threshold
			if idx == soft {
				percent = original.softThreshold()
			}
			// A held modifier can still end its momentary set. Do
			// not start another shortcut during the same squeeze.
			down := e.held&bit != 0
			if down || !e.waitForNeutral[leftTrigger+side] {
				e.setButton(idx, crossed(percent, down), now)
			}
		}
		a = e.axis[leftTrigger+side]
	}
	if e.waitForNeutral[leftTrigger+side] {
		base := e.layouts[0].axis[leftTrigger+side]
		if !crossed(max(1, base.softThreshold()), true) {
			e.waitForNeutral[leftTrigger+side] = false
		}
		return
	}
	high := crossed(a.Threshold, e.buttons[full].down)
	// Identical held outputs stay continuous when returning through soft travel.
	lo, hi := &e.buttons[soft], &e.buttons[full]
	if lo.mode == modeHeld && hi.mode == modeHeld && lo.action.kind != outputNone && lo.action == hi.action && lo.also == hi.also && e.modifierMask&((1<<soft)|(1<<full)) == 0 {
		e.deep[side] = false
		e.drive(soft, crossed(a.softThreshold(), lo.down), now)
		e.drive(full, high, now)
		return
	}
	low := crossed(a.softThreshold(), e.buttons[soft].down || e.deep[side])
	if high {
		if !e.deep[side] {
			// Cancel a pending soft tap or long press without treating it as a release.
			e.buttons[soft] = e.layouts[e.activeSet].buttons[soft]
		}
		e.deep[side] = true
	} else if !low {
		e.deep[side] = false
	}
	if e.modifierMask&(1<<soft) == 0 {
		e.drive(soft, low && !e.deep[side], now)
	}
	if e.modifierMask&(1<<full) == 0 {
		e.drive(full, high, now)
	}
}

func (e *engine) setPad(i int, touching bool, pos vector, now time.Time) {
	if e.waitForNeutral[leftPad+i] {
		if touching || e.restoring {
			return
		}
		e.waitForNeutral[leftPad+i] = false
	}
	pad := &e.pads[i]
	options := e.axis[leftPad+i]
	prefix := "lpad-"
	if i == 1 {
		prefix = "rpad-"
	}
	touch := sourceIndex[prefix+"touch"]
	if e.modifierMask&(1<<touch) != 0 {
		if !e.restoring {
			e.setButton(touch, touching, now)
		}
		options = e.axis[leftPad+i]
	} else {
		e.drive(touch, touching, now)
	}

	if options.Target == targetDPad || options.Target == targetClickPad {
		active := touching && (options.Target == targetDPad || e.held&(1<<livePadClick[i]) != 0)
		p := shape(pos, options)
		e.drive(sourceIndex[prefix+"up"], active && p.y < 0 && -p.y >= math.Abs(p.x)*0.5, now)
		e.drive(sourceIndex[prefix+"down"], active && p.y > 0 && p.y >= math.Abs(p.x)*0.5, now)
		e.drive(sourceIndex[prefix+"left"], active && p.x < 0 && -p.x >= math.Abs(p.y)*0.5, now)
		e.drive(sourceIndex[prefix+"right"], active && p.x > 0 && p.x >= math.Abs(p.y)*0.5, now)
	}
	if options.Target == targetMouse && touching && pad.touching {
		before, after := shape(pad.position, options), shape(pos, options)
		e.mouseDelta.x += (after.x - before.x) * 400
		e.mouseDelta.y += (after.y - before.y) * 400
	}
	pad.touching, pad.position = touching, pos
}

func (e *engine) gyroActive() bool {
	a := e.axis[gyro]
	if a.Target == targetOff {
		return false
	}
	if a.Activation == "" {
		return true
	}
	i := sourceIndex[a.Activation]
	// A shortcut can suppress the mapped action while held, then send a
	// brief tap on release. Gyro activation follows the physical hold.
	if bit := uint64(1) << i; e.modifierMask&bit != 0 {
		return e.held&bit != 0
	}
	return e.buttons[i].down
}

func (e *engine) setGyro(rate vector, timestamp uint64, now time.Time) {
	if !e.gyroActive() {
		e.gyroStamp = 0
		return
	}
	a := e.axis[gyro]
	rate.x -= e.cal.Gyro.X
	rate.y -= e.cal.Gyro.Y
	motion := shape(vector{rate.x / 3.5, rate.y / 3.5}, a)
	if a.Target == targetMouse {
		if timestamp > e.gyroStamp && e.gyroStamp != 0 {
			delta := timestamp - e.gyroStamp
			if delta <= uint64(50*time.Millisecond) {
				scale := 700 * float64(delta) / float64(time.Second)
				e.mouseDelta.x += motion.x * scale
				e.mouseDelta.y += motion.y * scale
			}
		}
		e.gyroStamp = timestamp
		return
	}
	e.gyroValue = motion
	e.gyroUntil = now.Add(60 * time.Millisecond)
}

func (e *engine) takeMotion() (x, y int32) {
	x, y = int32(e.mouseDelta.x), int32(e.mouseDelta.y)
	e.mouseDelta.x -= float64(x)
	e.mouseDelta.y -= float64(y)
	return x, y
}

func (e *engine) centered(stick int) bool {
	return shape(e.calibratedStick(stick), e.axis[stick]) == (vector{})
}

func (e *engine) output(now time.Time) (report, time.Time) {
	var state report
	next := e.updateSwitches(now)
	var sticks [2]vector
	addStick := func(target axisTarget, value vector) {
		var index int
		switch target {
		case targetLeftStick:
			index = 0
		case targetRightStick:
			index = 1
		default:
			return
		}
		sticks[index].x += value.x
		sticks[index].y += value.y
	}
	moving := false
	for i := leftStick; i <= rightStick; i++ {
		a := &e.axis[i]
		x, y := e.raw[i*2], e.raw[i*2+1]
		// A centered stick mapped to a D-pad still has to release directions.
		if a.Target == targetOff || x == 0 && y == 0 && e.cal.Sticks[i].isZero() && a.Target != targetDPad || e.waitForNeutral[i] && (a.Target == targetDPad || a.Target == targetMouse) {
			continue
		}
		v := shape(e.calibratedStick(i), *a)
		switch a.Target {
		case targetDPad:
			for j, down := range stickDirections(v) {
				e.drive(stickInputs[i][j], down, now)
			}
		case targetMouse:
			if v == (vector{}) {
				continue
			}
			moving = true
			if !e.stickTime.IsZero() {
				scale := min(now.Sub(e.stickTime).Seconds(), 0.04) * 1000
				e.mouseDelta.x += v.x * scale
				e.mouseDelta.y += v.y * scale
			}
		default:
			addStick(a.Target, v)
		}
	}
	if moving {
		e.stickTime = now
		next = earlier(next, now.Add(8*time.Millisecond))
	} else {
		e.stickTime = time.Time{}
	}
	for pending := e.reportButtons; pending != 0; pending &= pending - 1 {
		i := bits.TrailingZeros64(pending)
		b := &e.buttons[i]
		if !b.next.IsZero() {
			if !now.Before(b.next) {
				switch b.mode {
				case modeDouble:
					width := min(40*time.Millisecond, b.delay/2)
					switch b.pulse {
					case 1:
						b.pressed = false
						b.next = now.Add(b.delay - width)
					case 2:
						b.pressed = true
						b.next = now.Add(width)
					default:
						b.pressed = false
						b.next = time.Time{}
					}
					b.pulse++
				case modeTap, modeStart, modeRelease, modeEdges:
					b.pressed = false
					b.next = time.Time{}
				case modeLong:
					b.pressed = b.down
					b.next = time.Time{}
				default:
					steps := now.Sub(b.next)/b.halfPeriod + 1
					if steps%2 != 0 {
						b.pressed = !b.pressed
					}
					b.next = b.next.Add(steps * b.halfPeriod)
				}
			}
			next = earlier(next, b.next)
		}
		if !b.pressed {
			if b.next.IsZero() {
				e.reportButtons &^= uint64(1) << i
			}
			continue
		}
		state.add(b.action)
		if b.also.kind != outputNone {
			state.add(b.also)
		}
	}
	for i := range e.pads {
		if e.pads[i].touching {
			a := e.axis[leftPad+i]
			addStick(a.Target, shape(e.pads[i].position, a))
		}
	}
	if active := e.gyroActive(); active && now.Before(e.gyroUntil) {
		addStick(e.axis[gyro].Target, e.gyroValue)
		next = earlier(next, e.gyroUntil)
	} else if !active {
		e.gyroUntil = time.Time{}
		e.gyroStamp = 0
	}
	if sticks[0] != (vector{}) {
		state.pad.LX, state.pad.LY = stickValue(sticks[0].x), stickValue(-sticks[0].y)
	}
	if sticks[1] != (vector{}) {
		state.pad.RX, state.pad.RY = stickValue(sticks[1].x), stickValue(-sticks[1].y)
	}
	for i := leftTrigger; i <= rightTrigger; i++ {
		rawTrig := e.calibratedTrigger(i - leftTrigger)
		if rawTrig <= 0 || e.axis[i].Target == targetOff {
			continue
		}
		soft, full := triggerInputs[i-leftTrigger][0], triggerInputs[i-leftTrigger][1]
		if e.buttons[soft].repeatsAxis && e.buttons[soft].active ||
			e.buttons[full].repeatsAxis && e.buttons[full].active ||
			e.held&e.consumed&((1<<soft)|(1<<full)) != 0 {
			continue
		}
		a := e.axis[i]
		v := uint8(math.Round(255 * shapeAxis(float64(rawTrig)/math.MaxInt16, a)))
		switch a.Target {
		case targetLeftTrig:
			state.pad.LT = max(state.pad.LT, v)
		case targetRightTrig:
			state.pad.RT = max(state.pad.RT, v)
		}
	}
	return state, next
}

func earlier(a, b time.Time) time.Time {
	if !b.IsZero() && (a.IsZero() || b.Before(a)) {
		return b
	}
	return a
}

func normalize(v int16) float64 {
	if v < 0 {
		return float64(v) / -math.MinInt16
	}
	return float64(v) / math.MaxInt16
}

func stickValue(v float64) int16 {
	v = min(1, max(-1, v))
	if v < 0 {
		return int16(math.Round(v * -math.MinInt16))
	}
	return int16(math.Round(v * math.MaxInt16))
}

func shape(v vector, a axisOptions) vector {
	if a.InvertX {
		v.x = -v.x
	}
	if a.InvertY {
		v.y = -v.y
	}
	return vector{math.Copysign(shapeAxis(math.Abs(v.x), a), v.x), math.Copysign(shapeAxis(math.Abs(v.y), a), v.y)}
}

func shapeAxis(value float64, a axisOptions) float64 {
	deadzone := float64(a.Deadzone) / 100
	value = min(1, max(0, (value-deadzone)/(1-deadzone)))
	switch a.Curve {
	case curvePrecision:
		value *= value
	case curveAggressive:
		value = math.Sqrt(value)
	}
	return min(1, value*float64(a.Sensitivity)/100)
}

func (state *report) add(a action) {
	switch a.kind {
	case outputXboxButton:
		state.pad.Buttons |= a.code
	case outputXboxTrigger:
		if a.code == 0 {
			state.pad.LT = 255
		} else {
			state.pad.RT = 255
		}
	case outputKey:
		state.keys[a.code/64] |= 1 << (a.code % 64)
	case outputMouseButton:
		state.mouse |= 1 << a.code
	case outputEditor:
		state.editor = true
	}
}
