package input

import (
	"context"
	"errors"
	"log/slog"
	"testing"
	"testing/synctest"
	"time"

	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/viiperclient"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

func TestNormalizeAddressNeverResolvesLocalhost(t *testing.T) {
	cases := map[string]string{
		"localhost:3242":   "127.0.0.1:3242",
		"LOCALHOST:1":      "127.0.0.1:1",
		"127.0.0.1:3242":   "127.0.0.1:3242",
		"192.168.1.5:3242": "192.168.1.5:3242",
		"not-an-address":   "not-an-address",
	}
	for in, want := range cases {
		if got := NormalizeAddress(in); got != want {
			t.Errorf("NormalizeAddress(%q) = %q, want %q", in, got, want)
		}
	}
}

func TestBridgeStopsAfterDeviceRemoval(t *testing.T) {
	var q removalQueue
	finished := false
	q.enqueue(func(ctx context.Context) error {
		if _, ok := ctx.Deadline(); !ok {
			t.Error("unbounded device removal")
		}
		finished = true
		return nil
	})
	q.drain()
	if !finished {
		t.Fatal("service stopped while a device was still being removed")
	}
	q.enqueue(func(context.Context) error { t.Error("request sent after API shutdown"); return nil })
	q.drain()
}

func TestBridgeCanceledAttachRetry(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		release := make(chan struct{})
		added, removed := 0, 0
		mock := viiperclient.NewMockTransport(func(path string, payload any, params map[string]string) (string, error) {
			switch path {
			case "bus/create":
				<-release // The underlying transport outlives the caller.
				return "{\"busId\":1}", nil
			case "bus/list":
				return "{\"buses\":[1]}", nil
			case "bus/{id}/add":
				added++
				// Mock transports cannot open a stream after creating a device.
				return "{\"busId\":1,\"devId\":\"42\",\"type\":\"xbox360\"}", nil
			case "bus/{id}/remove":
				if params["id"] != "1" || payload != "42" {
					t.Errorf("removed the wrong device: %v %v", params, payload)
				}
				removed++
				return "{}", nil
			}
			return "", errors.New("unexpected bridge request")
		})
		v := &viiperBridge{
			ctx: t.Context(), client: viiperclient.WithTransport(mock),
			busGate: make(chan struct{}, 1), scheduled: make(map[sdl.GamepadID]*createDeviceEntry),
		}
		first, cancel := context.WithCancel(t.Context())
		created, stopped := v.CreateDevice(first, 1, defaultDeviceType)
		if cap(created) != 0 {
			t.Fatal("a buffered success could leave an unclaimed stream")
		}
		synctest.Wait()
		_, wrongType := v.CreateDevice(t.Context(), 1, "mouse")
		if err := <-wrongType; err == nil {
			t.Fatal("duplicate request was allowed to change the type being attached")
		}
		cancel()
		// Retries cannot pile up on the expired request. A different
		// controller can still schedule and cancel while bus creation stalls.
		for _, id := range []sdl.GamepadID{1, 1, 2} {
			next, stop := context.WithCancel(t.Context())
			_, failed := v.CreateDevice(next, id, defaultDeviceType)
			stop()
			if err := <-failed; !errors.Is(err, context.Canceled) {
				t.Fatal(err)
			}
		}
		close(release)
		if err := <-stopped; !errors.Is(err, context.Canceled) || v.IsCreateDeviceScheduled(1) || added != 0 {
			t.Fatalf("canceled attach left work pending: %v, added=%d", err, added)
		}
		_, failed := v.CreateDevice(t.Context(), 1, defaultDeviceType)
		if err := <-failed; err == nil {
			t.Fatal("expected mock stream failure")
		}
		v.removals.drain()
		if added != 1 || removed != 1 {
			t.Fatalf("partial stream cleanup: added=%d removed=%d", added, removed)
		}
		// A late completion after shutdown needs no request to a stopped
		// embedded server, but an external server still owns the device.
		late := &viiperclient.Device{BusID: 1, DevID: "42"}
		v.removeDevice(late, func() {})
		if removed != 1 {
			t.Fatal("tried to contact the stopped embedded server")
		}
		v.external = true
		v.removeDevice(late, func() {})
		if removed != 2 {
			t.Fatal("left a late attachment on the external server")
		}
	})
}

func TestBridgeLateDeviceOwnership(t *testing.T) {
	// Private loopback only, with Windows USB/IP attachment disabled.
	client, _, stop, err := viiperembed.Start(slog.Default(), false)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
	defer cancel()
	bus, err := client.BusCreateCtx(ctx, 0)
	if err != nil {
		t.Fatal(err)
	}
	for _, claim := range []bool{false, true} {
		stream, info, err := client.AddDeviceAndConnect(ctx, bus.BusID, defaultDeviceType, nil)
		if err != nil {
			t.Fatal(err)
		}
		removed := make(chan error, 1)
		device := viiperdevice.New(stream, info, func() {
			_, err := client.DeviceRemoveCtx(ctx, info.BusID, info.DevID)
			removed <- err
		})
		defer device.Close()
		abandoned, leave := context.WithCancel(ctx)
		failed := make(chan error, 1)
		entry := &createDeviceEntry{
			deviceType: defaultDeviceType,
			waiters:    []deviceWaiter{{ctx: abandoned, created: make(chan *viiperdevice.Device), failed: failed}},
		}
		v := &viiperBridge{ctx: ctx, scheduled: map[sdl.GamepadID]*createDeviceEntry{1: entry}}
		if claim {
			created, _ := v.CreateDevice(ctx, 1, defaultDeviceType)
			duplicate, duplicateErr := v.CreateDevice(ctx, 1, defaultDeviceType)
			leave()
			done := make(chan struct{})
			go func() {
				v.finishCreate(1, device, nil)
				close(done)
			}()
			select {
			case got := <-created:
				if got != device {
					t.Fatal("wrong device delivered")
				}
			case <-ctx.Done():
				t.Fatal("device handoff stalled")
			}
			select {
			case <-duplicate:
				t.Fatal("two requests took ownership of the same controller")
			case err := <-duplicateErr:
				if err == nil {
					t.Fatal("duplicate request was not rejected")
				}
			case <-ctx.Done():
				t.Fatal("duplicate request stalled")
			}
			<-done
		} else {
			leave()
			v.finishCreate(1, device, nil)
		}
		select {
		case err := <-failed:
			if !errors.Is(err, context.Canceled) {
				t.Fatalf("abandoned request returned %v", err)
			}
		default:
			t.Fatal("late success left an abandoned request waiting")
		}
		if device.IsClosed() == claim {
			t.Fatalf("claimed=%t closed=%t", claim, device.IsClosed())
		}
		if claim {
			_ = device.Close()
		}
		if err := <-removed; err != nil {
			t.Fatalf("remove virtual device: %v", err)
		}
	}
}

// Simulate a stale server cleanup arriving while the next controller
// has its address but the binding has not yet been registered.
func TestRemovalWaitsForAddressRegistration(t *testing.T) {
	mock := viiperclient.NewMockTransport(func(path string, payload any, params map[string]string) (string, error) {
		t.Errorf("sent a stale request for a live controller on %s", path)
		return "{}", nil
	})
	v := &viiperBridge{client: viiperclient.WithTransport(mock)}
	v.removals.addresses.RLock()
	v.removeDevice(&viiperclient.Device{BusID: 1, DevID: "7"}, func() {})
	v.mtx.Lock()
	v.active = map[virtualAddress]activeOutput{{1, "7"}: {device: &viiperdevice.Device{}}}
	v.mtx.Unlock()
	v.removals.addresses.RUnlock()
	v.removals.drain()
}

func TestAttachWaitsOnlyWhileLive(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		bridge, stop := context.WithCancel(t.Context())
		defer stop()
		mock := viiperclient.NewMockTransport(func(path string, _ any, _ map[string]string) (string, error) {
			switch path {
			case "bus/create":
				return "{\"busId\":1}", nil
			case "bus/list":
				return "{\"buses\":[1]}", nil
			}
			t.Errorf("unexpected request from a canceled attach: %s", path)
			return "", errors.New("canceled")
		})
		v := &viiperBridge{ctx: bridge, client: viiperclient.WithTransport(mock),
			busGate: make(chan struct{}, 1), scheduled: make(map[sdl.GamepadID]*createDeviceEntry)}
		release, started := make(chan struct{}), make(chan struct{})
		v.removals.enqueue(func(context.Context) error {
			close(started)
			<-release
			return nil
		})
		<-started
		ctx, cancel := context.WithCancel(t.Context())
		defer cancel()
		_, failed := v.CreateDevice(ctx, 2, defaultDeviceType)
		_, shutdown := v.CreateDevice(t.Context(), 3, defaultDeviceType)
		resumed := make(chan error, 1)
		go func() {
			err := v.removals.beginAttach(t.Context(), t.Context())
			if err == nil {
				v.removals.addresses.RUnlock()
			}
			resumed <- err
		}()
		synctest.Wait()
		if len(resumed) > 0 || !v.IsCreateDeviceScheduled(2) || !v.IsCreateDeviceScheduled(3) {
			t.Error("attach ran while removal owned the address")
		}
		cancel()
		synctest.Wait()
		if v.IsCreateDeviceScheduled(2) || !v.IsCreateDeviceScheduled(3) {
			t.Error("unplug did not release just the canceled pad")
		}
		stop()
		synctest.Wait()
		if v.IsCreateDeviceScheduled(3) {
			t.Error("attach outlived bridge shutdown")
		}
		close(release)
		v.removals.drain()
		if err := <-resumed; err != nil {
			t.Fatal(err)
		}
		for _, result := range []chan error{failed, shutdown} {
			if err := <-result; !errors.Is(err, context.Canceled) {
				t.Fatal(err)
			}
		}
	})
}

// A late attach can reach Windows after its caller unplugged. Its SDL echo
// must stay filtered until the transport has actually removed the device.
func TestCanceledTransportStillOwnsItsEcho(t *testing.T) {
	synctest.Test(t, func(t *testing.T) {
		adding, finishAdd := make(chan struct{}), make(chan struct{})
		removing, finishRemove := make(chan struct{}), make(chan struct{})
		mock := viiperclient.NewMockTransport(func(path string, _ any, _ map[string]string) (string, error) {
			switch path {
			case "bus/create":
				return "{\"busId\":1}", nil
			case "bus/{id}/add":
				close(adding)
				<-finishAdd
				return "{\"busId\":1,\"devId\":\"7\",\"type\":\"xbox360\"}", nil
			case "bus/{id}/remove":
				close(removing)
				<-finishRemove
				return "{}", nil
			}
			return "", errors.New("unexpected bridge request")
		})
		ds := newTestDeviceStore(false, map[sdl.GamepadID]gamepadProbe{
			9: {steamHandle: 1, name: "Xbox 360 Controller", vendor: viiperXboxVID, product: viiperXboxPID},
		}, nil)
		v := &viiperBridge{ctx: t.Context(), client: viiperclient.WithTransport(mock), outputs: ds.tracker,
			busGate: make(chan struct{}, 1), scheduled: make(map[sdl.GamepadID]*createDeviceEntry)}
		ctx, cancel := context.WithCancel(t.Context())
		_, failed := v.CreateDevice(ctx, 1, defaultDeviceType)
		<-adding
		cancel()
		synctest.Wait()
		if dev, err := ds.OpenGamePad(9); err != nil || dev != nil {
			t.Error("accepted the canceled attach as another input", err)
		}
		close(finishAdd)
		<-removing
		<-failed
		synctest.Wait()
		if dev, err := ds.OpenGamePad(9); err != nil || dev != nil {
			t.Error("forgot the output before the server removed it", err)
		}
		close(finishRemove)
		v.removals.drain()
		if dev, err := ds.OpenGamePad(9); err != nil || dev == nil {
			t.Error("an old output hid a new physical pad", err)
		}
		_ = ds.CloseGamePad(9)
	})
}
