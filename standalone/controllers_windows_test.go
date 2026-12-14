package standalone

import (
	"context"
	"errors"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/sdl"
)

// The input package tests four simultaneous Xbox streams. Exercise the other
// half of the same boundary with process-local SDL pads and a stalled bridge.
// No Windows driver or real keyboard, mouse, audio or controller is used.
func testGroup(t *testing.T, p profile) (*controllerGroup, []*testPad, func()) {
	t.Helper()
	pads := openTestPads(t, maxPlayers)
	ctx, cancel := context.WithCancel(t.Context())
	snapshot, position, sticks := liveSnapshot.Load(), livePosition.Load(), liveSticks.Load()
	players, output, selection := livePlayers.Load(), liveOutput.Load(), playerRequest.Swap(0)
	playerProfiles := livePlayerProfiles.Load()
	clearPlayerProfileRequests()
	g := newControllerGroup(ctx, &stalledBridge{}, func() {}, profileSet{Default: p})
	g.sendKeys = func(report, report) { t.Error("unexpected desktop output") }
	t.Cleanup(func() {
		cancel()
		g.close()
		livePlayers.Store(players)
		playerRequest.Store(selection)
		livePlayerProfiles.Store(playerProfiles)
		clearPlayerProfileRequests()
		liveOutput.Store(output)
		liveSnapshot.Store(snapshot)
		livePosition.Store(position)
		liveSticks.Store(sticks)
	})
	flush := func() {
		drainTestPads(t, func(ev sdl.Event) {
			g.handleEvent(ev)
			g.advance(ctx, time.Now())
		})
		g.advance(ctx, time.Now())
	}
	g.findControllers(0)
	flush() // arrival events for already-open pads are harmless
	if g.count != 4 || g.selected != 0 || livePlayers.Load().count != 4 {
		t.Fatal("missing players")
	}
	for i, pad := range pads {
		if g.slotFor(pad.id) != i || g.players[i].device.RealGamepad.ID() != pad.id {
			t.Fatalf("unexpected player order %d", i)
		}
	}
	return g, pads, flush
}

func TestFourControllersRouteAndHotplug(t *testing.T) {
	g, pads, flush := testGroup(t, newProfile(""))
	buttons := [4]uint32{xbox360.ButtonA, xbox360.ButtonB, xbox360.ButtonX, xbox360.ButtonY}
	for i, pad := range pads {
		pad.press(sources[i].button, true)
		pad.axis(sdl.GamepadAxisLeftX, int16(7000*(i+1)))
	}
	flush()
	var sent [4]report
	for i := range pads {
		sent[i] = g.players[i].last
		if sent[i].pad.Buttons != buttons[i] || sent[i].pad.LX <= 0 || (i > 0 && sent[i].pad.LX <= sent[i-1].pad.LX) {
			t.Fatalf("player %d received %+v", i+1, sent[i].pad)
		}
	}
	spare := attachTestPad(t)
	flush()
	if g.count != 4 || g.slotFor(spare.id) != -1 {
		t.Fatal("exceeded four active controllers")
	}
	oldID := pads[1].id
	pads[1].detach()
	flush()
	if g.count != 4 || g.slotFor(spare.id) != 1 || g.slotFor(oldID) != -1 {
		t.Fatal("replacement did not fill the vacant slot")
	}
	g.handleEvent(&sdl.GamepadButtonEvent{Which: uint32(oldID), Button: uint8(sdl.GamepadButtonNorth), Down: true})
	flush()
	if g.players[1].last != (report{}) {
		t.Fatalf("new player inherited stale input: %+v", g.players[1].last)
	}
	spare.press(sdl.GamepadButtonSouth, true)
	flush()
	if g.players[1].last.pad.Buttons != xbox360.ButtonA {
		t.Fatal("no input after hotplug")
	}
	for _, i := range []int{0, 2, 3} {
		if g.players[i].last != sent[i] {
			t.Fatalf("other player %d changed on hotplug", i+1)
		}
	}
	pads[0].detach()
	flush()
	if g.selected != 1 || g.count != 3 || livePlayers.Load().current() != spare.id {
		t.Fatal("lost selected controller without choosing another")
	}
}

func TestFourControllersIndependentActions(t *testing.T) {
	p := newProfile("")
	p.Bindings["a"] = binding{Output: "b", Mode: modeToggle}
	p.Bindings["y"] = binding{Output: "x", Mode: modeRapidHeld, Rate: 10}
	p.Sets = []actionSet{{Name: "Alternate", Hold: "lb", Notice: 4, Bindings: map[string]binding{"a": {Output: "y", Mode: modeHeld}}}}
	g, pads, flush := testGroup(t, p)
	pads[0].press(sdl.GamepadButtonLeftShoulder, true)
	pads[0].press(sdl.GamepadButtonSouth, true)
	pads[1].press(sdl.GamepadButtonSouth, true)
	pads[1].press(sdl.GamepadButtonSouth, false)
	pads[2].press(sdl.GamepadButtonNorth, true)
	flush()
	check := func(rapid uint32) {
		t.Helper()
		for i, b := range [4]uint32{xbox360.ButtonY, xbox360.ButtonB, rapid, 0} {
			if g.players[i].last.pad.Buttons != b || (g.players[i].engine.activeSet == 1) != (i == 0) {
				t.Fatalf("player %d got %+v (set %d), want buttons %x", i+1, g.players[i].last.pad, g.players[i].engine.activeSet, b)
			}
		}
	}
	check(xbox360.ButtonX)
	for _, want := range []uint32{0, xbox360.ButtonX, 0} {
		due := g.players[2].deadline
		if due.IsZero() {
			t.Fatal("lost scheduled action")
		}
		g.advance(t.Context(), due)
		check(want)
	}
}

func TestFourControllersSharedDesktop(t *testing.T) {
	g := newControllerGroup(t.Context(), nil, func() {}, profileSet{})
	var sent []report
	g.sendKeys = func(_, out report) { sent = append(sent, out) }
	a, b := &g.players[0], &g.players[3]
	held := report{keys: [4]uint64{0, 64}, mouse: 1}
	a.publish(held)
	b.publish(held)
	a.publish(report{})
	if len(sent) != 1 || sent[0] != held {
		t.Fatal("released another player's key or mouse button")
	}
	b.publish(report{})
	if len(sent) != 2 || sent[1] != (report{}) {
		t.Fatal("last player did not release all buttons")
	}
}

func TestFourControllersPickerAndDraft(t *testing.T) {
	p := newProfile("")
	g, pads, flush := testGroup(t, p)
	e := offlineEditor(t, p)
	g.setEditing(true, nil)
	for i, pad := range pads {
		s := &g.players[i]
		s.setOutputStatus(outputReady)
		s.recordBattery(sdl.GetTicksNS(), sdl.PowerStateOnBattery, 90-i*10)
		pad.press(sources[i].button, true)
	}
	flush()
	e.refresh(false)
	if e.selection(playerPicker) != 0 || e.send(playerPicker, 0x146, 0, 0) != 4 || e.dirty {
		t.Fatal("missing pad selector")
	}
	g.players[1].setOutputStatus(outputUnavailable)
	e.refresh(false)
	if e.players.needsHelp != 2 || e.outputStatus != outputReady || windowText(e.style.control(setHint)) != "Select Pad 2 for connection help." {
		t.Fatal("lost an unselected controller failure")
	}
	g.players[1].setOutputStatus(outputReady)
	e.refresh(false)
	if e.players.needsHelp != 0 {
		t.Fatal("stale failure")
	}
	e.command(testButton, 0)
	flush()
	check := func(i int) {
		t.Helper()
		e.refresh(false)
		s := &g.players[i]
		if g.selected != i || editorDevice.Load() != s.device || editorMeter.Load() != s.meter || s.meter.battery.Load().percent != 90-i*10 {
			t.Fatalf("wrong device or battery for player %d", i+1)
		}
		if s.test == nil || s.test.owner != e.tester || e.mask != uint64(1)<<i || e.dirty {
			t.Fatalf("wrong draft for player %d, mask %x", i+1, e.mask)
		}
		for j := range g.players {
			a := &g.players[j]
			if a.last != (report{}) || j != i && (a.test != nil || a.meter != nil) {
				t.Fatalf("player %d leaked input during Test", j+1)
			}
		}
	}
	choose := func(index int) {
		e.send(playerPicker, cbSetCurSel, uintptr(index), 0)
		e.command(playerPicker, selectChanged)
		flush()
	}
	check(0)
	for _, i := range []int{2, 1, 3} {
		choose(i)
		check(i)
	}
	pads[1].detach()
	flush()
	check(3)
	if e.selection(playerPicker) != 2 {
		t.Fatal("a missing controller changed the selection")
	}
	choose(1)
	check(2)
	// Selecting a device that was unplugged must not target its successor.
	playerRequest.Store(int32(pads[1].id))
	flush()
	check(2)
	pads[2].detach()
	flush()
	check(0)
	pads[3].detach()
	flush()
	check(0)
	if e.send(playerPicker, 0x146, 0, 0) != 0 {
		t.Fatal("stale multi-pad picker")
	}
	e.command(editorHome, 0)
	g.setEditing(false, nil)
	flush()
	if editorDevice.Load() != nil || editorMeter.Load() != nil || liveSnapshot.Load() != 0 {
		t.Fatal("editor retained a device after resume")
	}
}

func TestControllerStaleOutputResult(t *testing.T) {
	original := &input.Device{}
	s := session{id: 7, device: &input.Device{}, attach: make(chan attachResult, 1), outputStatus: outputStarting}
	s.attach <- attachResult{physical: original, id: s.id, err: errors.New("canceled")}
	s.pollOutput(t.Context(), time.Now())
	if s.outputStatus != outputStarting || !s.nextAttach.IsZero() {
		t.Fatal("stale attachment changed the replacement controller")
	}
}

func TestFourControllersLowBatteryOnResume(t *testing.T) {
	g, pads, flush := testGroup(t, newProfile(""))
	g.notifier.started = true // capture the queue without creating visible windows
	g.setEditing(true, nil)
	for i, pad := range pads {
		state := sdl.PowerStateOnBattery
		if i == 1 {
			state = sdl.PowerStateCharging
		}
		g.handleEvent(&sdl.JoyBatteryEvent{Which: uint32(pad.id), BaseEvent: sdl.BaseEvent{Timestamp: sdl.GetTicksNS()}, State: int32(state), Percent: [4]int32{14, 8, 40, 9}[i]})
	}
	flush()
	if g.notifier.queued {
		t.Fatal("unexpected warning during editing")
	}
	saved := g.profiles
	saved.BatteryAlert = 15
	g.setEditing(false, &saved)
	g.notifier.show(t.Context(), setNotice{"Pad 2  ·  Driving", 0, noticeActive})
	change, low := g.notifier.take()
	if change.state != noticeActive || low.state != noticeBattery || low.text != "Pads 1, 4  ·  15% or less" {
		t.Fatalf("lost a simultaneous alert: %+v, %+v", change, low)
	}
	g.setEditing(true, nil)
	g.setEditing(false, nil)
	if g.notifier.queued {
		t.Fatal("same low players were warned twice")
	}
}

func TestFourControllersUnplugIsNotAButtonRelease(t *testing.T) {
	p := newProfile("")
	p.Bindings["a"] = binding{Output: "key-32", Mode: modeRelease}
	g, pads, flush := testGroup(t, p)
	pads[0].press(sdl.GamepadButtonSouth, true)
	pads[1].press(sdl.GamepadButtonWest, true)
	flush()
	pads[0].detach()
	flush()
	if g.count != 3 || g.players[1].last.pad.Buttons != xbox360.ButtonX {
		t.Fatal("unplug disturbed another controller")
	}
}

func testGroupWithProfiles(t *testing.T, set profileSet) (*controllerGroup, []*testPad, func()) {
	t.Helper()
	pads := openTestPads(t, maxPlayers)
	ctx, cancel := context.WithCancel(t.Context())
	snapshot, position, sticks := liveSnapshot.Load(), livePosition.Load(), liveSticks.Load()
	players, output, selection := livePlayers.Load(), liveOutput.Load(), playerRequest.Swap(0)
	playerProfiles := livePlayerProfiles.Load()
	clearPlayerProfileRequests()
	g := newControllerGroup(ctx, &stalledBridge{}, func() {}, set)
	g.sendKeys = func(report, report) { t.Error("unexpected desktop output") }
	g.foregroundApp = func() string { return "" }
	t.Cleanup(func() {
		cancel()
		g.close()
		livePlayers.Store(players)
		playerRequest.Store(selection)
		livePlayerProfiles.Store(playerProfiles)
		clearPlayerProfileRequests()
		liveOutput.Store(output)
		liveSnapshot.Store(snapshot)
		livePosition.Store(position)
		liveSticks.Store(sticks)
	})
	flush := func() {
		drainTestPads(t, func(ev sdl.Event) {
			g.handleEvent(ev)
			g.advance(ctx, time.Now())
		})
		g.advance(ctx, time.Now())
	}
	g.findControllers(0)
	flush()
	if g.count != maxPlayers {
		t.Fatalf("got %d players, want %d", g.count, maxPlayers)
	}
	return g, pads, flush
}

func TestFourControllersIndependentProfiles(t *testing.T) {
	def := newProfile("")
	def.Bindings["a"] = binding{Output: "a", Mode: modeHeld}

	alpha := newProfile(`C:\Games\Alpha\alpha.exe`)
	alpha.Title = "Alpha"
	alpha.Bindings["a"] = binding{Output: "b", Mode: modeHeld}

	beta := newProfile(`C:\Games\Beta\beta.exe`)
	beta.Title = "Beta"
	beta.Bindings["a"] = binding{Output: "x", Mode: modeHeld}

	gamma := newProfile(`C:\Games\Gamma\gamma.exe`)
	gamma.Title = "Gamma"
	gamma.Bindings["a"] = binding{Output: "y", Mode: modeHeld}

	g, pads, flush := testGroupWithProfiles(t, profileSet{Default: def, Games: []profile{alpha, beta, gamma}})
	foreground := ""
	g.foregroundApp = func() string { return foreground }

	// Assign independent session profiles: Auto, Default, Alpha, Beta.
	requestSlotProfile(1, playerProfileChoice{mode: playerProfileDefault})
	requestSlotProfile(2, playerProfileChoice{mode: playerProfileGame, executable: alpha.Executable})
	requestSlotProfile(3, playerProfileChoice{mode: playerProfileGame, executable: beta.Executable})
	flush()

	// Press A on all four pads while Desktop is in foreground.
	for _, pad := range pads {
		pad.press(sdl.GamepadButtonSouth, true)
	}
	flush()
	wantDesktop := [4]uint32{xbox360.ButtonA, xbox360.ButtonA, xbox360.ButtonB, xbox360.ButtonX}
	for i, want := range wantDesktop {
		if g.players[i].last.pad.Buttons != want {
			t.Fatalf("desktop slot %d got %x, want %x", i+1, g.players[i].last.pad.Buttons, want)
		}
	}

	// Switch foreground to Gamma: only Automatic slot 0 should reset/switch;
	// pinned slots 1, 2, 3 must stay on their profiles and keep their held buttons.
	foreground = gamma.Executable
	g.nextProfile = time.Time{}
	g.advance(t.Context(), time.Now())
	if g.players[0].active != 3 || g.players[1].active != 0 || g.players[2].active != 1 || g.players[3].active != 2 {
		t.Fatalf("unexpected active indices: %d %d %d %d", g.players[0].active, g.players[1].active, g.players[2].active, g.players[3].active)
	}
	for i, want := range [4]uint32{0, xbox360.ButtonA, xbox360.ButtonB, xbox360.ButtonX} {
		if g.players[i].last.pad.Buttons != want {
			t.Fatalf("after foreground switch slot %d got %x, want %x", i+1, g.players[i].last.pad.Buttons, want)
		}
	}
	// Fresh press on slot 0 uses Gamma (Y).
	pads[0].press(sdl.GamepadButtonSouth, false)
	pads[0].press(sdl.GamepadButtonSouth, true)
	flush()
	if g.players[0].last.pad.Buttons != xbox360.ButtonY {
		t.Fatalf("auto slot 1 got %x, want Y", g.players[0].last.pad.Buttons)
	}

	// Quick-switch slot 2 to Gamma during gameplay without disturbing slots 0, 1, 3.
	requestSlotProfile(2, playerProfileChoice{mode: playerProfileGame, executable: gamma.Executable})
	flush()
	if g.players[2].active != 3 {
		t.Fatalf("slot 3 active = %d, want 3", g.players[2].active)
	}
	if g.players[0].last.pad.Buttons != xbox360.ButtonY || g.players[1].last.pad.Buttons != xbox360.ButtonA || g.players[3].last.pad.Buttons != xbox360.ButtonX {
		t.Fatal("switching one player's profile disturbed another player")
	}
	pads[2].press(sdl.GamepadButtonSouth, false)
	pads[2].press(sdl.GamepadButtonSouth, true)
	flush()
	if g.players[2].last.pad.Buttons != xbox360.ButtonY {
		t.Fatalf("slot 3 after quick switch got %x, want Y", g.players[2].last.pad.Buttons)
	}

	// Reset all slots to Automatic -> all follow foreground (Gamma).
	requestResetSlotProfiles()
	flush()
	for i := range maxPlayers {
		if g.choices[i].mode != playerProfileAuto || g.players[i].active != 3 {
			t.Fatalf("slot %d after reset: choice=%+v active=%d", i+1, g.choices[i], g.players[i].active)
		}
	}
}

func TestFourControllersProfileOverridesPreserveHotplugAndSavedEdits(t *testing.T) {
	def := newProfile("")
	alpha := newProfile(`C:\Games\Alpha\alpha.exe`)
	alpha.Title = "Alpha"
	alpha.Bindings["a"] = binding{Output: "b", Mode: modeHeld}

	beta := newProfile(`C:\Games\Beta\beta.exe`)
	beta.Title = "Beta"
	beta.Bindings["a"] = binding{Output: "x", Mode: modeHeld}

	initial := profileSet{Default: def, Games: []profile{alpha, beta}}
	g, pads, flush := testGroupWithProfiles(t, initial.clone())

	// Pin slot 1 to Beta and slot 2 to Alpha.
	requestSlotProfile(1, playerProfileChoice{mode: playerProfileGame, executable: beta.Executable})
	requestSlotProfile(2, playerProfileChoice{mode: playerProfileGame, executable: alpha.Executable})
	flush()

	// Unplug slot 1 and reconnect a replacement pad into slot 1: override survives hotplug.
	pads[1].detach()
	flush()
	replacement := attachTestPad(t)
	flush()
	if g.slotFor(replacement.id) != 1 || g.players[1].active != 2 {
		t.Fatalf("hotplug lost slot override: slot=%d active=%d", g.slotFor(replacement.id), g.players[1].active)
	}
	replacement.press(sdl.GamepadButtonSouth, true)
	flush()
	if g.players[1].last.pad.Buttons != xbox360.ButtonX {
		t.Fatalf("replacement pad got %x, want X (Beta)", g.players[1].last.pad.Buttons)
	}
	replacement.press(sdl.GamepadButtonSouth, false)
	flush()

	// Edit & save profiles: delete Alpha, keep Beta (now at index 1!) with updated mapping a -> rb.
	updatedBeta := beta.clone()
	updatedBeta.Title = "Beta Remastered"
	updatedBeta.Bindings["a"] = binding{Output: "rb", Mode: modeHeld}
	saved := profileSet{Default: def.clone(), Games: []profile{updatedBeta}}

	g.setEditing(true, nil)
	g.setEditing(false, &saved)
	flush()

	// Slot 1 stayed pinned to Beta at its new index (1) and uses the newly saved binding.
	if g.choices[1].mode != playerProfileGame || g.players[1].active != 1 {
		t.Fatalf("slot 2 lost override after save: choice=%+v active=%d", g.choices[1], g.players[1].active)
	}
	// Slot 2's deleted game profile cleanly fell back to Automatic.
	if g.choices[2].mode != playerProfileAuto || g.players[2].active != 0 {
		t.Fatalf("deleted game override did not fall back to Auto: choice=%+v active=%d", g.choices[2], g.players[2].active)
	}
	replacement.press(sdl.GamepadButtonSouth, true)
	flush()
	if g.players[1].last.pad.Buttons != xbox360.ButtonRShoulder {
		t.Fatalf("updated Beta binding not applied: got %x", g.players[1].last.pad.Buttons)
	}
	// Saved profile set itself remains uncorrupted.
	if len(g.profiles.Games) != 1 || g.profiles.Games[0].Title != "Beta Remastered" {
		t.Fatalf("saved profiles corrupted: %+v", g.profiles.Games)
	}
}

func TestOtherPlayerCannotInterruptEditing(t *testing.T) {
	def := newProfile("")
	def.Bindings["guide"] = binding{Output: "open-editor", Mode: modeHeld}

	alt := newProfile(`C:\Games\Alt\alt.exe`)
	alt.Title = "Alt"
	alt.Bindings["back"] = binding{Output: "open-editor", Mode: modeHeld}

	g, pads, flush := testGroupWithProfiles(t, profileSet{Default: def, Games: []profile{alt}})
	requestSlotProfile(1, playerProfileChoice{mode: playerProfileGame, executable: alt.Executable})
	flush()

	opens, returns := 0, 0
	g.openEditor = func() { opens++ }
	g.minimizeEditor = func() { returns++ }

	// Pad 1 (selected == 0) is editing; Pads 2, 3, 4 pressing their open-editor
	// buttons must NOT minimize or interrupt Pad 1's editing.
	g.setEditing(true, nil)
	flush()
	pads[1].press(sdl.GamepadButtonBack, true)
	pads[2].press(sdl.GamepadButtonGuide, true)
	pads[3].press(sdl.GamepadButtonGuide, true)
	flush()
	if returns != 0 || g.selected != 0 {
		t.Fatalf("unselected player interrupted editing: returns=%d selected=%d", returns, g.selected)
	}

	// Switch the editor's active player to Pad 2 while Pad 2 is still holding Back.
	// Releasing Back must not trigger minimize; only a fresh press on Pad 2 may minimize.
	playerRequest.Store(int32(pads[1].id))
	flush()
	if g.selected != 1 {
		t.Fatalf("selected = %d, want 1", g.selected)
	}
	// Now Pad 1 is unselected and cannot interrupt Pad 2.
	pads[0].press(sdl.GamepadButtonGuide, true)
	pads[0].press(sdl.GamepadButtonGuide, false)
	flush()
	if returns != 0 {
		t.Fatalf("former editor player interrupted Pad 2: returns=%d", returns)
	}
	// Release Pad 2's already-held Back, then do a fresh press.
	pads[1].press(sdl.GamepadButtonBack, false)
	flush()
	if returns != 0 {
		t.Fatalf("release minimized editor: returns=%d", returns)
	}
	pads[1].press(sdl.GamepadButtonBack, true)
	flush()
	if returns != 1 {
		t.Fatalf("selected player could not return to play: returns=%d", returns)
	}
	pads[1].press(sdl.GamepadButtonBack, false)
	pads[2].press(sdl.GamepadButtonGuide, false)
	pads[3].press(sdl.GamepadButtonGuide, false)
	g.setEditing(false, nil)
	flush()

	// During gameplay, Pad 2 pressing its open-editor button selects Pad 2 and
	// exposes Pad 2's active profile (Alt, index 1) via selectedProfile().
	pads[1].press(sdl.GamepadButtonBack, true)
	flush()
	if opens != 1 || g.selected != 1 || g.selectedProfile() != 1 {
		t.Fatalf("open from Pad 2: opens=%d selected=%d selectedProfile=%d", opens, g.selected, g.selectedProfile())
	}
}

func TestQuickSwitchPreservesOtherPlayerDesktopKey(t *testing.T) {
	def := newProfile("")
	def.Bindings["a"] = binding{Output: "key-32", Mode: modeHeld}
	other := newProfile(`C:\Games\Other\other.exe`)
	other.Bindings["a"] = binding{Output: "a", Mode: modeHeld}

	g, pads, flush := testGroupWithProfiles(t, profileSet{Default: def, Games: []profile{other}})
	var sent []report
	g.sendKeys = func(_, next report) { sent = append(sent, next) }

	pads[0].press(sdl.GamepadButtonSouth, true)
	pads[1].press(sdl.GamepadButtonSouth, true)
	flush()
	if len(sent) != 1 || sent[0].keys == [4]uint64{} {
		t.Fatalf("expected shared Space press, got %+v", sent)
	}

	// Quick-switching Pad 2 must not release Space while Pad 1 still holds it.
	requestSlotProfile(1, playerProfileChoice{mode: playerProfileGame, executable: other.Executable})
	flush()
	if len(sent) != 1 {
		t.Fatalf("quick switch released Pad 1's held desktop key: %+v", sent)
	}

	pads[0].press(sdl.GamepadButtonSouth, false)
	flush()
	if len(sent) != 2 || sent[1].keys != [4]uint64{} {
		t.Fatalf("Pad 1 release did not clear desktop key: %+v", sent)
	}
}
