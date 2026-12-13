package standalone

import (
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
	e.visible(false, titleLabel, helpLabel, resetButton, doneButton, setList, addGameButton, removeGameButton, newSet, activationButton)
	e.setTesting(true)
	e.visible(true, testPanel, returnToEdit)
	editorSendMessage.Call(e.style.hwnd, 0x28, e.style.control(testButton), 1) // WM_NEXTDLGCTL
	e.resumeTest()
}

func (e *editor) resumeTest() {
	t, err := startDraftTest(*e.profiles.at(e.profile))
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
	e.sample = t.sample()
	e.text(testPanel, e.sample.accessibleText())
	e.refresh(true)
	editorInvalidateRect.Call(e.hwnd.Load(), 0, 1)
	e.syncTestTimer()
}

func (e *editor) pauseTest() {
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
	e.visible(false, testPanel, testSetLabel, testSetList, returnToEdit)
	e.visible(true, addGameButton, setList, newSet)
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
		if sample.input != prev.input || sample.output != prev.output || sample.set != prev.set || sample.simulated != prev.simulated || sample.recent != prev.recent {
			e.text(testPanel, sample.accessibleText())
		} else {
			editorInvalidateRect.Call(e.style.control(testPanel), 0, 0)
		}
	}
	e.syncTestTimer()
}

func (sample testSample) accessibleText() string {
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
	output := sample.output
	if output == "" {
		output = "no output"
	}
	return label + " " + sample.input + ". Mapped action " + output + ". Active set " + sample.set + "."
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
		wrapped(dc, face, r, color, value, false)
	}
	row(s.large, 14, 39, p.text, "Test controls")
	guide := "Press a button on your controller or hold one on the picture."
	if !s.connected {
		guide = "Click and hold a control on the picture to test it."
	}
	if t := s.test.tester; t != nil && t.exampleSet > 0 {
		guide = "Clicks use the chosen set. On your controller, use its shortcut."
	}
	multi(s.small, 57, 43, p.secondary, guide)
	line(103)
	inputTitle, input, output := "Controller input", sample.input, sample.output
	if sample.simulated {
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
	multi(s.heading, 214, 48, result, output)
	row(s.small, 264, 25, p.secondary, "Active set")
	setRect := box(264, 25)
	setRect.left += s.px(82)
	textAt(dc, s.medium, setRect, p.text, sample.set, 2)
	line(301)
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
