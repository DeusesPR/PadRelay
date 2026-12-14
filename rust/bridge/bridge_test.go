package main

import (
	"bytes"
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"math"
	"net"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/usbip"
	"padrelay.local/padrelay/input/viiperdevice"
)

func TestEncodeXboxButtons(t *testing.T) {
	// Bit 0 is unused and bits >= 18 are ignored.
	got := encodeXboxInput(1|uint64(1<<18)|uint64(1<<63), [6]int16{})
	if got != (xbox360.InputState{}) {
		t.Fatalf("unused bits produced non-neutral state: %+v", got)
	}

	cases := []struct {
		name string
		bit  uint
		want xbox360.InputState
	}{
		{"a", 1, xbox360.InputState{Buttons: xbox360.ButtonA}},
		{"b", 2, xbox360.InputState{Buttons: xbox360.ButtonB}},
		{"x", 3, xbox360.InputState{Buttons: xbox360.ButtonX}},
		{"y", 4, xbox360.InputState{Buttons: xbox360.ButtonY}},
		{"lb", 5, xbox360.InputState{Buttons: xbox360.ButtonLShoulder}},
		{"rb", 6, xbox360.InputState{Buttons: xbox360.ButtonRShoulder}},
		{"ls", 7, xbox360.InputState{Buttons: xbox360.ButtonLThumb}},
		{"rs", 8, xbox360.InputState{Buttons: xbox360.ButtonRThumb}},
		{"back", 9, xbox360.InputState{Buttons: xbox360.ButtonBack}},
		{"start", 10, xbox360.InputState{Buttons: xbox360.ButtonStart}},
		{"guide", 11, xbox360.InputState{Buttons: xbox360.ButtonGuide}},
		{"up", 12, xbox360.InputState{Buttons: xbox360.ButtonDPadUp}},
		{"down", 13, xbox360.InputState{Buttons: xbox360.ButtonDPadDown}},
		{"left", 14, xbox360.InputState{Buttons: xbox360.ButtonDPadLeft}},
		{"right", 15, xbox360.InputState{Buttons: xbox360.ButtonDPadRight}},
		{"lt", 16, xbox360.InputState{LT: 255}},
		{"rt", 17, xbox360.InputState{RT: 255}},
	}
	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			st := encodeXboxInput(uint64(1)<<tc.bit, [6]int16{})
			if st != tc.want {
				t.Fatalf("bit %d (%s): got %+v want %+v", tc.bit, tc.name, st, tc.want)
			}
		})
	}
}

func TestAllStickYValues(t *testing.T) {
	for i := math.MinInt16; i <= math.MaxInt16; i++ {
		scale := 32768.0 / 32767.0
		if i < 0 {
			scale = 32767.0 / 32768.0
		}
		want := int16(math.Round(-float64(i) * scale))
		if got := invertStickY(int16(i)); got != want {
			t.Fatalf("Y %d gave %d, want %d", i, got, want)
		}
	}
}

func TestEncodeXboxAxesAndTriggers(t *testing.T) {
	// SDL axis order: LX, LY, RX, RY, LT, RT (Y positive down -> Xbox Y positive up).
	st := encodeXboxInput(0, [6]int16{7000, -4000, -11000, 6000, 16384, 32767})
	want := xbox360.InputState{
		LX: 7000,
		LY: 4000,
		RX: -11000,
		RY: -6000,
		LT: 128,
		RT: 255,
	}
	if st != want {
		t.Fatalf("axes: got %+v want %+v", st, want)
	}

	// MinInt16 Y must saturate to MaxInt16 (no int16 overflow), negative triggers clamp to 0.
	extreme := encodeXboxInput(0, [6]int16{math.MinInt16, math.MinInt16, math.MaxInt16, math.MaxInt16, -500, -32768})
	wantExtreme := xbox360.InputState{
		LX: math.MinInt16,
		LY: math.MaxInt16,
		RX: math.MaxInt16,
		RY: math.MinInt16,
		LT: 0,
		RT: 0,
	}
	if extreme != wantExtreme {
		t.Fatalf("extreme axes: got %+v want %+v", extreme, wantExtreme)
	}

	// Digital LT/RT button bits (16, 17) force full 255 even if analog axis is 0.
	digital := encodeXboxInput(bitXboxLT|bitXboxRT, [6]int16{0, 0, 0, 0, 100, 0})
	if digital.LT != 255 || digital.RT != 255 {
		t.Fatalf("digital trigger override: got LT=%d RT=%d want 255,255", digital.LT, digital.RT)
	}
}

func TestScaleRumble(t *testing.T) {
	low, high := scaleRumble(xbox360.XRumbleState{LeftMotor: 0, RightMotor: 255})
	if low != 0 || high != 65535 {
		t.Fatalf("got (%d,%d) want (0,65535)", low, high)
	}
	low, high = scaleRumble(xbox360.XRumbleState{LeftMotor: 1, RightMotor: 128})
	if low != 257 || high != 128*257 {
		t.Fatalf("got (%d,%d) want (257,%d)", low, high, 128*257)
	}
}

func TestOnDemandDriverProbeAndBounds(t *testing.T) {
	probeCalls := 0
	m := newBridgeManager(true, func() error {
		probeCalls++
		return errors.New("simulated missing usbip-win2")
	})
	defer m.Shutdown()

	// Invalid slot must fail before probing driver or starting host.
	if h, code, err := m.Open(4); err == nil || h != 0 || code != rcInvalidArg {
		t.Fatalf("slot 4: h=%d code=%d err=%v", h, code, err)
	}
	if probeCalls != 0 || m.host != nil {
		t.Fatalf("invalid slot probed driver (%d) or started host", probeCalls)
	}

	// Missing driver must return rcDriverUnavailable without starting host.
	if h, code, err := m.Open(0); err == nil || h != 0 || code != rcDriverUnavailable {
		t.Fatalf("missing driver: h=%d code=%d err=%v", h, code, err)
	}
	if probeCalls != 1 || m.host != nil {
		t.Fatalf("expected 1 probe and no host, got probes=%d host=%v", probeCalls, m.host)
	}
}

func TestFourSlotLifecycleAndUnplug(t *testing.T) {
	m := newBridgeManager(false, nil)
	defer m.Shutdown()

	if m.host != nil {
		t.Fatal("host started before first Open")
	}

	var handles [maxXboxSlots]uint64
	for slot := uint32(0); slot < maxXboxSlots; slot++ {
		h, code, err := m.Open(slot)
		if err != nil || code != rcOK || h == 0 {
			t.Fatalf("open slot %d: h=%d code=%d err=%v", slot, h, code, err)
		}
		handles[slot] = h
	}

	// Duplicate open on an active slot must fail.
	if h, code, err := m.Open(1); err == nil || h != 0 || code != rcSlotInUse {
		t.Fatalf("duplicate open slot 1: h=%d code=%d err=%v", h, code, err)
	}

	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()

	bus := m.host.Bus(m.busID)
	if bus == nil || len(bus.Devices()) != maxXboxSlots {
		t.Fatalf("expected %d virtual devices on bus, got %v", maxXboxSlots, bus)
	}

	// Consume initial neutral reports and verify per-slot input and rumble.
	neutral := xbox360.NewInputState().BuildReport()
	for slot := range maxXboxSlots {
		ep := bus.Devices()[slot]
		if raw := ep.HandleTransfer(ctx, 1, usbip.DirIn, nil); !bytes.Equal(raw, neutral) {
			t.Fatalf("slot %d initial report %x want %x", slot, raw, neutral)
		}

		btn := uint64(1) << (slot + 1)
		axes := [6]int16{int16(1000 * (slot + 1)), int16(-2000 * (slot + 1)), 0, 0, 0, 32767}
		if code, err := m.Submit(handles[slot], btn, axes); err != nil || code != rcOK {
			t.Fatalf("submit slot %d: code=%d err=%v", slot, code, err)
		}

		wantState := encodeXboxInput(btn, axes)
		want := wantState.BuildReport()
		if raw := ep.HandleTransfer(ctx, 1, usbip.DirIn, nil); !bytes.Equal(raw, want) {
			t.Fatalf("slot %d report %x want %x", slot, raw, want)
		}

		// Latest-wins rumble feedback: send two packets before polling.
		ep.HandleTransfer(ctx, 1, usbip.DirOut, []byte{0, 8, 0, 10, 20, 0, 0, 0})
		ep.HandleTransfer(ctx, 1, usbip.DirOut, []byte{0, 8, 0, byte(50 + slot), byte(100 + slot), 0, 0, 0})
		low, high, st := m.Feedback(handles[slot])
		if st != fbReady || low != uint16(50+slot)*257 || high != uint16(100+slot)*257 {
			t.Fatalf("slot %d feedback: status=%d (%d,%d)", slot, st, low, high)
		}
		if _, _, st := m.Feedback(handles[slot]); st != fbNone {
			t.Fatalf("slot %d second feedback poll: status=%d want %d", slot, st, fbNone)
		}
	}

	// Simulate external host unplug of slot 2's device.
	oldHandle := handles[2]
	entry2 := m.lookup(oldHandle)
	if err := bus.Remove(bus.Devices()[2]); err != nil {
		t.Fatalf("simulate unplug slot 2: %v", err)
	}
	deadline := time.Now().Add(2 * time.Second)
	for !entry2.isDead() && time.Now().Before(deadline) {
		time.Sleep(5 * time.Millisecond)
	}
	if !entry2.isDead() {
		t.Fatal("external unplug did not mark slot dead")
	}
	if code, err := m.Submit(oldHandle, bitXboxA, [6]int16{}); err == nil || code != rcDisconnected {
		t.Fatalf("submit on unplugged handle: code=%d err=%v", code, err)
	}

	// Reopening slot 2 while old handle hasn't been closed yet must succeed with a new handle.
	newHandle, code, err := m.Open(2)
	if err != nil || code != rcOK || newHandle == 0 || newHandle == oldHandle {
		t.Fatalf("reopen slot 2: h=%d code=%d err=%v", newHandle, code, err)
	}
	handles[2] = newHandle

	// Closing the stale handle must NOT affect the reopened slot 2.
	m.Close(oldHandle)
	if code, err := m.Submit(newHandle, bitXboxB, [6]int16{}); err != nil || code != rcOK {
		t.Fatalf("submit reopened slot 2 after stale close: code=%d err=%v", code, err)
	}

	// Closing all slots tears down the embedded VIIPER host automatically.
	for _, h := range handles {
		m.Close(h)
		// Double-close must be a safe no-op.
		m.Close(h)
	}
	if m.host != nil || m.client != nil {
		t.Fatal("host was not stopped after closing last slot")
	}

	// Reopening after full teardown restarts the host on demand.
	restarted, code, err := m.Open(0)
	if err != nil || code != rcOK || restarted == 0 {
		t.Fatalf("reopen after teardown: h=%d code=%d err=%v", restarted, code, err)
	}
	m.Shutdown()
	if m.host != nil || m.client != nil {
		t.Fatal("Shutdown did not stop host")
	}
}

func TestLoopbackUSBIPTransfer(t *testing.T) {
	if !patchedUSB {
		t.Skip("Run build.ps1 -Test to exercise the patched USB transport")
	}
	t.Run("client disconnect", func(t *testing.T) { loopbackTransfer(t, true) })
	t.Run("release before detach", func(t *testing.T) { loopbackTransfer(t, false) })
}

func loopbackTransfer(t *testing.T, disconnect bool) {
	m := newBridgeManager(false, nil)
	defer m.Shutdown()

	handle, code, err := m.Open(0)
	if err != nil || code != rcOK {
		t.Fatalf("open slot 0: code=%d err=%v", code, err)
	}
	entry := m.lookup(handle)
	port := m.host.USBPort()
	if port == 0 {
		t.Fatal("host USBPort is 0")
	}

	conn, err := (&net.Dialer{Timeout: 2 * time.Second}).Dial("tcp", fmt.Sprintf("127.0.0.1:%d", port))
	if err != nil {
		t.Fatalf("dial loopback USB/IP: %v", err)
	}
	defer conn.Close()

	// Import virtual Xbox 360 device over loopback USB/IP.
	var busName [32]byte
	copy(busName[:], fmt.Sprintf("%d-%s", entry.dev.Info().BusID, entry.dev.Info().DevID))
	var rep struct {
		usbip.MgmtHeader
		Body [312]byte
	}
	_ = conn.SetDeadline(time.Now().Add(3 * time.Second))
	if err := (&usbip.MgmtHeader{Version: usbip.Version, Command: usbip.OpReqImport}).Write(conn); err != nil {
		t.Fatal(err)
	}
	if _, err := conn.Write(busName[:]); err != nil {
		t.Fatal(err)
	}
	if err := binary.Read(conn, binary.BigEndian, &rep); err != nil {
		t.Fatal(err)
	}
	if rep.Command != usbip.OpRepImport || rep.Status != 0 {
		t.Fatalf("import failed: %+v", rep.MgmtHeader)
	}

	seq := uint32(0)
	urb := func(dir uint32, out []byte, n uint32) ([]byte, error) {
		seq++
		var req bytes.Buffer
		var ret usbip.RetSubmit
		_ = (&usbip.CmdSubmit{
			Basic:             usbip.HeaderBasic{Command: usbip.CmdSubmitCode, Seqnum: seq, Dir: dir, Ep: 1},
			TransferBufferLen: n,
		}).Write(&req)
		req.Write(out)
		if _, err := conn.Write(req.Bytes()); err != nil {
			return nil, err
		}
		if err := binary.Read(conn, binary.BigEndian, &ret); err != nil {
			return nil, err
		}
		if ret.Status != 0 || ret.ActualLength != n {
			return nil, fmt.Errorf("URB status=%d len=%d", ret.Status, ret.ActualLength)
		}
		if dir != usbip.DirIn {
			return nil, nil
		}
		buf := make([]byte, n)
		return buf, usbip.ReadExactly(conn, buf)
	}

	// Initial neutral report.
	neutral := xbox360.NewInputState().BuildReport()
	raw, err := urb(usbip.DirIn, nil, 20)
	if err != nil || !bytes.Equal(raw, neutral) {
		t.Fatalf("initial URB: %x err=%v", raw, err)
	}

	// Submit button A + stick Y down (positive SDL Y -> negative Xbox Y) + RT digital bit.
	axes := [6]int16{1234, 5678, -9000, -1000, 16384, 0}
	if code, err := m.Submit(handle, bitXboxA|bitXboxRT, axes); err != nil || code != rcOK {
		t.Fatalf("submit: code=%d err=%v", code, err)
	}
	wantState := encodeXboxInput(bitXboxA|bitXboxRT, axes)
	want := wantState.BuildReport()
	for {
		raw, err = urb(usbip.DirIn, nil, 20)
		if err != nil {
			t.Fatalf("read submitted URB: %v", err)
		}
		if bytes.Equal(raw, neutral) {
			continue
		}
		if !bytes.Equal(raw, want) {
			t.Fatalf("submitted URB %x want %x", raw, want)
		}
		break
	}

	// Send Xbox 360 rumble packet over USB/IP OUT endpoint.
	if _, err := urb(usbip.DirOut, []byte{0, 8, 0, 200, 100, 0, 0, 0}, 8); err != nil {
		t.Fatalf("send rumble URB: %v", err)
	}
	low, high, status := m.Feedback(handle)
	if status != fbReady || low != 200*257 || high != 100*257 {
		t.Fatalf("feedback over USB/IP: status=%d (%d,%d)", status, low, high)
	}

	peer, _, err := m.Open(1)
	if err != nil {
		t.Fatal(err)
	}
	if disconnect {
		conn.Close()
		select {
		case <-entry.dev.DeviceCtx.Done():
		case <-time.After(time.Second):
			t.Fatal("lost USB client still owns slot")
		}
		if code, _ := m.Submit(handle, bitXboxA, axes); code != rcDisconnected {
			t.Fatal("accepted input after disconnect")
		}
		fresh, code, err := m.Open(0)
		if code != rcOK || fresh == handle {
			t.Fatalf("reopen: %d %v", code, err)
		}
		m.Close(handle)
		if code, err := m.Submit(fresh, bitXboxB, axes); code != rcOK {
			t.Fatal(err)
		}
	} else {
		finished := make(chan struct{})
		go func() { m.Close(handle); close(finished) }()
		for {
			raw, err := urb(usbip.DirIn, nil, 20)
			if err != nil {
				t.Fatalf("closed without neutral report: %v", err)
			}
			if bytes.Equal(raw, neutral) {
				break
			}
		}
		select {
		case <-finished:
		case <-time.After(time.Second):
			t.Fatal("close stalled")
		}
	}
	if code, err := m.Submit(peer, bitXboxB, axes); code != rcOK {
		t.Fatal(err)
	}
}

func TestBlockedAttach(t *testing.T) {
	for _, shutdown := range []bool{false, true} {
		t.Run(fmt.Sprintf("shutdown=%t", shutdown), func(t *testing.T) {
			m := newBridgeManager(false, nil)
			defer m.Shutdown()
			peer, _, err := m.Open(1)
			if err != nil {
				t.Fatal(err)
			}
			started := make(chan *viiperdevice.Device, 1)
			stuck := make(chan struct{})
			defer close(stuck)
			m.connect = func(ctx context.Context, host *viiperembed.Host, bus uint32, closed func(*viiperdevice.Device)) (*viiperdevice.Device, error) {
				d, err := viiperdevice.NewLocalXbox(ctx, host, bus, closed)
				started <- d
				<-stuck // deliberately ignore cancellation to simulate a blocked driver
				return d, err
			}
			if !shutdown {
				m.attachTimeout = 500 * time.Millisecond
			}
			result := make(chan int32, 1)
			go func() { _, code, _ := m.Open(0); result <- code }()
			select {
			case d := <-started:
				if d == nil {
					t.Fatal("no device")
				}
			case <-time.After(time.Second):
				t.Fatal("attach never started")
			}
			closed := make(chan struct{})
			go func() { m.Close(peer); close(closed) }()
			select {
			case <-closed:
			case <-time.After(400 * time.Millisecond):
				t.Fatal("peer blocked behind attach")
			}
			if shutdown {
				m.Shutdown()
			}
			select {
			case code := <-result:
				if code != rcDisconnected {
					t.Fatal(code)
				}
			case <-time.After(time.Second):
				t.Fatal("open ignored cancellation")
			}
			if m.host != nil || len(m.handles) != 0 {
				t.Fatal("abandoned host still owned")
			}
			m.connect = viiperdevice.NewLocalXbox
			if _, code, err := m.Open(0); code != rcOK {
				t.Fatal(err)
			}
		})
	}
}

func TestFourConcurrentOpens(t *testing.T) {
	m := newBridgeManager(false, nil)
	defer m.Shutdown()
	results := make(chan error, maxXboxSlots)
	for slot := range uint32(maxXboxSlots) {
		go func() { _, _, err := m.Open(slot); results <- err }()
	}
	for range maxXboxSlots {
		if err := <-results; err != nil {
			t.Fatal(err)
		}
	}
	if len(m.host.Bus(m.busID).Devices()) != maxXboxSlots {
		t.Fatal("missing pad")
	}
}
