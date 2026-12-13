package standalone

import (
	"runtime"
	"testing"

	"padrelay.local/padrelay/sdl"
	"padrelay.local/padrelay/standalone/internal/testpad"
)

type testPad struct {
	t   *testing.T
	id  sdl.GamepadID
	joy *sdl.Joystick
}

// SDL's devices, hints and event queue are process-wide. Use this only in a
// nonparallel test. Stop the consumer before the test's cleanup runs.
func openTestPads(t *testing.T, n int) []*testPad {
	t.Helper()
	runtime.LockOSThread()
	t.Cleanup(runtime.UnlockOSThread)
	if testpad.Initialized() {
		t.Fatal("test pads require an isolated SDL instance")
	}
	t.Cleanup(sdl.Quit)
	// Disable every Windows hardware backend before SDL initializes. HIDAPI
	// has per-driver overrides that can take priority over its master switch.
	for _, hint := range []sdl.Hint{
		sdl.HintXInputEnabled, sdl.HintJoystickDirectinput, sdl.HintJoystickWGI,
		sdl.HintJoystickRawinput, sdl.HintJoystickGameinput, sdl.HintJoystickGameinputRaw,
		sdl.HintJoystickThread, sdl.HintJoystickHIDAPI, sdl.HintHIDAPILibusb,
		sdl.HintJoystickHIDAPISteam, sdl.HintJoystickHIDAPISteamHori, sdl.HintJoystickHIDAPISteamdeck,
		sdl.HintJoystickHIDAPIGamecube, sdl.HintJoystickHIDAPILuna, sdl.HintJoystickHIDAPIShield,
		sdl.HintJoystickHIDAPIPS3, sdl.HintJoystickHIDAPIPS3SixaxisDriver,
		sdl.HintJoystickHIDAPIPS4, sdl.HintJoystickHIDAPIPS5, sdl.HintJoystickHIDAPIStadia,
		sdl.HintJoystickHIDAPIJoyCons, sdl.HintJoystickHIDAPINintendoClassic,
		sdl.HintJoystickHIDAPISwitch, sdl.HintJoystickHIDAPISwitch2, sdl.HintJoystickHIDAPIWii,
		sdl.HintJoystickHIDAPIXbox, sdl.HintJoystickHIDAPIXbox360, sdl.HintJoystickHIDAPIXbox360Wireless,
		sdl.HintJoystickHIDAPIXboxOne, sdl.HintJoystickHIDAPIGIP, sdl.HintJoystickHIDAPILg4ff,
		sdl.HintJoystickHIDAPI8bitdo, sdl.HintJoystickHIDAPIFlydigi, sdl.HintJoystickHIDAPISinput,
		sdl.HintJoystickHIDAPIGamesir, sdl.HintJoystickHIDAPIZuiki,
	} {
		if err := sdl.SetHintWithPriority(hint, "0", sdl.HintPriorityOverride); err != nil {
			t.Fatalf("disabling %s: %v", hint, err)
		}
	}
	if err := sdl.SetHintWithPriority(sdl.HintGamecontrollerIgnoreDevicesExcept, standaloneControllers, sdl.HintPriorityOverride); err != nil {
		t.Fatal(err)
	}
	if err := sdl.Init(sdl.InitFlagGamepad); err != nil {
		t.Fatal(err)
	}
	if ids, err := sdl.GetJoysticks(); err != nil || len(ids) != 0 {
		t.Fatalf("SDL test instance did not start empty: %d joysticks, %v", len(ids), err)
	}
	pads := make([]*testPad, n)
	for i := range pads {
		pads[i] = attachTestPad(t)
	}
	return pads
}

func attachTestPad(t *testing.T) *testPad {
	t.Helper()
	id := sdl.JoystickID(testpad.Attach())
	if id == 0 {
		t.Fatal(sdl.GetError())
	}
	if !sdl.IsJoystickVirtual(id) {
		t.Fatal("unexpected joystick backend")
	}
	joy, err := sdl.OpenJoystick(id)
	if err != nil {
		sdl.DetachVirtualJoystick(id)
		t.Fatal(err)
	}
	p := &testPad{t: t, id: sdl.GamepadID(id), joy: joy}
	t.Cleanup(p.detach)
	return p
}

func (p *testPad) press(button sdl.GamepadButton, down bool) {
	p.t.Helper()
	if !p.joy.SetVirtualButton(int(button), down) {
		p.t.Fatal(sdl.GetError())
	}
	sdl.UpdateJoysticks()
}

func (p *testPad) axis(axis sdl.GamepadAxis, value int16) {
	p.t.Helper()
	if !p.joy.SetVirtualAxis(int(axis), value) {
		p.t.Fatal(sdl.GetError())
	}
	sdl.UpdateJoysticks()
}

func (p *testPad) detach() {
	p.t.Helper()
	if p.joy == nil {
		return
	}
	p.joy.Close()
	p.joy = nil
	if !sdl.DetachVirtualJoystick(sdl.JoystickID(p.id)) {
		p.t.Error(sdl.GetError())
	}
}

func drainTestPads(t *testing.T, handle func(sdl.Event)) {
	t.Helper()
	var buf sdl.GamepadEventBuffer
	for range 4096 {
		ev, ok := buf.Poll()
		if !ok {
			return
		}
		if ev != nil {
			handle(ev)
		}
	}
	t.Fatal("SDL test event queue did not drain")
}

func TestVirtualPads(t *testing.T) {
	pads := openTestPads(t, 4)
	added, removed := map[uint32]bool{}, map[uint32]bool{}
	buttons, axes := map[uint32]bool{}, map[uint32]int16{}
	handle := func(event sdl.Event) {
		switch e := event.(type) {
		case *sdl.GamepadDeviceEvent:
			switch e.Type {
			case sdl.EventTypeGamepadAdded:
				added[uint32(e.Which)] = true
			case sdl.EventTypeGamepadRemoved:
				removed[uint32(e.Which)] = true
			}
		case *sdl.GamepadButtonEvent:
			if e.Button == uint8(sdl.GamepadButtonSouth) {
				buttons[e.Which] = e.Down
			}
		case *sdl.GamepadAxisEvent:
			if e.Axis == uint8(sdl.GamepadAxisLeftX) {
				axes[e.Which] = e.Value
			}
		}
	}
	drainTestPads(t, handle)
	if len(added) != len(pads) {
		t.Fatalf("got %d distinct SDL gamepad arrivals", len(added))
	}
	for i, pad := range pads {
		if !added[uint32(pad.id)] || sdl.GetGamepadVendorForID(pad.id) != 0x28de || sdl.GetGamepadProductForID(pad.id) != 0x1304 {
			t.Fatalf("missing test Steam Controller %d", i)
		}
		gp, err := sdl.OpenGamepad(pad.id)
		if err != nil {
			t.Fatal(err)
		}
		t.Cleanup(gp.Close)
		pad.press(sdl.GamepadButtonSouth, true)
		pad.axis(sdl.GamepadAxisLeftX, int16(7000*(i+1)))
	}
	drainTestPads(t, handle)
	for i, pad := range pads {
		id := uint32(pad.id)
		if !buttons[id] || axes[id] != int16(7000*(i+1)) {
			t.Fatalf("pad %d button=%v axis=%d", i, buttons[id], axes[id])
		}
	}
	pads[0].press(sdl.GamepadButtonSouth, false)
	pads[1].detach()
	replacement := attachTestPad(t)
	drainTestPads(t, handle)
	if buttons[uint32(pads[0].id)] || !buttons[uint32(pads[2].id)] || !buttons[uint32(pads[3].id)] ||
		len(removed) != 1 || !removed[uint32(pads[1].id)] || len(added) != 5 || !added[uint32(replacement.id)] {
		t.Fatal("one player's release, removal or replacement affected the other controllers")
	}
}
