package standalone

import (
	"math"
	"slices"
	"strings"
	"testing"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/sdl"
)

func TestBrowseActionsWithoutAssigning(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	for _, key := range []string{"b", "l4", "rt"} {
		e.canvas.onSelect(key)
		for _, id := range []int{groupXbox, groupMouse, groupKey, groupApp, buttonMore, buttonLess, groupXbox} {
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

func comboItemText(e *editor, id, index int) string {
	const cbGetLBTextLen, cbGetLBText = 0x0149, 0x0148
	n := e.send(id, cbGetLBTextLen, uintptr(index), 0)
	if n == ^uintptr(0) {
		return ""
	}
	buf := make([]uint16, n+1)
	e.send(id, cbGetLBText, uintptr(index), uintptr(unsafe.Pointer(&buf[0])))
	return windows.UTF16ToString(buf[:n])
}

func TestOpenEditorActionAssignAndReset(t *testing.T) {
	if actionTiles[openEditorTile-quickA].action != "open-editor" {
		t.Fatal("openEditorTile does not refer to open-editor")
	}
	e := offlineEditor(t, newProfile(""))
	isVisible := func(id int) bool {
		v, _, _ := getWindowLong.Call(e.style.control(id), ^uintptr(15))
		return v&wsVisible != 0
	}

	// Click Steam button, browse PadRelay without dirtying, then assign.
	clickView(t, e.canvas, "guide")
	e.command(groupApp, 0)
	e.syncDraft()
	if e.dirty || !isVisible(openEditorTile) || e.style.selectedAction == openEditorTile {
		t.Fatal("browsing PadRelay should show the unselected Open PadRelay editor tile without dirtying")
	}
	e.command(openEditorTile, 0)
	e.syncDraft()
	if !e.dirty || e.panel.choice != actionIndex["open-editor"] || e.style.selectedAction != openEditorTile {
		t.Fatal("clicking Open PadRelay editor did not assign it")
	}
	if got := windowText(e.style.control(summaryLabel)); got != "Open PadRelay editor" {
		t.Fatalf("summaryLabel = %q, want %q", got, "Open PadRelay editor")
	}
	if got := e.current().binding(sourceIndex["guide"]); got.Output != "open-editor" || got.Mode != modeHeld || got.Also != "" {
		t.Fatalf("unexpected Steam binding: %+v", got)
	}
	if err := e.profiles.validate(); err != nil {
		t.Fatalf("profile failed validation: %v", err)
	}

	// Reopening Steam selects the PadRelay tab and keeps the tile active without extra changes.
	e.command(doneButton, 0)
	clickView(t, e.canvas, "guide")
	if e.group != 3 || e.style.selectedGroup != groupApp || e.style.selectedAction != openEditorTile || !isVisible(openEditorTile) {
		t.Fatal("reopening Steam did not restore the PadRelay tab and active tile")
	}
	e.command(resetButton, 0)
	e.syncDraft()
	if e.dirty || e.current().binding(sourceIndex["guide"]).Output != "guide" || e.group != 0 {
		t.Fatal("Reset mapping did not restore Steam default")
	}

	// Also works on rear paddles and triggers (disabling default analog trigger travel until reset).
	clickView(t, e.backCanvas, "l4")
	e.command(groupApp, 0)
	e.command(openEditorTile, 0)
	e.syncDraft()
	if got := e.current().binding(sourceIndex["l4"]); got.Output != "open-editor" || got.Mode != modeHeld || got.Also != "" {
		t.Fatalf("unexpected L4 binding: %+v", got)
	}
	e.command(resetButton, 0)
	e.syncDraft()
	if e.dirty {
		t.Fatal("resetting L4 left a change")
	}

	clickView(t, e.backCanvas, "rt")
	e.command(groupApp, 0)
	e.command(openEditorTile, 0)
	e.syncDraft()
	if e.current().binding(sourceIndex["rt"]).Output != "open-editor" || e.current().axis(rightTrigger).Target != targetOff {
		t.Fatal("assigning Open PadRelay editor to R2 did not replace default analog travel")
	}
	e.command(resetButton, 0)
	e.syncDraft()
	if e.dirty || e.current().axis(rightTrigger).Target != targetRightTrig {
		t.Fatal("resetting R2 did not restore analog travel")
	}
}

func TestOpenEditorExcludedFromAlsoAndResetsBehavior(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	isVisible := func(id int) bool {
		v, _, _ := getWindowLong.Call(e.style.control(id), ^uintptr(15))
		return v&wsVisible != 0
	}
	isEnabled := func(id int) bool {
		v, _, _ := editorIsWindowEnabled.Call(e.style.control(id))
		return v != 0
	}

	// Open PadRelay editor must be excluded from the Also picker, while all other actions keep their positions.
	const cbGetCount = 0x0146
	count := int(e.send(alsoList, cbGetCount, 0, 0))
	if count != len(actions)-1 {
		t.Fatalf("alsoList count = %d, want %d", count, len(actions)-1)
	}
	for i := range count {
		text := comboItemText(e, alsoList, i)
		if text == "Open PadRelay editor" {
			t.Fatalf("alsoList contains Open PadRelay editor at index %d", i)
		}
		if e.alsoOutputs[i] != i || actions[i].kind == outputEditor {
			t.Fatalf("alsoList index %d mapped to %d (%s)", i, e.alsoOutputs[i], actions[e.alsoOutputs[i]].id)
		}
	}

	// Start with Rapid + Also on L4, then assign Open PadRelay editor.
	clickView(t, e.backCanvas, "l4")
	e.command(quickX, 0)
	e.command(buttonMore, 0)
	e.send(alsoList, cbSetCurSel, uintptr(actionIndex["a"]), 0)
	e.command(alsoList, selectChanged)
	e.send(behaviorList, cbSetCurSel, uintptr(slices.Index(buttonModes, modeRapidHeld)), 0)
	e.command(behaviorList, selectChanged)
	e.text(rateEdit, "18")
	e.syncDraft()
	if got := e.current().binding(sourceIndex["l4"]); got.Output != "x" || got.Also != "a" || got.Mode != modeRapidHeld || got.Rate != 18 {
		t.Fatalf("setup binding mismatch: %+v", got)
	}
	e.command(buttonLess, 0)
	e.command(groupApp, 0)
	e.command(openEditorTile, 0)
	e.syncDraft()

	if e.selection(behaviorList) != 0 || e.selection(alsoList) != 0 || e.panel.more {
		t.Fatalf("assigning Open PadRelay editor did not reset behavior (%d), also (%d), more (%v)", e.selection(behaviorList), e.selection(alsoList), e.panel.more)
	}
	for _, id := range []int{normalPress, togglePress, rapidPress, buttonMore, buttonLess, behaviorLabel, behaviorList, alsoLabel, alsoList, rateLabel, rateEdit, speedSlider, delayLabel, delayEdit, delaySlider} {
		if isVisible(id) {
			t.Fatalf("inappropriate behavior control %d is visible for Open PadRelay editor", id)
		}
	}
	for _, id := range []int{normalPress, togglePress, rapidPress, buttonMore, behaviorList, alsoList} {
		if isEnabled(id) {
			t.Fatalf("inappropriate behavior control %d is enabled for Open PadRelay editor", id)
		}
	}
	// Attempting behavior commands while Open PadRelay editor is active must be ignored.
	for _, id := range []int{togglePress, rapidPress, normalPress, buttonMore} {
		e.command(id, 0)
	}
	e.syncDraft()
	if e.panel.more || e.selection(behaviorList) != 0 || e.selection(alsoList) != 0 {
		t.Fatal("behavior commands mutated Open PadRelay editor")
	}
	if got := e.current().binding(sourceIndex["l4"]); got.Output != "open-editor" || got.Mode != modeHeld || got.Also != "" || got.Delay != 0 {
		t.Fatalf("committed binding invalid: %+v", got)
	}
	if err := e.profiles.validate(); err != nil {
		t.Fatalf("profile invalid after assigning Open PadRelay editor: %v", err)
	}

	// Browsing other families keeps behavior controls hidden until another action or Clear is chosen.
	for _, tab := range []int{groupXbox, groupKey, groupMouse} {
		e.command(tab, 0)
		for _, id := range []int{normalPress, togglePress, rapidPress, buttonMore} {
			if isVisible(id) {
				t.Fatalf("behavior control %d reappeared while browsing tab %d with Open PadRelay editor assigned", id, tab)
			}
		}
	}
	e.command(groupNone, 0)
	if !isVisible(normalPress) || !isVisible(buttonMore) || !isEnabled(buttonMore) {
		t.Fatal("clearing Open PadRelay editor did not restore behavior controls")
	}

	// Also verify resetting from a timed mode (Tap + Also).
	clickView(t, e.canvas, "b")
	e.command(buttonMore, 0)
	e.send(alsoList, cbSetCurSel, uintptr(actionIndex["key-32"]), 0)
	e.command(alsoList, selectChanged)
	e.send(behaviorList, cbSetCurSel, uintptr(slices.Index(buttonModes, modeTap)), 0)
	e.command(behaviorList, selectChanged)
	e.text(delayEdit, "400")
	e.syncDraft()
	e.command(buttonLess, 0)
	e.command(groupApp, 0)
	e.command(openEditorTile, 0)
	e.syncDraft()
	if got := e.current().binding(sourceIndex["b"]); got.Output != "open-editor" || got.Mode != modeHeld || got.Also != "" || got.Delay != 0 {
		t.Fatalf("timed binding was not reset on Open PadRelay editor assign: %+v", got)
	}
	if err := e.profiles.validate(); err != nil {
		t.Fatalf("profile invalid after timed reset: %v", err)
	}
}

func TestReservedInstantShortcutHelpAndTapDelay(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Driving", Hold: "guide", HoldMS: 0}}
	e := offlineEditor(t, p)
	isVisible := func(id int) bool {
		v, _, _ := getWindowLong.Call(e.style.control(id), ^uintptr(15))
		return v&wsVisible != 0
	}

	clickView(t, e.canvas, "guide")
	if !e.panel.reserved || e.panel.shortcut != 1 {
		t.Fatal("instant Steam shortcut should reserve the button")
	}
	if isVisible(groupApp) || isVisible(openEditorTile) || isVisible(normalPress) {
		t.Fatal("action picker should stay hidden while instant shortcut reserves the button")
	}
	if got := windowText(e.style.control(switchControlsButton)); got != "Edit switch shortcut" {
		t.Fatalf("switch button = %q, want %q", got, "Edit switch shortcut")
	}
	help := windowText(e.style.control(helpLabel))
	if !isVisible(helpLabel) || !strings.Contains(help, "Edit switch shortcut") || !strings.Contains(strings.ToLower(help), "delay") || !strings.Contains(strings.ToLower(help), "tap") {
		t.Fatalf("reserved shortcut help must explain Edit switch shortcut and adding a delay for tap: %q", help)
	}
	e.assignAction(actionIndex["open-editor"])
	e.syncDraft()
	if e.current().binding(sourceIndex["guide"]).Output == "open-editor" {
		t.Fatal("reserved shortcut allowed direct assignment")
	}

	// Add a hold delay via the switch shortcut dialog; Steam can now assign Open PadRelay editor on tap.
	d := hiddenButtonSwitch(t, e)
	d.chooseOption(switchStartList, 1) // 250 ms
	if err := d.validateChoice(); err != nil {
		t.Fatal(err)
	}
	e.applySwitch(d)
	e.editControlSet(0)
	clickView(t, e.canvas, "guide")
	if e.panel.reserved || e.panel.shortcut != 1 {
		t.Fatalf("delayed shortcut should allow tap assignment: reserved=%v shortcut=%d", e.panel.reserved, e.panel.shortcut)
	}
	e.command(groupApp, 0)
	e.command(openEditorTile, 0)
	e.syncDraft()
	if got := e.current().binding(sourceIndex["guide"]); got.Output != "open-editor" || got.Mode != modeHeld {
		t.Fatalf("delayed Steam tap did not assign Open PadRelay editor: %+v", got)
	}
	tapHelp := windowText(e.style.control(helpLabel))
	if !strings.Contains(strings.ToLower(tapHelp), "short tap") || !strings.Contains(tapHelp, "Driving") {
		t.Fatalf("expected short-tap + hold-to-switch help, got %q", tapHelp)
	}
	if err := e.profiles.validate(); err != nil {
		t.Fatalf("delayed shortcut + Open PadRelay editor failed validation: %v", err)
	}
}
