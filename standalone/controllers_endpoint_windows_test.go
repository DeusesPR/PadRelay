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
func TestFourControllersLocalXboxEndpoints(t *testing.T) {
	pads := openTestPads(t, maxPlayers)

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

	// Open all 4 virtual pads and verify each endpoint emits an initial neutral 20-byte report.
	g.findControllers(0)
	flush()
	if g.count != maxPlayers {
		t.Fatalf("got %d attached players, want %d", g.count, maxPlayers)
	}
	for i := range maxPlayers {
		awaitAttached(i)
		if info := g.players[i].device.ViiperDevice.Info(); info.BusID != busID || info.DevID != strconv.Itoa(i+1) {
			t.Fatalf("player %d attached to unexpected address %+v", i+1, info)
		}
	}
	if devs := host.Bus(busID).Devices(); len(devs) != maxPlayers {
		t.Fatalf("got %d virtual Xbox endpoints on bus %d, want %d", len(devs), busID, maxPlayers)
	}
	for i := range maxPlayers {
		readReport(host.Bus(busID).Devices()[i], xbox360.InputState{}, fmt.Sprintf("player %d initial neutral", i+1))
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
	for i, in := range pressInputs {
		pads[i].press(in.btn, true)
		pads[i].axis(sdl.GamepadAxisLeftX, in.lx)
		pads[i].axis(sdl.GamepadAxisLeftY, in.ly)
	}
	flush()
	for i, in := range pressInputs {
		readReport(host.Bus(busID).Devices()[i], in.want, fmt.Sprintf("player %d press+stick", i+1))
	}

	// Independent release: release player 1 fully and player 3's button only while peers stay held.
	pads[0].press(sdl.GamepadButtonSouth, false)
	pads[0].axis(sdl.GamepadAxisLeftX, 0)
	pads[0].axis(sdl.GamepadAxisLeftY, 0)
	pads[2].press(sdl.GamepadButtonWest, false)
	flush()
	readReport(host.Bus(busID).Devices()[0], xbox360.InputState{}, "player 1 independent release")
	readReport(host.Bus(busID).Devices()[2], xbox360.InputState{LX: 18000, LY: 9000}, "player 3 button release keeping stick")

	// Release remaining players; each must return to neutral with no cross-talk reports queued ahead.
	pads[1].press(sdl.GamepadButtonEast, false)
	pads[1].axis(sdl.GamepadAxisLeftX, 0)
	pads[1].axis(sdl.GamepadAxisLeftY, 0)
	pads[2].axis(sdl.GamepadAxisLeftX, 0)
	pads[2].axis(sdl.GamepadAxisLeftY, 0)
	pads[3].press(sdl.GamepadButtonNorth, false)
	pads[3].axis(sdl.GamepadAxisLeftX, 0)
	pads[3].axis(sdl.GamepadAxisLeftY, 0)
	flush()
	for _, i := range []int{1, 2, 3} {
		readReport(host.Bus(busID).Devices()[i], xbox360.InputState{}, fmt.Sprintf("player %d neutral release", i+1))
	}

	// Change only player 1's action set (lb hold remaps a -> y and left-stick -> right-stick).
	pads[0].press(sdl.GamepadButtonLeftShoulder, true)
	flush()
	for i := range maxPlayers {
		if (g.players[i].engine.activeSet == 1) != (i == 0) {
			t.Fatalf("player %d activeSet = %d, want only player 1 in alternate set", i+1, g.players[i].engine.activeSet)
		}
	}
	pads[0].press(sdl.GamepadButtonSouth, true)
	pads[0].axis(sdl.GamepadAxisLeftX, 14000)
	pads[1].press(sdl.GamepadButtonSouth, true)
	pads[1].axis(sdl.GamepadAxisLeftX, 14000)
	flush()
	readReport(host.Bus(busID).Devices()[0], xbox360.InputState{Buttons: xbox360.ButtonY, RX: 14000}, "player 1 alternate action set")
	readReport(host.Bus(busID).Devices()[1], xbox360.InputState{Buttons: xbox360.ButtonA, LX: 14000}, "player 2 base set unaffected")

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

	// Hold input on player 4, then unplug player 2 while its button and stick are held.
	pads[3].press(sdl.GamepadButtonWest, true)
	flush()
	readReport(host.Bus(busID).Devices()[3], xbox360.InputState{Buttons: xbox360.ButtonX}, "player 4 held before peer removal")

	removedID := pads[1].id
	removedVirtual := g.players[1].device.ViiperDevice
	removedEndpoint := host.Bus(busID).Devices()[1]
	pads[1].detach()
	flush()

	if g.count != 3 || g.slotFor(removedID) != -1 || g.players[1].device != nil {
		t.Fatalf("slot 2 was not cleared on detach: count=%d slot=%d", g.count, g.slotFor(removedID))
	}
	if !removedVirtual.IsClosed() || host.Bus(busID).GetDeviceContext(removedEndpoint) != nil {
		t.Fatal("removed slot left a live virtual Xbox endpoint")
	}
	if devs := host.Bus(busID).Devices(); len(devs) != 3 {
		t.Fatalf("got %d endpoints after detach, want 3", len(devs))
	}
	if raw := removedEndpoint.HandleTransfer(timedCtx, 1, usbip.DirIn, nil); raw != nil {
		t.Fatalf("removed endpoint replayed or kept output: %x", raw)
	}

	// Late SDL events for the removed controller must not leak into any remaining endpoint.
	g.handleEvent(&sdl.GamepadButtonEvent{Which: uint32(removedID), Button: uint8(sdl.GamepadButtonNorth), Down: true})
	g.advance(groupCtx, time.Now())

	// Unaffected peers (now bus indices 0, 1, 2 for players 1, 3, 4) continue working cleanly.
	pads[2].press(sdl.GamepadButtonEast, true)
	pads[2].axis(sdl.GamepadAxisRightX, -16000)
	flush()
	readReport(host.Bus(busID).Devices()[1], xbox360.InputState{Buttons: xbox360.ButtonRShoulder, RX: -16000}, "player 3 unaffected after slot 2 removal")
	pads[2].press(sdl.GamepadButtonEast, false)
	pads[2].axis(sdl.GamepadAxisRightX, 0)
	flush()
	readReport(host.Bus(busID).Devices()[1], xbox360.InputState{}, "player 3 release after slot 2 removal")

	pads[3].press(sdl.GamepadButtonSouth, true)
	flush()
	readReport(host.Bus(busID).Devices()[2], xbox360.InputState{Buttons: xbox360.ButtonX | xbox360.ButtonA}, "player 4 kept held button across peer removal")
	pads[3].press(sdl.GamepadButtonWest, false)
	flush()
	readReport(host.Bus(busID).Devices()[2], xbox360.InputState{Buttons: xbox360.ButtonA}, "player 4 partial release")
	pads[3].press(sdl.GamepadButtonSouth, false)
	flush()
	readReport(host.Bus(busID).Devices()[2], xbox360.InputState{}, "player 4 full release")

	pads[0].press(sdl.GamepadButtonNorth, true)
	flush()
	readReport(host.Bus(busID).Devices()[0], xbox360.InputState{Buttons: xbox360.ButtonY}, "player 1 unaffected with no cross-talk")
	pads[0].press(sdl.GamepadButtonNorth, false)
	flush()
	readReport(host.Bus(busID).Devices()[0], xbox360.InputState{}, "player 1 neutral after check")

	// Attaching a replacement into the vacated slot must start neutral with no replay or stuck state.
	replacement := attachTestPad(t)
	flush()
	if g.count != maxPlayers || g.slotFor(replacement.id) != 1 {
		t.Fatalf("replacement did not claim slot 2: count=%d slot=%d", g.count, g.slotFor(replacement.id))
	}
	awaitAttached(1)
	if info := g.players[1].device.ViiperDevice.Info(); info.DevID != "2" {
		t.Fatalf("replacement reused unexpected DevID %q", info.DevID)
	}
	if devs := host.Bus(busID).Devices(); len(devs) != maxPlayers {
		t.Fatalf("got %d endpoints after replacement, want %d", len(devs), maxPlayers)
	}
	readReport(host.Bus(busID).Devices()[3], xbox360.InputState{}, "replacement initial neutral")
	replacement.press(sdl.GamepadButtonWest, true)
	flush()
	readReport(host.Bus(busID).Devices()[3], xbox360.InputState{Buttons: xbox360.ButtonX}, "replacement press")
	replacement.press(sdl.GamepadButtonWest, false)
	flush()
	readReport(host.Bus(busID).Devices()[3], xbox360.InputState{}, "replacement release")

	for i := range maxPlayers {
		if overflows := g.players[i].device.ViiperDevice.XboxOverflows(); overflows != 0 {
			t.Fatalf("player %d dropped %d Xbox reports", i+1, overflows)
		}
	}
}
