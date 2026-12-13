package viiperdevice

import (
	"context"
	"encoding"
	"fmt"
	"log/slog"
	"sync"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/viiperclient"
)

const stateBufferSize = 32
const gamepadQueueSize = 1

type Type string

const (
	DeviceTypeUnknown       Type = "unknown"
	DeviceTypeXbox360       Type = "xbox360"
	DeviceTypeDualShock4    Type = "dualshock4"
	DeviceTypeDualSense     Type = "dualsense"
	DeviceTypeDualSenseEdge Type = "dualsenseedge"
	DeviceTypeNS2Pro        Type = "ns2pro"
	DeviceTypeKeyboard      Type = "keyboard"
	DeviceTypeMouse         Type = "mouse"
)

type Device struct {
	controlStream *viiperclient.DeviceStream
	deviceInfo    *viiperclient.Device

	closeFunc func()
	closeOnce sync.Once

	DeviceCtx       context.Context
	deviceCtxCancel context.CancelFunc

	FeedbackCh    <-chan encoding.BinaryUnmarshaler
	FeedbackErrCh <-chan error

	state         encoding.BinaryMarshaler
	stateChan     chan []byte
	xbox          *xboxQueue
	coalesce      bool
	queueMu       sync.Mutex
	done          chan struct{}
	writerStopped chan struct{}
}

func New(
	controlStream *viiperclient.DeviceStream,
	deviceInfo *viiperclient.Device,
	closeFunc func(),
) *Device {
	deviceType := Type(deviceInfo.Type)
	deviceCtx, cancel := context.WithCancel(context.Background())

	decodeFeedback := readUnknownFeedback
	switch deviceType {
	case DeviceTypeKeyboard:
		decodeFeedback = readKeyboardFeedback
	case DeviceTypeDualShock4:
		decodeFeedback = readDualShock4Feedback
	case DeviceTypeXbox360:
		decodeFeedback = readXbox360Feedback
	case DeviceTypeDualSense, DeviceTypeDualSenseEdge:
		decodeFeedback = readDualSenseFeedback
	case DeviceTypeNS2Pro:
		decodeFeedback = readNS2ProFeedback
	}

	feedbackCh, errCh := controlStream.StartReading(deviceCtx, stateBufferSize, decodeFeedback)

	d := &Device{
		controlStream:   controlStream,
		deviceInfo:      deviceInfo,
		closeFunc:       closeFunc,
		DeviceCtx:       deviceCtx,
		deviceCtxCancel: cancel,
		FeedbackCh:      feedbackCh,
		FeedbackErrCh:   errCh,
		done:            make(chan struct{}),
		writerStopped:   make(chan struct{}),
	}
	d.initQueue(deviceType)
	go d.handleState()
	return d
}

func (d *Device) Info() viiperclient.Device {
	return *d.deviceInfo
}

func (d *Device) Type() Type {
	return Type(d.deviceInfo.Type)
}

func (d *Device) State() *encoding.BinaryMarshaler {
	return &d.state
}

func (d *Device) initQueue(kind Type) {
	switch kind {
	case DeviceTypeXbox360:
		d.xbox = &xboxQueue{ready: make(chan struct{}, 1)}
	case DeviceTypeKeyboard, DeviceTypeMouse:
		d.stateChan = make(chan []byte, stateBufferSize)
	default:
		d.coalesce = true
		d.stateChan = make(chan []byte, gamepadQueueSize)
	}
}

func (d *Device) QueueStateSend() {
	d.queueMu.Lock()
	defer d.queueMu.Unlock()

	if d.state == nil {
		slog.Warn("No VIIPER state available to marshal", "device_type", d.deviceInfo.Type)
		return
	}

	if d.IsClosed() {
		slog.Warn("Attempted to update VIIPER device after it was closed")
		return
	}

	if d.xbox != nil {
		state, ok := d.state.(*xbox360.InputState)
		if !ok || state == nil {
			slog.Error("Invalid Xbox controller state")
			return
		}
		d.xbox.push(*state)
		return
	}

	data, err := d.state.MarshalBinary()
	if err != nil {
		slog.Error("Failed to marshal VIIPER device state", "error", err)
		return
	}

	select {
	case <-d.done:
		slog.Warn("Attempted to update VIIPER device after it was closed")
		return
	case d.stateChan <- data:
		return
	default:
	}

	// Keyboard edges and relative mouse reports must remain in order.
	if !d.coalesce {
		return
	}
	select {
	case <-d.stateChan:
	default:
	}
	select {
	case <-d.done:
	case d.stateChan <- data:
	}
}

// Only the writer uses scratch, and Write finishes before the next report.
func (d *Device) nextReport(scratch *[20]byte) []byte {
	if d.xbox != nil {
		state, ok := d.nextXbox(context.Background())
		if !ok {
			return nil
		}

		// The concrete encoder inlines here. Reuse the wire buffer instead of
		// allocating once per report through encoding.BinaryMarshaler.
		data, _ := state.MarshalBinary()
		copy(scratch[:], data)
		return scratch[:]
	}
	select {
	case <-d.done:
		return nil
	case data := <-d.stateChan:
		return data
	}
}

func (d *Device) handleState() {
	defer d.Close() // Safe after writerStopped is signalled, even on a write error.
	defer close(d.writerStopped)
	var packet [20]byte
	for {
		data := d.nextReport(&packet)
		if data == nil {
			return
		}
		n, err := d.controlStream.Write(data)
		if err == nil && n != len(data) {
			err = fmt.Errorf("short write: wrote %d of %d bytes", n, len(data))
		}
		if err != nil {
			if !d.IsClosed() {
				slog.Error("Failed to send state to VIIPER device", "error", err)
			}
			return
		}
	}
}

func (d *Device) IsClosed() bool {
	select {
	case <-d.done:
		return true
	default:
		return false
	}
}

func (d *Device) Close() error {
	var err error
	d.closeOnce.Do(func() {
		close(d.done)
		d.deviceCtxCancel()

		if d.controlStream != nil {
			// VIIPER's reader and writer both access the stream's closed
			// flag. Interrupt their I/O and let both finish before Close.
			now := time.Now()
			_ = d.controlStream.SetWriteDeadline(now)
			_ = d.controlStream.SetReadDeadline(now)
			<-d.writerStopped
			for range d.FeedbackErrCh {
				// StartReading closes this channel on exit.
			}
			err = d.controlStream.Close()
		}
		if d.closeFunc != nil {
			d.closeFunc()
		}
	})

	return err
}
