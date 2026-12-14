package viiperdevice

import (
	"context"
	"encoding"
	"sync"

	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/usbip"
)

// localXbox keeps VIIPER's Xbox descriptors, controls and output handling.
// Feed each USB input request from PadRelay's queue directly. A stream to
// the same process would add a second queue that only retains the last
// snapshot, so a quick press/release could vanish between two USB reads.
type localXbox struct {
	*xbox360.Xbox360
	pad        *Device
	feedback   chan encoding.BinaryUnmarshaler
	feedbackMu sync.Mutex
}

func NewLocalXbox(ctx context.Context, host *viiperembed.Host, bus uint32, closed func(*Device)) (*Device, error) {
	controller, err := xbox360.New(nil)
	if err != nil {
		return nil, err
	}
	feedback := make(chan encoding.BinaryUnmarshaler, 1)
	d := &Device{done: make(chan struct{}), FeedbackCh: feedback}
	d.initQueue(DeviceTypeXbox360)
	d.xbox.push(*xbox360.NewInputState())
	endpoint := &localXbox{Xbox360: controller, pad: d, feedback: feedback}
	controller.SetRumbleCallback(endpoint.rumble)
	attached, err := host.ConnectXbox(ctx, bus, endpoint)
	if err != nil {
		close(d.done)
		return nil, err
	}

	d.deviceInfo = &attached.Info
	d.DeviceCtx, d.deviceCtxCancel = context.WithCancel(attached.Context)
	d.closeFunc = func() {
		attached.Remove()
		if closed != nil {
			closed(d)
		}
	}
	context.AfterFunc(attached.Context, func() { _ = d.Close() })
	return d, nil
}

func (x *localXbox) HandleTransfer(ctx context.Context, ep, direction uint32, out []byte) []byte {
	if ep != 1 || direction != usbip.DirIn {
		return x.Xbox360.HandleTransfer(ctx, ep, direction, out)
	}
	state, ok := x.pad.nextXbox(ctx)
	if !ok {
		return nil
	}
	return state.BuildReport()
}

// Motors have absolute levels. Replace a pending command with the latest
// one, including a stop, without waiting for the controller's HID write.
func (x *localXbox) rumble(r xbox360.XRumbleState) {
	x.feedbackMu.Lock()
	defer x.feedbackMu.Unlock()
	if x.pad.IsClosed() {
		return
	}
	select {
	case <-x.feedback:
	default:
	}
	x.feedback <- &r
}

// FinalXboxReport is queried under the USB writer lock by the Next bridge.
// Once draining, even an old cached completion must release every control.
func (x *localXbox) FinalXboxReport() ([]byte, chan<- struct{}) {
	if ack := x.pad.xbox.final.Load(); ack != nil {
		return xbox360.NewInputState().BuildReport(), *ack
	}
	return nil, nil
}

// DrainXbox waits for the transport to write a release, not just dequeue it.
// A disconnected or suspended client must never hold up shutdown indefinitely.
func (d *Device) DrainXbox(ctx context.Context) bool {
	ack := make(chan struct{}, 1)
	d.xbox.final.Store(&ack)
	d.queueMu.Lock()
	d.xbox.push(*xbox360.NewInputState())
	d.queueMu.Unlock()
	select {
	case <-ack:
		return true
	case <-ctx.Done():
		return false
	case <-d.done:
		return false
	}
}
