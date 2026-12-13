package standalone

import (
	"math"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/sdl"
)

func rapidHoldProfile(holdMS int) profile {
	p := newProfile("")
	lt := p.axis(leftTrigger)
	lt.Target, lt.Soft, lt.Threshold = targetOff, 20, 75
	rt := p.axis(rightTrigger)
	rt.Target, rt.Soft, rt.Threshold = targetOff, 25, 80
	p.Sets = []actionSet{{
		Name:   "Rapid",
		Hold:   "lb",
		Latch:  false,
		HoldMS: holdMS,
		Axes: map[string]axisOptions{
			"left-trigger":  lt,
			"right-trigger": rt,
		},
		Bindings: map[string]binding{
			"up":      {Output: "up", Mode: modeRapidHeld, Rate: 10},
			"down":    {Output: "a", Mode: modeRapidHeld, Rate: 20},
			"left":    {Output: "key-32", Mode: modeRapidHeld, Rate: 10},
			"right":   {Output: "b", Mode: modeRapidToggle, Rate: 10},
			"lt-soft": {Output: "x", Mode: modeRapidHeld, Rate: 10},
			"lt":      {Output: "lt", Mode: modeRapidHeld, Rate: 20},
			"rt-soft": {Output: "y", Mode: modeRapidToggle, Rate: 10},
			"rt":      {Output: "rt", Mode: modeRapidHeld, Rate: 10},
		},
	}}
	return p
}

func TestMomentaryButtonRapidTransitions(t *testing.T) {
	p := rapidHoldProfile(0)
	if err := p.validate(); err != nil {
		t.Fatal(err)
	}
	e := newEngine(p)
	now := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)

	check := func(ms int, wantSet int, wantButtons uint32, wantKey bool, wantDeadline time.Duration) {
		t.Helper()
		now = now.Add(time.Duration(ms) * time.Millisecond)
		r, next := e.output(now)
		var deadline time.Time
		if wantDeadline > 0 {
			deadline = now.Add(wantDeadline)
		}
		if e.activeSet != wantSet || r.pad.Buttons != wantButtons || (r.keys[0] != 0) != wantKey || !next.Equal(deadline) {
			t.Fatalf("at +%dms: set=%d buttons=%#x keys=%v deadline=%v, want set=%d buttons=%#x key=%v deadline=%v",
				ms, e.activeSet, r.pad.Buttons, r.keys, next, wantSet, wantButtons, wantKey, deadline)
		}
	}

	// Held D-pad up + left in Base transition cleanly to Rapid in Set 1 and restore from OFF-phase.
	e.setButton(sourceIndex["up"], true, now)
	e.setButton(sourceIndex["left"], true, now)
	check(0, 0, xbox360.ButtonDPadUp|xbox360.ButtonDPadLeft, false, 0)

	e.setButton(sourceIndex["lb"], true, now)
	check(0, 1, xbox360.ButtonDPadUp, true, 50*time.Millisecond)
	check(50, 1, 0, false, 50*time.Millisecond) // OFF-phase of 10 Hz rapid

	// Releasing LB during the OFF-phase restores Base held bindings with no stuck key, timer, or LB tap.
	e.setButton(sourceIndex["lb"], false, now)
	check(0, 0, xbox360.ButtonDPadUp|xbox360.ButtonDPadLeft, false, 0)
	if e.shortPulses != 0 {
		t.Fatalf("unexpected short pulse after instant hold release: %#x", e.shortPulses)
	}

	// Re-hold LB and release during the ON-phase; verify exact restoration again.
	e.setButton(sourceIndex["lb"], true, now)
	check(0, 1, xbox360.ButtonDPadUp, true, 50*time.Millisecond)
	e.setButton(sourceIndex["lb"], false, now.Add(10*time.Millisecond))
	check(10, 0, xbox360.ButtonDPadUp|xbox360.ButtonDPadLeft, false, 0)

	// Releasing the normal buttons while inside the set leaves Base completely idle on LB release.
	e.setButton(sourceIndex["lb"], true, now)
	check(0, 1, xbox360.ButtonDPadUp, true, 50*time.Millisecond)
	e.setButton(sourceIndex["up"], false, now)
	e.setButton(sourceIndex["left"], false, now)
	check(0, 1, 0, false, 0)
	e.setButton(sourceIndex["lb"], false, now)
	check(0, 0, 0, false, 0)

	// Pressing down inside Set 1, then releasing LB before releasing down restores Base D-pad down.
	e.setButton(sourceIndex["lb"], true, now)
	check(0, 1, 0, false, 0)
	e.setButton(sourceIndex["down"], true, now)
	check(0, 1, xbox360.ButtonA, false, 25*time.Millisecond)
	check(25, 1, 0, false, 25*time.Millisecond)
	check(25, 1, xbox360.ButtonA, false, 25*time.Millisecond)
	e.setButton(sourceIndex["lb"], false, now)
	check(0, 0, xbox360.ButtonDPadDown, false, 0)
	e.setButton(sourceIndex["down"], false, now)
	check(0, 0, 0, false, 0)

	// Held button entering a Rapid (toggle) binding must not phantom-latch; a fresh press toggles and clears on exit.
	e.setButton(sourceIndex["right"], true, now)
	check(0, 0, xbox360.ButtonDPadRight, false, 0)
	e.setButton(sourceIndex["lb"], true, now)
	check(0, 1, 0, false, 0) // no phantom latch
	e.setButton(sourceIndex["right"], false, now)
	check(0, 1, 0, false, 0)
	e.setButton(sourceIndex["right"], true, now)
	e.setButton(sourceIndex["right"], false, now)
	check(0, 1, xbox360.ButtonB, false, 50*time.Millisecond)
	check(50, 1, 0, false, 50*time.Millisecond)
	check(50, 1, xbox360.ButtonB, false, 50*time.Millisecond)
	e.setButton(sourceIndex["lb"], false, now)
	check(0, 0, 0, false, 0) // rapid toggle cleared cleanly, no stuck pulse
	check(100, 0, 0, false, 0)
}

func TestMomentaryTriggerStagesRapidAndAnalogOff(t *testing.T) {
	p := rapidHoldProfile(0)
	e := newEngine(p)
	now := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)

	pullLT := func(v int16) { e.setAxis(sdl.GamepadAxisLeftTrigger, v, now) }
	pullRT := func(v int16) { e.setAxis(sdl.GamepadAxisRightTrigger, v, now) }
	holdLB := func(down bool) { e.setButton(sourceIndex["lb"], down, now) }

	check := func(ms int, wantSet int, wantLT, wantRT uint8, wantButtons uint32, wantDeadline time.Duration) {
		t.Helper()
		now = now.Add(time.Duration(ms) * time.Millisecond)
		r, next := e.output(now)
		var deadline time.Time
		if wantDeadline > 0 {
			deadline = now.Add(wantDeadline)
		}
		if e.activeSet != wantSet || r.pad.LT != wantLT || r.pad.RT != wantRT || r.pad.Buttons != wantButtons || !next.Equal(deadline) {
			t.Fatalf("at +%dms: set=%d pad=%+v deadline=%v, want set=%d LT=%d RT=%d buttons=%#x deadline=%v",
				ms, e.activeSet, r.pad, next, wantSet, wantLT, wantRT, wantButtons, deadline)
		}
	}

	// Initial held soft LT (50%) in Base produces analog LT=128; holding LB turns analog Off and starts lt-soft Rapid X.
	pullLT(16384)
	check(0, 0, 128, 0, 0, 0)
	holdLB(true)
	check(0, 1, 0, 0, xbox360.ButtonX, 50*time.Millisecond)
	check(50, 1, 0, 0, 0, 50*time.Millisecond)
	check(50, 1, 0, 0, xbox360.ButtonX, 50*time.Millisecond)

	// Crossing into full pull inside Set 1 cancels lt-soft cleanly and starts lt Rapid (20 Hz digital LT).
	pullLT(32767)
	check(0, 1, 255, 0, 0, 25*time.Millisecond)
	check(25, 1, 0, 0, 0, 25*time.Millisecond) // analog is Off so OFF-phase is 0
	check(25, 1, 255, 0, 0, 25*time.Millisecond)

	// Releasing LB during OFF-phase restores exact analog LT=255 with no pending timer or LB tap.
	check(25, 1, 0, 0, 0, 25*time.Millisecond)
	holdLB(false)
	check(0, 0, 255, 0, 0, 0)
	if e.shortPulses != 0 {
		t.Fatalf("unexpected short pulse after trigger transition: %#x", e.shortPulses)
	}

	// Easing from full pull (100%) to soft travel (50%) in analog-only Base, then re-holding LB:
	// Base had no trigger stages, so Set 1 must evaluate the held 50% trigger cleanly as lt-soft Rapid.
	pullLT(16384)
	check(0, 0, 128, 0, 0, 0)
	holdLB(true)
	check(0, 1, 0, 0, xbox360.ButtonX, 50*time.Millisecond)
	check(50, 1, 0, 0, 0, 50*time.Millisecond)

	// Inside Set 1 itself, pulling full and easing back to soft suppresses lt-soft until returning to neutral.
	pullLT(32767)
	check(0, 1, 255, 0, 0, 25*time.Millisecond)
	pullLT(16384)
	check(0, 1, 0, 0, 0, 0)
	pullLT(0)
	check(0, 1, 0, 0, 0, 0)
	pullLT(16384)
	check(0, 1, 0, 0, xbox360.ButtonX, 50*time.Millisecond)
	holdLB(false)
	check(0, 0, 128, 0, 0, 0)
	pullLT(0)
	check(0, 0, 0, 0, 0, 0)

	// Held soft RT entering rt-soft (modeRapidToggle) must not phantom-latch; full RT starts Rapid held and restores analog on release.
	pullRT(16384)
	check(0, 0, 0, 128, 0, 0)
	holdLB(true)
	check(0, 1, 0, 0, 0, 0) // no phantom toggle on rt-soft, analog RT is Off
	pullRT(32767)
	check(0, 1, 0, 255, 0, 50*time.Millisecond)
	check(50, 1, 0, 0, 0, 50*time.Millisecond)
	holdLB(false)
	check(0, 0, 0, 255, 0, 0)
	pullRT(0)
	check(0, 0, 0, 0, 0, 0)
}

func TestMomentaryTriggerThresholdChangesAcrossSets(t *testing.T) {
	now := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)

	t.Run("HigherSetThresholdActivatesSoftStage", func(t *testing.T) {
		p := newProfile("")
		// Base uses default analog trigger (Threshold=70, unassigned stages).
		lt := p.axis(leftTrigger)
		lt.Target, lt.Soft, lt.Threshold = targetOff, 20, 90
		p.Sets = []actionSet{{
			Name: "HighFull", Hold: "lb", Latch: false, HoldMS: 0,
			Axes: map[string]axisOptions{"left-trigger": lt},
			Bindings: map[string]binding{
				"lt-soft": {Output: "x", Mode: modeRapidHeld, Rate: 10},
				"lt":      {Output: "a", Mode: modeRapidHeld, Rate: 20},
			},
		}}
		e := newEngine(p)
		// 80% exceeds Base's 70% threshold, but sits cleanly in Set 1's 20%..90% soft band.
		e.setAxis(sdl.GamepadAxisLeftTrigger, 26214, now)
		if r, _ := e.output(now); r.pad.LT == 0 || r.pad.Buttons != 0 {
			t.Fatalf("base output = %+v", r.pad)
		}
		e.setButton(sourceIndex["lb"], true, now)
		if r, next := e.output(now); r.pad.LT != 0 || r.pad.Buttons != xbox360.ButtonX || next.Sub(now) != 50*time.Millisecond {
			t.Fatalf("set 1 did not activate lt-soft at 80%%: pad=%+v next=%v", r.pad, next)
		}
		e.setButton(sourceIndex["lb"], false, now)
		if r, next := e.output(now); r.pad.LT != 204 || r.pad.Buttons != 0 || !next.IsZero() {
			t.Fatalf("base analog not restored: pad=%+v next=%v", r.pad, next)
		}
	})

	t.Run("LowerSetThresholdRestoresBaseSoftStage", func(t *testing.T) {
		p := newProfile("")
		baseLT := p.axis(leftTrigger)
		baseLT.Soft, baseLT.Threshold = 20, 85
		p.Axes["left-trigger"] = baseLT
		p.Bindings["lt-soft"] = binding{Output: "y", Mode: modeHeld}
		p.Bindings["lt"] = binding{Output: "a", Mode: modeHeld}

		setLT := baseLT
		setLT.Target, setLT.Soft, setLT.Threshold = targetOff, 20, 50
		p.Sets = []actionSet{{
			Name: "LowFull", Hold: "lb", Latch: false, HoldMS: 0,
			Axes: map[string]axisOptions{"left-trigger": setLT},
			Bindings: map[string]binding{
				"lt-soft": {Output: "x", Mode: modeRapidHeld, Rate: 10},
				"lt":      {Output: "b", Mode: modeRapidHeld, Rate: 20},
			},
		}}
		e := newEngine(p)
		// Hold at 60%: soft in Base (Y + analog), full in Set 1 (Rapid B, analog Off).
		e.setAxis(sdl.GamepadAxisLeftTrigger, 19660, now)
		if r, _ := e.output(now); r.pad.LT != 153 || r.pad.Buttons != xbox360.ButtonY {
			t.Fatalf("base soft output = %+v", r.pad)
		}
		e.setButton(sourceIndex["lb"], true, now)
		if r, next := e.output(now); r.pad.LT != 0 || r.pad.Buttons != xbox360.ButtonB || next.Sub(now) != 25*time.Millisecond {
			t.Fatalf("set 1 full output = %+v next=%v", r.pad, next)
		}
		// Releasing LB at 60% must restore Base's lt-soft (Y) and analog LT=153.
		e.setButton(sourceIndex["lb"], false, now)
		if r, next := e.output(now); r.pad.LT != 153 || r.pad.Buttons != xbox360.ButtonY || !next.IsZero() {
			t.Fatalf("base lt-soft not restored after release: pad=%+v next=%v", r.pad, next)
		}
	})

	t.Run("UnchangedTriggerPreservesDeepSuppressionAcrossLayerSwitch", func(t *testing.T) {
		p := newProfile("")
		baseLT := p.axis(leftTrigger)
		baseLT.Soft, baseLT.Threshold = 20, 75
		p.Axes["left-trigger"] = baseLT
		p.Bindings["lt-soft"] = binding{Output: "y", Mode: modeHeld}
		p.Bindings["lt"] = binding{Output: "a", Mode: modeHeld}
		p.Sets = []actionSet{{
			Name: "FaceOnly", Hold: "lb", Latch: false, HoldMS: 0,
			Bindings: map[string]binding{"up": {Output: "up", Mode: modeRapidHeld, Rate: 10}},
		}}
		e := newEngine(p)
		e.setAxis(sdl.GamepadAxisLeftTrigger, 32767, now)
		e.output(now)
		e.setAxis(sdl.GamepadAxisLeftTrigger, 16384, now)
		if r, _ := e.output(now); r.pad.Buttons != 0 {
			t.Fatalf("soft stage fired while returning from full pull: %+v", r.pad)
		}
		e.setButton(sourceIndex["lb"], true, now)
		if r, _ := e.output(now); e.activeSet != 1 || r.pad.Buttons != 0 {
			t.Fatalf("unrelated layer switch spuriously fired lt-soft: set=%d pad=%+v", e.activeSet, r.pad)
		}
	})
}

func TestMomentaryReholdAndCombinations(t *testing.T) {
	now := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)

	t.Run("ChordOrdersAndRehold", func(t *testing.T) {
		for _, reversePress := range []bool{false, true} {
			p := newProfile("")
			p.Sets = []actionSet{{
				Name: "Combo", Hold: "lb", Second: "rb", Latch: false, HoldMS: 0,
				Bindings: map[string]binding{"up": {Output: "a", Mode: modeRapidHeld, Rate: 10}},
			}}
			e := newEngine(p)
			first, second := sourceIndex["lb"], sourceIndex["rb"]
			if reversePress {
				first, second = second, first
			}

			// Tapping one half of the chord alone remains a normal short pulse.
			e.setButton(first, true, now)
			e.setButton(first, false, now.Add(15*time.Millisecond))
			r, next := e.output(now.Add(15 * time.Millisecond))
			if e.activeSet != 0 || r.pad.Buttons == 0 || next.Sub(now.Add(15*time.Millisecond)) != 45*time.Millisecond {
				t.Fatalf("single button tap of chord did not pulse: set=%d pad=%+v next=%v", e.activeSet, r.pad, next)
			}
			now = next
			if r, next = e.output(now); r != (report{}) || !next.IsZero() {
				t.Fatalf("short pulse stuck: %+v %v", r, next)
			}

			// Complete the chord with D-pad up already held, release second, re-hold second, then release both.
			e.setButton(sourceIndex["up"], true, now)
			e.setButton(first, true, now)
			if r, _ := e.output(now); e.activeSet != 0 || r.pad.Buttons != xbox360.ButtonDPadUp {
				t.Fatalf("incomplete chord changed state: set=%d pad=%+v", e.activeSet, r.pad)
			}
			now = now.Add(10 * time.Millisecond)
			e.setButton(second, true, now)
			if r, next := e.output(now); e.activeSet != 1 || r.pad.Buttons != xbox360.ButtonA || next.Sub(now) != 50*time.Millisecond {
				t.Fatalf("chord did not activate rapid: set=%d pad=%+v next=%v", e.activeSet, r.pad, next)
			}
			now = now.Add(50 * time.Millisecond)
			if r, _ := e.output(now); r.pad.Buttons != 0 {
				t.Fatalf("expected rapid off-phase, got %+v", r.pad)
			}

			// Release second while keeping first held -> back to Base without unintended taps.
			e.setButton(second, false, now)
			if r, next := e.output(now); e.activeSet != 0 || r.pad.Buttons != xbox360.ButtonDPadUp || !next.IsZero() || e.shortPulses != 0 {
				t.Fatalf("releasing second failed clean restore: set=%d pad=%+v next=%v pulses=%#x", e.activeSet, r.pad, next, e.shortPulses)

			}

			// Re-hold second while first stays held -> re-enters chord cleanly.
			now = now.Add(20 * time.Millisecond)
			e.setButton(second, true, now)
			if r, next := e.output(now); e.activeSet != 1 || r.pad.Buttons != xbox360.ButtonA || next.Sub(now) != 50*time.Millisecond {
				t.Fatalf("re-holding chord failed: set=%d pad=%+v next=%v", e.activeSet, r.pad, next)
			}

			// Release first, then second -> Base restored with no unintended taps on either chord button.
			now = now.Add(20 * time.Millisecond)
			e.setButton(first, false, now)
			e.setButton(second, false, now)
			if r, next := e.output(now); e.activeSet != 0 || r.pad.Buttons != xbox360.ButtonDPadUp || !next.IsZero() || e.shortPulses != 0 {
				t.Fatalf("releasing both chord buttons leaked tap or timer: set=%d pad=%+v next=%v pulses=%#x", e.activeSet, r.pad, next, e.shortPulses)
			}
		}
	})

	t.Run("ChordBeatsSingleHoldRegardlessOfSetOrder", func(t *testing.T) {
		for _, chordFirst := range []bool{true, false} {
			chord := actionSet{
				Name: "Chord", Hold: "lb", Second: "rb", Latch: false, HoldMS: 0,
				Bindings: map[string]binding{"up": {Output: "b", Mode: modeRapidHeld, Rate: 10}},
			}
			single := actionSet{
				Name: "Single", Hold: "lb", Latch: false, HoldMS: 0,
				Bindings: map[string]binding{"up": {Output: "a", Mode: modeRapidHeld, Rate: 10}},
			}
			p := newProfile("")
			wantChord, wantSingle := 1, 2
			if chordFirst {
				p.Sets = []actionSet{chord, single}
			} else {
				p.Sets = []actionSet{single, chord}
				wantChord, wantSingle = 2, 1
			}
			e := newEngine(p)
			t0 := now
			e.setButton(sourceIndex["up"], true, t0)
			// Both buttons arrive at the identical timestamp t0 (e.g. same HID frame or live seed).
			e.setButton(sourceIndex["lb"], true, t0)
			e.setButton(sourceIndex["rb"], true, t0)
			if r, _ := e.output(t0); e.activeSet != wantChord || r.pad.Buttons != xbox360.ButtonB {
				t.Fatalf("chordFirst=%v: got set=%d buttons=%#x, want chord set=%d ButtonB", chordFirst, e.activeSet, r.pad.Buttons, wantChord)
			}
			// Releasing RB while holding LB falls back to the single-button hold.
			t1 := t0.Add(20 * time.Millisecond)
			e.setButton(sourceIndex["rb"], false, t1)
			if r, _ := e.output(t1); e.activeSet != wantSingle || r.pad.Buttons != xbox360.ButtonA || e.shortPulses != 0 {
				t.Fatalf("chordFirst=%v fallback: got set=%d buttons=%#x pulses=%#x", chordFirst, e.activeSet, r.pad.Buttons, e.shortPulses)
			}
			// Releasing LB returns cleanly to Base.
			t2 := t1.Add(20 * time.Millisecond)
			e.setButton(sourceIndex["lb"], false, t2)
			if r, next := e.output(t2); e.activeSet != 0 || r.pad.Buttons != xbox360.ButtonDPadUp || !next.IsZero() || e.shortPulses != 0 {
				t.Fatalf("chordFirst=%v release: set=%d pad=%+v next=%v pulses=%#x", chordFirst, e.activeSet, r.pad, next, e.shortPulses)
			}
		}
	})

	t.Run("OverlappingIndependentHolds", func(t *testing.T) {
		p := newProfile("")
		p.Sets = []actionSet{
			{Name: "First", Hold: "lb", Latch: false, HoldMS: 0, Bindings: map[string]binding{"up": {Output: "a", Mode: modeRapidHeld, Rate: 10}}},
			{Name: "Second", Hold: "l4", Latch: false, HoldMS: 0, Bindings: map[string]binding{"up": {Output: "x", Mode: modeRapidHeld, Rate: 20}}},
		}
		e := newEngine(p)
		t0 := now
		e.setButton(sourceIndex["up"], true, t0)
		e.setButton(sourceIndex["lb"], true, t0)
		if r, next := e.output(t0); e.activeSet != 1 || r.pad.Buttons != xbox360.ButtonA || next.Sub(t0) != 50*time.Millisecond {
			t.Fatalf("first hold: set=%d pad=%+v next=%v", e.activeSet, r.pad, next)
		}
		t1 := t0.Add(30 * time.Millisecond)
		e.setButton(sourceIndex["l4"], true, t1)
		if r, next := e.output(t1); e.activeSet != 2 || r.pad.Buttons != xbox360.ButtonX || next.Sub(t1) != 25*time.Millisecond {
			t.Fatalf("second hold: set=%d pad=%+v next=%v", e.activeSet, r.pad, next)
		}
		t2 := t1.Add(25 * time.Millisecond)
		e.setButton(sourceIndex["l4"], false, t2)
		if r, next := e.output(t2); e.activeSet != 1 || r.pad.Buttons != xbox360.ButtonA || next.Sub(t2) != 50*time.Millisecond {
			t.Fatalf("return to first hold: set=%d pad=%+v next=%v", e.activeSet, r.pad, next)
		}
		t3 := t2.Add(50 * time.Millisecond)
		e.setButton(sourceIndex["lb"], false, t3)
		if r, next := e.output(t3); e.activeSet != 0 || r.pad.Buttons != xbox360.ButtonDPadUp || !next.IsZero() || e.shortPulses != 0 {
			t.Fatalf("return to base: set=%d pad=%+v next=%v pulses=%#x", e.activeSet, r.pad, next, e.shortPulses)
		}
	})
}

func TestInstantHoldVsOptInDelay(t *testing.T) {
	now := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)

	// Instant hold (HoldMS: 0): activates immediately, quick tap never emits LB short pulse.
	instant := newEngine(rapidHoldProfile(0))
	instant.setButton(sourceIndex["lb"], true, now)
	if r, next := instant.output(now); instant.activeSet != 1 || r != (report{}) || !next.IsZero() {
		t.Fatalf("instant hold did not activate immediately: set=%d report=%+v next=%v", instant.activeSet, r, next)
	}
	instant.setButton(sourceIndex["lb"], false, now.Add(20*time.Millisecond))
	if r, next := instant.output(now.Add(20 * time.Millisecond)); instant.activeSet != 0 || r != (report{}) || !next.IsZero() || instant.shortPulses != 0 {
		t.Fatalf("instant hold emitted unintended tap: set=%d report=%+v next=%v pulses=%#x", instant.activeSet, r, next, instant.shortPulses)
	}

	// Opt-in delay (HoldMS: 200): short press stays in Base and sends a 45ms LB tap;
	// full hold activates at exactly 200ms and converts held inputs to Rapid with analog Off.
	delayed := newEngine(rapidHoldProfile(200))
	delayed.setButton(sourceIndex["up"], true, now)
	delayed.setAxis(sdl.GamepadAxisLeftTrigger, 32767, now)
	if r, next := delayed.output(now); delayed.activeSet != 0 || r.pad.Buttons != xbox360.ButtonDPadUp || r.pad.LT != 255 || !next.IsZero() {
		t.Fatalf("initial base state = %+v next=%v", r.pad, next)
	}

	// Press LB, wait 100ms (< 200ms) -> still Base, deadline is t+200ms.
	delayed.setButton(sourceIndex["lb"], true, now)
	if r, next := delayed.output(now.Add(100 * time.Millisecond)); delayed.activeSet != 0 || r.pad.Buttons != xbox360.ButtonDPadUp || r.pad.LT != 255 || !next.Equal(now.Add(200*time.Millisecond)) {
		t.Fatalf("delayed hold activated early: set=%d pad=%+v next=%v", delayed.activeSet, r.pad, next)
	}

	// Release LB at 100ms -> emits 45ms LB tap alongside held Base inputs, then expires cleanly at 145ms.
	tRel := now.Add(100 * time.Millisecond)
	delayed.setButton(sourceIndex["lb"], false, tRel)
	if r, next := delayed.output(tRel); delayed.activeSet != 0 || r.pad.Buttons != xbox360.ButtonDPadUp|xbox360.ButtonLShoulder || r.pad.LT != 255 || !next.Equal(tRel.Add(45*time.Millisecond)) {
		t.Fatalf("short press under opt-in delay missed LB tap: set=%d pad=%+v next=%v", delayed.activeSet, r.pad, next)
	}

	// Re-press LB during the 45ms short pulse -> cancels old pulse cleanly and arms a fresh 200ms delay.
	tRe := tRel.Add(20 * time.Millisecond)
	delayed.setButton(sourceIndex["lb"], true, tRe)
	if r, next := delayed.output(tRe); delayed.activeSet != 0 || r.pad.Buttons != xbox360.ButtonDPadUp || r.pad.LT != 255 || !next.Equal(tRe.Add(200*time.Millisecond)) || delayed.shortPulses != 0 {
		t.Fatalf("re-press did not cancel short pulse: set=%d pad=%+v next=%v pulses=%#x", delayed.activeSet, r.pad, next, delayed.shortPulses)
	}

	// At 199ms still Base; at 200ms switches to Set 1 -> analog Off, up & lt Rapid start immediately.
	if r, next := delayed.output(tRe.Add(199 * time.Millisecond)); delayed.activeSet != 0 || r.pad.LT != 255 || !next.Equal(tRe.Add(200*time.Millisecond)) {
		t.Fatalf("activated at 199ms: set=%d pad=%+v next=%v", delayed.activeSet, r.pad, next)
	}
	tAct := tRe.Add(200 * time.Millisecond)
	if r, next := delayed.output(tAct); delayed.activeSet != 1 || r.pad.Buttons != xbox360.ButtonDPadUp || r.pad.LT != 255 || next.Sub(tAct) != 25*time.Millisecond {
		t.Fatalf("at 200ms activation: set=%d pad=%+v next=%v", delayed.activeSet, r.pad, next)
	}
	// Verify analog is Off on LT rapid OFF-phase at +25ms.
	if r, next := delayed.output(tAct.Add(25 * time.Millisecond)); delayed.activeSet != 1 || r.pad.Buttons != xbox360.ButtonDPadUp || r.pad.LT != 0 || next.Sub(tAct.Add(25*time.Millisecond)) != 25*time.Millisecond {
		t.Fatalf("at +25ms rapid off-phase: set=%d pad=%+v next=%v", delayed.activeSet, r.pad, next)
	}

	// Release LB after activation -> restores Base cleanly with zero short pulse.
	tDone := tAct.Add(30 * time.Millisecond)
	delayed.setButton(sourceIndex["lb"], false, tDone)
	if r, next := delayed.output(tDone); delayed.activeSet != 0 || r.pad.Buttons != xbox360.ButtonDPadUp || r.pad.LT != 255 || !next.IsZero() || delayed.shortPulses != 0 {
		t.Fatalf("release after delayed activation failed: set=%d pad=%+v next=%v pulses=%#x", delayed.activeSet, r.pad, next, delayed.shortPulses)
	}

	// Releasing LB at the exact 200ms expiration timestamp must consume LB without emitting a tap.
	tEdge := tDone.Add(50 * time.Millisecond)
	delayed.setButton(sourceIndex["lb"], true, tEdge)
	delayed.setButton(sourceIndex["lb"], false, tEdge.Add(200*time.Millisecond))
	if r, next := delayed.output(tEdge.Add(200 * time.Millisecond)); delayed.activeSet != 0 || r.pad.Buttons != xbox360.ButtonDPadUp || r.pad.LT != 255 || !next.IsZero() || delayed.shortPulses != 0 {
		t.Fatalf("release at exact hold boundary leaked tap: set=%d pad=%+v next=%v pulses=%#x", delayed.activeSet, r.pad, next, delayed.shortPulses)
	}
}

func TestLiveTestEngineMomentaryTransitions(t *testing.T) {
	p := rapidHoldProfile(0)
	d := startTestFixture(t, p)
	s := previewSession()

	// Seed already-held D-pad up and 50% LT before opening live test.
	s.live.buttons = 1 << sourceIndex["up"]
	s.live.setAxis(sdl.GamepadAxisLeftTrigger, 16384)
	now := time.Now()
	if next := s.previewDraft(now); !next.IsZero() {
		t.Fatalf("base held inputs scheduled unexpected deadline: %v", next)
	}
	if s.test == nil || s.test.activeSet != 0 {
		t.Fatalf("expected live test engine in Base, got %+v", s.test)
	}
	if got := d.sampleAt(now); got.set != "Base" || got.input != "D-pad up + L2 50%" || got.output != "Xbox D-pad up + Xbox LT 50%" {
		t.Fatalf("initial live test readout = %+v", got)
	}

	// Press LB via SDL event path -> live test engine switches to Set 1 instantly, analog LT turns Off, rapid timers arm.
	s.handleEvent(&sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonLeftShoulder), Down: true})
	tHold := time.Now()
	next := s.previewDraft(tHold)
	if s.test.activeSet != 1 || next.IsZero() || s.test.shortPulses != 0 {
		t.Fatalf("live test did not enter rapid set cleanly: set=%d next=%v pulses=%#x", s.test.activeSet, next, s.test.shortPulses)
	}
	if got := d.sampleAt(tHold); got.set != "Rapid" || got.input != "Left bumper + D-pad up + L2 50%" || got.output != "Xbox X + Xbox D-pad up" {
		t.Fatalf("rapid set readout = %+v", got)
	}

	// Two repeated bindings each produce two presses, with a shared rate.
	nextOff := s.previewDraft(next)
	if s.test.trace.output.report.pad.LT != 0 || nextOff.IsZero() {
		t.Fatalf("expected rapid off-phase with analog LT Off and next deadline, got pad=%+v next=%v", s.test.trace.output.report.pad, nextOff)
	}
	s.previewDraft(nextOff)
	if got := d.sampleAt(nextOff); got.set != "Rapid" || got.output != "Xbox X + Xbox D-pad up" || got.rapidCount != 4 || got.rapidRate != 10 {
		t.Fatalf("second rapid pulse readout = %+v", got)
	}

	// Pull LT to full (100%) in live test -> switches from lt-soft (X) to lt (digital RT/LT rapid) with analog still Off.
	s.handleEvent(&sdl.GamepadAxisEvent{Which: 9, Axis: uint8(sdl.GamepadAxisLeftTrigger), Value: math.MaxInt16})
	tFull := time.Now()
	nextFull := s.previewDraft(tFull)
	if got := d.sampleAt(tFull); got.set != "Rapid" || got.output != "Xbox D-pad up + Xbox LT 100%" || nextFull.IsZero() {
		t.Fatalf("full pull in live test = %+v next=%v", got, nextFull)
	}
	// Advance to LT rapid OFF-phase (+25ms): analog LT must stay 0 while D-pad up is still ON.
	s.previewDraft(nextFull)
	if s.test.trace.output.report.pad.LT != 0 || s.test.trace.output.report.pad.Buttons != xbox360.ButtonDPadUp {
		t.Fatalf("expected LT rapid off-phase with D-pad up still held, got %+v", s.test.trace.output.report.pad)
	}

	// Release LB via SDL event path -> Base restores exact held D-pad up + analog LT 100%, zero deadline, no LB tap.
	s.handleEvent(&sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonLeftShoulder), Down: false})
	tRel := time.Now()
	if next := s.previewDraft(tRel); !next.IsZero() || s.test.activeSet != 0 || s.test.shortPulses != 0 {
		t.Fatalf("live test release left stale state: set=%d next=%v pulses=%#x", s.test.activeSet, next, s.test.shortPulses)
	}
	if got := d.sampleAt(tRel); got.set != "Base" || got.input != "D-pad up + L2 100%" || got.output != "Xbox D-pad up + Xbox LT 100%" {
		t.Fatalf("restored live test readout = %+v", got)
	}
	// Gameplay engine must remain completely untouched by live draft testing.
	if s.engine.activeSet != 0 || s.engine.held != 0 || s.engine.raw != ([6]int16{}) || s.engine.reportButtons != 0 {
		t.Fatalf("live test mutated gameplay engine: set=%d held=%#x raw=%v report=%#x",
			s.engine.activeSet, s.engine.held, s.engine.raw, s.engine.reportButtons)
	}

	// Simulated example for the momentary HoldMS:0 set drives Rapid button and trigger stages and releases cleanly.
	d.chooseExample(1)
	simNow := time.Date(2026, 1, 1, 12, 0, 0, 0, time.UTC)
	d.pressAt("lt-soft", simNow)
	if got := d.sampleAt(simNow); !got.simulated || got.set != "Rapid" || got.output != "Xbox X" {
		t.Fatalf("simulated lt-soft = %+v", got)
	}
	if got := d.sampleAt(simNow.Add(100 * time.Millisecond)); !got.simulated || got.output != "Xbox X" || got.rapidCount != 2 {
		t.Fatalf("simulated lt-soft rapid repeat = %+v", got)
	}
	d.releaseAt(simNow.Add(110 * time.Millisecond))
	if d.sim.activeSet != 1 || d.sim.reportButtons != 0 || !d.sim.deadline.IsZero() {
		t.Fatalf("simulated release left pending rapid state: set=%d report=%#x deadline=%v",
			d.sim.activeSet, d.sim.reportButtons, d.sim.deadline)
	}
}
