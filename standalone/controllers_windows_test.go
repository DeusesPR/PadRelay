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
	g := newControllerGroup(ctx, &stalledBridge{}, func() {}, profileSet{Default: p})
	g.sendKeys = func(report, report) { t.Error("unexpected desktop output") }
	t.Cleanup(func() {
		cancel()
		g.close()
		livePlayers.Store(players)
		playerRequest.Store(selection)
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
