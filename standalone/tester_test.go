package standalone

import (
	"math"
	"strings"
	"testing"
	"time"

	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/sdl"
)

func startTestFixture(t testing.TB, p profile) *draftTester {
	t.Helper()
	tester, err := startDraftTest(p)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(tester.stop)
	t.Cleanup(func() { publishLive(0) })
	return tester
}

// A placeholder input device makes session.accepts work without opening
// any hardware, attaching a virtual pad or starting the SDL event loop.
func previewSession() *session {
	p := newProfile("")
	return &session{editing: true, id: 9, device: &input.Device{}, profiles: profileSet{Default: p}, engine: newEngine(p)}
}

func TestDraftTestIsolatedLiveEvents(t *testing.T) {
	p := newProfile("")
	p.Bindings["b"] = binding{Mode: modeHeld, Output: "x", Also: "key-32"}
	d := startTestFixture(t, p)
	delete(p.Bindings, "b")
	s := previewSession()
	now := time.Now()
	s.previewDraft(now)
	ev := &sdl.GamepadButtonEvent{Which: 8, Button: uint8(sdl.GamepadButtonEast), Down: true}
	s.handleEvent(ev)
	s.previewDraft(now)
	if got := d.sampleAt(now); got != (testSample{set: "Base"}) {
		t.Fatalf("wrong controller affected test: %+v", got)
	}
	ev.Which = 9
	s.handleEvent(ev)
	s.previewDraft(now)
	want := testSample{input: "B", output: "Xbox X + Keyboard Space", set: "Base"}
	if got := d.sampleAt(now); got != want {
		t.Fatalf("draft outputs = %+v, want %+v", got, want)
	}
	if out, deadline := s.engine.output(now); out != (report{}) || !deadline.IsZero() || s.last != (report{}) {
		t.Fatal("test event reached gameplay engine")
	}
	ev.Down = false
	s.handleEvent(ev)
	s.previewDraft(now)
	want.recent = true
	if got := d.sampleAt(now.Add(100 * time.Millisecond)); got != want {
		t.Fatalf("short press vanished between UI samples: %+v", got)
	}
	if got := d.sampleAt(now.Add(recentTest)); got != (testSample{set: "Base"}) {
		t.Fatalf("short press did not expire: %+v", got)
	}
	ev.Down = true
	s.handleEvent(ev)
	s.previewDraft(now)
	s.closeDevice()
	if got := d.sampleAt(now); got != (testSample{set: "Base"}) || s.test != nil {
		t.Fatalf("disconnected controller left stale preview: %+v", got)
	}
}

func TestDraftTestShortcutsAndDeadlines(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Arcade", Hold: "back", Second: "r4", HoldMS: 300,
		Bindings: map[string]binding{"b": {Output: "mouse-right", Mode: modeRapidHeld, Rate: 10}}}}
	d := startTestFixture(t, p)
	p.Sets[0].Name = "Edited"
	delete(p.Sets[0].Bindings, "b")
	s := previewSession()
	s.live.buttons = 1<<sourceIndex["back"] | 1<<sourceIndex["r4"]
	now := time.Now()
	due := s.previewDraft(now)
	if due != now.Add(300*time.Millisecond) || d.sampleAt(now).set != "Base" {
		t.Fatal("missing chord hold deadline")
	}
	s.previewDraft(due)
	if got := d.sampleAt(due); got.set != "Arcade" {
		t.Fatalf("shortcut did not activate: %+v", got)
	}
	s.handleEvent(&sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonEast), Down: true})
	next := s.previewDraft(time.Now())
	if got := d.sample(); got.output != "Mouse right button" || next.IsZero() {
		t.Fatalf("rapid output or deadline missing: %+v, %v", got, next)
	}
	next = s.previewDraft(next)
	s.previewDraft(next)
	if got := d.sampleAt(next); got.output != "Mouse right button" || got.rapidCount != 2 {
		t.Fatalf("lost repeated pulse: %+v", got)
	}
	d.stop()
	if next := s.previewDraft(next); !next.IsZero() || s.test != nil || d.sample() != (testSample{}) {
		t.Fatal("stop left pending test state")
	}
}

func TestDraftTestLiveTouchMotionAndGyro(t *testing.T) {
	p := newProfile("")
	p.Axes["left-pad"] = axisOptions{Target: targetMouse, Sensitivity: 100, Curve: curveLinear}
	p.Axes["gyro"] = axisOptions{Target: targetRightStick, Sensitivity: 100, Curve: curveLinear}
	p.Bindings["lg-touch"] = binding{Mode: modeHeld, Output: "key-32"}
	d := startTestFixture(t, p)
	s := previewSession()
	now := time.Now()
	s.live.setPad(0, true, 0.501, 0.501)
	s.previewDraft(now)
	if s.test.pads[0].position != s.live.fingers[0] {
		t.Fatal("initial touch rounded to display position")
	}
	s.handleEvent(&sdl.GamepadTouchpadEvent{Which: 9, X: 0.75, Y: 0.501})
	s.previewDraft(now)
	if got := d.sampleAt(now); got.input != "Left pad touch" || got.output != "Mouse move → 199" {
		t.Fatalf("touch result = %+v", got)
	}
	s.handleEvent(&sdl.GamepadTouchpadEvent{Which: 9, BaseEvent: sdl.BaseEvent{Type: sdl.EventTypeGamepadTouchpadUp}})
	s.handleEvent(&sdl.GamepadCapSenseEvent{Which: 9, Sensor: sdl.GamepadCapSenseLeftGrip, Down: true})
	s.handleEvent(&sdl.GamepadAxisEvent{Which: 9, Axis: uint8(sdl.GamepadAxisRightTrigger), Value: 16384})
	s.handleEvent(&sdl.GamepadSensorEvent{Which: 9, Sensor: int32(sdl.SensorTypeGyroscope), Data1: -3.5, SensorTimestamp: 3})
	s.previewDraft(now)
	if got := d.sampleAt(now); got.input != "Left grip touch + R2 50% + Gyro" || got.output != "Keyboard Space + Xbox RT 50% + Xbox right stick → 100%" {
		t.Fatalf("motion outputs = %+v", got)
	}
	if s.engine.held != 0 || s.engine.raw != ([6]int16{}) || s.engine.gyroStamp != 0 || s.engine.mouseDelta != (vector{}) {
		t.Fatal("draft motion changed gameplay state")
	}
}

func TestDraftTestTimingWindow(t *testing.T) {
	var w testTiming
	var got testSample
	now := time.Now()
	w.add(now, 0, 123)
	w.add(now, 100, 99)
	w.add(now, 100, 100)
	w.add(now, 1, 2+uint64(timingWindow))
	w.read(now, &got)
	if got != (testSample{}) {
		t.Fatal("invalid timestamps yielded a reading", got)
	}
	for i := range 65 {
		w.add(now, 1, uint64(i)+2)
	}
	w.read(now, &got)
	if got.samples != 64 || got.latency != 33 || got.peak != 65 {
		t.Fatalf("rolling window = %+v", got)
	}
	got = testSample{}
	w.read(now.Add(timingWindow), &got)
	if got != (testSample{}) {
		t.Fatal("stale timing did not expire", got)
	}
}

func TestDraftTestMouseAndControllerStaySeparate(t *testing.T) {
	p := newProfile("")
	p.Bindings["b"] = binding{Mode: modeHeld, Output: "x"}
	d := startTestFixture(t, p)
	s := previewSession()
	now := time.Now()
	s.live.buttons = 1 << sourceIndex["a"]
	s.previewDraft(now)
	d.timing.add(now, 100, 200)
	d.pressAt("b", now)
	if got := d.sampleAt(now); got.output != "Xbox X" || !got.simulated || got.samples != 0 || got.latency != 0 {
		t.Fatalf("simulated input mixed with physical input: %+v", got)
	}
	d.releaseAt(now)
	if got := d.sampleAt(now.Add(recentTest)); got.output != "Xbox A" || got.simulated || got.latency != 100 || got.samples != 1 {
		t.Fatalf("did not return to controller: %+v", got)
	}
	s.detachTest()
	if got := d.sampleAt(now); got != (testSample{set: "Base"}) {
		t.Fatalf("detached controller retained timing: %+v", got)
	}
}

func TestDraftTestOfflineGestures(t *testing.T) {
	p := newProfile("")
	p.Bindings["b"] = binding{Mode: modeLong, Delay: 400, Output: "x"}
	p.Bindings["a"] = binding{Mode: modeTap, Delay: 300, Output: "key-32"}
	p.Axes["right-trigger"] = axisOptions{Target: targetOff, Sensitivity: 100, Curve: curveLinear, Soft: 24, Threshold: 25}
	p.Bindings["rt-soft"] = binding{Mode: modeHeld, Output: "mouse-left"}
	p.Bindings["rt"] = binding{Mode: modeHeld, Output: "rt"}
	d := startTestFixture(t, p)
	now := time.Now()
	d.pressAt("b", now)
	if got := d.sampleAt(now.Add(399 * time.Millisecond)); got.output != "" {
		t.Fatalf("early output: %+v", got)
	}
	now = now.Add(400 * time.Millisecond)
	d.releaseAt(now)
	if got := d.sampleAt(now); got.output != "Xbox X" || !got.simulated || !got.recent {
		t.Fatalf("missing long press: %+v", got)
	}
	for _, tc := range []struct{ id, input, output string }{
		{"a", "A", "Keyboard Space"},
		{"rt-soft", "R2 24%", "Mouse left button"},
		{"rt", "R2 100%", "Xbox RT 100%"},
		{"left-stick", "Left stick → 100%", "Xbox left stick → 100%"},
		{"rs-up", "Right stick ↑ 100%", "Xbox right stick ↑ 100%"},
		{"lpad-click", "Left pad click", ""},
	} {
		now = now.Add(time.Second)
		d.pressAt(tc.id, now)
		d.releaseAt(now.Add(time.Millisecond))
		got := d.sampleAt(now.Add(2 * time.Millisecond))
		if got.input != tc.input || got.output != tc.output || !got.simulated || got.latency != 0 {
			t.Errorf("%s = %+v", tc.id, got)
		}
	}
}

func TestDraftTestRejectsInvalidBindings(t *testing.T) {
	p := newProfile("")
	p.Bindings["b"] = binding{Output: "a", Mode: modeRapidHeld, Rate: 0}
	if d, err := startDraftTest(p); err == nil || d != nil {
		t.Fatal("invalid rate must be rejected before compilation")
	}
}

func TestDraftTestSimulationBetweenUIFrames(t *testing.T) {
	p := newProfile("")
	p.Bindings["a"] = binding{Mode: modeDouble, Delay: minDelay, Output: "x"}
	p.Bindings["b"] = binding{Mode: modeRapidHeld, Rate: maxRate, Output: "b"}
	d := startTestFixture(t, p)
	now := time.Now()
	d.pressAt("a", now)
	d.releaseAt(now.Add(5 * time.Millisecond))
	if got := d.sampleAt(now.Add(120 * time.Millisecond)); got.output != "Xbox X ×2" || !got.recent {
		t.Fatalf("double press lost between UI frames: %+v", got)
	}
	now = now.Add(time.Second)
	d.pressAt("b", now)
	if got := d.sampleAt(now.Add(90 * time.Millisecond)); got.output != "Xbox B" || got.rapidCount != 3 {
		t.Fatalf("repeated presses between UI frames: %+v", got)
	}
	d.releaseAt(now.Add(95 * time.Millisecond))
	if got := d.sampleAt(now.Add(time.Hour)); got.output != "" || got.samples != 0 {
		t.Fatalf("simulated input did not go idle: %+v", got)
	}
}

func TestDraftTestEveryControlReleases(t *testing.T) {
	d := startTestFixture(t, newProfile(""))
	now := time.Now()
	for _, part := range parts {
		for _, page := range part.pages {
			d.pressAt(page, now)
			if got := d.sampleAt(now); got.input == "" || !got.simulated || got.latency != 0 {
				t.Errorf("no simulated input for %s: %+v", page, got)
			}
			d.releaseAt(now.Add(100 * time.Millisecond))
			now = now.Add(2 * time.Second)
			if got := d.sampleAt(now); got.input != "" || got.output != "" || d.sim.held != 0 {
				t.Fatalf("%s stuck after simulated release: %+v", page, got)
			}
		}
	}
}

func TestDraftTestGameplayStillUsesSavedProfile(t *testing.T) {
	p := newProfile("")
	p.Bindings["b"] = binding{Mode: modeToggle, Output: "x"}
	d := startTestFixture(t, p)
	s := previewSession()
	s.previewDraft(time.Now())
	ev := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonEast), Down: true}
	s.handleEvent(ev)
	s.previewDraft(time.Now())
	if got := d.sample(); got.output != "Xbox X" {
		t.Fatalf("draft inactive: %+v", got)
	}
	d.stop()
	s.editing = false
	s.detachTest()
	s.handleEvent(ev)
	out, _ := s.engine.output(time.Now())
	want := report{}
	want.add(actions[actionIndex["b"]])
	if out != want || s.test != nil || d.sample() != (testSample{}) {
		t.Fatal("a simulated latch or the draft mapping reached gameplay")
	}
}

func TestDraftTestRestingGripDoesNotMaskTaps(t *testing.T) {
	d := startTestFixture(t, newProfile(""))
	s := previewSession()
	now := time.Now()
	s.live.capsense = 1<<sourceIndex["lg-touch"] | 1<<sourceIndex["rs-touch"]
	s.previewDraft(now)
	if got := d.sampleAt(now); !strings.Contains(got.input, "Left grip touch") {
		t.Fatalf("grip was not visible on its own: %+v", got)
	}
	d.pressAt("a", now)
	d.releaseAt(now.Add(time.Millisecond))
	ev := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonEast), Down: true}
	s.handleEvent(ev)
	s.previewDraft(now.Add(2 * time.Millisecond))
	ev.Down = false
	s.handleEvent(ev)
	s.previewDraft(now.Add(3 * time.Millisecond))
	got := d.sampleAt(now.Add(33 * time.Millisecond))
	if got.simulated || got.input != "B" || got.output != "Xbox B" || !got.recent {
		t.Fatalf("grip or previous example hid a hardware tap: %+v", got)
	}
}

func TestDraftTestPartialTriggerAndRestart(t *testing.T) {
	p := newProfile("")
	p.Axes["right-trigger"] = axisOptions{Target: targetOff, Sensitivity: 100, Curve: curveLinear, Soft: 15, Threshold: 85}
	p.Bindings["rt-soft"] = binding{Mode: modeHeld, Output: "mouse-right"}
	p.Bindings["rt"] = binding{Mode: modeRapidToggle, Rate: 25, Output: "rt"}
	d := startTestFixture(t, p)
	s := previewSession()
	s.live.setAxis(sdl.GamepadAxisRightTrigger, 16384)
	now := time.Now()
	if deadline := s.previewDraft(now); !deadline.IsZero() {
		t.Fatalf("ordinary held trigger scheduled needless wake: %v", deadline)
	}
	if got := d.sampleAt(now); got.input != "R2 50%" || got.output != "Mouse right button" {
		t.Fatalf("partly-held trigger when test starts: %+v", got)
	}
	s.handleEvent(&sdl.GamepadAxisEvent{Which: 9, Axis: uint8(sdl.GamepadAxisRightTrigger), Value: math.MaxInt16})
	if deadline := s.previewDraft(time.Now()); deadline.IsZero() {
		t.Fatal("rapid trigger has no deadline")
	}
	s.handleEvent(&sdl.GamepadAxisEvent{Which: 9, Axis: uint8(sdl.GamepadAxisRightTrigger), Value: 0})
	s.previewDraft(time.Now())
	d.stop()
	if deadline := s.previewDraft(time.Now()); !deadline.IsZero() {
		t.Fatal("rapid trigger kept running after stop")
	}
	reopened := startTestFixture(t, p)
	if deadline := s.previewDraft(time.Now()); !deadline.IsZero() || reopened.sample() != (testSample{set: "Base"}) {
		t.Fatal("stale latch or trigger activation followed the next test")
	}
}

func TestDraftTestSimulateDirectionOnClick(t *testing.T) {
	p := newProfile("")
	p.Axes["right-pad"] = axisOptions{Target: targetClickPad, Sensitivity: 100, Curve: curveLinear}
	d := startTestFixture(t, p)
	d.tap("rpad-up")
	if got := d.sample(); got.input != "Right pad click" || got.output != "Xbox D-pad up" {
		t.Fatalf("direction on click was not pressed: %+v", got)
	}
}

func TestDraftTestSimulationPose(t *testing.T) {
	p := newProfile("")
	p.Axes["left-trigger"] = axisOptions{Target: targetLeftTrig, Sensitivity: 100, Curve: curveLinear, Soft: 1, Threshold: 2}
	d := startTestFixture(t, p)
	publishSample(liveConnected|1<<sourceIndex["a"], 35<<40, 123)
	for _, tc := range []struct {
		id, highlight string
		pos           uint64
		sticks        uint32
	}{
		{"b", "b", 0, 0},
		{"lt-soft", "lt", 1 << 32, 0},
		{"rt", "rt", 100 << 40, 0},
		{"left-stick", "ls-touch", 0, 100},
		{"rs-up", "rs-touch", 0, 156 << 24},
		{"rpad-right", "rpad-touch", (100 | 50<<8) << 16, 0},
		{"ls", "ls", 0, 0},
	} {
		d.press(tc.id)
		mask, pos, stick, ok := d.simulationPose()
		if !ok || mask != 1<<sourceIndex[tc.highlight] || pos != tc.pos || stick != tc.sticks {
			t.Errorf("example %s gave mask %#x, position %#x, sticks %#x, ok %v", tc.id, mask, pos, stick, ok)
		}
		d.release()
		if _, _, _, ok := d.simulationPose(); ok {
			t.Errorf("%s stayed down on the photo", tc.id)
		}
	}
	if liveSnapshot.Load() != liveConnected|1<<sourceIndex["a"] || livePosition.Load() != 35<<40 || liveSticks.Load() != 123 {
		t.Fatal("example pose overwrote the physical controller")
	}
}

func TestDraftTestToggleKeepsSourceUntilSwitchedOff(t *testing.T) {
	p := newProfile("")
	p.Bindings["b"] = binding{Mode: modeToggle, Output: "x"}
	d := startTestFixture(t, p)
	now := time.Now()
	s := previewSession()
	s.previewDraft(now)
	d.pressAt("b", now)
	d.releaseAt(now)
	now = now.Add(10 * time.Second)
	if got := d.sampleAt(now); got.input != "B" || got.output != "Xbox X" || !got.recent {
		t.Fatalf("held toggle lost its source: %+v", got)
	}
	d.pressAt("b", now)
	if got := d.sampleAt(now); got.input != "B" || got.output != "" || got.recent {
		t.Fatalf("toggling off retained a stale result: %+v", got)
	}
}

func TestDraftTestDelayedPulseSurvivesHardwareIdle(t *testing.T) {
	p := newProfile("")
	p.Bindings["b"] = binding{Mode: modeDouble, Output: "x", Delay: 2000}
	d := startTestFixture(t, p)
	now := time.Now()
	s := previewSession()
	s.previewDraft(now)
	d.pressAt("b", now)
	d.releaseAt(now.Add(time.Millisecond))
	if got := d.sampleAt(now.Add(1750 * time.Millisecond)); !got.simulated {
		t.Fatalf("lost pending second pulse while controller idle: %+v", got)
	}
	if got := d.sampleAt(now.Add(2 * time.Second)); !got.simulated || got.input != "B" || got.output != "Xbox X ×2" {
		t.Fatalf("delayed simulated pulse missing: %+v", got)
	}
}

func TestDraftTestCrossMappedStickNoise(t *testing.T) {
	p := newProfile("")
	p.Axes["left-stick"] = axisOptions{Target: targetRightStick, Sensitivity: 1, Curve: curveLinear, InvertX: true}
	p.Axes["right-stick"] = axisOptions{Target: targetLeftStick, Sensitivity: 100, Curve: curveLinear}
	d := startTestFixture(t, p)
	s := previewSession()
	s.live.setAxis(sdl.GamepadAxisLeftX, math.MaxInt16)
	s.live.setAxis(sdl.GamepadAxisRightY, 350)
	s.previewDraft(time.Now())
	if got := d.sample(); got.input != "Left stick → 100%" || got.output != "Xbox right stick ← 1%" {
		t.Fatalf("noise hid the direction or intentional 1%% output: %+v", got)
	}
}

func TestDraftTestConcurrentReadout(t *testing.T) {
	d := startTestFixture(t, newProfile(""))
	s := previewSession()
	done := make(chan struct{})
	go func() {
		defer close(done)
		for n := range 1000 {
			s.handleEvent(&sdl.GamepadAxisEvent{Which: 9, Axis: uint8(sdl.GamepadAxisLeftY), Value: int16(n * math.MaxInt16 / 1000)})
			s.previewDraft(time.Now())
			if n%100 == 0 {
				s.detachTest()
			}
		}
	}()
	for i := range 1000 {
		if i%100 == 0 {
			d.tap("b")
		}
		_ = d.sample()
	}
	<-done
}

func BenchmarkDraftPreview(b *testing.B) {
	d := startTestFixture(b, newProfile(""))
	s := previewSession()
	s.previewDraft(time.Now())
	ev := &sdl.GamepadAxisEvent{Which: 9, Axis: uint8(sdl.GamepadAxisRightTrigger)}
	b.ReportAllocs()
	for b.Loop() {
		ev.Value = (ev.Value + 543) & math.MaxInt16
		ev.Timestamp = sdl.GetTicksNS()
		s.handleEvent(ev)
		s.previewDraft(time.Now())
	}
	if d.sample().samples == 0 {
		b.Fatal("no measured events")
	}
}

func BenchmarkDraftReadout(b *testing.B) {
	for _, tc := range []struct {
		name              string
		buttons, contacts uint64
	}{
		{"Idle", 0, 0},
		{"RestingHands", 0, 1<<sourceIndex["lg-touch"] | 1<<sourceIndex["rg-touch"]},
		{"HeldButton", 1 << sourceIndex["b"], 0},
	} {
		b.Run(tc.name, func(b *testing.B) {
			d := startTestFixture(b, newProfile(""))
			s := previewSession()
			s.live.buttons, s.live.capsense = tc.buttons, tc.contacts
			if next := s.previewDraft(time.Now()); !next.IsZero() {
				b.Fatal("unnecessary timer during idle test")
			}
			b.ReportAllocs()
			for b.Loop() {
				_ = d.sample()
			}
		})
	}
}
