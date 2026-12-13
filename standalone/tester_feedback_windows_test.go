package standalone

import (
	"slices"
	"strings"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/sdl"
)

func startFeedbackTestFixture(t testing.TB, p profile) (*draftTester, *[]switchFeedback) {
	t.Helper()
	var cues []switchFeedback
	tester, err := startTestWithFeedback(p, func(c switchFeedback) {
		cues = append(cues, c)
	})
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(tester.stop)
	t.Cleanup(func() { publishLive(0) })
	return tester, &cues
}

func assertNoHardwareOutput(t testing.TB, s *session) {
	t.Helper()
	if s.device == nil || s.device.ViiperDevice != nil || s.device.RealGamepad != nil {
		t.Fatalf("preview session touched real or virtual hardware: %+v", s.device)
	}
	if s.engine.activeSet != 0 || s.engine.held != 0 || s.engine.raw != ([6]int16{}) ||
		s.engine.reportButtons != 0 || s.engine.shortPulses != 0 || s.engine.mouseDelta != (vector{}) {
		t.Fatalf("test input mutated gameplay engine: set=%d held=%#x report=%#x pulses=%#x",
			s.engine.activeSet, s.engine.held, s.engine.reportButtons, s.engine.shortPulses)
	}
	if s.last != (report{}) || s.haveSent || s.sent != (xbox360.InputState{}) {
		t.Fatalf("test input produced real desktop or gamepad output: last=%+v sent=%+v haveSent=%v",
			s.last, s.sent, s.haveSent)
	}
}

func feedbackTestProfile() profile {
	p := newProfile("")
	p.Sets = []actionSet{
		{
			Name:      "Wing",
			Hold:      "lb",
			HoldMS:    0,
			Latch:     false,
			Notice:    1,
			OnSound:   builtInSound,
			OffSound:  strings.Repeat("a", 64),
			Vibration: 2,
			PulseMS:   60,
			Bindings: map[string]binding{
				"up": {Output: "a", Mode: modeHeld},
			},
		},
		{
			Name:      "Cruise",
			Hold:      "rb",
			HoldMS:    500,
			Latch:     true,
			Notice:    2,
			OnSound:   strings.Repeat("b", 64),
			OffSound:  builtInSound,
			Vibration: 1,
			PulseMS:   220,
			Bindings: map[string]binding{
				"up": {Output: "y", Mode: modeHeld},
			},
		},
		{
			Name:      "Mute",
			Hold:      "l4",
			HoldMS:    0,
			Latch:     false,
			Notice:    4,
			OnSound:   "",
			OffSound:  "",
			Vibration: 0,
			Bindings: map[string]binding{
				"up": {Output: "x", Mode: modeHeld},
			},
		},
	}
	return p
}

func TestStartTestWithFeedbackControllerTransitions(t *testing.T) {
	for _, bad := range []profile{
		func() profile {
			p := newProfile("")
			p.Sets = []actionSet{{Name: "Broken", Hold: "lb", Vibration: 99}}
			return p
		}(),
		func() profile {
			p := newProfile("")
			p.Bindings["up"] = binding{Output: "up", Mode: modeRapidHeld, Rate: maxRate + 1}
			return p
		}(),
	} {
		badFired := false
		if d, err := startTestWithFeedback(bad, func(switchFeedback) { badFired = true }); err == nil || d != nil || badFired {
			t.Fatalf("invalid profile accepted or fired cue: d=%v err=%v fired=%v", d, err, badFired)
		}
	}

	p := feedbackTestProfile()
	wingOn := p.Sets[0].cue(true)
	wingOff := p.Sets[0].cue(false)
	cruiseOn := p.Sets[1].cue(true)
	cruiseOff := p.Sets[1].cue(false)
	muteOn := p.Sets[2].cue(true)
	muteOff := p.Sets[2].cue(false)

	d, cues := startFeedbackTestFixture(t, p)
	// Mutating the caller's profile after starting must not affect emitted cues.
	p.Sets[0].Name = "Edited"
	p.Sets[0].OnSound = ""
	p.Sets[0].Vibration = 0

	s := previewSession()
	t0 := time.Now()
	if next := s.previewDraft(t0); !next.IsZero() {
		t.Fatalf("idle preview scheduled deadline: %v", next)
	}
	if len(*cues) != 0 {
		t.Fatalf("initial idle preview emitted cues: %+v", *cues)
	}

	// Momentary hold ("Wing") and clean return to Base without extra LB tap.
	lbDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonLeftShoulder), Down: true}
	lbUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonLeftShoulder), Down: false}
	upDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadUp), Down: true}
	upUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadUp), Down: false}

	before := time.Now()
	s.handleEvent(lbDown)
	s.previewDraft(before)
	if got := d.sampleAt(before); got.set != "Wing" || got.activeSet != 1 {
		t.Fatalf("did not enter Wing: %+v", got)
	}
	// Normal button presses inside the active layer must not re-fire switch cues.
	s.handleEvent(upDown)
	s.previewDraft(before)
	if got := d.sampleAt(before); got.output != "Xbox A" || got.set != "Wing" {
		t.Fatalf("Wing binding = %+v", got)
	}
	s.handleEvent(upUp)
	s.previewDraft(before)
	s.handleEvent(lbUp)
	s.previewDraft(before)
	if s.test.activeSet != 0 || s.test.shortPulses != 0 {
		t.Fatalf("Wing release left activeSet=%d shortPulses=%#x", s.test.activeSet, s.test.shortPulses)
	}
	want := []switchFeedback{wingOn, wingOff}
	if !slices.Equal(*cues, want) {
		t.Fatalf("momentary cues = %+v, want %+v", *cues, want)
	}

	// Delayed toggle ("Cruise", HoldMS=500): short tap stays in Base with no cue.
	rbDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonRightShoulder), Down: true}
	rbUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonRightShoulder), Down: false}

	before = time.Now()
	s.handleEvent(rbDown)
	due := s.previewDraft(before)
	if due.IsZero() || s.test.activeSet != 0 || len(*cues) != len(want) {
		t.Fatalf("delayed toggle activated early: due=%v set=%d cues=%d", due, s.test.activeSet, len(*cues))
	}
	s.handleEvent(rbUp)
	pulseEnd := s.previewDraft(before)
	if pulseEnd.IsZero() || s.test.activeSet != 0 || s.test.shortPulses == 0 || len(*cues) != len(want) {
		t.Fatalf("short RB tap failed: pulseEnd=%v set=%d pulses=%#x cues=%d", pulseEnd, s.test.activeSet, s.test.shortPulses, len(*cues))
	}
	if next := s.previewDraft(pulseEnd); !next.IsZero() || s.test.shortPulses != 0 {
		t.Fatalf("short RB pulse did not clear: next=%v pulses=%#x", next, s.test.shortPulses)
	}

	// Hold RB to exact synthetic deadline -> Cruise ON cue fires once, stays latched on release.
	before = time.Now()
	s.handleEvent(rbDown)
	due = s.previewDraft(before)
	if due.IsZero() {
		t.Fatal("missing delayed toggle deadline")
	}
	s.previewDraft(due.Add(-time.Millisecond))
	if s.test.activeSet != 0 || len(*cues) != len(want) {
		t.Fatalf("delayed toggle fired 1ms early: set=%d cues=%d", s.test.activeSet, len(*cues))
	}
	s.previewDraft(due)
	want = append(want, cruiseOn)
	if s.test.activeSet != 2 || !slices.Equal(*cues, want) {
		t.Fatalf("delayed toggle activation: set=%d cues=%+v, want %+v", s.test.activeSet, *cues, want)
	}
	s.handleEvent(rbUp)
	s.previewDraft(due)
	if s.test.activeSet != 2 || s.test.shortPulses != 0 || len(*cues) != len(want) {
		t.Fatalf("releasing latched RB changed state: set=%d pulses=%#x cues=%d", s.test.activeSet, s.test.shortPulses, len(*cues))
	}

	// Direct layer switch Cruise -> Wing -> Cruise announces destination once per transition.
	before = time.Now()
	s.handleEvent(lbDown)
	s.previewDraft(before)
	want = append(want, wingOn)
	if s.test.activeSet != 1 || !slices.Equal(*cues, want) {
		t.Fatalf("Cruise -> Wing cues = %+v, want %+v", *cues, want)
	}
	s.handleEvent(lbUp)
	s.previewDraft(before)
	want = append(want, cruiseOn)
	if s.test.activeSet != 2 || !slices.Equal(*cues, want) {
		t.Fatalf("Wing -> Cruise cues = %+v, want %+v", *cues, want)
	}

	// Short RB tap while latched stays in Cruise; full 500ms hold toggles back to Base.
	before = time.Now()
	s.handleEvent(rbDown)
	s.previewDraft(before)
	s.handleEvent(rbUp)
	pulseEnd = s.previewDraft(before)
	s.previewDraft(pulseEnd)
	if s.test.activeSet != 2 || len(*cues) != len(want) {
		t.Fatalf("short RB tap unlatched Cruise: set=%d cues=%d", s.test.activeSet, len(*cues))
	}
	before = time.Now()
	s.handleEvent(rbDown)
	dueOff := s.previewDraft(before)
	s.previewDraft(dueOff.Add(-time.Millisecond))
	if s.test.activeSet != 2 || len(*cues) != len(want) {
		t.Fatalf("Cruise toggled off early: set=%d cues=%d", s.test.activeSet, len(*cues))
	}
	s.previewDraft(dueOff)
	want = append(want, cruiseOff)
	if s.test.activeSet != 0 || !slices.Equal(*cues, want) {
		t.Fatalf("Cruise toggle-off cues = %+v, want %+v", *cues, want)
	}
	s.handleEvent(rbUp)
	s.previewDraft(dueOff)
	if s.test.shortPulses != 0 || len(*cues) != len(want) {
		t.Fatalf("Cruise toggle-off release leaked pulse or cue: pulses=%#x cues=%d", s.test.shortPulses, len(*cues))
	}

	// Opted-out set ("Mute"): delivers silent switchFeedback (corner=4, no sound, strength=0).
	if feedbackTestProfile().Sets[2].feedbackSummary() != "Off" {
		t.Fatal("Mute set should report Off feedback summary")
	}
	l4Down := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonLeftPaddle1), Down: true}
	l4Up := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonLeftPaddle1), Down: false}
	before = time.Now()
	s.handleEvent(l4Down)
	s.previewDraft(before)
	s.handleEvent(l4Up)
	s.previewDraft(before)
	want = append(want, muteOn, muteOff)
	if !slices.Equal(*cues, want) {
		t.Fatalf("opted-out Mute cues = %+v, want %+v", *cues, want)
	}
	if muteOn.notice.corner != 4 || muteOn.sound != "" || muteOn.strength != 0 ||
		muteOff.notice.corner != 4 || muteOff.sound != "" || muteOff.strength != 0 {
		t.Fatalf("Mute cues were not silent: on=%+v off=%+v", muteOn, muteOff)
	}
	assertNoHardwareOutput(t, s)

	// Opted-out callback (startDraftTest passes nil) handles transitions silently.
	d.stop()
	silent := startTestFixture(t, feedbackTestProfile())
	before = time.Now()
	s.previewDraft(before)
	s.handleEvent(lbDown)
	s.previewDraft(before)
	if got := silent.sampleAt(before); got.set != "Wing" {
		t.Fatalf("nil-feedback tester did not enter Wing: %+v", got)
	}
	s.handleEvent(lbUp)
	s.previewDraft(before)
	if got := silent.sampleAt(before); got.set != "Base" {
		t.Fatalf("nil-feedback tester did not return to Base: %+v", got)
	}
	assertNoHardwareOutput(t, s)
}

func TestStartTestWithFeedbackMouseAndStopSuppression(t *testing.T) {
	p := feedbackTestProfile()
	p.Sets[1].HoldMS = 250
	wingOn, wingOff := p.Sets[0].cue(true), p.Sets[0].cue(false)
	cruiseOn, cruiseOff := p.Sets[1].cue(true), p.Sets[1].cue(false)

	d, cues := startFeedbackTestFixture(t, p)
	now := time.Date(2026, 6, 1, 12, 0, 0, 0, time.UTC)

	// Mouse pressAt/releaseAt in Automatic mode exercises real hold/return.
	d.pressAt("lb", now)
	if got := d.sampleAt(now); !got.simulated || got.set != "Wing" {
		t.Fatalf("mouse Wing hold = %+v", got)
	}
	now = now.Add(40 * time.Millisecond)
	d.releaseAt(now)
	if got := d.sampleAt(now); got.set != "Base" {
		t.Fatalf("mouse Wing release = %+v", got)
	}
	want := []switchFeedback{wingOn, wingOff}
	if !slices.Equal(*cues, want) {
		t.Fatalf("mouse hold/return cues = %+v, want %+v", *cues, want)
	}

	// Mouse delayed toggle: short tap produces no cue; full 250ms hold latches and toggles off.
	now = now.Add(time.Second)
	d.pressAt("rb", now)
	d.releaseAt(now.Add(100 * time.Millisecond))
	if got := d.sampleAt(now.Add(120 * time.Millisecond)); got.set != "Base" || len(*cues) != len(want) {
		t.Fatalf("mouse short RB tap switched set or fired cue: %+v cues=%d", got, len(*cues))
	}
	now = now.Add(time.Second)
	d.pressAt("rb", now)
	if got := d.sampleAt(now.Add(249 * time.Millisecond)); got.set != "Base" || len(*cues) != len(want) {
		t.Fatalf("mouse delayed toggle fired early: %+v cues=%d", got, len(*cues))
	}
	if got := d.sampleAt(now.Add(250 * time.Millisecond)); got.set != "Cruise" {
		t.Fatalf("mouse delayed toggle did not activate: %+v", got)
	}
	want = append(want, cruiseOn)
	if !slices.Equal(*cues, want) {
		t.Fatalf("mouse delayed toggle ON cues = %+v, want %+v", *cues, want)
	}
	d.releaseAt(now.Add(270 * time.Millisecond))
	if got := d.sampleAt(now.Add(300 * time.Millisecond)); got.set != "Cruise" || len(*cues) != len(want) {
		t.Fatalf("mouse release unlatched Cruise: %+v cues=%d", got, len(*cues))
	}
	now = now.Add(time.Second)
	d.pressAt("rb", now)
	if got := d.sampleAt(now.Add(250 * time.Millisecond)); got.set != "Base" {
		t.Fatalf("mouse delayed toggle did not turn off: %+v", got)
	}
	d.releaseAt(now.Add(270 * time.Millisecond))
	want = append(want, cruiseOff)
	if !slices.Equal(*cues, want) {
		t.Fatalf("mouse delayed toggle OFF cues = %+v, want %+v", *cues, want)
	}

	// chooseExample emits enter cue when simulated press starts the example, and restore cue on exit.
	now = now.Add(time.Second)
	d.chooseExample(1)
	if got := d.sampleAt(now); got.set != "Wing" || len(*cues) != len(want) {
		t.Fatalf("chooseExample(1) before press: %+v cues=%d", got, len(*cues))
	}
	d.pressAt("up", now)
	want = append(want, wingOn)
	if got := d.sampleAt(now); got.output != "Xbox A" || !slices.Equal(*cues, want) {
		t.Fatalf("example 1 first press: %+v cues=%+v", got, *cues)
	}
	d.releaseAt(now.Add(20 * time.Millisecond))
	d.pressAt("down", now.Add(40*time.Millisecond))
	d.releaseAt(now.Add(60 * time.Millisecond))
	if len(*cues) != len(want) {
		t.Fatalf("repeated presses inside example 1 emitted extra cues: %+v", *cues)
	}
	d.chooseExample(2)
	want = append(want, wingOff)
	if !slices.Equal(*cues, want) {
		t.Fatalf("chooseExample(2) did not emit restore cue for example 1: %+v", *cues)
	}
	d.pressAt("up", now.Add(100*time.Millisecond))
	want = append(want, cruiseOn)
	if got := d.sampleAt(now.Add(100 * time.Millisecond)); got.output != "Xbox Y" || !slices.Equal(*cues, want) {
		t.Fatalf("example 2 press: %+v cues=%+v", got, *cues)
	}
	d.releaseAt(now.Add(120 * time.Millisecond))
	d.chooseExample(0)
	want = append(want, cruiseOff)
	if !slices.Equal(*cues, want) {
		t.Fatalf("chooseExample(0) did not emit restore cue for example 2: %+v", *cues)
	}
	d.chooseExample(0)
	if len(*cues) != len(want) {
		t.Fatalf("idle chooseExample(0) emitted cue: %+v", *cues)
	}

	// Suppression after d.stop(): neither controller detach/events nor mouse calls emit cues.
	s := previewSession()
	before := time.Now()
	s.previewDraft(before)
	s.handleEvent(&sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonLeftShoulder), Down: true})
	s.previewDraft(before)
	want = append(want, wingOn)
	if !slices.Equal(*cues, want) {
		t.Fatalf("controller Wing before stop: %+v", *cues)
	}
	d.chooseExample(2)
	d.pressAt("up", now.Add(time.Second))
	want = append(want, cruiseOn)
	if !slices.Equal(*cues, want) {
		t.Fatalf("mouse Cruise before stop: %+v", *cues)
	}

	countBeforeStop := len(*cues)
	d.stop()
	if next := s.previewDraft(time.Now()); !next.IsZero() || s.test != nil {
		t.Fatalf("previewDraft did not detach after stop: next=%v test=%v", next, s.test)
	}
	d.pressAt("lb", now.Add(2*time.Second))
	d.releaseAt(now.Add(2*time.Second + 20*time.Millisecond))
	d.chooseExample(0)
	d.switchFeedback(1, 0)
	if len(*cues) != countBeforeStop {
		t.Fatalf("cues fired after d.stop(): %+v", (*cues)[countBeforeStop:])
	}
	if got := d.sampleAt(now.Add(2 * time.Second)); got != (testSample{}) {
		t.Fatalf("stopped tester returned non-empty sample: %+v", got)
	}

	// Replacing an active tester suppresses cues from the superseded tester.
	d1, cues1 := startFeedbackTestFixture(t, p)
	d1.pressAt("lb", now.Add(3*time.Second))
	if len(*cues1) != 1 {
		t.Fatalf("d1 initial cue count = %d, want 1", len(*cues1))
	}
	d2, cues2 := startFeedbackTestFixture(t, p)
	d1.chooseExample(0)
	d1.releaseAt(now.Add(3*time.Second + 20*time.Millisecond))
	d1.switchFeedback(1, 0)
	if len(*cues1) != 1 {
		t.Fatalf("superseded tester emitted cues: %+v", *cues1)
	}
	d2.pressAt("lb", now.Add(4*time.Second))
	d2.releaseAt(now.Add(4*time.Second + 20*time.Millisecond))
	if !slices.Equal(*cues2, []switchFeedback{wingOn, wingOff}) {
		t.Fatalf("replacement tester cues = %+v", *cues2)
	}
	assertNoHardwareOutput(t, s)
}

func TestRapidReadoutMinMaxRatesSecondaryAndHeld(t *testing.T) {
	for _, tc := range []struct {
		name string
		rate int
	}{
		{"MinRate", minRate},
		{"ElevatedOddRate", 15},
		{"MaxRate", maxRate},
	} {
		t.Run(tc.name, func(t *testing.T) {
			halfPeriod := time.Second / time.Duration(tc.rate*2)
			p := newProfile("")
			p.Bindings["up"] = binding{Output: "up", Also: "key-69", Mode: modeRapidHeld, Rate: tc.rate}
			p.Bindings["y"] = binding{Output: "y", Mode: modeHeld}

			// Controller path: steady readable output across both phases (including deep inside OFF-phase),
			// held secondary control, and clean release during OFF-phase.
			d := startTestFixture(t, p)
			s := previewSession()
			s.previewDraft(time.Now())

			upDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadUp), Down: true}
			upUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadUp), Down: false}
			yDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonNorth), Down: true}
			yUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonNorth), Down: false}

			before := time.Now()
			s.handleEvent(upDown)
			offAt := s.previewDraft(before)
			if offAt.IsZero() {
				t.Fatal("missing rapid half-period deadline")
			}
			got := d.sampleAt(before)
			if got.output != "Xbox D-pad up + Keyboard E" || got.rapidCount != 1 || got.rapidRate != tc.rate || got.recent {
				t.Fatalf("cycle 1 ON = %+v", got)
			}
			if !strings.Contains(got.accessibleText(), "presses per second") {
				t.Fatalf("accessibleText missing rate: %q", got.accessibleText())
			}

			// Advance to OFF-phase: underlying button is released and trace enters quiet, while readout stays steady even past the 120ms hold window.
			on2At := s.previewDraft(offAt)
			if s.test.buttons[sourceIndex["up"]].pressed || s.test.trace.repeat.down != 0 || s.test.trace.quiet.IsZero() || on2At.Sub(offAt) != halfPeriod {
				t.Fatalf("cycle 1 OFF state pressed=%v down=%#x quiet=%v step=%v want=%v",
					s.test.buttons[sourceIndex["up"]].pressed, s.test.trace.repeat.down, s.test.trace.quiet, on2At.Sub(offAt), halfPeriod)
			}
			midOff := offAt.Add(halfPeriod / 2)
			if got := d.sampleAt(midOff); got.output != "Xbox D-pad up + Keyboard E" || got.rapidCount != 1 || got.rapidRate != tc.rate || got.recent {
				t.Fatalf("cycle 1 OFF mid-phase = %+v", got)
			}

			// Press a separate held button ("Y") during OFF-phase: combines cleanly without resetting rapidCount.
			s.handleEvent(yDown)
			if next := s.previewDraft(midOff); !next.Equal(on2At) {
				t.Fatalf("holding Y altered rapid deadline: got %v want %v", next, on2At)
			}
			if got := d.sampleAt(midOff); got.input != "Y + D-pad up" || got.output != "Xbox Y + Xbox D-pad up + Keyboard E" ||
				got.rapidCount != 1 || got.rapidRate != tc.rate || got.recent {
				t.Fatalf("held Y during rapid OFF-phase = %+v", got)
			}

			// Cycle 2 ON-phase with Y still held.
			off2At := s.previewDraft(on2At)

			if got := d.sampleAt(on2At); got.output != "Xbox Y + Xbox D-pad up + Keyboard E" || got.rapidCount != 2 || got.rapidRate != tc.rate || got.recent {
				t.Fatalf("cycle 2 ON with Y held = %+v", got)
			}

			// Cycle 2 OFF-phase: release Y while rapid stays active -> only Y drops, rapidCount preserved.
			on3At := s.previewDraft(off2At)
			s.handleEvent(yUp)
			if next := s.previewDraft(off2At.Add(time.Millisecond)); !next.Equal(on3At) {
				t.Fatalf("releasing Y altered rapid deadline: got %v want %v", next, on3At)
			}
			if got := d.sampleAt(off2At.Add(time.Millisecond)); got.input != "D-pad up" || got.output != "Xbox D-pad up + Keyboard E" ||
				got.rapidCount != 2 || got.rapidRate != tc.rate || got.recent {
				t.Fatalf("after releasing Y during rapid OFF-phase = %+v", got)
			}

			// Cycle 3 ON and OFF, then release D-pad up deep inside OFF-phase.
			off3At := s.previewDraft(on3At)
			if got := d.sampleAt(on3At); got.output != "Xbox D-pad up + Keyboard E" || got.rapidCount != 3 || got.rapidRate != tc.rate {
				t.Fatalf("cycle 3 ON = %+v", got)
			}
			s.previewDraft(off3At)
			relAt := off3At.Add(halfPeriod / 2)
			s.handleEvent(upUp)
			if next := s.previewDraft(relAt); !next.IsZero() {
				t.Fatalf("release during OFF-phase left pending deadline: %v", next)
			}
			if got := d.sampleAt(relAt); got.output != "Xbox D-pad up + Keyboard E" || got.rapidCount != 0 || got.rapidRate != 0 || !got.recent {
				t.Fatalf("immediately after OFF-phase release = %+v", got)
			}
			if got := d.sampleAt(relAt.Add(recentTest)); got != (testSample{set: "Base"}) {
				t.Fatalf("did not expire cleanly after release: %+v", got)
			}
			// Releasing the rapid source while another button stays held clears rapid state without dropping Y.
			before = time.Now()
			s.handleEvent(yDown)
			s.handleEvent(upDown)
			s.previewDraft(before)
			s.handleEvent(upUp)
			if next := s.previewDraft(before); !next.IsZero() {
				t.Fatalf("releasing rapid while Y held left deadline: %v", next)
			}
			if got := d.sampleAt(before); got.input != "Y" || got.output != "Xbox Y" || got.rapidCount != 0 || got.rapidRate != 0 || got.recent {
				t.Fatalf("after releasing rapid with Y still held = %+v", got)
			}
			s.handleEvent(yUp)
			s.previewDraft(before)
			assertNoHardwareOutput(t, s)

			// Mouse path: pressAt/sampleAt across both phases and release.
			dm := startTestFixture(t, p)
			sim := time.Date(2026, 6, 1, 13, 0, 0, 0, time.UTC)
			dm.pressAt("up", sim)
			if got := dm.sampleAt(sim); !got.simulated || got.output != "Xbox D-pad up + Keyboard E" || got.rapidCount != 1 || got.rapidRate != tc.rate {
				t.Fatalf("mouse ON = %+v", got)
			}
			if got := dm.sampleAt(sim.Add(halfPeriod + halfPeriod/2)); !got.simulated || got.output != "Xbox D-pad up + Keyboard E" || got.rapidCount != 1 || got.rapidRate != tc.rate || got.recent {
				t.Fatalf("mouse OFF = %+v", got)
			}
			if got := dm.sampleAt(sim.Add(2 * halfPeriod)); !got.simulated || got.output != "Xbox D-pad up + Keyboard E" || got.rapidCount != 2 || got.rapidRate != tc.rate {
				t.Fatalf("mouse cycle 2 ON = %+v", got)
			}
			dm.releaseAt(sim.Add(2*halfPeriod + time.Millisecond))
			if !dm.sim.deadline.IsZero() {
				t.Fatalf("mouse release left pending deadline: %v", dm.sim.deadline)
			}
			if got := dm.sampleAt(sim.Add(2*halfPeriod + time.Millisecond + recentTest)); got.output != "" || got.rapidCount != 0 || got.rapidRate != 0 {
				t.Fatalf("mouse did not go idle after release: %+v", got)
			}
		})
	}
}

func TestRapidReadoutToggleAndLayerTransitions(t *testing.T) {
	p := newProfile("")
	p.Bindings["up"] = binding{Output: "up", Also: "key-69", Mode: modeRapidHeld, Rate: minRate}
	p.Bindings["x"] = binding{Output: "x", Also: "key-32", Mode: modeRapidToggle, Rate: maxRate}
	p.Bindings["y"] = binding{Output: "y", Mode: modeHeld}
	p.Sets = []actionSet{
		{
			Name:    "Wing",
			Hold:    "lb",
			HoldMS:  0,
			Notice:  1,
			OnSound: builtInSound,
			Bindings: map[string]binding{
				"up": {Output: "a", Also: "key-32", Mode: modeRapidHeld, Rate: maxRate},
				"x":  {Output: "b", Mode: modeRapidToggle, Rate: 10},
			},
		},
		{
			Name:    "Cruise",
			Hold:    "rb",
			HoldMS:  0,
			Latch:   true,
			Notice:  2,
			OnSound: builtInSound,
			Bindings: map[string]binding{
				"up": {Output: "y", Mode: modeHeld},
			},
		},
	}

	wingOn, wingOff := p.Sets[0].cue(true), p.Sets[0].cue(false)
	cruiseOn := p.Sets[1].cue(true)

	d, cues := startFeedbackTestFixture(t, p)
	s := previewSession()
	s.previewDraft(time.Now())

	xDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonWest), Down: true}
	xUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonWest), Down: false}
	yDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonNorth), Down: true}
	yUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonNorth), Down: false}
	upDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadUp), Down: true}
	upUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadUp), Down: false}
	lbDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonLeftShoulder), Down: true}
	lbUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonLeftShoulder), Down: false}
	rbDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonRightShoulder), Down: true}
	rbUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonRightShoulder), Down: false}

	// Rapid toggle: stays active after physical release and past recentTest, with steady output in both phases.
	before := time.Now()
	s.handleEvent(xDown)
	next := s.previewDraft(before)
	s.handleEvent(xUp)
	s.previewDraft(before.Add(time.Millisecond))
	// Step 40 full cycles (80 half-periods = 1600ms > recentTest) using synthetic deadlines.
	now := next
	for step := range 80 {
		now = s.previewDraft(now)
		wantCount := 1 + (step+1)/2
		if got := d.sampleAt(now); got.output != "Xbox X + Keyboard Space" || got.rapidCount != wantCount || got.rapidRate != maxRate || got.recent {
			t.Fatalf("rapid toggle step %d: %+v (want count=%d)", step, got, wantCount)
		}
	}
	// Holding another button while rapid toggle runs merges cleanly and restores on release.
	s.handleEvent(yDown)
	s.previewDraft(now)
	if got := d.sampleAt(now); got.output != "Xbox X + Xbox Y + Keyboard Space" || got.rapidCount != 41 || got.rapidRate != maxRate {
		t.Fatalf("rapid toggle with held Y = %+v", got)
	}
	s.handleEvent(yUp)
	s.previewDraft(now)
	if got := d.sampleAt(now); got.output != "Xbox X + Keyboard Space" || got.rapidCount != 41 || got.rapidRate != maxRate || got.recent {
		t.Fatalf("rapid toggle after releasing Y = %+v", got)
	}
	// Second press toggles rapid off immediately with no stuck output or timer.
	s.handleEvent(xDown)
	if deadline := s.previewDraft(now); !deadline.IsZero() {
		t.Fatalf("rapid toggle-off left deadline: %v", deadline)
	}
	if got := d.sampleAt(now); got.output != "" || got.rapidCount != 0 || got.rapidRate != 0 || got.recent {
		t.Fatalf("rapid toggle-off sample = %+v", got)
	}
	s.handleEvent(xUp)
	s.previewDraft(now)

	// Layer transition: Base rapid (minRate) -> Wing rapid (maxRate) resets rapidCount and switches rate/output.
	before = time.Now()
	s.handleEvent(upDown)
	off1 := s.previewDraft(before)
	on2 := s.previewDraft(off1)
	s.previewDraft(on2)
	if got := d.sampleAt(on2); got.set != "Base" || got.rapidCount != 2 || got.rapidRate != minRate || got.output != "Xbox D-pad up + Keyboard E" {
		t.Fatalf("Base rapid before switch = %+v", got)
	}
	before = time.Now()
	s.handleEvent(lbDown)
	wingOffPhase := s.previewDraft(before)
	if got := d.sampleAt(before); got.set != "Wing" || got.rapidCount != 1 || got.rapidRate != maxRate || got.output != "Xbox A + Keyboard Space" {
		t.Fatalf("Wing rapid after layer switch = %+v", got)
	}
	s.previewDraft(wingOffPhase)
	if got := d.sampleAt(wingOffPhase); got.set != "Wing" || got.rapidCount != 1 || got.rapidRate != maxRate || got.output != "Xbox A + Keyboard Space" {
		t.Fatalf("Wing rapid OFF-phase = %+v", got)
	}

	// Latch Wing's own rapid toggle on X, then release LB back to Base -> toggle clears cleanly without extra actions.
	before = time.Now()
	s.handleEvent(upUp)
	s.previewDraft(before)
	s.handleEvent(xDown)
	s.previewDraft(before)
	s.handleEvent(xUp)
	s.previewDraft(before)
	if got := d.sampleAt(before); got.set != "Wing" || got.output != "Xbox B" || got.rapidCount != 1 || got.rapidRate != 10 {
		t.Fatalf("Wing rapid toggle = %+v", got)
	}
	s.handleEvent(lbUp)
	if deadline := s.previewDraft(before); !deadline.IsZero() || s.test.shortPulses != 0 {
		t.Fatalf("leaving Wing left deadline=%v pulses=%#x", deadline, s.test.shortPulses)
	}
	if got := d.sampleAt(before); got.set != "Base" || got.output != "" || got.rapidCount != 0 || got.rapidRate != 0 {
		t.Fatalf("Base after leaving Wing rapid toggle = %+v", got)
	}

	// Switch from Base rapid into Cruise where "up" is plain held -> rapidCount clears, steady held output remains.
	before = time.Now()
	s.handleEvent(upDown)
	s.previewDraft(before)
	s.handleEvent(rbDown)
	if deadline := s.previewDraft(before); !deadline.IsZero() {
		t.Fatalf("Cruise non-rapid set kept rapid deadline: %v", deadline)
	}
	if got := d.sampleAt(before); got.set != "Cruise" || got.output != "Xbox Y" || got.rapidCount != 0 || got.rapidRate != 0 {
		t.Fatalf("Cruise after switching from Base rapid = %+v", got)
	}
	s.handleEvent(rbUp)
	s.handleEvent(upUp)
	s.previewDraft(before)

	wantCues := []switchFeedback{wingOn, wingOff, cruiseOn}
	if !slices.Equal(*cues, wantCues) {
		t.Fatalf("layer transition cues = %+v, want %+v", *cues, wantCues)
	}
	assertNoHardwareOutput(t, s)
}

func TestRapidReadoutMultiSourceMaskAndSyntheticGaps(t *testing.T) {
	t.Run("SameRateStableMaskSumsRisingEdges", func(t *testing.T) {
		p := newProfile("")
		p.Bindings["up"] = binding{Output: "up", Mode: modeRapidHeld, Rate: maxRate}
		p.Bindings["left"] = binding{Output: "left", Mode: modeRapidHeld, Rate: maxRate}
		d := startTestFixture(t, p)
		s := previewSession()
		s.previewDraft(time.Now())

		before := time.Now()
		s.handleEvent(&sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadUp), Down: true})
		s.handleEvent(&sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadLeft), Down: true})
		next := s.previewDraft(before)
		if got := d.sampleAt(before); got.output != "Xbox D-pad up + Xbox D-pad left" || got.rapidCount != 2 || got.rapidRate != maxRate {
			t.Fatalf("two sources cycle 1 ON = %+v", got)
		}
		// Advance past both sources' OFF edges (handleEvent timestamps may differ by <1ms).
		halfPeriod := time.Second / time.Duration(maxRate*2)
		offAt := next.Add(halfPeriod / 2)
		on2At := s.previewDraft(offAt)
		if s.test.trace.repeat.down != 0 || s.test.trace.quiet.IsZero() ||
			s.test.buttons[sourceIndex["up"]].pressed || s.test.buttons[sourceIndex["left"]].pressed {
			t.Fatalf("expected combined OFF-phase, got down=%#x quiet=%v", s.test.trace.repeat.down, s.test.trace.quiet)
		}
		if got := d.sampleAt(offAt); got.output != "Xbox D-pad up + Xbox D-pad left" || got.rapidCount != 2 || got.rapidRate != maxRate {
			t.Fatalf("two sources cycle 1 OFF = %+v", got)
		}
		// Advance past both sources' second ON edges.
		on2Done := on2At.Add(halfPeriod / 2)
		s.previewDraft(on2Done)
		if got := d.sampleAt(on2Done); got.output != "Xbox D-pad up + Xbox D-pad left" || got.rapidCount != 4 || got.rapidRate != maxRate {
			t.Fatalf("two sources cycle 2 ON = %+v", got)
		}
		assertNoHardwareOutput(t, s)
	})

	t.Run("MixedRatesAndMaskChange", func(t *testing.T) {
		p := newProfile("")
		p.Bindings["up"] = binding{Output: "up", Mode: modeRapidHeld, Rate: minRate}     // 500ms half-period
		p.Bindings["down"] = binding{Output: "down", Mode: modeRapidHeld, Rate: maxRate} // 20ms half-period
		d := startTestFixture(t, p)
		s := previewSession()
		s.previewDraft(time.Now())

		upDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadUp), Down: true}
		downDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadDown), Down: true}
		downUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadDown), Down: false}

		// Start both sources together (minRate=1 and maxRate=25): mixed rate is 0 and rising edges
		// from BOTH sources sum across the stable mask over a full 1s cycle (2 from up + 26 from down = 28).
		before := time.Now()
		s.handleEvent(upDown)
		s.handleEvent(downDown)
		next := s.previewDraft(before)
		got := d.sampleAt(before)
		if got.output != "Xbox D-pad up + Xbox D-pad down" || got.rapidCount != 2 || got.rapidRate != 0 {
			t.Fatalf("mixed mask start = %+v", got)
		}
		if strings.Contains(got.accessibleText(), "presses per second") || !strings.Contains(got.accessibleText(), ". Rapid.") {
			t.Fatalf("mixed rate accessibleText = %q", got.accessibleText())
		}
		upOn2 := s.test.buttons[sourceIndex["up"]].next.Add(500 * time.Millisecond)
		downEnd := s.test.buttons[sourceIndex["down"]].next.Add(980 * time.Millisecond)
		stopAt := upOn2
		if downEnd.After(stopAt) {
			stopAt = downEnd
		}
		cur := before
		for !next.IsZero() && !next.After(stopAt) {
			cur = next
			next = s.previewDraft(cur)
			if sample := d.sampleAt(cur); sample.output != "Xbox D-pad up + Xbox D-pad down" || sample.rapidRate != 0 || sample.recent {
				t.Fatalf("mixed mask unstable at %v: %+v", cur.Sub(before), sample)
			}
		}
		if got := d.sampleAt(cur); got.rapidCount != 28 || got.rapidRate != 0 {
			t.Fatalf("mixed mask 1s rising-edge sum = %+v, want rapidCount=28", got)
		}

		// Step into up's OFF-phase (+500ms after upOn2), then release down while up is OFF:
		// mask narrows to {up}; count resets to bits.OnesCount64(down=0)=0, rate restores to minRate,
		// output stays steady, and up's next rising edge increments count to 1.
		upOff2 := upOn2.Add(500 * time.Millisecond)
		for !next.IsZero() && !next.After(upOff2) {
			cur = next
			next = s.previewDraft(cur)
		}
		if s.test.buttons[sourceIndex["up"]].pressed {
			t.Fatal("expected slow source in OFF-phase before releasing fast source")
		}
		upOn3 := s.test.buttons[sourceIndex["up"]].next
		s.handleEvent(downUp)
		if after := s.previewDraft(cur.Add(time.Millisecond)); !after.Equal(upOn3) {
			t.Fatalf("slow deadline lost after releasing fast source: got %v want %v", after, upOn3)
		}
		if got := d.sampleAt(cur.Add(time.Millisecond)); got.output != "Xbox D-pad up" || !got.rapid || got.rapidCount != 0 || got.rapidRate != minRate || got.recent {
			t.Fatalf("after releasing fast source during slow OFF-phase = %+v", got)
		}
		s.previewDraft(upOn3)
		if got := d.sampleAt(upOn3); got.output != "Xbox D-pad up" || got.rapidCount != 1 || got.rapidRate != minRate {
			t.Fatalf("slow source next rising edge = %+v", got)
		}
		assertNoHardwareOutput(t, s)
	})

	t.Run("ControllerAndMouseSyntheticGaps", func(t *testing.T) {
		p := newProfile("")
		p.Bindings["up"] = binding{Output: "up", Also: "key-69", Mode: modeRapidHeld, Rate: maxRate}
		halfPeriod := time.Second / time.Duration(maxRate*2) // 20ms

		// Controller gaps: jumping across an even number of half-periods (ON -> ON) does not double-count;
		// jumping across an odd number (ON -> OFF) keeps steady output and releases cleanly.
		d := startTestFixture(t, p)
		s := previewSession()
		s.previewDraft(time.Now())

		before := time.Now()
		s.handleEvent(&sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadUp), Down: true})
		firstOff := s.previewDraft(before)
		// Jump 4 half-periods past start (3 half-periods past firstOff): lands in ON-phase.
		evenGap := firstOff.Add(3 * halfPeriod)
		nextOff := s.previewDraft(evenGap)
		if got := d.sampleAt(evenGap); got.output != "Xbox D-pad up + Keyboard E" || got.rapidCount != 1 || got.rapidRate != maxRate {
			t.Fatalf("after ON-to-ON controller gap = %+v", got)
		}
		// Step through OFF -> ON cleanly: count advances to 2.
		nextOn := s.previewDraft(nextOff)
		offAfterOn := s.previewDraft(nextOn)
		if got := d.sampleAt(nextOn); got.rapidCount != 2 || got.output != "Xbox D-pad up + Keyboard E" {
			t.Fatalf("controller resume after even gap = %+v", got)
		}
		// Jump 3 half-periods past nextOn (2 half-periods past offAfterOn): lands in OFF-phase.
		oddGap := offAfterOn.Add(2 * halfPeriod)
		s.previewDraft(oddGap)
		if s.test.buttons[sourceIndex["up"]].pressed || s.test.trace.repeat.down != 0 || s.test.trace.quiet.IsZero() {
			t.Fatalf("expected OFF-phase after odd gap, got pressed=%v down=%#x quiet=%v",
				s.test.buttons[sourceIndex["up"]].pressed, s.test.trace.repeat.down, s.test.trace.quiet)
		}
		if got := d.sampleAt(oddGap); got.output != "Xbox D-pad up + Keyboard E" || got.rapidCount != 2 || got.rapidRate != maxRate || got.recent {
			t.Fatalf("after odd controller gap = %+v", got)
		}
		s.handleEvent(&sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonDpadUp), Down: false})
		if next := s.previewDraft(oddGap.Add(time.Millisecond)); !next.IsZero() {
			t.Fatalf("controller release after gap left deadline: %v", next)
		}
		assertNoHardwareOutput(t, s)

		// Mouse gaps: short multi-cycle gap replays exact edges; huge sleep-like gap hits 256-step cap safely.
		dm := startTestFixture(t, p)
		sim := time.Date(2026, 6, 1, 14, 0, 0, 0, time.UTC)
		dm.pressAt("up", sim)
		// +100ms at 25/s = 5 half-periods: edges at 0 (ON #1), 20 (OFF), 40 (ON #2), 60 (OFF), 80 (ON #3), 100 (OFF).
		if got := dm.sampleAt(sim.Add(100 * time.Millisecond)); !got.simulated || got.output != "Xbox D-pad up + Keyboard E" || got.rapidCount != 3 || got.rapidRate != maxRate || got.recent {
			t.Fatalf("mouse 100ms gap = %+v", got)
		}
		// +10s exceeds the 256-step advance cap: completes bounded work with deadline strictly after now.
		huge := sim.Add(10 * time.Second)
		if got := dm.sampleAt(huge); !got.simulated || got.output != "Xbox D-pad up + Keyboard E" || got.rapidCount < 100 || got.rapidRate != maxRate || !dm.sim.deadline.After(huge) {
			t.Fatalf("mouse 10s bounded gap = %+v deadline=%v", got, dm.sim.deadline)
		}
		dm.releaseAt(huge.Add(5 * time.Millisecond))
		if !dm.sim.deadline.IsZero() {
			t.Fatalf("mouse release after huge gap left deadline: %v", dm.sim.deadline)
		}
		if got := dm.sampleAt(huge.Add(5*time.Millisecond + recentTest)); got.output != "" || got.rapidCount != 0 || got.rapidRate != 0 {
			t.Fatalf("mouse did not go idle after huge gap release: %+v", got)
		}
	})
}
