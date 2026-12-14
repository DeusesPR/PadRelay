package standalone

import (
	"context"
	"fmt"
	"time"
)

const testerTimer = 0x7112

type testView struct {
	testing, wasDetail, wasActivating bool
	timerActive                       bool
	tester                            *draftTester
	sample                            testSample
	nextTiming                        time.Time
	testFrame                         mapBitmap
	play                              func(context.Context, *notifier, switchFeedback)
	stopCues                          context.CancelFunc
}

func (e *editor) setTesting(on bool) {
	e.testing = on
	for _, m := range e.views() {
		if m != nil {
			m.testing = on
		}
	}
}

func (e *editor) enterTest() {
	if e.testing {
		return
	}
	e.wasDetail, e.wasActivating = e.detail, e.activating
	e.stopCapture()
	e.setDetail(false)
	e.setDetail(true)
	e.visible(false, titleLabel, helpLabel, resetButton, doneButton, setList, setHeading, addGameButton, removeGameButton, newSet, activationButton)
	e.setTesting(true)
	e.visible(true, testPanel, returnToEdit)
	editorSendMessage.Call(e.style.hwnd, 0x28, e.style.control(testButton), 1) // WM_NEXTDLGCTL
	e.resumeTest()
}

func playTestCue(ctx context.Context, n *notifier, c switchFeedback) {
	if ctx.Err() == nil {
		c.play(ctx, n, editorDevice.Load())
	}
}

func (e *editor) resumeTest() {
	// Only the interactive editor supplies an output sink. Cancel it on
	// minimize or exit so a queued notice cannot leak into gameplay.
	var output func(switchFeedback)
	if play := e.play; play != nil {
		ctx, stop := context.WithCancel(e.ctx)
		e.stopCues = stop
		n := &notifier{}
		output = func(c switchFeedback) {
			if ctx.Err() == nil {
				play(ctx, n, c)
			}
		}
	}
	t, err := startCalibratedTest(*e.profiles.at(e.profile), output, e.profiles.Calibration)
	if err != nil {
		e.exitTest(false)
		profileError(e.hwnd.Load(), err)
		return
	}
	e.tester = t
	hasSets := len(t.draft.Sets) > 0
	e.visible(hasSets, testSetLabel, testSetList)
	if hasSets {
		e.send(testSetList, cbResetContent, 0, 0)
		e.add(testSetList, "Automatic")
		for _, set := range t.draft.Sets {
			e.add(testSetList, set.Name)
		}
		e.send(testSetList, cbSetCurSel, uintptr(e.set), 0)
		t.chooseExample(e.set)
	}
	e.updateShortcutButton()
	e.sample = t.sample()
	e.text(testPanel, e.sample.accessibleText())
	e.refresh(true)
	editorInvalidateRect.Call(e.hwnd.Load(), 0, 1)
	e.syncTestTimer()
}

func (e *editor) pauseTest() {
	if e.stopCues != nil {
		e.stopCues()
		e.stopCues = nil
	}
	if e.tester == nil {
		return
	}
	e.releasePresses()
	e.tester.stop()
	e.testFrame.close()
	e.tester, e.sample, e.nextTiming = nil, testSample{}, time.Time{}
	e.syncTestTimer()
}

// Hardware updates can arrive independently of the button overlay. Offline,
// only scheduled gestures and fading results need a periodic sample.
func (e *editor) syncTestTimer() {
	active := e.tester != nil && e.connected
	if e.tester != nil && e.tester.sim != nil {
		r := e.tester.sim
		fading := e.sample.recent && (!r.trace.quiet.IsZero() || r.trace.output == (testOutput{}))
		active = active || !r.deadline.IsZero() || fading
	}
	if active == e.timerActive {
		return
	}
	if active {
		id, _, _ := startMotion.Call(e.hwnd.Load(), testerTimer, 33, 0)
		e.timerActive = id != 0
	} else {
		endMotion.Call(e.hwnd.Load(), testerTimer)
		e.timerActive = false
	}
}

func (e *editor) exitTest(restore bool) {
	if !e.testing {
		return
	}
	e.pauseTest()
	e.setTesting(false)
	editorSendMessage.Call(e.style.hwnd, 0x28, e.style.control(editorHome), 1)
	e.visible(false, testPanel, testSetLabel, testSetList, testShortcutButton, returnToEdit)
	e.visible(true, addGameButton, setList, setHeading, newSet)
	e.show(removeGameButton, e.profile > 0)
	e.setDetail(false)
	e.loadSets()
	if restore && e.wasDetail {
		if e.wasActivating {
			e.openActivation()
		} else {
			e.choose(e.part, e.page)
		}
	}
	editorInvalidateRect.Call(e.hwnd.Load(), 0, 1)
}

func (e *editor) updateShortcutButton() {
	t := e.tester
	enabled := t != nil && t.exampleSet > 0
	e.show(testShortcutButton, enabled)
	if enabled {
		label := "Hold shortcut"
		if t.sim != nil && t.sim.shortcutDown {
			label = "Release shortcut"
		}
		e.text(testShortcutButton, label)
	}
	editorInvalidateRect.Call(e.style.control(testPanel), 0, 0)
}

func (e *editor) updateTest() {
	if e.tester == nil || e.style == nil {
		return
	}
	sample := e.tester.sample()
	// Keep button presses responsive, but let people read the numbers.
	// Changes to the internal sample count alone never need a repaint.
	if sample.samples > 0 {
		now := time.Now()
		sample.samples = 1
		if e.sample.samples > 0 && now.Before(e.nextTiming) {
			sample.latency, sample.peak = e.sample.latency, e.sample.peak
		} else {
			e.nextTiming = now.Add(250 * time.Millisecond)
			sample.latency, sample.peak = displayLatency(sample.latency), displayLatency(sample.peak)
		}
	}
	if sample != e.sample {
		// The native control exposes each new input and its result to
		// screen readers. Timing updates alone should not interrupt them.
		prev := e.sample
		e.sample = sample
		if sample.input != prev.input || sample.output != prev.output || sample.set != prev.set || sample.switched != prev.switched || sample.switching != prev.switching || sample.lastRapidCount != prev.lastRapidCount || sample.rapidRate != prev.rapidRate || sample.rapid != prev.rapid || sample.simulated != prev.simulated || sample.preview != prev.preview || sample.recent != prev.recent {
			e.text(testPanel, sample.accessibleText())
		} else {
			editorInvalidateRect.Call(e.style.control(testPanel), 0, 0)
		}
	}
	e.syncTestTimer()
}

// A shortcut acts inside PadRelay. Keep it separate from the output sent
// to the game so the readout never implies a second game button press.
func (sample testSample) actionLabel() string {
	switch {
	case sample.switching:
		return "Keep holding to switch"
	case sample.switched && sample.activeSet == 0:
		return "Back to Base"
	case sample.switched:
		return "Switched to " + sample.set
	default:
		return sample.output
	}
}

// A selection previews the edited bindings for the mouse. The controller
// always uses real shortcuts, independent of the selection.
func (v *testView) guide(connected bool) string {
	t, sample := v.tester, v.sample
	if t != nil && t.exampleSet > 0 {
		set := t.draft.Sets[t.exampleSet-1]
		if t.sim != nil && t.sim.manual {
			if t.sim.shortcutDown {
				if sample.switching {
					return fmt.Sprintf("Holding %s. The set switches after %d ms.", set.shortcutName(), set.HoldMS)
				}
				if set.Latch {
					return "Holding " + set.shortcutName() + ". Release and hold again to toggle back."
				}
				return "Holding " + set.shortcutName() + ". Choose Release shortcut to return to Base."
			}
			if set.Latch && sample.activeSet > 0 {
				return "The set stays on. Choose Hold shortcut again to switch it off."
			}
			return "Clicks use the active set. Choose Hold shortcut to switch again."
		}
		if sample.preview || sample.simulated {
			return "Click to try this set. Hold shortcut simulates " + set.shortcutName() + "."
		}
	}
	if t != nil && len(t.draft.Sets) > 0 {
		if sample.activeSet > 0 && sample.activeSet <= len(t.draft.Sets) {
			return t.draft.Sets[sample.activeSet-1].description()
		}
		if t.exampleSet > 0 {
			return "Use " + t.draft.Sets[t.exampleSet-1].shortcutName() + " on the controller or choose Hold shortcut."
		}
		return "Try a shortcut on the controller or choose a set above to test with the mouse."
	}
	if connected {
		return "Press a button on your controller or hold one on the picture."
	}
	return "Click and hold a control on the picture to test it."
}

func (sample testSample) accessibleText() string {
	if sample.preview {
		return "Mouse preview of " + sample.set + ". Waiting for input."
	}
	label := "Controller input"
	if sample.simulated {
		label = "Simulated input"
	}
	if sample.recent {
		label = "Last " + label
	}
	if sample.input == "" {
		return "Waiting for input. Active set " + sample.set + "."
	}
	output := sample.actionLabel()
	if output == "" {
		output = "no output"
	}
	if sample.rapid {
		output += ". Rapid"
		if sample.rapidRate > 0 {
			output += fmt.Sprintf(", %d presses per second", sample.rapidRate)
		}
	}
	if sample.lastRapidCount > 0 {
		output += ". Rapid stopped. " + pressTotal(sample.lastRapidCount)
	}
	return label + " " + sample.input + ". Mapped action " + output + ". Active set " + sample.set + "."
}

func pressTotal(count int) string {
	if count == 1 {
		return "1 press"
	}
	return fmt.Sprintf("%d presses", count)
}

func displayLatency(d time.Duration) time.Duration {
	if d < 10*time.Microsecond {
		return time.Nanosecond
	}
	return d.Round(10 * time.Microsecond)
}

func (e *editor) simulatePress(id string) {
	if e.tester == nil {
		return
	}
	// Let a player try the exact page they just edited, e.g. the soft
	// pull of a trigger or movement instead of a stick click.
	if e.wasDetail && !e.wasActivating && parts[e.part].id == id {
		id = parts[e.part].pages[e.page]
	}
	// Clicking the shortcut itself should exercise both edges. An
	// assisted example would otherwise already have that button down.
	if n := e.tester.exampleSet; n > 0 {
		set := e.tester.draft.Sets[n-1]
		if set.Hold == id || set.Second == id {
			e.tester.chooseExample(0)
			e.send(testSetList, cbSetCurSel, 0, 0)
			e.updateShortcutButton()
		}
	}
	e.tester.press(id)
	e.updateTest()
	e.refresh(true)
}

func (e *editor) simulateRelease() {
	if e.tester == nil {
		return
	}
	e.tester.release()
	e.updateTest()
	e.refresh(true)
}

func (e *editor) simulateTap(id string) {
	if n := indexOfPart(id); n >= 0 {
		e.rear = parts[n].side(e.rear)
		e.followSide()
	}
	e.simulatePress(id)
	e.simulateRelease()
}

func indexOfPart(id string) int {
	for i, p := range parts {
		if p.id == id {
			return i
		}
	}
	return -1
}

func formatLatency(d time.Duration) string {
	if d <= 0 {
		return "—"
	}
	if d < 10*time.Microsecond {
		return "<0.01 ms"
	}
	return fmt.Sprintf("%.2f ms", float64(d)/float64(time.Millisecond))
}

// Present the completed readout in one copy. A press changes many rows at
// once, and direct drawing can expose an empty or partly drawn sidebar.
func (s *editorStyle) paintTestPanel(hwnd, dc uintptr, r editorRect) {
	frame := &s.test.testFrame
	if s.test.tester != nil && (frame.dc == 0 || frame.width != r.right || frame.height != r.bottom) {
		frame.close()
		*frame = newMapBitmap(dc, r.right, r.bottom)
	}
	target := frame.dc
	if target == 0 {
		target = dc
	}
	s.drawTestResults(target, r)
	if focus, _, _ := editorGetFocus.Call(); focus == hwnd && s.keyboardFocus() {
		s.fill(target, s.palette.accent, editorRect{0, 0, s.px(2), r.bottom})
	}
	if target != dc {
		mapBitBlt.Call(dc, 0, 0, uintptr(r.right), uintptr(r.bottom), target, 0, 0, mapSRCCopy)
	}
}

// Values may span two lines for chords and multi-output mappings. Keep
// timing local to the app and omit readings for the on-screen controller.
func (s *editorStyle) drawTestResults(dc uintptr, r editorRect) {
	p, sample := s.palette, s.test.sample
	s.fill(dc, p.sidebar, r)
	pad := s.px(23)
	box := func(y, h int32) editorRect {
		return editorRect{pad, s.px(y), r.right - pad, s.px(y + h)}
	}
	line := func(y int32) {
		rect := box(y, 1)
		rect.bottom = rect.top + 1
		s.fill(dc, p.line, rect)
	}
	row := func(face uintptr, y, h int32, c editorColor, value string) {
		textAt(dc, face, box(y, h), c, value, 0)
	}
	multi := func(face uintptr, y, h int32, color editorColor, value string) {
		r := box(y, h)
		if face == s.heading && textWidth(dc, face, value) > r.right-r.left {
			face = s.medium
		}
		wrapped(dc, face, r, color, value, false)
	}
	row(s.large, 14, 39, p.text, "Test controls")
	multi(s.small, 57, 43, p.secondary, s.test.guide(s.connected))
	line(103)
	inputTitle, input, output := "Controller input", sample.input, sample.actionLabel()
	if sample.simulated || sample.preview || !s.connected {
		inputTitle = "Simulated input"
	}
	if sample.recent {
		inputTitle = "Last input"
		if sample.simulated {
			inputTitle = "Last simulated input"
		}
	}
	value, result := p.text, p.live
	if input == "" {
		input = "Waiting for input…"
		value = p.secondary
	}
	if output == "" {
		output = "No output"
		result = p.secondary
	}
	row(s.small, 114, 22, p.secondary, inputTitle)
	multi(s.heading, 138, 48, value, input)
	row(s.small, 190, 22, p.secondary, "Mapped action")
	height := int32(48)
	if sample.rapid || sample.lastRapidCount > 0 {
		height = 39
	}
	multi(s.heading, 214, height, result, output)
	if sample.rapid || sample.lastRapidCount > 0 {
		rapid, count := "Rapid", sample.rapidCount
		if sample.lastRapidCount > 0 {
			rapid, count = "Rapid stopped", sample.lastRapidCount
		} else if sample.rapidRate > 0 {
			rapid += fmt.Sprintf("  ·  %d per second", sample.rapidRate)
		}
		r := box(253, 23)
		r.right -= s.px(126)
		textAt(dc, s.small, r, p.live, rapid, 0)
		r = box(253, 23)
		r.left = r.right - s.px(130)
		textAt(dc, s.small, r, p.text, pressTotal(count), 2)
	}
	setTitle := "Active set"
	if sample.preview {
		setTitle = "Preview set"
	}
	row(s.small, 276, 23, p.secondary, setTitle)
	setRect := box(276, 23)
	setRect.left += s.px(94)
	setColor := p.text
	if sample.activeSet > 0 {
		setColor = p.live
	}
	textAt(dc, s.medium, setRect, setColor, sample.set, 2)
	line(304)
	row(s.heading, 312, 29, p.text, "Input latency in PadRelay")
	if sample.samples > 0 && !sample.simulated && s.connected {
		a := box(350, 23)
		b := a
		b.left = (a.right+a.left)/2 + s.px(6)
		a.right = b.left - s.px(12)
		textAt(dc, s.small, a, p.secondary, "Average", 0)
		textAt(dc, s.small, b, p.secondary, "Peak", 0)
		a.top, b.top, a.bottom, b.bottom = s.px(374), s.px(374), s.px(404), s.px(404)
		textAt(dc, s.heading, a, p.live, formatLatency(sample.latency), 0)
		textAt(dc, s.heading, b, p.text, formatLatency(sample.peak), 0)
	} else {
		how := "Move a stick or press a button to measure recent input."
		if !s.connected {
			how = "Connect a controller to measure input latency."
		} else if sample.simulated {
			how = "On-screen presses have no hardware timing."
		}
		multi(s.normal, 352, 49, p.secondary, how)
	}
	multi(s.small, 412, 62, p.secondary, "Time from input reaching PadRelay to mapped output. Excludes wireless, game and display delays.")
}
