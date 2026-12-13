package standalone

import (
	"context"
	"strings"
	"testing"
	"time"
)

func testFlightControls() profile {
	p := newProfile("")
	p.Sets = []actionSet{{
		Name: "Flight", Hold: "l4", Second: "x", HoldMS: 250,
		Bindings: map[string]binding{"right": {Output: "a", Mode: modeRapidHeld, Rate: 12}},
	}}
	return p
}

func TestTryShortcutWithoutDevice(t *testing.T) {
	for _, latch := range []bool{false, true} {
		p := testFlightControls()
		p.Sets[0].Latch = latch
		d := startTestFixture(t, p)
		now := time.Unix(1, 0)
		d.chooseExample(1)
		if got := d.sampleAt(now); !got.preview || got.activeSet != 1 || !strings.Contains(got.accessibleText(), "Mouse preview") {
			t.Fatalf("offline selection should be a preview: %+v", got)
		}
		d.tryShortcut(now)
		if got := d.sampleAt(now.Add(249 * time.Millisecond)); got.preview || got.activeSet != 0 || !got.switching || got.actionLabel() != "Keep holding to switch" || !strings.Contains(got.input, "L4") || !strings.Contains(got.input, "X") {
			t.Fatalf("waiting: %+v", got)
		}
		if got := d.sampleAt(now.Add(250 * time.Millisecond)); got.activeSet != 1 || got.output != "" || got.actionLabel() != "Switched to Flight" {
			t.Fatalf("activation: %+v", got)
		}
		if mask, _, _, ok := d.simulationPose(); !ok || mask&p.Sets[0].mask() != p.Sets[0].mask() {
			t.Fatal("held combo not highlighted")
		}
		d.pressAt("right", now.Add(time.Second))
		if got := d.sampleAt(now.Add(1400 * time.Millisecond)); got.output != "Xbox A" || got.rapidCount != 5 || got.rapidRate != 12 || !got.simulated || got.samples != 0 {
			t.Fatalf("repeating: %+v", got)
		}
		d.releaseAt(now.Add(1500 * time.Millisecond))
		d.tryShortcut(now.Add(1600 * time.Millisecond))
		if latch {
			if got := d.sampleAt(now.Add(1700 * time.Millisecond)); got.activeSet != 1 {
				t.Fatal("release undid toggle")
			}
			d.tryShortcut(now.Add(1800 * time.Millisecond))
			d.sampleAt(now.Add(2090 * time.Millisecond))
			d.tryShortcut(now.Add(2200 * time.Millisecond))
		}
		if got := d.sampleAt(now.Add(2250 * time.Millisecond)); got.set != "Base" || got.rapid || got.output != "" || got.actionLabel() != "Back to Base" {
			t.Fatalf("released: %+v", got)
		}
		d.pressAt("right", now.Add(2300*time.Millisecond))
		if got := d.sampleAt(now.Add(2300 * time.Millisecond)); got.output != "Xbox D-pad right" || got.activeSet != 0 || got.rapid {
			t.Fatalf("base controls not restored: %+v", got)
		}
		d.stop()
	}
}

func TestEditorCuesFollowTestLifetime(t *testing.T) {
	p := testFlightControls()
	p.Sets[0].HoldMS = 0
	e := offlineEditor(t, p)
	e.editControlSet(1)
	var cues []switchFeedback
	var lifetime context.Context
	e.play = func(ctx context.Context, n *notifier, c switchFeedback) {
		if n == nil || ctx.Err() != nil {
			t.Fatal("invalid cue receiver")
		}
		lifetime = ctx
		cues = append(cues, c)
	}
	e.command(testButton, 0)
	e.command(testShortcutButton, 0)
	if len(cues) != 1 || e.sample.activeSet != 1 || windowText(e.style.control(testShortcutButton)) != "Release shortcut" {
		t.Fatalf("missing activation: %+v", e.sample)
	}
	e.simulatePress("right")
	if !e.sample.rapid || !strings.Contains(e.sample.accessibleText(), "12 presses per second") {
		t.Fatalf("missing speed: %+v", e.sample)
	}
	e.simulateRelease()
	e.command(testShortcutButton, 0)
	if len(cues) != 2 || cues[0].notice.state != noticeActive || cues[1].notice.state != noticeRestored || e.sample.activeSet != 0 {
		t.Fatal("inconsistent return cues")
	}
	e.command(testShortcutButton, 0)
	old := e.tester.feedback
	e.setMinimized(true)
	old(cues[0])
	if lifetime.Err() == nil || len(cues) != 3 || e.tester != nil || e.timerActive {
		t.Fatal("preview escaped into play")
	}
	e.setMinimized(false)
	e.command(returnToEdit, 0)
	if len(cues) != 3 || e.set != 1 || e.hasChanges() {
		t.Fatal("restoring the editor played a cue or mutated the draft")
	}
}

func TestTryShortcutPreview(t *testing.T) {
	dir := previewDirectory(t)
	p := testFlightControls()
	e := offlineEditor(t, p)
	e.editControlSet(1)
	e.command(testButton, 0)
	snap := func(name string) { captureDialog(t, dir, name, e.style) }
	now := time.Now().Add(-2 * time.Second)
	d := e.tester
	at := func(ms int) time.Time { return now.Add(time.Duration(ms) * time.Millisecond) }
	show := func(ms int, name string) {
		e.sample = d.sampleAt(at(ms))
		e.updateShortcutButton()
		e.refresh(true)
		snap(name)
	}
	show(0, "test-ready")
	d.tryShortcut(now)
	show(100, "test-hold")
	show(400, "test-switched")
	d.pressAt("right", at(500))
	show(1100, "test-repeat")
	d.releaseAt(at(1200))
	d.tryShortcut(at(1300))
	show(1350, "test-return")
}

func TestRapidFinishedCount(t *testing.T) {
	p := newProfile("")
	p.Bindings["a"] = binding{Output: "x", Mode: modeRapidHeld, Rate: 10}
	d := startTestFixture(t, p)
	now := time.Unix(1, 0)
	for _, elapsed := range []time.Duration{210 * time.Millisecond, 275 * time.Millisecond} {
		d.pressAt("a", now)
		off := now.Add(elapsed)
		d.releaseAt(off)
		for _, at := range []time.Time{off, off.Add(recentTest - time.Nanosecond)} {
			got := d.sampleAt(at)
			if got.rapid || got.rapidCount != 0 || got.lastRapidCount != 3 || got.output != "Xbox X" || !got.recent || !strings.Contains(got.accessibleText(), "3 presses") {
				t.Fatalf("final press count disappeared after %v: %+v", elapsed, got)
			}
		}
		if got := d.sampleAt(off.Add(recentTest)); got.lastRapidCount != 0 || got.output != "" || got.recent {
			t.Fatalf("final press count did not expire: %+v", got)
		}
		now = off.Add(2 * recentTest)
		d.pressAt("b", now)
		if got := d.sampleAt(now); got.lastRapidCount != 0 || got.output != "Xbox B" {
			t.Fatalf("count followed the next action: %+v", got)
		}
		d.releaseAt(now)
		now = now.Add(time.Second)
	}
}
