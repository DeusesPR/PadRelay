package input

import (
	"context"
	"log/slog"
	"math"
	"sync"

	"github.com/Alia5/VIIPER/device/dualsense"
	"github.com/Alia5/VIIPER/device/dualshock4"
	"github.com/Alia5/VIIPER/device/keyboard"
	"github.com/Alia5/VIIPER/device/ns2pro"
	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

type Device struct {
	RealGamepad         *sdl.Gamepad
	SteamVirtualGamepad *sdl.Gamepad
	ViiperDevice        *viiperdevice.Device
	vibration           vibration

	realGamepadID         sdl.GamepadID
	steamVirtualGamepadID sdl.GamepadID
	realVendor            uint16
	realProduct           uint16

	// Per-device ownership of an in-flight VIIPER creation attempt (guarded by mtx).
	createPending bool
	createGen     uint64
	createGamepad sdl.GamepadID
	createCancel  context.CancelFunc

	// Game rumble state for SteamVirtualGamepad and session ownership (guarded by mtx).
	steamGameRumble   [2]uint16
	steamRumbleTarget *sdl.Gamepad
	gameRumbleOwner   *viiperdevice.Device
	rumbleGamepadFn   func(gp *sdl.Gamepad, low, high uint16, durationMs uint32) bool

	mtx sync.Mutex
}

func (d *Device) Lock() {
	d.mtx.Lock()
}

func (d *Device) Unlock() {
	d.mtx.Unlock()
}

// SetRealGamepad assigns the physical gamepad handle and its metadata.
// Caller must hold d.Lock().
func (d *Device) SetRealGamepad(gp *sdl.Gamepad, id sdl.GamepadID, vendor, product uint16) {
	if d == nil {
		return
	}
	if d.RealGamepad != gp {
		d.vibration.stopCue()
		d.vibration.game = [2]uint16{}
		if d.steamGameRumble == [2]uint16{} {
			d.gameRumbleOwner = nil
		}
	}
	d.RealGamepad = gp
	if gp == nil {
		d.realGamepadID = 0
		d.realVendor = 0
		d.realProduct = 0
		return
	}
	d.realGamepadID = id
	d.realVendor = vendor
	d.realProduct = product
}

// SetSteamVirtualGamepad assigns the Steam virtual gamepad handle and ID.
// Caller must hold d.Lock().
func (d *Device) SetSteamVirtualGamepad(gp *sdl.Gamepad, id sdl.GamepadID) {
	if d == nil {
		return
	}
	if d.SteamVirtualGamepad != gp {
		d.steamGameRumble = [2]uint16{}
		d.steamRumbleTarget = nil
		if d.vibration.game == [2]uint16{} {
			d.gameRumbleOwner = nil
		}
	}
	d.SteamVirtualGamepad = gp
	if gp == nil {
		d.steamVirtualGamepadID = 0
		return
	}
	d.steamVirtualGamepadID = id
}

// RealGamepadID returns the live SDL ID of RealGamepad, or 0 if none is attached.
// Caller must hold d.Lock().
func (d *Device) RealGamepadID() sdl.GamepadID {
	if d == nil || d.RealGamepad == nil {
		return 0
	}
	if id := d.RealGamepad.ID(); id != 0 {
		return id
	}
	return d.realGamepadID
}

// SteamVirtualGamepadID returns the live SDL ID of SteamVirtualGamepad, or 0 if none is attached.
// Caller must hold d.Lock().
func (d *Device) SteamVirtualGamepadID() sdl.GamepadID {
	if d == nil || d.SteamVirtualGamepad == nil {
		return 0
	}
	if id := d.SteamVirtualGamepad.ID(); id != 0 {
		return id
	}
	return d.steamVirtualGamepadID
}

// HasLiveSteamVirtualGamepad reports whether d currently holds a live
// SteamVirtualGamepad with the given SDL ID. Caller must hold d.Lock().
func (d *Device) HasLiveSteamVirtualGamepad(id sdl.GamepadID) bool {
	return d != nil && id != 0 && d.SteamVirtualGamepad != nil && d.SteamVirtualGamepadID() == id
}

// IsViiperCreatePending reports whether a VIIPER creation attempt is currently
// owned by this device. Caller must hold d.Lock().
func (d *Device) IsViiperCreatePending() bool {
	return d != nil && d.createPending
}

// BeginViiperCreate claims per-device ownership of a VIIPER device creation
// attempt for gpID. Caller must hold d.Lock().
func (d *Device) BeginViiperCreate(gpID sdl.GamepadID) (uint64, bool) {
	if d == nil || d.createPending {
		return 0, false
	}
	if !d.HasLiveSteamVirtualGamepad(gpID) {
		return 0, false
	}
	if d.ViiperDevice != nil && !d.ViiperDevice.IsClosed() {
		return 0, false
	}
	d.createGen++
	d.createPending = true
	d.createGamepad = gpID
	d.createCancel = nil
	return d.createGen, true
}

// SetViiperCreateCancel associates cancel with the active creation attempt
// identified by token. Caller must hold d.Lock().
func (d *Device) SetViiperCreateCancel(token uint64, cancel context.CancelFunc) {
	if d != nil && d.createPending && d.createGen == token {
		d.createCancel = cancel
	}
}

// CompleteViiperCreate validates that token still owns creation for live gpID
// and installs vd on d. Caller must hold d.Lock(). Any closed previous device
// returned as replaced should be closed after releasing d.Lock().
func (d *Device) CompleteViiperCreate(token uint64, gpID sdl.GamepadID, vd *viiperdevice.Device) (assigned bool, replaced *viiperdevice.Device) {
	if d == nil {
		return false, nil
	}
	owned := d.createPending && d.createGen == token && d.createGamepad == gpID
	if d.createPending && d.createGen == token {
		d.createPending = false
		d.createGamepad = 0
		d.createCancel = nil
	}
	if !owned || vd == nil || vd.IsClosed() || !d.HasLiveSteamVirtualGamepad(gpID) {
		return false, nil
	}
	if d.ViiperDevice != nil && !d.ViiperDevice.IsClosed() {
		return false, nil
	}
	replaced = d.ViiperDevice
	d.clearGameVibration()
	d.ViiperDevice = vd
	go d.handleFeedback(vd)
	return true, replaced
}

// FinishViiperCreate releases per-device creation ownership after an error or
// cancellation. Returns true if token was still the active attempt.
// Caller must hold d.Lock().
func (d *Device) FinishViiperCreate(token uint64) bool {
	if d == nil || !d.createPending || d.createGen != token {
		return false
	}
	d.createPending = false
	d.createGamepad = 0
	d.createCancel = nil
	return true
}

// CancelViiperCreate invalidates any in-flight VIIPER creation attempt and
// cancels its context. Caller must hold d.Lock().
func (d *Device) CancelViiperCreate() {
	if d == nil {
		return
	}
	d.createGen++
	cancel := d.createCancel
	d.createPending = false
	d.createGamepad = 0
	d.createCancel = nil
	if cancel != nil {
		cancel()
	}
}

func (d *Device) detachViiperDevice() *viiperdevice.Device {
	if d == nil {
		return nil
	}
	d.CancelViiperCreate()
	d.clearGameVibration()
	if d.RealGamepad == nil {
		d.vibration.stopCue()
	}
	vd := d.ViiperDevice
	d.ViiperDevice = nil
	return vd
}

func (d *Device) Gamepad(id sdl.GamepadID) (gp *sdl.Gamepad, isVirtual bool, err error) {
	if d == nil {
		return gp, isVirtual, ErrNoDeviceForID
	}
	if d.RealGamepad != nil && d.RealGamepadID() == id {
		return d.RealGamepad, false, nil
	}
	if d.SteamVirtualGamepad != nil && d.SteamVirtualGamepadID() == id {
		return d.SteamVirtualGamepad, true, nil
	}
	return gp, isVirtual, ErrNoDeviceForID
}

func (d *Device) Close() {
	if d == nil {
		return
	}
	d.CancelViiperCreate()
	hadCue := d.vibration.cue != [2]uint16{} || !d.vibration.until.IsZero()
	hadRealGame := d.vibration.game != [2]uint16{}
	d.vibration.stopCue()
	d.clearGameVibration()
	if hadCue && !hadRealGame {
		d.applyVibration()
	}
	same := d.RealGamepad != nil && d.RealGamepad == d.SteamVirtualGamepad
	if d.RealGamepad != nil {
		slog.Debug("Closing real gamepad", "id", d.RealGamepadID())
		d.RealGamepad.Close()
		d.RealGamepad = nil
	}
	if d.SteamVirtualGamepad != nil {
		if !same {
			slog.Debug("Closing steam virtual gamepad", "id", d.SteamVirtualGamepadID())
			d.SteamVirtualGamepad.Close()
		}
		d.SteamVirtualGamepad = nil
	}
	d.realGamepadID = 0
	d.steamVirtualGamepadID = 0
	d.realVendor = 0
	d.realProduct = 0
	if d.ViiperDevice != nil {
		vd := d.ViiperDevice
		d.ViiperDevice = nil
		slog.Debug("Closing VIIPER device", "info", vd.Info())
		err := vd.Close()
		if err != nil {
			slog.Error("Failed to close VIIPER device", "error", err)
		}
	}
}

func (d *Device) SetViiperDevice(vd *viiperdevice.Device) {
	if d == nil || vd == nil {
		return
	}
	if d.ViiperDevice == vd {
		return
	}
	old := d.ViiperDevice
	d.clearGameVibration()
	d.ViiperDevice = vd
	if old != nil {
		slog.Warn("Device already has a VIIPER device assigned, Overwriting")
		err := old.Close()
		if err != nil {
			slog.Error("Failed to close existing VIIPER device when setting new one", "error", err)
		}
	}
	go d.handleFeedback(vd)
}

func (d *Device) rumbleGamepad(gp *sdl.Gamepad, low, high uint16, durationMs uint32) bool {
	if d == nil || gp == nil {
		return false
	}
	if d.rumbleGamepadFn != nil {
		return d.rumbleGamepadFn(gp, low, high, durationMs)
	}
	return gp.Rumble(low, high, durationMs)
}

func (d *Device) applySteamGameRumble(vd *viiperdevice.Device, gp *sdl.Gamepad, low, high uint16) {
	duration := uint32(math.MaxUint32)
	if low == 0 && high == 0 {
		duration = 0
		d.steamGameRumble = [2]uint16{}
		d.steamRumbleTarget = nil
		if d.vibration.game == [2]uint16{} && d.gameRumbleOwner == vd {
			d.gameRumbleOwner = nil
		}
	} else {
		d.steamGameRumble = [2]uint16{low, high}
		d.steamRumbleTarget = gp
		d.gameRumbleOwner = vd
	}
	_ = d.rumbleGamepad(gp, low, high, duration)
}

func (d *Device) clearGameVibration() {
	if d == nil {
		return
	}
	if d.steamGameRumble != [2]uint16{} {
		gp := d.SteamVirtualGamepad
		target := d.steamRumbleTarget
		d.steamGameRumble = [2]uint16{}
		d.steamRumbleTarget = nil
		if gp != nil && gp == target {
			_ = d.rumbleGamepad(gp, 0, 0, 0)
		}
	}
	if d.vibration.game != [2]uint16{} {
		d.vibration.game = [2]uint16{}
		d.applyVibration()
	}
	d.gameRumbleOwner = nil
}

func (d *Device) handleFeedback(vd *viiperdevice.Device) {
	if d == nil || vd == nil {
		return
	}
	// An idle controller may never send another report. Always close the
	// VIIPER device and stop stale game rumble when the feedback reader exits.
	defer func() {
		_ = vd.Close()
		d.mtx.Lock()
		defer d.mtx.Unlock()
		if d.ViiperDevice == vd || (d.ViiperDevice == nil && d.gameRumbleOwner == vd) {
			d.clearGameVibration()
		}
	}()
	var done <-chan struct{}
	if vd.DeviceCtx != nil {
		done = vd.DeviceCtx.Done()
	}
	for {
		select {
		case fb, ok := <-vd.FeedbackCh:
			if !ok || fb == nil {
				return
			}
			switch fb := fb.(type) {
			case *xbox360.XRumbleState:
				d.handleXbox360Feedback(vd, fb)
				continue
			case *dualshock4.OutputState:
				d.handleDualShock4Feedback(vd, fb)
				continue
			case *keyboard.LEDState:
				d.handleKeyboardFeedback(fb)
				continue
			case *dualsense.OutputState:
				d.handleDualSenseFeedback(vd, fb)
				continue
			case *ns2pro.OutputState:
				d.handleNS2ProFeedback(vd, fb)
				continue
			default:
				slog.Warn("Received feedback of unknown type for VIIPER device; ignoring", "feedback", fb)
				continue
			}
		case e := <-vd.FeedbackErrCh:
			if e != nil {
				slog.Debug("feedback error", "error", e)
			}
			return
		case <-done:
			slog.Debug("VIIPER device context done, stopping feedback handling")
			return
		}
	}
}

func (d *Device) handleXbox360Feedback(vd *viiperdevice.Device, rs *xbox360.XRumbleState) {
	if d == nil || vd == nil || rs == nil {
		return
	}
	d.mtx.Lock()
	defer d.mtx.Unlock()
	if vd != d.ViiperDevice || vd.IsClosed() {
		return
	}
	low, high := uint16(rs.LeftMotor)*257, uint16(rs.RightMotor)*257
	if gp := d.SteamVirtualGamepad; gp != nil {
		d.applySteamGameRumble(vd, gp, low, high)
		return
	}
	d.vibration.game = [2]uint16{low, high}
	if low != 0 || high != 0 {
		d.gameRumbleOwner = vd
	} else if d.steamGameRumble == [2]uint16{} && d.gameRumbleOwner == vd {
		d.gameRumbleOwner = nil
	}
	d.applyVibration()
}

func (d *Device) handleDualShock4Feedback(vd *viiperdevice.Device, os *dualshock4.OutputState) {
	if d == nil || vd == nil || os == nil {
		return
	}
	d.mtx.Lock()
	defer d.mtx.Unlock()
	if vd != d.ViiperDevice || vd.IsClosed() {
		return
	}
	gp := d.SteamVirtualGamepad
	if gp == nil {
		slog.Warn("Received feedback for VIIPER device without a Steam virtual gamepad assigned; ignoring rumble/led command")
		return
	}
	d.applySteamGameRumble(vd, gp, uint16(os.RumbleLarge)*257, uint16(os.RumbleSmall)*257)

	// TODO: handleFlashOnFlashOff
	rgp := d.RealGamepad
	if rgp != nil {
		props := rgp.GetProperties()
		switch {
		case props == 0:
		case sdl.GetBooleanProperty(props, sdl.PropGamepadCapRGBLEDBoolean(), false):
			_ = gp.SetLED(os.LedRed, os.LedGreen, os.LedBlue)
		case sdl.GetBooleanProperty(props, sdl.PropGamepadCapMonoLEDBoolean(), false):
			avg := (os.LedRed + os.LedGreen + os.LedBlue)
			_ = gp.SetLED(avg, avg, avg)
		}
	}
}

func (d *Device) handleKeyboardFeedback(ls *keyboard.LEDState) {
	// TODO: Implement keyboard LED feedback handling
}

func (d *Device) handleDualSenseFeedback(vd *viiperdevice.Device, os *dualsense.OutputState) {
	if d == nil || vd == nil || os == nil {
		return
	}
	d.mtx.Lock()
	defer d.mtx.Unlock()
	if vd != d.ViiperDevice || vd.IsClosed() {
		return
	}
	gp := d.SteamVirtualGamepad
	if gp == nil {
		slog.Warn("Received feedback for VIIPER device without a Steam virtual gamepad assigned; ignoring rumble/led command")
		return
	}
	d.applySteamGameRumble(vd, gp, uint16(os.RumbleLarge)*257, uint16(os.RumbleSmall)*257)
}

func (d *Device) handleNS2ProFeedback(vd *viiperdevice.Device, os *ns2pro.OutputState) {
	if d == nil || vd == nil || os == nil {
		return
	}
	d.mtx.Lock()
	defer d.mtx.Unlock()
	if vd != d.ViiperDevice || vd.IsClosed() {
		return
	}
	gp := d.SteamVirtualGamepad
	if gp == nil {
		slog.Warn("Received feedback for VIIPER device without a Steam virtual gamepad assigned; ignoring rumble/led command")
		return
	}
	d.applySteamGameRumble(vd, gp, uint16(os.LeftRumble[0])*257, uint16(os.RightRumble[0])*257)
}
