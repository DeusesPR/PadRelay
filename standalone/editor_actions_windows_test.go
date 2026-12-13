package standalone

import (
	"math"
	"strings"
	"testing"
	"time"

	"padrelay.local/padrelay/sdl"
)

func TestBrowseActionsWithoutAssigning(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	for _, key := range []string{"b", "l4", "rt"} {
		e.canvas.onSelect(key)
		for _, id := range []int{groupXbox, groupMouse, groupKey, buttonMore, buttonLess, groupXbox} {
			e.command(id, 0)
			e.syncDraft()
			if e.dirty {
				t.Fatalf("browsing %s with %d changed the profile", key, id)
			}
		}
	}
	e.canvas.onSelect("l4")
	e.command(groupKey, 0)
	e.send(outputList, cbSetCurSel, 1, 0)
	e.command(outputList, selectChanged)
	before := e.panel.choice
	e.send(outputList, cbSetCurSel, 0, 0)
	e.command(outputList, selectChanged)
	if before == 0 || e.panel.choice != before || e.selection(outputList) != 1 {
		t.Fatal("keyboard placeholder lost the previous selection")
	}
	e.command(quickX, 0)
	e.command(rapidPress, 0)
	e.command(buttonMore, 0)
	if label := windowText(e.style.control(buttonLess)); !strings.Contains(label, "Xbox X") {
		t.Fatalf("advanced panel hid its action (%q)", label)
	}
	e.syncDraft()
	if got := e.current().binding(sourceIndex["l4"]); got.Output != "x" || got.Mode != modeRapidHeld {
		t.Fatalf("wrong remap: %+v", got)
	}
	e.command(resetButton, 0)
	e.syncDraft()
	if e.dirty {
		t.Fatal("reset left a change")
	}
}

func TestTriggerActionResetAndRapid(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	clickView(t, e.backCanvas, "rt")
	e.command(quickX, 0)
	e.syncDraft()
	if e.current().axis(rightTrigger).Target != targetOff {
		t.Fatal("new unrelated action also sent the original trigger")
	}
	e.command(doneButton, 0)
	clickView(t, e.backCanvas, "rt")
	e.command(resetButton, 0)
	e.syncDraft()
	if e.dirty || e.current().axis(rightTrigger).Target != targetRightTrig {
		t.Fatal("reset left the trigger disabled")
	}
	e.command(rapidPress, 0)
	e.text(rateEdit, "20")
	e.syncDraft()
	p := e.current()
	if b := p.binding(sourceIndex["rt"]); b.Output != "rt" || b.Mode != modeRapidHeld || b.Rate != 20 {
		t.Fatalf("one-click Rapid did not assign the trigger: %+v", b)
	}
	if p.axis(rightTrigger).Target != targetRightTrig {
		t.Fatal("lost partial pull below full threshold")
	}
	clock := time.Unix(5, 0)
	m := newEngine(p)
	m.setAxis(sdl.GamepadAxisRightTrigger, math.MaxInt16/2, clock)
	if out, _ := m.output(clock); out.pad.RT < 126 || out.pad.RT > 128 {
		t.Fatalf("partial pull = %d", out.pad.RT)
	}
	m.setAxis(sdl.GamepadAxisRightTrigger, math.MaxInt16, clock)
	for n := range 8 {
		v, next := m.output(clock)
		if v.pad.RT != []uint8{255, 0}[n%2] || next.Sub(clock) != 25*time.Millisecond {
			t.Fatalf("phase %d = %d, next in %s", n, v.pad.RT, next.Sub(clock))
		}
		clock = next
	}
	m.setAxis(sdl.GamepadAxisRightTrigger, 0, clock)
	if out, next := m.output(clock); out.pad.RT != 0 || !next.IsZero() {
		t.Fatal("trigger did not return to neutral")
	}
}

func TestRapidOnlyReplacesMatchingTrigger(t *testing.T) {
	for _, tc := range []struct {
		name, primary, secondary string
		target                   axisTarget
		offLT, offRT             uint8
	}{
		{"separate output", "a", "", targetLeftTrig, 255, 0},
		{"other trigger", "rt", "", targetLeftTrig, 255, 0},
		{"secondary", "a", "lt", targetLeftTrig, 0, 0},
		{"crossmapped", "rt", "", targetRightTrig, 0, 0},
		{"independent analog", "lt", "", targetRightTrig, 0, 255},
	} {
		t.Run(tc.name, func(t *testing.T) {
			p := newProfile("")
			a := p.axis(leftTrigger)
			a.Target = tc.target
			p.Axes["left-trigger"] = a
			p.Bindings["lt"] = binding{Output: tc.primary, Also: tc.secondary, Mode: modeRapidHeld, Rate: 10}
			e := newEngine(p)
			now := time.Now()
			e.setAxis(sdl.GamepadAxisLeftTrigger, math.MaxInt16, now)
			on, due := e.output(now)
			off, next := e.output(due)
			if on == off || off.pad.LT != tc.offLT || off.pad.RT != tc.offRT || off.pad.Buttons != 0 || next.Sub(due) != 50*time.Millisecond {
				t.Fatalf("on %+v off %+v", on.pad, off.pad)
			}
		})
	}
}

func TestShortcutCancelAndSave(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	shown := func(id int) bool {
		v, _, _ := getWindowLong.Call(e.style.control(id), ^uintptr(15))
		return v&0x10000000 != 0
	}
	for _, cancel := range []int{cancelButton, resetButton} {
		e.command(newSet, 0)
		e.syncDraft()
		if e.selection(holdList) != -1 || !e.creatingSet || e.selection(switchList) != 0 || windowText(e.style.control(holdEdit)) != "0" {
			t.Fatal("new set should start with an empty, immediate hold shortcut")
		}
		if shown(saveProfiles) || shown(playButton) || shown(saveAndPlay) || shown(revertButton) {
			t.Fatal("draft actions compete with picking the shortcut")
		}
		clickView(t, e.canvas, "b")
		e.syncDraft()
		if shown(saveProfiles) || shown(revertButton) || !shown(doneButton) || !shown(resetButton) {
			t.Fatal("finish or cancel the shortcut before offering global actions")
		}
		if !e.dirty || !e.creatingSet {
			t.Fatal("shortcut was not staged")
		}
		e.command(cancel, 0)
		if !shown(saveProfiles) || e.dirty || e.activating || len(e.profiles.Default.Sets) != 0 || e.set != 0 || e.detail {
			t.Fatal("cancel did not roll back the unfinished set")
		}
	}
	e.command(newSet, 0)
	clickView(t, e.canvas, "x")
	e.text(nameEdit, "Passenger")
	saves := 0
	e.save = func(p profileSet) error { saves++; return p.validate() }
	e.command(saveProfiles, 0)
	if e.dirty || e.creatingSet || e.activating || e.set != 1 || saves != 1 || e.profiles.Default.Sets[0].Hold != "x" {
		t.Fatal("saving did not finish the new set")
	}
	e.command(activationButton, 0)
	e.command(cancelButton, 0)
	if e.activating || e.detail || e.set != 1 || !shown(saveProfiles) || e.dirty {
		t.Fatal("Esc should return from an existing shortcut to its map")
	}
}

func TestPlayAvailableAfterEdits(t *testing.T) {
	prev := liveOutput.Load()
	t.Cleanup(func() { liveOutput.Store(prev) })
	e := offlineEditor(t, newProfile(""))
	shown := func(id int) bool {
		v, _, _ := getWindowLong.Call(e.style.control(id), ^uintptr(15))
		return v&0x10000000 != 0
	}
	clickView(t, e.backCanvas, "l5")
	e.command(quickY, 0)
	e.syncDraft()
	if shown(saveAndPlay) || !shown(saveProfiles) {
		t.Fatal("offline editing must still support saving")
	}
	publishLive(liveConnected)
	publishOutputStatus(outputReady)
	e.refresh(true)
	if !shown(saveAndPlay) || !shown(saveProfiles) || !shown(revertButton) || shown(playButton) {
		t.Fatal("connected draft lacks explicit save and play choices")
	}
	e.command(testButton, 0)
	e.save = func(p profileSet) error { return p.validate() }
	e.command(saveProfiles, 0)
	if !e.testing || e.dirty || !shown(playButton) || shown(saveAndPlay) || !strings.Contains(windowText(e.style.control(setHint)), "Minimize") {
		t.Fatal("saving in Test must show how to resume gameplay")
	}
}

func TestMinimizeWithUnsavedChanges(t *testing.T) {
	for _, tc := range []struct {
		name            string
		choice          int
		minimize, saved bool
	}{
		{"save and minimize", 6, true, true},
		{"keep draft", 7, true, false},
		{"stay in editor", 2, false, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			calls := stubPrompt(t, tc.choice)
			e, saves := draftEditor(t)
			if e.confirmMinimize() != tc.minimize || (*saves == 1) != tc.saved || e.hasChanges() == tc.saved || *calls != 1 {
				t.Fatalf("prompts %d, saves %d, draft %v", *calls, *saves, e.hasChanges())
			}
			if e.profiles.Default.Bindings["r5"].Output != "b" {
				t.Fatal("minimizing discarded the current draft")
			}
			if !tc.minimize {
				e.command(windowMinimize, 0)
				editorSendMessage.Call(e.hwnd.Load(), 0x112, 0xf020, 0)
				if *calls != 3 || e.canvas.suspended {
					t.Fatal("a minimize button bypassed Cancel")
				}
			}
		})
	}
}
