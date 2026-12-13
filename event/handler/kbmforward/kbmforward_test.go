package kbmforward

import (
	"context"
	"net"
	"sync"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/viiperclient"
	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/event/handler"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

type stubKBMCall struct {
	ctx        context.Context
	id         sdl.GamepadID
	deviceType string
	created    chan *viiperdevice.Device
	failed     chan error
}

type stubKBMBridge struct {
	mtx       sync.Mutex
	scheduled map[sdl.GamepadID]bool
	calls     int
	callCh    chan *stubKBMCall
}

func newStubKBMBridge() *stubKBMBridge {
	return &stubKBMBridge{
		scheduled: make(map[sdl.GamepadID]bool),
		callCh:    make(chan *stubKBMCall, 16),
	}
}

func (b *stubKBMBridge) CreateDevice(ctx context.Context, id sdl.GamepadID, devType string) (chan *viiperdevice.Device, chan error) {
	b.mtx.Lock()
	b.scheduled[id] = true
	b.calls++
	c := &stubKBMCall{
		ctx:        ctx,
		id:         id,
		deviceType: devType,
		created:    make(chan *viiperdevice.Device),
		failed:     make(chan error, 1),
	}
	b.mtx.Unlock()
	b.callCh <- c
	return c.created, c.failed
}

func (b *stubKBMBridge) unschedule(id sdl.GamepadID) {
	b.mtx.Lock()
	delete(b.scheduled, id)
	b.mtx.Unlock()
}

func (b *stubKBMBridge) callCount() int {
	b.mtx.Lock()
	defer b.mtx.Unlock()
	return b.calls
}

func (b *stubKBMBridge) IsCreateDeviceScheduled(id sdl.GamepadID) bool {
	b.mtx.Lock()
	defer b.mtx.Unlock()
	return b.scheduled[id]
}

func (b *stubKBMBridge) Ping(context.Context) (*viiperclient.PingResponse, error) { return nil, nil }
func (b *stubKBMBridge) Info() *viiperclient.PingResponse                         { return nil }
func (b *stubKBMBridge) Ready() bool                                              { return true }
func (b *stubKBMBridge) ResolvedAddressAndPort() string                           { return "127.0.0.1:3242" }
func (b *stubKBMBridge) IsLoopbackAddress() bool                                  { return false }

func newLoopbackKBMDevice(t *testing.T, devID, devType string) (*viiperdevice.Device, func()) {
	t.Helper()
	ln, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()
	client := viiperclient.New(ln.Addr().String())
	stream, err := client.OpenStream(ctx, 1, devID)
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
	vd := viiperdevice.New(stream, &viiperclient.Device{BusID: 1, DevID: devID, Type: devType}, nil)
	return vd, func() {
		_ = vd.Close()
		_ = peer.Close()
		_ = ln.Close()
	}
}

func waitUntil(t *testing.T, cond func() bool, msg string) {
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

func TestKBMForwardGuardsDuplicatesDuringHandoffWindow(t *testing.T) {
	bridge := newStubKBMBridge()
	c := &cmd.Context{ViiperBridge: bridge}
	devices := &handler.KBMDevices{}
	defer devices.Close()

	keyDown := KeyboardDown(c, devices)
	mouseMove := MouseMotion(c, devices)
	mouseDown := MouseButtonDown(c, devices)
	mouseWheel := MouseWheel(c, devices)

	if err := keyDown.Handler.Handle(t.Context(), &sdl.KeyboardEvent{Scancode: 4}); err != nil {
		t.Fatal(err)
	}
	kbCall := <-bridge.callCh
	bridge.unschedule(kbCall.id)

	// Repeated key events after bridge unscheduled must NOT duplicate creation.
	for range 4 {
		if err := keyDown.Handler.Handle(t.Context(), &sdl.KeyboardEvent{Scancode: 5}); err != nil {
			t.Fatal(err)
		}
	}

	if err := mouseMove.Handler.Handle(t.Context(), &sdl.MouseMotionEvent{XRel: 5, YRel: -3}); err != nil {
		t.Fatal(err)
	}
	msCall := <-bridge.callCh
	bridge.unschedule(msCall.id)

	// Repeated mouse motion/button/wheel events during handoff must NOT duplicate creation.
	for range 3 {
		if err := mouseMove.Handler.Handle(t.Context(), &sdl.MouseMotionEvent{XRel: 1}); err != nil {
			t.Fatal(err)
		}
		if err := mouseDown.Handler.Handle(t.Context(), &sdl.MouseButtonEvent{Button: 1}); err != nil {
			t.Fatal(err)
		}
		if err := mouseWheel.Handler.Handle(t.Context(), &sdl.MouseWheelEvent{IntegerY: 1}); err != nil {
			t.Fatal(err)
		}
	}

	if got := bridge.callCount(); got != 2 {
		t.Fatalf("CreateDevice called %d times during handoff, want 2 (1 keyboard + 1 mouse)", got)
	}

	kbVD, kbCleanup := newLoopbackKBMDevice(t, "k1", "keyboard")
	defer kbCleanup()
	msVD, msCleanup := newLoopbackKBMDevice(t, "m1", "mouse")
	defer msCleanup()

	kbCall.created <- kbVD
	msCall.created <- msVD

	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return devices.KeyboardDev == kbVD && devices.MouseDev == msVD
	}, "KBM devices were not assigned")
}

func TestKBMForwardRecoversClosedDevicesAndHandlesNil(t *testing.T) {
	bridge := newStubKBMBridge()
	c := &cmd.Context{ViiperBridge: bridge}

	// Nil devices and nil events must not panic.
	for _, fn := range []func() error{
		func() error { return KeyboardDown(c, nil).Handler.Handle(t.Context(), &sdl.KeyboardEvent{}) },
		func() error { return KeyboardUp(c, nil).Handler.Handle(t.Context(), &sdl.KeyboardEvent{}) },
		func() error { return MouseMotion(c, nil).Handler.Handle(t.Context(), &sdl.MouseMotionEvent{}) },
		func() error { return MouseButtonDown(c, nil).Handler.Handle(t.Context(), &sdl.MouseButtonEvent{}) },
		func() error { return MouseButtonUp(c, nil).Handler.Handle(t.Context(), &sdl.MouseButtonEvent{}) },
		func() error { return MouseWheel(c, nil).Handler.Handle(t.Context(), &sdl.MouseWheelEvent{}) },
		func() error { return WindowFocusLost(c, nil, nil).Handler.Handle(t.Context(), &sdl.WindowEvent{}) },
		func() error { return WindowHidden(c, nil, nil).Handler.Handle(t.Context(), &sdl.WindowEvent{}) },
	} {
		if err := fn(); err != nil {
			t.Fatal(err)
		}
	}

	devices := &handler.KBMDevices{}
	defer devices.Close()
	if err := KeyboardDown(c, devices).Handler.Handle(t.Context(), nil); err != nil {
		t.Fatal(err)
	}
	if err := MouseMotion(c, devices).Handler.Handle(t.Context(), nil); err != nil {
		t.Fatal(err)
	}

	// Closed KeyboardDev and MouseDev are cleared and recreated cleanly on next input.
	kb1, kb1Cleanup := newLoopbackKBMDevice(t, "k1", "keyboard")
	defer kb1Cleanup()
	ms1, ms1Cleanup := newLoopbackKBMDevice(t, "m1", "mouse")
	defer ms1Cleanup()
	_ = kb1.Close()
	_ = ms1.Close()

	devices.Lock()
	devices.KeyboardDev = kb1
	devices.MouseDev = ms1
	devices.Unlock()

	// Focus lost / hidden clear closed devices without sending state.
	if err := WindowFocusLost(c, nil, devices).Handler.Handle(t.Context(), &sdl.WindowEvent{}); err != nil {
		t.Fatal(err)
	}
	devices.Lock()
	if devices.KeyboardDev != nil || devices.MouseDev != nil {
		devices.Unlock()
		t.Fatal("WindowFocusLost did not clear closed KBM devices")
	}
	devices.KeyboardDev = kb1
	devices.MouseDev = ms1
	devices.Unlock()

	if err := KeyboardDown(c, devices).Handler.Handle(t.Context(), &sdl.KeyboardEvent{Scancode: 4}); err != nil {
		t.Fatal(err)
	}
	kbCall := <-bridge.callCh
	if err := MouseButtonDown(c, devices).Handler.Handle(t.Context(), &sdl.MouseButtonEvent{Button: 1}); err != nil {
		t.Fatal(err)
	}
	msCall := <-bridge.callCh

	kb2, kb2Cleanup := newLoopbackKBMDevice(t, "k2", "keyboard")
	defer kb2Cleanup()
	ms2, ms2Cleanup := newLoopbackKBMDevice(t, "m2", "mouse")
	defer ms2Cleanup()
	bridge.unschedule(kbCall.id)
	bridge.unschedule(msCall.id)
	kbCall.created <- kb2
	msCall.created <- ms2

	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return devices.KeyboardDev == kb2 && devices.MouseDev == ms2
	}, "recreated KBM devices were not assigned")
}
