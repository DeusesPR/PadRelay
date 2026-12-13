package input

import (
	"context"
	"math"
	"net"
	"sync"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/dualsense"
	"github.com/Alia5/VIIPER/device/dualshock4"
	"github.com/Alia5/VIIPER/device/ns2pro"
	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/viiperclient"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

type rumbleCall struct {
	gp         *sdl.Gamepad
	low, high  uint16
	durationMs uint32
}

type rumbleRecorder struct {
	mu    sync.Mutex
	calls []rumbleCall
}

func (r *rumbleRecorder) record(gp *sdl.Gamepad, low, high uint16, durationMs uint32) bool {
	r.mu.Lock()
	r.calls = append(r.calls, rumbleCall{gp: gp, low: low, high: high, durationMs: durationMs})
	r.mu.Unlock()
	return true
}

func (r *rumbleRecorder) snapshot() []rumbleCall {
	r.mu.Lock()
	defer r.mu.Unlock()
	out := make([]rumbleCall, len(r.calls))
	copy(out, r.calls)
	return out
}

func newLoopbackDeviceWithPeer(t *testing.T, info viiperclient.Device, onClose func()) (*viiperdevice.Device, net.Conn, func()) {
	t.Helper()
	ln, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()

	client := viiperclient.New(ln.Addr().String())
	stream, err := client.OpenStream(ctx, info.BusID, info.DevID)
	if err != nil {
		_ = ln.Close()
		t.Fatal(err)
	}
	peer, err := ln.Accept()
	if err != nil {
		_ = stream.Close()
		_ = ln.Close()
		t.Fatal(err)
	}
	infoCopy := info
	vd := viiperdevice.New(stream, &infoCopy, onClose)
	cleanup := func() {
		_ = vd.Close()
		_ = peer.Close()
		_ = ln.Close()
	}
	return vd, peer, cleanup
}

func waitFor(t *testing.T, cond func() bool, msg string) {
	t.Helper()
	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		if cond() {
			return
		}
		time.Sleep(time.Millisecond)
	}
	t.Fatal(msg)
}

func TestHandleFeedbackEOFClosesAllViiperTypesAndStopsSteamRumble(t *testing.T) {
	ds4Bytes, err := (&dualshock4.OutputState{RumbleLarge: 120, RumbleSmall: 64}).MarshalBinary()
	if err != nil {
		t.Fatal(err)
	}
	ds5Bytes, err := (&dualsense.OutputState{RumbleLarge: 90, RumbleSmall: 45}).MarshalBinary()
	if err != nil {
		t.Fatal(err)
	}

	cases := []struct {
		name      string
		devType   viiperdevice.Type
		wireBytes []byte
		wantLow   uint16
		wantHigh  uint16
	}{
		{
			name:      "xbox360",
			devType:   viiperdevice.DeviceTypeXbox360,
			wireBytes: []byte{40, 80},
			wantLow:   40 * 257,
			wantHigh:  80 * 257,
		},
		{
			name:      "dualshock4",
			devType:   viiperdevice.DeviceTypeDualShock4,
			wireBytes: ds4Bytes,
			wantLow:   120 * 257,
			wantHigh:  64 * 257,
		},
		{
			name:      "dualsense",
			devType:   viiperdevice.DeviceTypeDualSense,
			wireBytes: ds5Bytes,
			wantLow:   90 * 257,
			wantHigh:  45 * 257,
		},
		{
			name:      "dualsenseedge",
			devType:   viiperdevice.DeviceTypeDualSenseEdge,
			wireBytes: ds5Bytes,
			wantLow:   90 * 257,
			wantHigh:  45 * 257,
		},
		{
			name:    "ns2pro",
			devType: viiperdevice.DeviceTypeNS2Pro,
		},
		{
			name:    "keyboard",
			devType: viiperdevice.DeviceTypeKeyboard,
		},
	}

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			closedCh := make(chan struct{}, 1)
			vd, peer, cleanup := newLoopbackDeviceWithPeer(t, viiperclient.Device{
				BusID: 1,
				DevID: "1",
				Type:  string(tc.devType),
			}, func() {
				closedCh <- struct{}{}
			})
			defer cleanup()

			rec := &rumbleRecorder{}
			steamGP := &sdl.Gamepad{}
			d := &Device{rumbleGamepadFn: rec.record}
			d.Lock()
			d.SetSteamVirtualGamepad(steamGP, 10)
			d.SetViiperDevice(vd)
			d.Unlock()

			if len(tc.wireBytes) > 0 {
				if _, err := peer.Write(tc.wireBytes); err != nil {
					t.Fatal(err)
				}
				waitFor(t, func() bool {
					calls := rec.snapshot()
					return len(calls) >= 1 && calls[0].low == tc.wantLow && calls[0].high == tc.wantHigh
				}, "did not receive expected rumble feedback")
			} else if tc.devType == viiperdevice.DeviceTypeNS2Pro {
				var out ns2pro.OutputState
				out.LeftRumble[0] = 55
				out.RightRumble[0] = 77
				d.handleNS2ProFeedback(vd, &out)
				calls := rec.snapshot()
				if len(calls) != 1 || calls[0].low != 55*257 || calls[0].high != 77*257 {
					t.Fatalf("unexpected NS2Pro rumble calls: %+v", calls)
				}
			}

			// Peer drops connection without any input writes from PadRelay.
			_ = peer.Close()

			select {
			case <-closedCh:
			case <-time.After(2 * time.Second):
				t.Fatalf("%s: feedback EOF did not run vd.Close", tc.name)
			}
			if !vd.IsClosed() {
				t.Fatalf("%s: expected vd.IsClosed() == true after feedback EOF", tc.name)
			}
			if tc.devType != viiperdevice.DeviceTypeKeyboard {
				waitFor(t, func() bool {
					calls := rec.snapshot()
					return len(calls) >= 2 &&
						calls[len(calls)-1] == (rumbleCall{gp: steamGP, low: 0, high: 0, durationMs: 0})
				}, "SteamVirtualGamepad rumble was not stopped on feedback EOF")
			}
		})
	}
}

func TestSteamRumbleStopsEvenWhenViiperDeviceClearedBeforeFeedbackExit(t *testing.T) {
	vd, peer, cleanup := newLoopbackDeviceWithPeer(t, viiperclient.Device{
		BusID: 1, DevID: "2", Type: string(viiperdevice.DeviceTypeDualSense),
	}, nil)
	defer cleanup()

	rec := &rumbleRecorder{}
	steamGP := &sdl.Gamepad{}
	d := &Device{rumbleGamepadFn: rec.record}
	d.Lock()
	d.SetSteamVirtualGamepad(steamGP, 20)
	d.SetViiperDevice(vd)
	d.Unlock()

	d.handleDualSenseFeedback(vd, &dualsense.OutputState{RumbleLarge: 200, RumbleSmall: 100})

	// Hold d.Lock while closing vd and clearing d.ViiperDevice = nil (just like
	// gamepadupdated does when it observes IsClosed() before handleFeedback's defer locks).
	d.Lock()
	_ = peer.Close()
	waitFor(t, func() bool { return vd.IsClosed() }, "vd did not close on peer EOF")
	d.ViiperDevice = nil
	d.Unlock()

	waitFor(t, func() bool {
		calls := rec.snapshot()
		return len(calls) >= 2 && calls[len(calls)-1] == (rumbleCall{gp: steamGP, low: 0, high: 0, durationMs: 0})
	}, "stale SteamVirtualGamepad rumble was not stopped after ViiperDevice cleared to nil")
}

func TestSteamRumbleReplacementDoesNotInterruptNewSession(t *testing.T) {
	vd1, peer1, cleanup1 := newLoopbackDeviceWithPeer(t, viiperclient.Device{
		BusID: 1, DevID: "3", Type: string(viiperdevice.DeviceTypeDualShock4),
	}, nil)
	defer cleanup1()
	vd2, _, cleanup2 := newLoopbackDeviceWithPeer(t, viiperclient.Device{
		BusID: 1, DevID: "4", Type: string(viiperdevice.DeviceTypeDualShock4),
	}, nil)
	defer cleanup2()

	rec := &rumbleRecorder{}
	steamGP := &sdl.Gamepad{}
	d := &Device{rumbleGamepadFn: rec.record}
	d.Lock()
	d.SetSteamVirtualGamepad(steamGP, 30)
	d.SetViiperDevice(vd1)
	d.Unlock()

	d.handleDualShock4Feedback(vd1, &dualshock4.OutputState{RumbleLarge: 180, RumbleSmall: 90})

	// Hold d.Lock across replacement and new session rumble so vd1's exiting
	// handleFeedback defer runs strictly AFTER vd2 starts its own rumble.
	d.Lock()
	_ = peer1.Close()
	waitFor(t, func() bool { return vd1.IsClosed() }, "vd1 did not close")
	d.SetViiperDevice(vd2)
	d.Unlock()

	// Replacement must have stopped vd1's rumble.
	calls := rec.snapshot()
	if len(calls) < 2 || calls[len(calls)-1] != (rumbleCall{gp: steamGP, low: 0, high: 0, durationMs: 0}) {
		t.Fatalf("expected stop rumble on replacement, got %+v", calls)
	}

	// New session starts rumble; late vd1 feedback or defer must NOT stop it.
	d.handleDualShock4Feedback(vd2, &dualshock4.OutputState{RumbleLarge: 50, RumbleSmall: 25})
	d.handleDualShock4Feedback(vd1, &dualshock4.OutputState{RumbleLarge: 255, RumbleSmall: 255})
	time.Sleep(20 * time.Millisecond)

	calls = rec.snapshot()
	last := calls[len(calls)-1]
	want := rumbleCall{gp: steamGP, low: 50 * 257, high: 25 * 257, durationMs: math.MaxUint32}
	if last != want {
		t.Fatalf("new session rumble interrupted: last=%+v want=%+v all=%+v", last, want, calls)
	}

	// Detach while SteamVirtualGamepad is still open stops vd2's rumble.
	d.Lock()
	detached := d.detachViiperDevice()
	d.Unlock()
	if detached != vd2 {
		t.Fatalf("expected detached == vd2, got %v", detached)
	}
	_ = detached.Close()

	calls = rec.snapshot()
	if calls[len(calls)-1] != (rumbleCall{gp: steamGP, low: 0, high: 0, durationMs: 0}) {
		t.Fatalf("detach did not stop SteamVirtualGamepad rumble: %+v", calls)
	}

	// CompleteViiperCreate replacement path also clears stale SteamVirtualGamepad rumble.
	vd3, _, cleanup3 := newLoopbackDeviceWithPeer(t, viiperclient.Device{
		BusID: 1, DevID: "10", Type: string(viiperdevice.DeviceTypeDualSense),
	}, nil)
	defer cleanup3()
	vd4, _, cleanup4 := newLoopbackDeviceWithPeer(t, viiperclient.Device{
		BusID: 1, DevID: "11", Type: string(viiperdevice.DeviceTypeDualSense),
	}, nil)
	defer cleanup4()

	d.Lock()
	d.SetViiperDevice(vd3)
	d.Unlock()
	d.handleDualSenseFeedback(vd3, &dualsense.OutputState{RumbleLarge: 140, RumbleSmall: 70})

	// Close vd3 while keeping d.Lock so CompleteViiperCreate sees closed vd3 and replaces it.
	d.Lock()
	_ = vd3.Close()
	token, ok := d.BeginViiperCreate(30)
	if !ok {
		d.Unlock()
		t.Fatal("BeginViiperCreate failed for closed vd3")
	}
	assigned, replaced := d.CompleteViiperCreate(token, 30, vd4)
	d.Unlock()
	if !assigned || replaced != vd3 {
		t.Fatalf("CompleteViiperCreate = (%t, %v), want (true, vd3)", assigned, replaced)
	}
	calls = rec.snapshot()
	if calls[len(calls)-1] != (rumbleCall{gp: steamGP, low: 0, high: 0, durationMs: 0}) {
		t.Fatalf("CompleteViiperCreate replacement did not stop stale rumble: %+v", calls)
	}
}

func TestDetachAndCloseAvoidSDLOnClosedHandles(t *testing.T) {
	// Case 1: CloseGamePad order (gp.Close -> SetSteamVirtualGamepad(nil, 0) -> detachViiperDevice)
	// must NEVER call Rumble after gp.Close().
	vd1, _, cleanup1 := newLoopbackDeviceWithPeer(t, viiperclient.Device{
		BusID: 1, DevID: "5", Type: string(viiperdevice.DeviceTypeXbox360),
	}, nil)
	defer cleanup1()

	rec := &rumbleRecorder{}
	steamGP := &sdl.Gamepad{}
	d := &Device{rumbleGamepadFn: rec.record}
	d.Lock()
	d.SetSteamVirtualGamepad(steamGP, 40)
	d.SetViiperDevice(vd1)
	d.Unlock()

	d.handleXbox360Feedback(vd1, &xbox360.XRumbleState{LeftMotor: 200, RightMotor: 100})
	before := len(rec.snapshot())

	d.Lock()
	steamGP.Close()
	d.SetSteamVirtualGamepad(nil, 0)
	detached := d.detachViiperDevice()
	d.Unlock()
	if detached != nil {
		_ = detached.Close()
	}
	time.Sleep(20 * time.Millisecond)

	if after := len(rec.snapshot()); after != before {
		t.Fatalf("rumble was called on closed SteamVirtualGamepad handle: before=%d after=%d calls=%+v", before, after, rec.snapshot())
	}

	// Case 2: Device.Close() stops rumble BEFORE closing open SteamVirtualGamepad,
	// and a second Close() makes zero additional calls.
	vd2, _, cleanup2 := newLoopbackDeviceWithPeer(t, viiperclient.Device{
		BusID: 1, DevID: "6", Type: string(viiperdevice.DeviceTypeDualSense),
	}, nil)
	defer cleanup2()

	rec2 := &rumbleRecorder{}
	openGP := &sdl.Gamepad{}
	d2 := &Device{rumbleGamepadFn: rec2.record}
	d2.Lock()
	d2.SetRealGamepad(openGP, 41, 0x054C, 0x0CE6)
	d2.SetSteamVirtualGamepad(openGP, 41) // shared handle path
	d2.SetViiperDevice(vd2)
	d2.Unlock()

	d2.handleDualSenseFeedback(vd2, &dualsense.OutputState{RumbleLarge: 128, RumbleSmall: 64})
	d2.Lock()
	d2.Close()
	d2.Close() // idempotent
	d2.Unlock()
	time.Sleep(20 * time.Millisecond)

	calls := rec2.snapshot()
	if len(calls) != 2 || calls[1] != (rumbleCall{gp: openGP, low: 0, high: 0, durationMs: 0}) {
		t.Fatalf("unexpected rumble calls during Device.Close: %+v", calls)
	}
}

func TestGameVibrationStopPreservesValidLocalCue(t *testing.T) {
	vd1, peer1, cleanup1 := newLoopbackDeviceWithPeer(t, viiperclient.Device{
		BusID: 1, DevID: "7", Type: string(viiperdevice.DeviceTypeXbox360),
	}, nil)
	defer cleanup1()
	vd2, _, cleanup2 := newLoopbackDeviceWithPeer(t, viiperclient.Device{
		BusID: 1, DevID: "8", Type: string(viiperdevice.DeviceTypeXbox360),
	}, nil)
	defer cleanup2()

	d := &Device{}
	realGP := &sdl.Gamepad{}
	d.Lock()
	d.SetRealGamepad(realGP, 50, 0x28DE, 0x1304)
	d.SetViiperDevice(vd1)
	cueUntil := time.Now().Add(time.Second)
	cueTimer := time.AfterFunc(time.Hour, func() {})
	defer cueTimer.Stop()
	d.vibration.cue = [2]uint16{12000, 24000}
	d.vibration.until = cueUntil
	d.vibration.timer = cueTimer
	d.vibration.generation = 7
	d.Unlock()

	assertCueIntact := func(stage string) {
		t.Helper()
		d.Lock()
		defer d.Unlock()
		if d.vibration.game != [2]uint16{} {
			t.Fatalf("%s: game vibration not cleared: %v", stage, d.vibration.game)
		}
		if d.vibration.cue != [2]uint16{12000, 24000} || !d.vibration.until.Equal(cueUntil) || d.vibration.timer != cueTimer || d.vibration.generation != 7 {
			t.Fatalf("%s: valid local cue was interrupted: %+v", stage, d.vibration)
		}
		low, high, _ := d.vibration.mix(cueUntil.Add(-500 * time.Millisecond))
		if low != 12000 || high != 24000 {
			t.Fatalf("%s: mixed output lost local cue: %d/%d", stage, low, high)
		}
	}

	// 1. Endpoint loss clears game rumble while preserving local cue.
	d.handleXbox360Feedback(vd1, &xbox360.XRumbleState{LeftMotor: 255, RightMotor: 128})
	_ = peer1.Close()
	waitFor(t, func() bool {
		d.Lock()
		defer d.Unlock()
		return vd1.IsClosed() && d.vibration.game == [2]uint16{}
	}, "endpoint loss did not clear game vibration")
	assertCueIntact("endpoint loss")

	// 2. Replacement clears game rumble while preserving local cue.
	d.Lock()
	d.SetViiperDevice(vd2)
	d.Unlock()
	d.handleXbox360Feedback(vd2, &xbox360.XRumbleState{LeftMotor: 200, RightMotor: 100})
	vd3, _, cleanup3 := newLoopbackDeviceWithPeer(t, viiperclient.Device{
		BusID: 1, DevID: "9", Type: string(viiperdevice.DeviceTypeXbox360),
	}, nil)
	defer cleanup3()
	d.Lock()
	d.SetViiperDevice(vd3)
	d.Unlock()
	assertCueIntact("replacement")

	// 3. Detach clears game rumble while preserving local cue.
	d.handleXbox360Feedback(vd3, &xbox360.XRumbleState{LeftMotor: 150, RightMotor: 75})
	d.Lock()
	detached := d.detachViiperDevice()
	d.Unlock()
	if detached != nil {
		_ = detached.Close()
	}
	assertCueIntact("detach")

	// 4. Full Device.Close() stops cue timer cleanly.
	d.Lock()
	d.Close()
	if d.vibration.timer != nil || !d.vibration.until.IsZero() || d.vibration.cue != [2]uint16{} {
		d.Unlock()
		t.Fatalf("Device.Close did not stop local cue: %+v", d.vibration)
	}
	d.Unlock()
}

func TestNilDeviceAndTypedNilFeedbackDoNotPanic(t *testing.T) {
	var nilDev *Device
	nilDev.SetRealGamepad(nil, 0, 0, 0)
	nilDev.SetSteamVirtualGamepad(nil, 0)
	if nilDev.RealGamepadID() != 0 || nilDev.SteamVirtualGamepadID() != 0 || nilDev.HasLiveSteamVirtualGamepad(1) {
		t.Fatal("nil device reported live gamepad")
	}
	if nilDev.IsViiperCreatePending() {
		t.Fatal("nil device reported create pending")
	}
	if _, ok := nilDev.BeginViiperCreate(1); ok {
		t.Fatal("nil device accepted BeginViiperCreate")
	}
	nilDev.SetViiperCreateCancel(1, func() {})
	if assigned, replaced := nilDev.CompleteViiperCreate(1, 1, nil); assigned || replaced != nil {
		t.Fatal("nil device accepted CompleteViiperCreate")
	}
	if nilDev.FinishViiperCreate(1) {
		t.Fatal("nil device accepted FinishViiperCreate")
	}
	nilDev.CancelViiperCreate()
	if nilDev.detachViiperDevice() != nil {
		t.Fatal("nil device returned detached device")
	}
	if _, _, err := nilDev.Gamepad(1); err != ErrNoDeviceForID {
		t.Fatalf("nil device Gamepad err = %v, want ErrNoDeviceForID", err)
	}
	nilDev.SetViiperDevice(nil)
	nilDev.clearGameVibration()
	nilDev.handleFeedback(nil)
	nilDev.Close()

	// Typed nil feedback payloads and nil vd on a live Device must not panic.
	d := &Device{}
	d.handleFeedback(nil)
	d.handleXbox360Feedback(nil, nil)
	d.handleDualShock4Feedback(nil, nil)
	d.handleDualSenseFeedback(nil, nil)
	d.handleNS2ProFeedback(nil, nil)

	vd := &viiperdevice.Device{}
	d.ViiperDevice = vd
	d.SteamVirtualGamepad = &sdl.Gamepad{}
	d.handleXbox360Feedback(vd, (*xbox360.XRumbleState)(nil))
	d.handleDualShock4Feedback(vd, (*dualshock4.OutputState)(nil))
	d.handleDualSenseFeedback(vd, (*dualsense.OutputState)(nil))
	d.handleNS2ProFeedback(vd, (*ns2pro.OutputState)(nil))
}
