package handler

import (
	"context"
	"log/slog"
	"sync"

	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

const (
	kbmCreateKeyboardVirtualID sdl.GamepadID = -10001
	kbmCreateMouseVirtualID    sdl.GamepadID = -10002
)

type kbmCreateSlot struct {
	pending bool
	gen     uint64
	cancel  context.CancelFunc
}

type KBMDevices struct {
	KeyboardDev *viiperdevice.Device
	MouseDev    *viiperdevice.Device

	keyboardCreate kbmCreateSlot
	mouseCreate    kbmCreateSlot
	closed         bool

	mtx sync.RWMutex
}

func (d *KBMDevices) Lock() {
	d.mtx.Lock()
}

func (d *KBMDevices) Unlock() {
	d.mtx.Unlock()
}

func (d *KBMDevices) slotForType(deviceType string) (**viiperdevice.Device, *kbmCreateSlot, sdl.GamepadID, bool) {
	if d == nil {
		return nil, nil, 0, false
	}
	switch deviceType {
	case string(viiperdevice.DeviceTypeKeyboard):
		return &d.KeyboardDev, &d.keyboardCreate, kbmCreateKeyboardVirtualID, true
	case string(viiperdevice.DeviceTypeMouse):
		return &d.MouseDev, &d.mouseCreate, kbmCreateMouseVirtualID, true
	default:
		return nil, nil, 0, false
	}
}

// LiveKeyboard returns the currently owned virtual keyboard device, clearing a
// closed handle so a subsequent input event can recreate it.
// Caller must hold d.Lock().
func (d *KBMDevices) LiveKeyboard() *viiperdevice.Device {
	if d == nil {
		return nil
	}
	if d.KeyboardDev != nil && d.KeyboardDev.IsClosed() {
		d.KeyboardDev = nil
	}
	return d.KeyboardDev
}

// LiveMouse returns the currently owned virtual mouse device, clearing a
// closed handle so a subsequent input event can recreate it.
// Caller must hold d.Lock().
func (d *KBMDevices) LiveMouse() *viiperdevice.Device {
	if d == nil {
		return nil
	}
	if d.MouseDev != nil && d.MouseDev.IsClosed() {
		d.MouseDev = nil
	}
	return d.MouseDev
}

// IsCreatePending reports whether a creation attempt for deviceType is
// currently owned by d. Caller must hold d.Lock().
func (d *KBMDevices) IsCreatePending(deviceType string) bool {
	_, slot, _, ok := d.slotForType(deviceType)
	return ok && slot.pending
}

// BeginCreate claims per-slot ownership of a KBM VIIPER device creation
// attempt. Caller must hold d.Lock().
func (d *KBMDevices) BeginCreate(deviceType string) (uint64, bool) {
	if d == nil || d.closed {
		return 0, false
	}
	devPtr, slot, _, ok := d.slotForType(deviceType)
	if !ok || slot.pending {
		return 0, false
	}
	if *devPtr != nil && !(*devPtr).IsClosed() {
		return 0, false
	}
	slot.gen++
	slot.pending = true
	slot.cancel = nil
	return slot.gen, true
}

// SetCreateCancel associates cancel with the active creation attempt
// identified by token. Caller must hold d.Lock().
func (d *KBMDevices) SetCreateCancel(deviceType string, token uint64, cancel context.CancelFunc) {
	_, slot, _, ok := d.slotForType(deviceType)
	if ok && slot.pending && slot.gen == token {
		slot.cancel = cancel
	}
}

// CompleteCreate validates that token still owns creation for deviceType and
// installs vd on d. Caller must hold d.Lock(). Any closed previous device
// returned as replaced should be closed after releasing d.Lock().
func (d *KBMDevices) CompleteCreate(deviceType string, token uint64, vd *viiperdevice.Device) (assigned bool, replaced *viiperdevice.Device) {
	devPtr, slot, _, ok := d.slotForType(deviceType)
	if !ok {
		return false, nil
	}
	owned := !d.closed && slot.pending && slot.gen == token
	if slot.pending && slot.gen == token {
		slot.pending = false
		slot.cancel = nil
	}
	if !owned || vd == nil || vd.IsClosed() {
		return false, nil
	}
	if *devPtr != nil && !(*devPtr).IsClosed() {
		return false, nil
	}
	replaced = *devPtr
	*devPtr = vd
	return true, replaced
}

// FinishCreate releases per-slot creation ownership after an error or
// cancellation. Returns true if token was still the active attempt.
// Caller must hold d.Lock().
func (d *KBMDevices) FinishCreate(deviceType string, token uint64) bool {
	_, slot, _, ok := d.slotForType(deviceType)
	if !ok || !slot.pending || slot.gen != token {
		return false
	}
	slot.pending = false
	slot.cancel = nil
	return true
}

func (d *KBMDevices) cancelCreateLocked(slot *kbmCreateSlot) context.CancelFunc {
	slot.gen++
	cancel := slot.cancel
	slot.pending = false
	slot.cancel = nil
	return cancel
}

// CancelCreate invalidates any in-flight creation attempt for deviceType and
// cancels its context. Caller must hold d.Lock().
func (d *KBMDevices) CancelCreate(deviceType string) {
	_, slot, _, ok := d.slotForType(deviceType)
	if !ok {
		return
	}
	if cancel := d.cancelCreateLocked(slot); cancel != nil {
		cancel()
	}
}

// Close cancels any in-flight KBM device creations, marks d closed so late
// results are discarded, and closes any currently owned keyboard/mouse devices.
func (d *KBMDevices) Close() {
	if d == nil {
		return
	}
	d.Lock()
	d.closed = true
	kbCancel := d.cancelCreateLocked(&d.keyboardCreate)
	msCancel := d.cancelCreateLocked(&d.mouseCreate)
	kb := d.KeyboardDev
	ms := d.MouseDev
	d.KeyboardDev = nil
	d.MouseDev = nil
	d.Unlock()

	if kbCancel != nil {
		kbCancel()
	}
	if msCancel != nil {
		msCancel()
	}
	if kb != nil {
		_ = kb.Close()
	}
	if ms != nil {
		_ = ms.Close()
	}
}

func (d *KBMDevices) watchDevice(deviceType string, vd *viiperdevice.Device) {
	if vd == nil {
		return
	}
	var done <-chan struct{}
	if vd.DeviceCtx != nil {
		done = vd.DeviceCtx.Done()
	}
	if deviceType == string(viiperdevice.DeviceTypeMouse) {
		// Mouse has no VIIPER feedback decoder, so its reader emits EOF
		// immediately while the stream is still healthy; only clear on close.
		if done != nil {
			<-done
		}
		if d != nil {
			d.Lock()
			if d.MouseDev == vd {
				d.MouseDev = nil
			}
			d.Unlock()
		}
		return
	}
	defer func() {
		_ = vd.Close()
		if d == nil {
			return
		}
		d.Lock()
		if devPtr, _, _, ok := d.slotForType(deviceType); ok && *devPtr == vd {
			*devPtr = nil
		}
		d.Unlock()
	}()
	for {
		select {
		case fb, ok := <-vd.FeedbackCh:
			if !ok || fb == nil {
				return
			}
		case e := <-vd.FeedbackErrCh:
			if e != nil {
				slog.Debug("KBM feedback error", "device_type", deviceType, "error", e)
			}
			return
		case <-done:
			return
		}
	}
}
