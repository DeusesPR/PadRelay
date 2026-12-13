package gamepadupdated

import (
	"context"
	"net"
	"sync"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/viiperclient"
	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

type stubStore struct {
	mtx     sync.Mutex
	devices map[sdl.GamepadID]*input.Device
}

func (s *stubStore) OpenGamePad(id sdl.GamepadID) (*input.Device, error) { return nil, nil }
func (s *stubStore) CloseGamePad(id sdl.GamepadID) error {
	s.mtx.Lock()
	dev, ok := s.devices[id]
	delete(s.devices, id)
	s.mtx.Unlock()
	if ok && dev != nil {
		dev.Lock()
		dev.CancelViiperCreate()
		dev.SetSteamVirtualGamepad(nil, 0)
		vd := dev.ViiperDevice
		dev.ViiperDevice = nil
		dev.Unlock()
		if vd != nil {
			_ = vd.Close()
		}
	}
	return nil
}
func (s *stubStore) DeviceForID(id sdl.GamepadID) (*input.Device, bool) {
	s.mtx.Lock()
	defer s.mtx.Unlock()
	dev, ok := s.devices[id]
	return dev, ok
}
func (s *stubStore) Empty() bool              { return len(s.devices) == 0 }
func (s *stubStore) Devices() []*input.Device { return nil }

type stubCall struct {
	ctx     context.Context
	id      sdl.GamepadID
	created chan *viiperdevice.Device
	failed  chan error
}

type stubBridge struct {
	mtx       sync.Mutex
	scheduled map[sdl.GamepadID]bool
	calls     int
	callCh    chan *stubCall
}

func newStubBridge() *stubBridge {
	return &stubBridge{
		scheduled: make(map[sdl.GamepadID]bool),
		callCh:    make(chan *stubCall, 16),
	}
}

func (b *stubBridge) CreateDevice(ctx context.Context, id sdl.GamepadID, _ string) (chan *viiperdevice.Device, chan error) {
	b.mtx.Lock()
	b.scheduled[id] = true
	b.calls++
	c := &stubCall{
		ctx:     ctx,
		id:      id,
		created: make(chan *viiperdevice.Device),
		failed:  make(chan error, 1),
	}
	b.mtx.Unlock()
	b.callCh <- c
	return c.created, c.failed
}

func (b *stubBridge) unschedule(id sdl.GamepadID) {
	b.mtx.Lock()
	delete(b.scheduled, id)
	b.mtx.Unlock()
}

func (b *stubBridge) callCount() int {
	b.mtx.Lock()
	defer b.mtx.Unlock()
	return b.calls
}

func (b *stubBridge) IsCreateDeviceScheduled(id sdl.GamepadID) bool {
	b.mtx.Lock()
	defer b.mtx.Unlock()
	return b.scheduled[id]
}

func (b *stubBridge) Ping(context.Context) (*viiperclient.PingResponse, error) { return nil, nil }
func (b *stubBridge) Info() *viiperclient.PingResponse                         { return nil }
func (b *stubBridge) Ready() bool                                              { return true }
func (b *stubBridge) ResolvedAddressAndPort() string                           { return "127.0.0.1:3242" }
func (b *stubBridge) IsLoopbackAddress() bool                                  { return true }

func newLoopbackDevice(t *testing.T, devID string) (*viiperdevice.Device, func()) {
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
	vd := viiperdevice.New(stream, &viiperclient.Device{BusID: 1, DevID: devID, Type: "xbox360"}, nil)
	return vd, func() {
		_ = vd.Close()
		_ = peer.Close()
		_ = ln.Close()
	}
}

func TestGamepadUpdatedDoesNotDuplicateScheduleAcrossFrames(t *testing.T) {
	const gpID sdl.GamepadID = 77
	dev := &input.Device{}
	dev.Lock()
	dev.SetSteamVirtualGamepad(&sdl.Gamepad{}, gpID)
	dev.Unlock()

	store := &stubStore{devices: map[sdl.GamepadID]*input.Device{gpID: dev}}
	bridge := newStubBridge()
	c := &cmd.Context{
		DeviceStore:  store,
		ViiperBridge: bridge,
		Config: &cmd.SessionConfig{
			ControllerEmulation: &config.ControllerEmulation{DefaultControllerType: "xbox360"},
		},
	}

	op := GamepadUpdated(c)
	ev := &sdl.GamepadDeviceEvent{Which: int32(gpID)}

	if err := op.Handler.Handle(t.Context(), ev); err != nil {
		t.Fatal(err)
	}
	call := <-bridge.callCh

	// Bridge drops scheduled flag before goroutine assigns vd.
	bridge.unschedule(gpID)

	// Subsequent update frames MUST NOT schedule duplicate VIIPER creations!
	for range 5 {
		if err := op.Handler.Handle(t.Context(), ev); err != nil {
			t.Fatal(err)
		}
	}
	if got := bridge.callCount(); got != 1 {
		t.Fatalf("CreateDevice called %d times across update frames, want 1", got)
	}

	vd, cleanup := newLoopbackDevice(t, "77")
	defer cleanup()
	call.created <- vd

	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		dev.Lock()
		ok := dev.ViiperDevice == vd && !dev.IsViiperCreatePending()
		dev.Unlock()
		if ok {
			return
		}
		time.Sleep(time.Millisecond)
	}
	t.Fatal("VIIPER device was never assigned")
}

func TestGamepadUpdatedRecoversClosedViiperDevice(t *testing.T) {
	const gpID sdl.GamepadID = 88
	dev := &input.Device{}
	vd1, cleanup1 := newLoopbackDevice(t, "88")
	defer cleanup1()

	dev.Lock()
	dev.SetSteamVirtualGamepad(&sdl.Gamepad{}, gpID)
	dev.SetViiperDevice(vd1)
	dev.Unlock()

	store := &stubStore{devices: map[sdl.GamepadID]*input.Device{gpID: dev}}
	bridge := newStubBridge()
	c := &cmd.Context{
		DeviceStore:  store,
		ViiperBridge: bridge,
		Config: &cmd.SessionConfig{
			ControllerEmulation: &config.ControllerEmulation{DefaultControllerType: "xbox360"},
		},
	}

	op := GamepadUpdated(c)
	ev := &sdl.GamepadDeviceEvent{Which: int32(gpID)}

	_ = vd1.Close()

	// First update clears closed ViiperDevice.
	if err := op.Handler.Handle(t.Context(), ev); err != nil {
		t.Fatal(err)
	}
	dev.Lock()
	if dev.ViiperDevice != nil {
		dev.Unlock()
		t.Fatal("closed ViiperDevice was not cleared")
	}
	dev.Unlock()

	// Next two updates schedule exactly one recreation.
	if err := op.Handler.Handle(t.Context(), ev); err != nil {
		t.Fatal(err)
	}
	call := <-bridge.callCh
	bridge.unschedule(gpID)
	if err := op.Handler.Handle(t.Context(), ev); err != nil {
		t.Fatal(err)
	}
	if got := bridge.callCount(); got != 1 {
		t.Fatalf("expected 1 recreate call, got %d", got)
	}

	vd2, cleanup2 := newLoopbackDevice(t, "89")
	defer cleanup2()
	call.created <- vd2

	deadline := time.Now().Add(2 * time.Second)
	for time.Now().Before(deadline) {
		dev.Lock()
		ok := dev.ViiperDevice == vd2
		dev.Unlock()
		if ok {
			return
		}
		time.Sleep(time.Millisecond)
	}
	t.Fatal("recreated VIIPER device was not assigned")
}
