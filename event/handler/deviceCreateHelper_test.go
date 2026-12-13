package handler

import (
	"context"
	"errors"
	"net"
	"slices"
	"sync"
	"sync/atomic"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/viiperclient"
	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

type fakeDeviceStore struct {
	mtx     sync.Mutex
	devices map[sdl.GamepadID]*input.Device
	lookups atomic.Int32
}

func newFakeDeviceStore() *fakeDeviceStore {
	return &fakeDeviceStore{
		devices: make(map[sdl.GamepadID]*input.Device),
	}
}

func (s *fakeDeviceStore) addLive(id sdl.GamepadID, dev *input.Device) {
	s.mtx.Lock()
	defer s.mtx.Unlock()
	s.devices[id] = dev
}

func (s *fakeDeviceStore) removeLive(id sdl.GamepadID) {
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
}

func (s *fakeDeviceStore) OpenGamePad(id sdl.GamepadID) (*input.Device, error) {
	dev, ok := s.DeviceForID(id)
	if !ok {
		return nil, errors.New("not found")
	}
	return dev, nil
}

func (s *fakeDeviceStore) CloseGamePad(id sdl.GamepadID) error {
	s.removeLive(id)
	return nil
}

func (s *fakeDeviceStore) DeviceForID(id sdl.GamepadID) (*input.Device, bool) {
	s.mtx.Lock()
	defer s.mtx.Unlock()
	dev, ok := s.devices[id]
	s.lookups.Add(1)
	return dev, ok
}

func (s *fakeDeviceStore) Empty() bool {
	s.mtx.Lock()
	defer s.mtx.Unlock()
	return len(s.devices) == 0
}

func (s *fakeDeviceStore) Devices() []*input.Device {
	s.mtx.Lock()
	defer s.mtx.Unlock()
	out := make([]*input.Device, 0, len(s.devices))
	for _, d := range s.devices {
		if !slices.Contains(out, d) {
			out = append(out, d)
		}
	}
	return out
}

type bridgeCall struct {
	ctx        context.Context
	gamepadID  sdl.GamepadID
	deviceType string
	created    chan *viiperdevice.Device
	failed     chan error
}

type fakeViiperBridge struct {
	mtx       sync.Mutex
	ready     bool
	scheduled map[sdl.GamepadID]bool
	calls     []*bridgeCall
	callCh    chan *bridgeCall
	pingCount atomic.Int32
}

func newFakeViiperBridge() *fakeViiperBridge {
	return &fakeViiperBridge{
		ready:     true,
		scheduled: make(map[sdl.GamepadID]bool),
		callCh:    make(chan *bridgeCall, 32),
	}
}

func (b *fakeViiperBridge) CreateDevice(ctx context.Context, gamepadID sdl.GamepadID, deviceType string) (chan *viiperdevice.Device, chan error) {
	b.mtx.Lock()
	b.scheduled[gamepadID] = true
	call := &bridgeCall{
		ctx:        ctx,
		gamepadID:  gamepadID,
		deviceType: deviceType,
		created:    make(chan *viiperdevice.Device),
		failed:     make(chan error, 1),
	}
	b.calls = append(b.calls, call)
	b.mtx.Unlock()
	b.callCh <- call
	return call.created, call.failed
}

func (b *fakeViiperBridge) unschedule(gamepadID sdl.GamepadID) {
	b.mtx.Lock()
	delete(b.scheduled, gamepadID)
	b.mtx.Unlock()
}

func (b *fakeViiperBridge) createCallCount() int {
	b.mtx.Lock()
	defer b.mtx.Unlock()
	return len(b.calls)
}

func (b *fakeViiperBridge) IsCreateDeviceScheduled(gamepadID sdl.GamepadID) bool {
	b.mtx.Lock()
	defer b.mtx.Unlock()
	return b.scheduled[gamepadID]
}

func (b *fakeViiperBridge) Ping(ctx context.Context) (*viiperclient.PingResponse, error) {
	b.pingCount.Add(1)
	return &viiperclient.PingResponse{Server: "VIIPER", Version: "v0.9.0"}, nil
}

func (b *fakeViiperBridge) Info() *viiperclient.PingResponse { return nil }
func (b *fakeViiperBridge) Ready() bool                      { return b.ready }
func (b *fakeViiperBridge) ResolvedAddressAndPort() string   { return "127.0.0.1:3242" }
func (b *fakeViiperBridge) IsLoopbackAddress() bool          { return true }

func newTestViiperDevice(t *testing.T, devID string) (*viiperdevice.Device, func()) {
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
	vd := viiperdevice.New(stream, &viiperclient.Device{
		BusID: 1,
		DevID: devID,
		Vid:   "0x045e",
		Pid:   "0x028e",
		Type:  "xbox360",
	}, nil)
	return vd, func() {
		_ = vd.Close()
		_ = peer.Close()
		_ = ln.Close()
	}
}

func newTestCmdContext(store input.DeviceStore, bridge input.ViiperBridge) *cmd.Context {
	return &cmd.Context{
		DeviceStore:  store,
		ViiperBridge: bridge,
		Config: &cmd.SessionConfig{
			ControllerEmulation: &config.ControllerEmulation{
				DefaultControllerType: "xbox360",
			},
		},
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

func TestCreateViiperDevicePreventsDuplicateAfterBridgeClearsScheduled(t *testing.T) {
	store := newFakeDeviceStore()
	bridge := newFakeViiperBridge()
	cmdCtx := newTestCmdContext(store, bridge)

	const gpID sdl.GamepadID = 101
	dev := &input.Device{}
	dev.Lock()
	dev.SetSteamVirtualGamepad(&sdl.Gamepad{}, gpID)
	dev.Unlock()
	store.addLive(gpID, dev)

	// Frame 1 schedules creation.
	dev.Lock()
	CreateViiperDevice(t.Context(), cmdCtx, gpID, dev)
	dev.Unlock()

	call := <-bridge.callCh

	// Reproduce the exact viiperBridge.finishCreate race window:
	// 1) Hold dev.Lock() (simulating Frame 2 entering before the goroutine assigns vd).
	// 2) Bridge deletes gpID from scheduled and hands vd to deviceChan.
	// 3) Frame 2 calls CreateViiperDevice while IsCreateDeviceScheduled(gpID) == false and dev.ViiperDevice == nil!
	vd, cleanup := newTestViiperDevice(t, "1")
	defer cleanup()

	dev.Lock()
	bridge.unschedule(gpID)
	if bridge.IsCreateDeviceScheduled(gpID) {
		dev.Unlock()
		t.Fatal("expected bridge scheduled entry to be cleared")
	}
	// Hand off vd; goroutine receives vd, checks store, then blocks waiting for dev.Lock().
	call.created <- vd

	// Frame 2 arrives before assignment completes: must NOT schedule a duplicate!
	CreateViiperDevice(t.Context(), cmdCtx, gpID, dev)
	if got := bridge.createCallCount(); got != 1 {
		dev.Unlock()
		t.Fatalf("duplicate CreateDevice scheduled during handoff window: count=%d", got)
	}
	dev.Unlock()

	waitUntil(t, func() bool {
		dev.Lock()
		defer dev.Unlock()
		return dev.ViiperDevice == vd && !dev.IsViiperCreatePending()
	}, "vd was not assigned after Frame 2 unlocked dev")

	if got := bridge.createCallCount(); got != 1 {
		t.Fatalf("unexpected CreateDevice count = %d, want 1", got)
	}
	if vd.IsClosed() {
		t.Fatal("assigned stream was closed")
	}
}

func TestCreateViiperDeviceDiscardsAndClosesStaleResultAfterUnplug(t *testing.T) {
	store := newFakeDeviceStore()
	bridge := newFakeViiperBridge()
	cmdCtx := newTestCmdContext(store, bridge)

	const gpID sdl.GamepadID = 202
	dev := &input.Device{}
	dev.Lock()
	dev.SetSteamVirtualGamepad(&sdl.Gamepad{}, gpID)
	dev.Unlock()
	store.addLive(gpID, dev)

	dev.Lock()
	CreateViiperDevice(t.Context(), cmdCtx, gpID, dev)
	dev.Unlock()
	call := <-bridge.callCh

	// Unplug while creation is in flight.
	store.removeLive(gpID)

	select {
	case <-call.ctx.Done():
	default:
		t.Fatal("unplug did not cancel in-flight creation context")
	}

	// Simulate a bridge race where vd still gets delivered on deviceChan after unplug.
	vd, cleanup := newTestViiperDevice(t, "2")
	defer cleanup()

	select {
	case call.created <- vd:
		// Receiver took ownership; it must detect stale unplug and close vd.
		waitUntil(t, func() bool { return vd.IsClosed() }, "stale VIIPER stream was not closed after unplug")
	case <-time.After(100 * time.Millisecond):
		// Receiver already exited via <-createCtx.Done(); bridge would close unclaimed vd.
	}

	dev.Lock()
	assigned := dev.ViiperDevice
	pending := dev.IsViiperCreatePending()
	dev.Unlock()
	if assigned != nil {
		t.Fatal("stale VIIPER device was installed on unplugged device")
	}
	if pending {
		t.Fatal("pending ownership flag stuck after unplug")
	}
}

func TestCreateViiperDeviceClosesStaleStreamDeliveredDuringUnplugRace(t *testing.T) {
	store := newFakeDeviceStore()
	bridge := newFakeViiperBridge()
	cmdCtx := newTestCmdContext(store, bridge)

	const gpID sdl.GamepadID = 203
	dev := &input.Device{}
	dev.Lock()
	dev.SetSteamVirtualGamepad(&sdl.Gamepad{}, gpID)
	dev.Unlock()
	store.addLive(gpID, dev)

	dev.Lock()
	CreateViiperDevice(t.Context(), cmdCtx, gpID, dev)
	dev.Unlock()
	call := <-bridge.callCh

	vd, cleanup := newTestViiperDevice(t, "203")
	defer cleanup()

	// Hold dev.Lock() so the goroutine receives vd from deviceChan, passes
	// DeviceForID(gpID), and blocks at dev.Lock(). Then unplug while dev.Lock()
	// is still held, simulating unplug right before assignment!
	dev.Lock()
	bridge.unschedule(gpID)
	call.created <- vd
	// Wait until the callback looked up the live pad before it was unplugged.

	// Simulate unplug removing gpID and clearing live SteamVirtualGamepad under dev.Lock().
	store.mtx.Lock()
	delete(store.devices, gpID)
	store.mtx.Unlock()
	dev.CancelViiperCreate()
	dev.SetSteamVirtualGamepad(nil, 0)
	dev.Unlock()

	waitUntil(t, func() bool { return vd.IsClosed() }, "stale stream was not closed after race unplug")

	dev.Lock()
	if dev.ViiperDevice != nil || dev.IsViiperCreatePending() {
		dev.Unlock()
		t.Fatalf("unexpected device state after stale discard: vd=%v pending=%t", dev.ViiperDevice, dev.IsViiperCreatePending())
	}
	dev.Unlock()
}

func TestCreateViiperDevicePartialUnplugAndReopenGenerationGuard(t *testing.T) {
	store := newFakeDeviceStore()
	bridge := newFakeViiperBridge()
	cmdCtx := newTestCmdContext(store, bridge)

	const (
		realID   sdl.GamepadID = 300
		steamID1 sdl.GamepadID = 301
		steamID2 sdl.GamepadID = 302
	)
	dev := &input.Device{}
	dev.Lock()
	dev.SetRealGamepad(&sdl.Gamepad{}, realID, 0x28DE, 0x1304)
	dev.SetSteamVirtualGamepad(&sdl.Gamepad{}, steamID1)
	dev.Unlock()
	store.addLive(realID, dev)
	store.addLive(steamID1, dev)

	// Start attempt 1 for steamID1.
	dev.Lock()
	CreateViiperDevice(t.Context(), cmdCtx, steamID1, dev)
	dev.Unlock()
	call1 := <-bridge.callCh

	// Hold dev.Lock while attempt 1 receives vd1? Even better: remove steamID1 (keeping realID!),
	// pair steamID2 on the SAME dev, and start attempt 2 BEFORE attempt 1's vd1 finishes!
	store.removeLive(steamID1)
	bridge.unschedule(steamID1)

	dev.Lock()
	dev.SetSteamVirtualGamepad(&sdl.Gamepad{}, steamID2)
	dev.Unlock()
	store.addLive(steamID2, dev)

	dev.Lock()
	CreateViiperDevice(t.Context(), cmdCtx, steamID2, dev)
	dev.Unlock()
	call2 := <-bridge.callCh

	// Late vd1 from attempt 1 must be discarded & closed and MUST NOT clear attempt 2's ownership.
	vd1, cleanup1 := newTestViiperDevice(t, "31")
	defer cleanup1()
	select {
	case call1.created <- vd1:
		waitUntil(t, func() bool { return vd1.IsClosed() }, "late vd1 was not closed")
	default:
	}

	dev.Lock()
	stillPending := dev.IsViiperCreatePending()
	dev.Unlock()
	if !stillPending {
		t.Fatal("stale attempt 1 cleared attempt 2's pending ownership")
	}

	// Attempt 2 delivers vd2 -> cleanly installed!
	vd2, cleanup2 := newTestViiperDevice(t, "32")
	defer cleanup2()
	bridge.unschedule(steamID2)
	call2.created <- vd2

	waitUntil(t, func() bool {
		dev.Lock()
		defer dev.Unlock()
		return dev.ViiperDevice == vd2 && !dev.IsViiperCreatePending()
	}, "attempt 2 vd2 was not installed")
}

func TestCreateViiperDeviceErrorAndTimeoutReleaseOwnership(t *testing.T) {
	oldTimeout := createDeviceTimeout
	createDeviceTimeout = 25 * time.Millisecond
	t.Cleanup(func() { createDeviceTimeout = oldTimeout })

	store := newFakeDeviceStore()
	bridge := newFakeViiperBridge()
	cmdCtx := newTestCmdContext(store, bridge)

	const gpID sdl.GamepadID = 404
	dev := &input.Device{}
	dev.Lock()
	dev.SetSteamVirtualGamepad(&sdl.Gamepad{}, gpID)
	dev.Unlock()
	store.addLive(gpID, dev)

	// Attempt 1 fails with an error.
	dev.Lock()
	CreateViiperDevice(t.Context(), cmdCtx, gpID, dev)
	dev.Unlock()
	call1 := <-bridge.callCh
	bridge.unschedule(gpID)
	call1.failed <- errors.New("boom")

	waitUntil(t, func() bool {
		dev.Lock()
		defer dev.Unlock()
		return !dev.IsViiperCreatePending()
	}, "error did not release device creation ownership")
	waitUntil(t, func() bool { return bridge.pingCount.Load() == 1 }, "expected Ping after create error")

	// Attempt 2 times out.
	dev.Lock()
	CreateViiperDevice(t.Context(), cmdCtx, gpID, dev)
	dev.Unlock()
	_ = <-bridge.callCh
	bridge.unschedule(gpID)

	waitUntil(t, func() bool {
		dev.Lock()
		defer dev.Unlock()
		return !dev.IsViiperCreatePending()
	}, "timeout did not release device creation ownership")

	// Attempt 3 succeeds.
	dev.Lock()
	CreateViiperDevice(t.Context(), cmdCtx, gpID, dev)
	dev.Unlock()
	call3 := <-bridge.callCh
	vd3, cleanup := newTestViiperDevice(t, "43")
	defer cleanup()
	bridge.unschedule(gpID)
	call3.created <- vd3

	waitUntil(t, func() bool {
		dev.Lock()
		defer dev.Unlock()
		return dev.ViiperDevice == vd3 && !dev.IsViiperCreatePending()
	}, "retry after error/timeout did not succeed")
}

func TestCreateViiperDeviceConcurrentMultiControllerStress(t *testing.T) {
	store := newFakeDeviceStore()
	bridge := newFakeViiperBridge()
	cmdCtx := newTestCmdContext(store, bridge)

	const numControllers = 4
	var wg sync.WaitGroup
	var cleanupsMtx sync.Mutex
	var cleanups []func()
	var streams []*viiperdevice.Device
	defer func() {
		cleanupsMtx.Lock()
		defer cleanupsMtx.Unlock()
		for _, fn := range cleanups {
			fn()
		}
	}()

	// Responder goroutine fulfills bridge requests with slight interleaving.
	done := make(chan struct{})
	var respWG sync.WaitGroup
	respWG.Go(func() {
		var seq atomic.Int32
		for {
			select {
			case <-done:
				return
			case call := <-bridge.callCh:
				n := seq.Add(1)
				vd, cl := newTestViiperDevice(t, string(rune('A'+(n%20))))
				cleanupsMtx.Lock()
				cleanups = append(cleanups, cl)
				streams = append(streams, vd)
				cleanupsMtx.Unlock()
				bridge.unschedule(call.gamepadID)
				select {
				case call.created <- vd:
				case <-call.ctx.Done():
					_ = vd.Close()
				}
			}
		}
	})

	for i := range numControllers {
		gpID := sdl.GamepadID(500 + i)
		wg.Go(func() {
			for round := range 5 {
				id := gpID + sdl.GamepadID(round*10)
				dev := &input.Device{}
				dev.Lock()
				dev.SetSteamVirtualGamepad(&sdl.Gamepad{}, id)
				dev.Unlock()
				store.addLive(id, dev)

				for range 4 {
					dev.Lock()
					CreateViiperDevice(t.Context(), cmdCtx, id, dev)
					dev.Unlock()
				}
				time.Sleep(2 * time.Millisecond)
				store.removeLive(id)
			}
		})
	}

	wg.Wait()
	close(done)
	respWG.Wait()

	waitUntil(t, func() bool {
		for _, vd := range streams {
			if !vd.IsClosed() {
				return false
			}
		}
		return true
	}, "a stream survived concurrent unplug")
}

func newTypedTestViiperDevice(t *testing.T, devID, devType string, onClose func()) (*viiperdevice.Device, net.Conn, func()) {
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
	vd := viiperdevice.New(stream, &viiperclient.Device{
		BusID: 1,
		DevID: devID,
		Type:  devType,
	}, onClose)
	return vd, peer, func() {
		_ = vd.Close()
		_ = peer.Close()
		_ = ln.Close()
	}
}

func TestCreateViiperKBMDevicePreventsDuplicateDuringHandoffWindow(t *testing.T) {
	bridge := newFakeViiperBridge()
	cmdCtx := &cmd.Context{ViiperBridge: bridge}
	devices := &KBMDevices{}
	defer devices.Close()

	// Schedule keyboard creation.
	devices.Lock()
	CreateViiperKBMDevice(t.Context(), cmdCtx, string(viiperdevice.DeviceTypeKeyboard), devices)
	devices.Unlock()
	kbCall := <-bridge.callCh

	// Mouse creation is independent and can proceed while keyboard is pending.
	devices.Lock()
	CreateViiperKBMDevice(t.Context(), cmdCtx, string(viiperdevice.DeviceTypeMouse), devices)
	devices.Unlock()
	msCall := <-bridge.callCh

	kbVD, _, kbCleanup := newTypedTestViiperDevice(t, "k1", string(viiperdevice.DeviceTypeKeyboard), nil)
	defer kbCleanup()
	msVD, _, msCleanup := newTypedTestViiperDevice(t, "m1", string(viiperdevice.DeviceTypeMouse), nil)
	defer msCleanup()

	// Reproduce the exact handoff window for BOTH keyboard and mouse:
	// bridge unschedules virtualID and delivers vd while devices.Lock() is held.
	devices.Lock()
	bridge.unschedule(kbmCreateKeyboardVirtualID)
	bridge.unschedule(kbmCreateMouseVirtualID)
	kbCall.created <- kbVD
	msCall.created <- msVD

	// Subsequent events during the handoff window must NOT schedule duplicates.
	CreateViiperKBMDevice(t.Context(), cmdCtx, string(viiperdevice.DeviceTypeKeyboard), devices)
	CreateViiperKBMDevice(t.Context(), cmdCtx, string(viiperdevice.DeviceTypeMouse), devices)
	if got := bridge.createCallCount(); got != 2 {
		devices.Unlock()
		t.Fatalf("duplicate KBM CreateDevice scheduled during handoff window: count=%d", got)
	}
	devices.Unlock()

	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return devices.KeyboardDev == kbVD && devices.MouseDev == msVD &&
			!devices.IsCreatePending(string(viiperdevice.DeviceTypeKeyboard)) &&
			!devices.IsCreatePending(string(viiperdevice.DeviceTypeMouse))
	}, "KBM devices were not assigned after handoff")

	// Calling again while live must be a no-op.
	devices.Lock()
	CreateViiperKBMDevice(t.Context(), cmdCtx, string(viiperdevice.DeviceTypeKeyboard), devices)
	CreateViiperKBMDevice(t.Context(), cmdCtx, string(viiperdevice.DeviceTypeMouse), devices)
	devices.Unlock()
	if got := bridge.createCallCount(); got != 2 {
		t.Fatalf("CreateDevice called for live KBM devices: count=%d", got)
	}
}

func TestCreateViiperKBMDeviceChecksContextNilAndDiscardsStaleResults(t *testing.T) {
	bridge := newFakeViiperBridge()
	cmdCtx := &cmd.Context{ViiperBridge: bridge}
	devices := &KBMDevices{}

	// Nil inputs and canceled context before call must not panic or schedule.
	var nilCtx context.Context
	canceledCtx, cancelNow := context.WithCancel(t.Context())
	cancelNow()

	CreateViiperKBMDevice(nilCtx, cmdCtx, "keyboard", devices)
	CreateViiperKBMDevice(t.Context(), nil, "keyboard", devices)
	CreateViiperKBMDevice(t.Context(), &cmd.Context{}, "keyboard", devices)
	CreateViiperKBMDevice(t.Context(), cmdCtx, "keyboard", nil)
	CreateViiperKBMDevice(canceledCtx, cmdCtx, "keyboard", devices)
	CreateViiperKBMDevice(t.Context(), cmdCtx, "unknown", devices)
	if got := bridge.createCallCount(); got != 0 {
		t.Fatalf("unexpected CreateDevice calls on invalid inputs: %d", got)
	}

	// Closed/nil deviceChan delivery must not panic and must release pending ownership.
	devices.Lock()
	CreateViiperKBMDevice(t.Context(), cmdCtx, "keyboard", devices)
	devices.Unlock()
	callNil := <-bridge.callCh
	bridge.unschedule(kbmCreateKeyboardVirtualID)
	close(callNil.created)
	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return !devices.IsCreatePending("keyboard") && devices.KeyboardDev == nil
	}, "closed deviceChan did not release KBM pending ownership")

	// Parent context canceled right as vd is delivered (without CancelCreate) ->
	// must discard, close vd, and release pending ownership.
	runCtx, stopRun := context.WithCancel(t.Context())
	devices.Lock()
	CreateViiperKBMDevice(runCtx, cmdCtx, "keyboard", devices)
	devices.Unlock()
	callCancel := <-bridge.callCh
	vdCancel, _, cleanupCancel := newTypedTestViiperDevice(t, "k2", "keyboard", nil)
	defer cleanupCancel()

	bridge.unschedule(kbmCreateKeyboardVirtualID)
	stopRun()
	select {
	case callCancel.created <- vdCancel:
		waitUntil(t, func() bool { return vdCancel.IsClosed() }, "canceled KBM result was not closed")
	case <-time.After(100 * time.Millisecond):
		// Goroutine already exited via <-createCtx.Done().
	}
	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return !devices.IsCreatePending("keyboard") && devices.KeyboardDev == nil
	}, "canceled parent ctx did not release KBM pending ownership")

	// Generation guard: CancelCreate + retry ensures late attempt 1 does not clobber attempt 2.
	devices.Lock()
	CreateViiperKBMDevice(t.Context(), cmdCtx, "mouse", devices)
	devices.Unlock()
	call1 := <-bridge.callCh

	devices.Lock()
	devices.CancelCreate("mouse")
	bridge.unschedule(kbmCreateMouseVirtualID)
	CreateViiperKBMDevice(t.Context(), cmdCtx, "mouse", devices)
	devices.Unlock()
	call2 := <-bridge.callCh

	vdStale, _, cleanupStale := newTypedTestViiperDevice(t, "m2", "mouse", nil)
	defer cleanupStale()
	select {
	case call1.created <- vdStale:
		waitUntil(t, func() bool { return vdStale.IsClosed() }, "stale mouse device was not closed")
	default:
	}

	devices.Lock()
	stillPending := devices.IsCreatePending("mouse")
	devices.Unlock()
	if !stillPending {
		t.Fatal("stale attempt 1 cleared attempt 2's mouse pending ownership")
	}

	vdFresh, _, cleanupFresh := newTypedTestViiperDevice(t, "m3", "mouse", nil)
	defer cleanupFresh()
	bridge.unschedule(kbmCreateMouseVirtualID)
	call2.created <- vdFresh

	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return devices.MouseDev == vdFresh && !devices.IsCreatePending("mouse")
	}, "fresh mouse device was not assigned")

	// Close() during an in-flight keyboard handoff discards and closes late vd.
	devices.Lock()
	CreateViiperKBMDevice(t.Context(), cmdCtx, "keyboard", devices)
	devices.Unlock()
	callClose := <-bridge.callCh
	vdLate, _, cleanupLate := newTypedTestViiperDevice(t, "k3", "keyboard", nil)
	defer cleanupLate()

	devices.Lock()
	bridge.unschedule(kbmCreateKeyboardVirtualID)
	callClose.created <- vdLate
	devices.Unlock()
	devices.Close()

	waitUntil(t, func() bool { return vdLate.IsClosed() && vdFresh.IsClosed() }, "KBMDevices.Close did not close owned and in-flight devices")
}

func TestCreateViiperKBMDeviceErrorTimeoutAndEOFRecovery(t *testing.T) {
	oldTimeout := createDeviceTimeout
	createDeviceTimeout = 25 * time.Millisecond
	t.Cleanup(func() { createDeviceTimeout = oldTimeout })

	bridge := newFakeViiperBridge()
	cmdCtx := &cmd.Context{ViiperBridge: bridge}
	devices := &KBMDevices{}
	defer devices.Close()

	// 1. Error releases pending ownership.
	devices.Lock()
	CreateViiperKBMDevice(t.Context(), cmdCtx, "keyboard", devices)
	devices.Unlock()
	callErr := <-bridge.callCh
	bridge.unschedule(kbmCreateKeyboardVirtualID)
	callErr.failed <- errors.New("boom")

	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return !devices.IsCreatePending("keyboard")
	}, "error did not release keyboard pending ownership")

	// 2. Timeout releases pending ownership.
	devices.Lock()
	CreateViiperKBMDevice(t.Context(), cmdCtx, "keyboard", devices)
	devices.Unlock()
	_ = <-bridge.callCh
	bridge.unschedule(kbmCreateKeyboardVirtualID)

	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return !devices.IsCreatePending("keyboard")
	}, "timeout did not release keyboard pending ownership")

	// 3. Keyboard peer EOF closes vd and clears KeyboardDev ownership.
	devices.Lock()
	CreateViiperKBMDevice(t.Context(), cmdCtx, "keyboard", devices)
	devices.Unlock()
	callKB := <-bridge.callCh
	kbClosed := make(chan struct{}, 1)
	kbVD, kbPeer, kbCleanup := newTypedTestViiperDevice(t, "k4", "keyboard", func() {
		kbClosed <- struct{}{}
	})
	defer kbCleanup()
	bridge.unschedule(kbmCreateKeyboardVirtualID)
	callKB.created <- kbVD

	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return devices.KeyboardDev == kbVD
	}, "keyboard device was not assigned")

	_ = kbPeer.Close()
	select {
	case <-kbClosed:
	case <-time.After(2 * time.Second):
		t.Fatal("keyboard peer EOF did not close vd")
	}
	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return devices.KeyboardDev == nil
	}, "keyboard peer EOF did not clear stale KeyboardDev ownership")

	// 4. Mouse remains open after creation (despite unknown feedback decoder)
	// and clears ownership once closed.
	devices.Lock()
	CreateViiperKBMDevice(t.Context(), cmdCtx, "mouse", devices)
	devices.Unlock()
	callMS := <-bridge.callCh
	msVD, _, msCleanup := newTypedTestViiperDevice(t, "m4", "mouse", nil)
	defer msCleanup()
	bridge.unschedule(kbmCreateMouseVirtualID)
	callMS.created <- msVD

	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return devices.MouseDev == msVD
	}, "mouse device was not assigned")

	time.Sleep(25 * time.Millisecond)
	if msVD.IsClosed() {
		t.Fatal("healthy mouse device was prematurely closed")
	}
	_ = msVD.Close()
	waitUntil(t, func() bool {
		devices.Lock()
		defer devices.Unlock()
		return devices.MouseDev == nil
	}, "closing mouse device did not clear MouseDev ownership")
}
