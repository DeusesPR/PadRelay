package standalone

import (
	"bytes"
	"context"
	"fmt"
	"log/slog"
	"strconv"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/usb"
	"github.com/Alia5/VIIPER/usbip"
	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

type localXboxBridge struct {
	input.ViiperBridge
	host  *viiperembed.Host
	busID uint32
}

func (b *localXboxBridge) CreateDevice(ctx context.Context, _ sdl.GamepadID, deviceType string) (chan *viiperdevice.Device, chan error) {
	created := make(chan *viiperdevice.Device, 1)
	failed := make(chan error, 1)
	if deviceType != string(viiperdevice.DeviceTypeXbox360) {
		failed <- fmt.Errorf("unexpected virtual device type %q", deviceType)
		return created, failed
	}
	vd, err := viiperdevice.NewLocalXbox(ctx, b.host, b.busID, nil)
	if err != nil {
		failed <- err
	} else {
		created <- vd
	}
	return created, failed
}

// Exercise the full Standalone path from isolated SDL virtual pads through
// controllerGroup and the standalone mapper to in-process VIIPER Xbox endpoints
// with Windows USB attach disabled.
func TestLocalXboxControllerCounts(t *testing.T) {
	for count := 1; count <= maxPlayers; count++ {
		t.Run(strconv.Itoa(count), func(t *testing.T) {
			checkLocalXboxEndpoints(t, count)
		})
	}
}

func checkLocalXboxEndpoints(t *testing.T, count int) {
	pads := openTestPads(t, count)

	timedCtx, cancelTimed := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancelTimed()

	client, _, host, stopHost, err := viiperembed.StartHost(slog.New(slog.DiscardHandler), false)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stopHost)

	busInfo, err := client.BusCreateCtx(timedCtx, 0)
	if err != nil {
		t.Fatal(err)
	}
	busID := busInfo.BusID

	p := newProfile("")
	p.Bindings["b"] = binding{Output: "rb", Mode: modeHeld}
	p.Bindings["guide"] = binding{Output: "open-editor", Mode: modeHeld}
	p.Sets = []actionSet{{
		Name:   "Alternate",
		Hold:   "lb",
		Notice: 4,
		Bindings: map[string]binding{
			"a": {Output: "y", Mode: modeHeld},
		},
		Axes: map[string]axisOptions{
			"left-stick": {Target: targetRightStick, Sensitivity: 100, Curve: curveLinear},
		},
	}}

	groupCtx, cancelGroup := context.WithCancel(timedCtx)
	snapshot, position, sticks := liveSnapshot.Load(), livePosition.Load(), liveSticks.Load()
	players, output, selection := livePlayers.Load(), liveOutput.Load(), playerRequest.Swap(0)
	playerProfiles := livePlayerProfiles.Load()
	clearPlayerProfileRequests()
	wake := make(chan struct{}, maxPlayers*2)
	g := newControllerGroup(groupCtx, &localXboxBridge{host: host, busID: busID}, func() {
		select {
		case wake <- struct{}{}:
		default:
		}
	}, profileSet{Default: p})
	g.sendKeys = func(report, report) { t.Error("unexpected desktop output") }
	t.Cleanup(func() {
		cancelGroup()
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
		t.Helper()
		drainTestPads(t, func(ev sdl.Event) {
			g.handleEvent(ev)
			g.advance(groupCtx, time.Now())
		})
		g.advance(groupCtx, time.Now())
	}

	awaitAttached := func(slot int) {
		t.Helper()
		s := &g.players[slot]
		for {
			g.advance(groupCtx, time.Now())
			if s.device != nil && s.device.ViiperDevice != nil && s.haveSent {
				return
			}
			select {
			case <-wake:
			case <-timedCtx.Done():
				t.Fatalf("player %d virtual Xbox did not attach (status=%d)", slot+1, s.outputStatus)
			}
		}
	}

	readReport := func(endpoint usb.Device, want xbox360.InputState, label string) {
		t.Helper()
		raw := endpoint.HandleTransfer(timedCtx, 1, usbip.DirIn, nil)
		if len(raw) != 20 {
			t.Fatalf("%s: got %d-byte report (%x), want 20 bytes", label, len(raw), raw)
		}
		if expected := want.BuildReport(); !bytes.Equal(raw, expected) {
			t.Fatalf("%s: got %x, want %x", label, raw, expected)
		}
	}

	// Start with exactly this many controllers. Each needs one neutral endpoint.
	g.findControllers(0)
	flush()
	if g.count != count {
		t.Fatalf("got %d attached players, want %d", g.count, count)
	}
	for i := range count {
		awaitAttached(i)
		if info := g.players[i].device.ViiperDevice.Info(); info.BusID != busID || info.DevID != strconv.Itoa(i+1) {
			t.Fatalf("player %d attached to unexpected address %+v", i+1, info)
		}
	}
	if devs := host.Bus(busID).Devices(); len(devs) != count {
		t.Fatalf("got %d virtual Xbox endpoints on bus %d, want %d", len(devs), busID, count)
	}
	for i := range count {
		readReport(host.Bus(busID).Devices()[i], xbox360.InputState{}, fmt.Sprintf("player %d initial neutral", i+1))
	}

	// The Steam button on any slot can request the shared editor. Resuming
	// with it still held must neither reopen the window nor send Xbox Guide.
	requests := 0
	g.openEditor = func() { requests++ }
	returns := 0
	g.minimizeEditor = func() { returns++ }
	pads[count-1].press(sdl.GamepadButtonGuide, true)
	flush()
	g.setEditing(true, nil)
	flush()
	g.setEditing(false, nil)
	flush()
	pads[count-1].press(sdl.GamepadButtonGuide, false)
	flush()
	if requests != 1 {
		t.Fatalf("Steam button requested editor %d times", requests)
	}
	// A second quick tap must not be swallowed by SDL's Guide debounce.
	pads[count-1].press(sdl.GamepadButtonGuide, true)
	flush()
	pads[count-1].press(sdl.GamepadButtonGuide, false)
	flush()
	if requests != 2 || g.players[count-1].last.editor {
		t.Fatalf("expected two distinct Steam taps, got %d requests", requests)
	}
	g.setEditing(true, nil)
	flush()
	pads[count-1].press(sdl.GamepadButtonSouth, true)
	flush()
	pads[count-1].press(sdl.GamepadButtonSouth, false)
	flush()
	if returns != 0 {
		t.Fatal("opening press or unrelated button minimized editor")
	}
	pads[count-1].press(sdl.GamepadButtonGuide, true)
	flush()
	if returns != 1 || requests != 2 {
		t.Fatalf("second press: returns=%d opens=%d", returns, requests)
	}
	g.setEditing(false, nil)
	flush()
	pads[count-1].press(sdl.GamepadButtonGuide, false)
	flush()
	if returns != 1 || requests != 2 {
		t.Fatal("release reopened editor after returning to play")
	}

	// Distinct button presses (including custom mapping b -> rb) and distinct stick inputs.
	pressInputs := [maxPlayers]struct {
		btn    sdl.GamepadButton
		lx, ly int16
		want   xbox360.InputState
	}{
		{sdl.GamepadButtonSouth, 7000, -4000, xbox360.InputState{Buttons: xbox360.ButtonA, LX: 7000, LY: 4000}},
		{sdl.GamepadButtonEast, -11000, 6000, xbox360.InputState{Buttons: xbox360.ButtonRShoulder, LX: -11000, LY: -6000}},
		{sdl.GamepadButtonWest, 18000, -9000, xbox360.InputState{Buttons: xbox360.ButtonX, LX: 18000, LY: 9000}},
		{sdl.GamepadButtonNorth, -25000, 12000, xbox360.InputState{Buttons: xbox360.ButtonY, LX: -25000, LY: -12000}},
	}
	for i, in := range pressInputs[:count] {
		pads[i].press(in.btn, true)
		pads[i].axis(sdl.GamepadAxisLeftX, in.lx)
		pads[i].axis(sdl.GamepadAxisLeftY, in.ly)
	}
	flush()
	for i, in := range pressInputs[:count] {
		readReport(host.Bus(busID).Devices()[i], in.want, fmt.Sprintf("player %d press+stick", i+1))
	}

	// Each release should reach its own endpoint without queuing a change
	// for a peer that is still held. Player 3 releases the button first.
	for i, pad := range pads {
		in := pressInputs[i]
		pad.press(in.btn, false)
		if i == 2 {
			flush()
			readReport(host.Bus(busID).Devices()[i], xbox360.InputState{LX: in.lx, LY: -in.ly}, "button released, stick held")
		}
		pad.axis(sdl.GamepadAxisLeftX, 0)
		pad.axis(sdl.GamepadAxisLeftY, 0)
		flush()
		readReport(host.Bus(busID).Devices()[i], xbox360.InputState{}, fmt.Sprintf("player %d neutral release", i+1))
	}

	// Change only player 1's action set (lb hold remaps a -> y and left-stick -> right-stick).
	pads[0].press(sdl.GamepadButtonLeftShoulder, true)
	flush()
	for i := range count {
		if (g.players[i].engine.activeSet == 1) != (i == 0) {
			t.Fatalf("player %d activeSet = %d, want only player 1 in alternate set", i+1, g.players[i].engine.activeSet)
		}
	}
	for _, pad := range pads[:min(count, 2)] {
		pad.press(sdl.GamepadButtonSouth, true)
		pad.axis(sdl.GamepadAxisLeftX, 14000)
	}
	flush()
	readReport(host.Bus(busID).Devices()[0], xbox360.InputState{Buttons: xbox360.ButtonY, RX: 14000}, "player 1 alternate action set")
	if count > 1 {
		readReport(host.Bus(busID).Devices()[1], xbox360.InputState{Buttons: xbox360.ButtonA, LX: 14000}, "player 2 base set unaffected")
	}

	// Return player 1 to base set and confirm base mapping is restored while player 2 stays held.
	pads[0].press(sdl.GamepadButtonSouth, false)
	pads[0].axis(sdl.GamepadAxisLeftX, 0)
	pads[0].press(sdl.GamepadButtonLeftShoulder, false)
	flush()
	if g.players[0].engine.activeSet != 0 {
		t.Fatalf("player 1 stayed in set %d after releasing modifier", g.players[0].engine.activeSet)
	}
	readReport(host.Bus(busID).Devices()[0], xbox360.InputState{}, "player 1 neutral after leaving set")
	pads[0].press(sdl.GamepadButtonSouth, true)
	flush()
	readReport(host.Bus(busID).Devices()[0], xbox360.InputState{Buttons: xbox360.ButtonA}, "player 1 restored base mapping")
	pads[0].press(sdl.GamepadButtonSouth, false)
	flush()
	readReport(host.Bus(busID).Devices()[0], xbox360.InputState{}, "player 1 released base mapping")

	// Unplug the second controller (the only controller in a solo session)
	// with its stick and a button held, then reconnect into the same slot.
	if count == 1 {
		pads[0].press(sdl.GamepadButtonSouth, true)
		pads[0].axis(sdl.GamepadAxisLeftX, 14000)
		flush()
		readReport(host.Bus(busID).Devices()[0], xbox360.InputState{Buttons: xbox360.ButtonA, LX: 14000}, "solo held before removal")
	}
	if count == 4 {
		pads[3].press(sdl.GamepadButtonWest, true)
		flush()
		readReport(host.Bus(busID).Devices()[3], xbox360.InputState{Buttons: xbox360.ButtonX}, "player 4 held before peer removal")
	}
	slot := min(count-1, 1)
	removedID := pads[slot].id
	removedVirtual := g.players[slot].device.ViiperDevice
	removedEndpoint := host.Bus(busID).Devices()[slot]
	pads[slot].detach()
	flush()

	if g.count != count-1 || g.slotFor(removedID) != -1 || g.players[slot].device != nil {
		t.Fatalf("slot was not cleared on detach: count=%d slot=%d", g.count, g.slotFor(removedID))
	}
	if !removedVirtual.IsClosed() || host.Bus(busID).GetDeviceContext(removedEndpoint) != nil {
		t.Fatal("removed slot left a live virtual Xbox endpoint")
	}
	if devs := host.Bus(busID).Devices(); len(devs) != count-1 {
		t.Fatalf("got %d endpoints after detach, want %d", len(devs), count-1)
	}
	if raw := removedEndpoint.HandleTransfer(timedCtx, 1, usbip.DirIn, nil); raw != nil {
		t.Fatalf("removed endpoint replayed or kept output: %x", raw)
	}

	// Late SDL events for the removed controller must not leak into any remaining endpoint.
	g.handleEvent(&sdl.GamepadButtonEvent{Which: uint32(removedID), Button: uint8(sdl.GamepadButtonNorth), Down: true})
	g.advance(groupCtx, time.Now())

	// The bus closes the gap, but peer slots and held buttons must survive.
	if count >= 3 {
		pads[2].press(sdl.GamepadButtonEast, true)
		pads[2].axis(sdl.GamepadAxisRightX, -16000)
		flush()
		readReport(host.Bus(busID).Devices()[1], xbox360.InputState{Buttons: xbox360.ButtonRShoulder, RX: -16000}, "player 3 unaffected after slot 2 removal")
		pads[2].press(sdl.GamepadButtonEast, false)
		pads[2].axis(sdl.GamepadAxisRightX, 0)
		flush()
		readReport(host.Bus(busID).Devices()[1], xbox360.InputState{}, "player 3 release after slot 2 removal")
	}
	if count == 4 {
		pads[3].press(sdl.GamepadButtonSouth, true)
		flush()
		readReport(host.Bus(busID).Devices()[2], xbox360.InputState{Buttons: xbox360.ButtonX | xbox360.ButtonA}, "player 4 kept held button across peer removal")
		pads[3].press(sdl.GamepadButtonWest, false)
		flush()
		readReport(host.Bus(busID).Devices()[2], xbox360.InputState{Buttons: xbox360.ButtonA}, "player 4 partial release")
		pads[3].press(sdl.GamepadButtonSouth, false)
		flush()
		readReport(host.Bus(busID).Devices()[2], xbox360.InputState{}, "player 4 full release")
	}
	if count > 1 {
		pads[0].press(sdl.GamepadButtonNorth, true)
		flush()
		readReport(host.Bus(busID).Devices()[0], xbox360.InputState{Buttons: xbox360.ButtonY}, "player 1 unaffected with no cross-talk")
		pads[0].press(sdl.GamepadButtonNorth, false)
		flush()
		readReport(host.Bus(busID).Devices()[0], xbox360.InputState{}, "player 1 neutral after check")
	}
	// Attaching a replacement into the vacated slot must start neutral with no replay or stuck state.
	replacement := attachTestPad(t)
	flush()
	if g.count != count || g.slotFor(replacement.id) != slot {
		t.Fatalf("replacement did not reclaim slot: count=%d slot=%d", g.count, g.slotFor(replacement.id))
	}
	awaitAttached(slot)
	if info := g.players[slot].device.ViiperDevice.Info(); info.DevID != strconv.Itoa(slot+1) {
		t.Fatalf("replacement reused unexpected DevID %q", info.DevID)
	}
	if devs := host.Bus(busID).Devices(); len(devs) != count {
		t.Fatalf("got %d endpoints after replacement, want %d", len(devs), count)
	}
	readReport(host.Bus(busID).Devices()[count-1], xbox360.InputState{}, "replacement initial neutral")
	replacement.press(sdl.GamepadButtonWest, true)
	flush()
	readReport(host.Bus(busID).Devices()[count-1], xbox360.InputState{Buttons: xbox360.ButtonX}, "replacement press")
	replacement.press(sdl.GamepadButtonWest, false)
	flush()
	readReport(host.Bus(busID).Devices()[count-1], xbox360.InputState{}, "replacement release")

	for i := range count {
		if overflows := g.players[i].device.ViiperDevice.XboxOverflows(); overflows != 0 {
			t.Fatalf("player %d dropped %d Xbox reports", i+1, overflows)
		}
	}
}

func TestLocalXboxIndependentPlayerProfiles(t *testing.T) {
	pads := openTestPads(t, 2)

	timedCtx, cancelTimed := context.WithTimeout(t.Context(), 10*time.Second)
	defer cancelTimed()

	client, _, host, stopHost, err := viiperembed.StartHost(slog.New(slog.DiscardHandler), false)
	if err != nil {
		t.Fatal(err)
	}
	t.Cleanup(stopHost)

	busInfo, err := client.BusCreateCtx(timedCtx, 0)
	if err != nil {
		t.Fatal(err)
	}
	busID := busInfo.BusID

	def := newProfile("")
	gameB := newProfile(`C:\Games\Beta\beta.exe`)
	gameB.Title = "Beta"
	gameB.Bindings["a"] = binding{Output: "x", Mode: modeHeld}
	gameC := newProfile(`C:\Games\Gamma\gamma.exe`)
	gameC.Title = "Gamma"
	gameC.Bindings["a"] = binding{Output: "y", Mode: modeHeld}

	groupCtx, cancelGroup := context.WithCancel(timedCtx)
	snapshot, position, sticks := liveSnapshot.Load(), livePosition.Load(), liveSticks.Load()
	players, output, selection := livePlayers.Load(), liveOutput.Load(), playerRequest.Swap(0)
	playerProfiles := livePlayerProfiles.Load()
	clearPlayerProfileRequests()
	wake := make(chan struct{}, maxPlayers*2)
	g := newControllerGroup(groupCtx, &localXboxBridge{host: host, busID: busID}, func() {
		select {
		case wake <- struct{}{}:
		default:
		}
	}, profileSet{Default: def, Games: []profile{gameB, gameC}})
	g.foregroundApp = func() string { return "" }
	g.sendKeys = func(report, report) { t.Error("unexpected desktop output") }
	t.Cleanup(func() {
		cancelGroup()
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
		t.Helper()
		drainTestPads(t, func(ev sdl.Event) {
			g.handleEvent(ev)
			g.advance(groupCtx, time.Now())
		})
		g.advance(groupCtx, time.Now())
	}
	awaitAttached := func(slot int) {
		t.Helper()
		s := &g.players[slot]
		for {
			g.advance(groupCtx, time.Now())
			if s.device != nil && s.device.ViiperDevice != nil && s.haveSent {
				return
			}
			select {
			case <-wake:
			case <-timedCtx.Done():
				t.Fatalf("player %d virtual Xbox did not attach", slot+1)
			}
		}
	}
	readReport := func(endpoint usb.Device, want xbox360.InputState, label string) {
		t.Helper()
		raw := endpoint.HandleTransfer(timedCtx, 1, usbip.DirIn, nil)
		if expected := want.BuildReport(); !bytes.Equal(raw, expected) {
			t.Fatalf("%s: got %x, want %x", label, raw, expected)
		}
	}

	g.findControllers(0)
	flush()
	for i := range 2 {
		awaitAttached(i)
		readReport(host.Bus(busID).Devices()[i], xbox360.InputState{}, fmt.Sprintf("player %d neutral", i+1))
	}

	// Quick-switch player 2 to Beta while player 1 remains on Default.
	requestSlotProfile(1, playerProfileChoice{mode: playerProfileGame, executable: gameB.Executable})
	flush()

	pads[0].press(sdl.GamepadButtonSouth, true)
	pads[1].press(sdl.GamepadButtonSouth, true)
	flush()
	readReport(host.Bus(busID).Devices()[0], xbox360.InputState{Buttons: xbox360.ButtonA}, "player 1 default A")
	readReport(host.Bus(busID).Devices()[1], xbox360.InputState{Buttons: xbox360.ButtonX}, "player 2 Beta A->X")

	// Quick-switch player 2 to Gamma mid-gameplay: player 2 neutralizes cleanly
	// and next press sends Y, while player 1 stays held on A.
	requestSlotProfile(1, playerProfileChoice{mode: playerProfileGame, executable: gameC.Executable})
	flush()
	readReport(host.Bus(busID).Devices()[1], xbox360.InputState{}, "player 2 neutral on quick switch")

	pads[1].press(sdl.GamepadButtonSouth, false)
	pads[1].press(sdl.GamepadButtonSouth, true)
	flush()
	readReport(host.Bus(busID).Devices()[1], xbox360.InputState{Buttons: xbox360.ButtonY}, "player 2 Gamma A->Y")

	pads[0].press(sdl.GamepadButtonSouth, false)
	pads[1].press(sdl.GamepadButtonSouth, false)
	flush()
	readReport(host.Bus(busID).Devices()[0], xbox360.InputState{}, "player 1 release")
	readReport(host.Bus(busID).Devices()[1], xbox360.InputState{}, "player 2 release")

	for i := range 2 {
		if overflows := g.players[i].device.ViiperDevice.XboxOverflows(); overflows != 0 {
			t.Fatalf("player %d dropped %d Xbox reports", i+1, overflows)
		}
	}
}
