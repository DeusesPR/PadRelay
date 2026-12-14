package standalone

import (
	"math/bits"
	"sync"
	"sync/atomic"
	"time"

	"padrelay.local/padrelay/sdl"
)

// Only one editor can be open. A request wakes the SDL thread even if no
// controller events are arriving. Nothing polls or wakes during gameplay.
var requestedTest atomic.Pointer[draftTester]
var testSignal struct {
	sync.Mutex
	wake func()
}

func setTestWake(wake func()) {
	testSignal.Lock()
	defer testSignal.Unlock()
	testSignal.wake = wake
	if wake == nil {
		requestedTest.Store(nil)
	}
}

func wakeTest() {
	testSignal.Lock()
	defer testSignal.Unlock()
	if testSignal.wake != nil {
		testSignal.wake()
	}
}

// A draft is immutable for the lifetime of a test. The hardware mapper
// belongs to the SDL thread, the simulated mapper to the editor thread.
// Only the small readout and timing window cross between the two.
type draftTester struct {
	draft       profile
	calibration [maxPlayers]deviceCalibration
	// Fixed before publishing the snapshot to the input thread.
	feedback  func(switchFeedback)
	mu        sync.Mutex
	connected bool
	trace     testTrace
	timing    testTiming

	sim        *testRun
	exampleSet int
	pressed    string
	released   time.Time
	labels     testLabels
}

type testSample struct {
	input, output, set               string
	activeSet, rapidCount, rapidRate int
	lastRapidCount                   int
	latency, peak                    time.Duration
	samples                          int
	recent, simulated, preview       bool
	switching, switched, rapid       bool
}

func startDraftTest(p profile) (*draftTester, error) {
	return startTestWithFeedback(p, nil)
}

func startTestWithFeedback(p profile, play func(switchFeedback)) (*draftTester, error) {
	return startCalibratedTest(p, play, [maxPlayers]deviceCalibration{})
}

func startCalibratedTest(p profile, play func(switchFeedback), calibration [maxPlayers]deviceCalibration) (*draftTester, error) {
	if err := p.validate(); err != nil {
		return nil, err
	}
	t := &draftTester{draft: p.clone(), feedback: play, calibration: calibration}
	requestedTest.Store(t)
	wakeTest()
	return t, nil
}

func (t *draftTester) stop() {
	if t != nil && requestedTest.CompareAndSwap(t, nil) {
		t.sim = nil
		wakeTest()
	}
}

// inputMapper is called only for accepted input from the selected device.
// Each event is followed by one output pass before the next SDL wait.
func (s *session) inputMapper(timestamp uint64) *engine {
	if !s.editing {
		return &s.engine
	}
	if s.selected() {
		recordInputTimestamp(timestamp)
	}
	if s.test == nil {
		return nil
	}
	s.test.timestamp = timestamp
	return &s.test.engine
}

type testRun struct {
	engine
	owner                *draftTester // nil for simulated input
	simulator            *draftTester // editor thread only
	assisted             uint64       // shortcut held for a one-click example
	timestamp            uint64
	trace                testTrace
	deadline             time.Time
	simGyro              bool
	manual, shortcutDown bool // on-screen shortcut currently being tried
}

func (s *session) detachTest() {
	if s.test == nil {
		return
	}
	t := s.test.owner
	s.test = nil
	t.mu.Lock()
	t.connected = false
	t.trace, t.timing = testTrace{}, testTiming{}
	t.mu.Unlock()
}

// previewDraft is entered only while gameplay is paused. It schedules
// exactly the same deadlines as the real mapper, including short pulses,
// held shortcuts, repeating buttons, accelerated mouse movement and gyro expiry.
func (s *session) previewDraft(now time.Time) time.Time {
	if s.device == nil {
		return time.Time{}
	}
	if calibrationWantsGyro() != s.calibratingGyro {
		s.configureGyro()
	}
	want := requestedTest.Load()
	if s.test != nil && s.test.owner != want {
		s.detachTest()
		if want == nil {
			s.configureGyro()
		}
	}
	if want == nil {
		return time.Time{}
	}
	if s.test == nil {
		s.test = &testRun{engine: newEngineWithCalibration(want.draft, want.calibration[s.slot]), owner: want}
		s.test.seed(&s.live, now)
		s.configureGyro()
	}
	return s.test.render(now)
}

func (r *testRun) seed(l *liveState, now time.Time) {
	for mask := l.buttons | l.capsense; mask != 0; mask &= mask - 1 {
		r.setButton(bits.TrailingZeros64(mask), true, now)
	}
	for i, axis := range l.axes {
		r.setAxis(sdl.GamepadAxis(i), axis, now)
	}
	for i := range l.pads {
		if l.pads[i] != 0 {
			r.setPad(i, true, l.fingers[i], now)
		}
	}
}

func (r *testRun) render(now time.Time) time.Time {
	out, next := r.output(now)
	x, y := r.takeMotion()
	// Sample the same monotonic clock as the SDL event immediately after
	// mapping. Never time a timer tick, UI refresh or simulated gesture.
	var mapped uint64
	if r.timestamp != 0 {
		mapped = sdl.GetTicksNS()
	}
	previous := r.trace.set
	r.record(out, x, y, now)
	if t := r.owner; t != nil {
		t.mu.Lock()
		t.connected = true
		t.trace = r.trace
		t.timing.add(now, r.timestamp, mapped)
		t.mu.Unlock()
	}
	if previous != r.activeSet {
		t := r.owner
		if t == nil {
			t = r.simulator
		}
		t.switchFeedback(previous, r.activeSet)
	}
	r.timestamp = 0
	r.deadline = next
	return next
}

// Measure transitions in the mapper rather than polling at display rate.
// Even a press and release between two frames use the same cues as play.
func (t *draftTester) switchFeedback(from, to int) {
	if t == nil || t.feedback == nil || requestedTest.Load() != t {
		return
	}
	if cue, ok := t.draft.switchCue(from, to); ok {
		t.feedback(cue)
	}
}

// SDL sets the common timestamp when it processes the HID report. This
// measures time queued in SDL plus PadRelay's work up to a draft report,
// excluding the radio, the virtual device, game and display. Multiple
// changed controls in a single HID report may share a timestamp.
type testTiming struct {
	entries [64]struct {
		at      time.Time
		elapsed time.Duration
	}
	cursor int
}

const timingWindow = 3 * time.Second

func (w *testTiming) add(now time.Time, event, mapped uint64) {
	if event == 0 || mapped <= event || mapped-event > uint64(timingWindow) {
		return
	}
	e := &w.entries[w.cursor]
	e.at, e.elapsed = now, time.Duration(mapped-event)
	w.cursor = (w.cursor + 1) % len(w.entries)
}

func (w *testTiming) read(now time.Time, s *testSample) {
	for _, e := range w.entries {
		if e.elapsed == 0 || now.Sub(e.at) >= timingWindow {
			continue
		}
		s.latency += e.elapsed
		s.peak = max(s.peak, e.elapsed)
		s.samples++
	}
	if s.samples > 0 {
		s.latency /= time.Duration(s.samples)
	}
}

func (t *draftTester) sample() testSample {
	return t.sampleAt(time.Now())
}

func (t *draftTester) sampleAt(now time.Time) testSample {
	if t == nil || requestedTest.Load() != t {
		return testSample{}
	}
	result := testSample{set: "Base"}
	t.mu.Lock()
	trace, connected := t.trace, t.connected
	if connected {
		t.timing.read(now, &result)
	}
	t.mu.Unlock()
	if !connected && t.exampleSet > 0 && t.sim == nil {
		result.preview = true
		result.set = t.draft.Sets[t.exampleSet-1].Name
		result.activeSet = t.exampleSet
	}
	if t.sim != nil {
		// A real press takes priority once the example has been released.
		// Otherwise let delayed pulses finish and toggles remain active.
		t.sim.advance(now)
		physical := trace.changed.After(t.released) || trace.released.After(t.released)
		finished := now.Sub(t.released) >= recentTest && (t.exampleSet > 0 && !t.sim.manual || !t.sim.pending(now))
		if connected && t.pressed == "" && !t.sim.shortcutDown && (physical || finished) {
			t.sim = nil
		} else {
			trace = t.sim.trace
			result = testSample{set: "Base", simulated: true}
		}
	}
	if trace.set > 0 {
		result.set = t.draft.Sets[trace.set-1].Name
		result.activeSet = trace.set
	}
	t.labels.describe(trace, now, &result)
	return result
}
