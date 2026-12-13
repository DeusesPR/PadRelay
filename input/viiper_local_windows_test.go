package input

import (
	"context"
	"log/slog"
	"net"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/viiperclient"
	"padrelay.local/padrelay/input/viiperdevice"
)

func TestEmbeddedVIIPERLifecycle(t *testing.T) {
	for range 2 {
		func() {
			client, address, stop, err := viiperembed.Start(slog.Default(), false)
			if err != nil {
				t.Fatal(err)
			}
			defer stop()
			ctx, cancel := context.WithTimeout(t.Context(), 5*time.Second)
			defer cancel()
			if host, _, err := net.SplitHostPort(address); err != nil || host != "127.0.0.1" {
				t.Fatalf("unexpected listener: %q (%v)", address, err)
			}
			if _, err := viiperclient.New(address).PingCtx(ctx); err == nil {
				t.Fatal("unauthenticated VIIPER request accepted")
			}
			if result, err := client.PingCtx(ctx); err != nil || result.Server != "VIIPER" {
				t.Fatalf("VIIPER ping = %v, %v", result, err)
			}
			bus, err := client.BusCreateCtx(ctx, 0)
			if err != nil {
				t.Fatal(err)
			}
			stream, _, err := client.AddDeviceAndConnect(ctx, bus.BusID, "xbox360", nil)
			if err != nil {
				t.Fatal(err)
			}
			defer stream.Close()
			for _, buttons := range []uint32{xbox360.ButtonA, 0} {
				state := xbox360.InputState{Buttons: buttons}
				data, err := state.MarshalBinary()
				if err != nil {
					t.Fatal(err)
				}
				if n, err := stream.Write(data); err != nil || n != len(data) {
					t.Fatalf("controller report write = %d, %v", n, err)
				}
			}
		}()
	}
}

// Exercise shutdown without attaching anything to the Windows USB/IP driver.
func TestCloseDuringQueuedReports(t *testing.T) {
	client, _, stop, err := viiperembed.Start(slog.Default(), false)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	ctx, cancel := context.WithTimeout(t.Context(), 4*time.Second)
	defer cancel()
	bus, err := client.BusCreateCtx(ctx, 0)
	if err != nil {
		t.Fatal(err)
	}
	stream, info, err := client.AddDeviceAndConnect(ctx, bus.BusID, "xbox360", nil)
	if err != nil {
		t.Fatal(err)
	}
	var queue removalQueue
	var removed bool
	var removeErr error
	d := viiperdevice.New(stream, info, func() {
		queue.enqueue(func(ctx context.Context) error {
			_, removeErr = client.DeviceRemoveCtx(ctx, info.BusID, info.DevID)
			removed = removeErr == nil
			return removeErr
		})
	})
	state := xbox360.InputState{}
	*d.State() = &state
	for i := range 120 {
		state.Buttons = uint32(i&1) * xbox360.ButtonA
		d.QueueStateSend()
	}
	exited := make(chan error, 1)
	go func() { exited <- d.Close() }()
	select {
	case err = <-exited:
		if err != nil {
			t.Fatal(err)
		}
	case <-ctx.Done():
		t.Fatal("sender still running")
	}
	queue.drain()
	if !removed || !d.IsClosed() {
		t.Fatalf("device cleanup failed %v", removeErr)
	}
}
