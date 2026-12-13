package viiperdevice

import (
	"bytes"
	"context"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/viiperclient"
)

func queueForTest(state *xbox360.InputState) *Device {
	ctx, cancel := context.WithCancel(context.Background())
	d := &Device{deviceInfo: &viiperclient.Device{Type: "xbox360"}, state: state, done: make(chan struct{}), DeviceCtx: ctx, deviceCtxCancel: cancel}
	d.initQueue(DeviceTypeXbox360)
	return d
}

func BenchmarkXboxQueue(b *testing.B) {
	for _, tc := range []struct {
		name string
		busy bool
	}{{"Send", false}, {"Busy", true}} {
		b.Run(tc.name, func(b *testing.B) {
			state := xbox360.InputState{}
			d := queueForTest(&state)
			defer d.Close()
			var wire [20]byte
			b.ReportAllocs()
			for b.Loop() {
				state.LX++
				d.QueueStateSend()
				if !tc.busy {
					raw := d.nextReport(&wire)
					if len(raw) != 20 || raw[6] != byte(state.LX) {
						b.Fatal("Wrong stick")
					}
				}
			}
		})
	}
}

func TestXboxQueuePreservesEdgesAndLatestStick(t *testing.T) {
	var state xbox360.InputState
	d := queueForTest(&state)
	defer d.Close()
	want := []xbox360.InputState{
		{LX: 123},
		{Buttons: xbox360.ButtonA, LX: -32768},
		{Buttons: xbox360.ButtonA | xbox360.ButtonB, RY: 32767},
		{Buttons: xbox360.ButtonB, RX: 6},
		{LT: 120}, {LT: 120, RT: 255}, {LT: 0, RT: 255},
		{Reserved: [6]byte{1, 2, 3, 4, 5, 6}}, {},
	}
	for _, s := range want {
		state = s
		state.LX = 555
		d.QueueStateSend()
		state = s
		d.QueueStateSend()
	}
	state.Buttons = xbox360.ButtonX // the producer reuses its state
	if d.xbox.count != len(want) {
		t.Fatalf("%d queued edges, want %d", d.xbox.count, len(want))
	}
	var packet [20]byte
	for i, s := range want {
		raw, err := s.MarshalBinary()
		if got := d.nextReport(&packet); err != nil || !bytes.Equal(got, raw) {
			t.Fatalf("edge %d: got %x, want %x (%v)", i, got, raw, err)
		}
	}
}

func TestXboxQueueOverflowRetainsMostRecentReports(t *testing.T) {
	var s xbox360.InputState
	d := queueForTest(&s)
	defer d.Close()
	for i := xboxQueueSize * 10; i >= 0; i-- {
		s.Buttons = uint32(i)
		d.QueueStateSend()
	}
	if d.xbox.count != xboxQueueSize {
		t.Fatal("queue did not stay bounded")
	}
	var packet [20]byte
	for i := xboxQueueSize - 1; i >= 0; i-- {
		if got := d.nextReport(&packet); got[0] != byte(i) {
			t.Fatalf("got %x, want %d", got, i)
		}
	}
}

func TestXboxQueueCloseWakesIdleWriter(t *testing.T) {
	d := queueForTest(&xbox360.InputState{})
	stopped := make(chan []byte, 1)
	go func() {
		var packet [20]byte
		stopped <- d.nextReport(&packet)
	}()
	if err := d.Close(); err != nil {
		t.Fatal(err)
	}
	select {
	case data := <-stopped:
		if data != nil {
			t.Fatalf("unexpected report after close: %x", data)
		}
	case <-time.After(2 * time.Second):
		t.Fatal("closed queue did not wake writer")
	}
}

func TestXboxReportAllocationBudget(t *testing.T) {
	s := xbox360.InputState{}
	d := queueForTest(&s)
	defer d.Close()
	var packet [20]byte
	if n := testing.AllocsPerRun(1000, func() {
		s.LX++
		d.QueueStateSend()
		d.nextReport(&packet)
	}); n != 0 {
		t.Fatalf("Xbox queue and encoding allocated %v times per report", n)
	}
}
