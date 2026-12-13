package viiperdevice

import (
	"bytes"
	"context"
	"log/slog"
	"sync"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/usb"
	"github.com/Alia5/VIIPER/usbip"
)

// Drive the USB end, including the gap between two Windows reads. No
// physical pads, driver installation, or operating system input required.
func TestLocalXboxBursts(t *testing.T) {
	client, _, host, stop, err := viiperembed.StartHost(slog.New(slog.DiscardHandler), false)
	if err != nil {
		t.Fatal(err)
	}
	defer stop()
	ctx, cancel := context.WithTimeout(t.Context(), 20*time.Second)
	defer cancel()
	bus, err := client.BusCreateCtx(ctx, 0)
	if err != nil {
		t.Fatal(err)
	}
	var endpoints [4]usb.Device
	var pads [4]*Device
	for i := range pads {
		pad, err := NewLocalXbox(ctx, host, bus.BusID, nil)
		if err != nil {
			t.Fatal(err)
		}
		defer pad.Close()
		pads[i] = pad
		endpoints[i] = host.Bus(bus.BusID).Devices()[i]
		if raw := endpoints[i].HandleTransfer(ctx, 1, usbip.DirIn, nil); !bytes.Equal(raw, xbox360.NewInputState().BuildReport()) {
			t.Fatalf("pad %d initial state %x", i+1, raw)
		}
	}
	var wg sync.WaitGroup
	for i, pad := range pads {
		wg.Go(func() {
			endpoint := endpoints[i]
			expired, abort := context.WithCancel(ctx)
			abort()
			var state xbox360.InputState
			*pad.State() = &state
			const bursts = 1000
			// 64 button transitions at 250 Hz model 256 ms of host backpressure.
			// This exceeds the backlog that lost taps with the original buffer.
			var expected [64]xbox360.InputState
			for round := range bursts {
				// The reader holds off until all 32 taps have finished.
				for n := range expected {
					state.Buttons = 0
					if n%2 == 0 {
						state.Buttons = uint32(xbox360.ButtonA) << i
					}
					for sample := range 4 {
						state.LX = int16(13*round + n + sample)
						state.RY = int16(i*1000 + sample)
						pad.QueueStateSend()
					}
					expected[n] = state
				}
				// Model an expired endpoint read racing a button press.
				if data := endpoint.HandleTransfer(expired, 1, usbip.DirIn, nil); data != nil {
					t.Errorf("pad %d: canceled read took a report", i+1)
					return
				}
				for n, st := range expected {
					if data := endpoint.HandleTransfer(ctx, 1, usbip.DirIn, nil); !bytes.Equal(data, st.BuildReport()) {
						t.Errorf("pad %d burst %d report %d: got %x want %x", i+1, round, n, data, st.BuildReport())
						return
					}
				}
			}
			if n := pad.XboxOverflows(); n != 0 {
				t.Errorf("pad %d dropped %d", i+1, n)
			}
		})
	}
	wg.Wait()
	if t.Failed() {
		return
	}

	// A delayed HID worker must still receive the stop command.
	for n := 255; n >= 0; n-- {
		endpoints[0].HandleTransfer(ctx, 1, usbip.DirOut, []byte{0, 8, 0, byte(n), byte(n), 0, 0, 0})
	}
	select {
	case r := <-pads[0].FeedbackCh:
		if got := *r.(*xbox360.XRumbleState); got != (xbox360.XRumbleState{}) {
			t.Fatal("stale rumble", got)
		}
	case <-ctx.Done():
		t.Fatal("feedback stalled")
	}
	read := make(chan []byte, 1)
	go func() { read <- endpoints[0].HandleTransfer(ctx, 1, usbip.DirIn, nil) }()
	if err := pads[0].Close(); err != nil {
		t.Fatal(err)
	}
	select {
	case raw := <-read:
		if raw != nil {
			t.Fatalf("closed read returned %x", raw)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("close did not release a USB read")
	}
}

func TestTriggerSweepDoesNotBuryTap(t *testing.T) {
	var state xbox360.InputState
	d := queueForTest(&state)
	defer d.Close()
	for _, button := range []uint32{xbox360.ButtonB, 0} {
		state.Buttons = button
		for n := 0; n <= 255; n++ {
			state.RT = uint8(n)
			d.QueueStateSend()
		}
		for n := 254; n >= 0; n-- {
			state.RT = uint8(n)
			d.QueueStateSend()
		}
	}
	if d.xbox.count != 6 || d.XboxOverflows() != 0 {
		t.Fatalf("pending %d dropped %d", d.xbox.count, d.XboxOverflows())
	}
	for _, button := range []uint32{xbox360.ButtonB, 0} {
		for _, level := range []uint8{0, 255, 0} {
			got, ok := d.nextXbox(t.Context())
			if !ok || got.Buttons != button || got.RT != level {
				t.Fatalf("got %+v, want %d %d", got, button, level)
			}
		}
	}
}
