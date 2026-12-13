package input

import (
	"fmt"
	"log/slog"
	"slices"
	"strings"
	"sync"

	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

type DeviceStore interface {
	OpenGamePad(id sdl.GamepadID) (*Device, error)
	CloseGamePad(id sdl.GamepadID) error
	DeviceForID(id sdl.GamepadID) (*Device, bool)
	Empty() bool
	Devices() []*Device
}

type gamepadProbe struct {
	id             sdl.GamepadID
	name           string
	path           string
	serial         string
	vendor         uint16
	product        uint16
	productVersion uint16
	guidCRC16      uint16
	gamepadType    sdl.GamepadType
	realType       sdl.GamepadType
	steamHandle    uint64
	pnpAncestors   []string
}

type deviceStore struct {
	devices         map[sdl.GamepadID]*Device
	deviceIdxOrder  []sdl.GamepadID
	noSteamMode     bool
	gyroPassthrough bool

	tracker      *OutputTracker
	openGamepad  func(id sdl.GamepadID) (*sdl.Gamepad, gamepadProbe, error)
	pnpAncestors func(path string) []string

	mtx sync.Mutex
}

func NewDeviceStore(noSteamMode bool, gyroPassthrough bool, outputs *OutputTracker) (DeviceStore, func()) {
	if outputs == nil {
		outputs = NewOutputTracker()
	}
	opener := &deviceStore{
		devices:         make(map[sdl.GamepadID]*Device),
		deviceIdxOrder:  make([]sdl.GamepadID, 0),
		noSteamMode:     noSteamMode,
		gyroPassthrough: gyroPassthrough,
		tracker:         outputs,
		openGamepad:     openSDLGamepad,
		pnpAncestors:    queryPnPAncestors,
	}
	return opener, opener.quit
}

func openSDLGamepad(id sdl.GamepadID) (*sdl.Gamepad, gamepadProbe, error) {
	gp, err := sdl.OpenGamepad(id)
	if err != nil {
		return nil, gamepadProbe{}, err
	}
	probe := gamepadProbe{
		id:             id,
		name:           gp.Name(),
		path:           gp.Path(),
		serial:         gp.Serial(),
		vendor:         gp.Vendor(),
		product:        gp.Product(),
		productVersion: gp.ProductVersion(),
		gamepadType:    gp.Type(),
		realType:       gp.RealType(),
		steamHandle:    gp.GetSteamHandle(),
	}
	if js := gp.Joystick(); js != nil {
		_, _, _, crc := sdl.GetJoystickGUIDInfo(js.GUID())
		probe.guidCRC16 = crc
	}
	return gp, probe, nil
}

func (ds *deviceStore) OpenGamePad(id sdl.GamepadID) (*Device, error) {
	ds.mtx.Lock()
	defer ds.mtx.Unlock()

	if dev, exists := ds.devices[id]; exists {
		return dev, nil
	}

	gp, probe, err := ds.openGamepad(id)
	if err != nil {
		return nil, err
	}

	if probe.steamHandle == 0 &&
		len(probe.pnpAncestors) == 0 &&
		ds.pnpAncestors != nil &&
		strings.HasPrefix(probe.path, `\\?\`) &&
		ds.tracker.isCandidateViiperVIDPID(probe.vendor, probe.product) {
		probe.pnpAncestors = ds.pnpAncestors(probe.path)
	}

	slog.Debug("Opened Gamepad",
		"id", id,
		"name", probe.name,
		"steamHandle", probe.steamHandle,
		"vendor", fmt.Sprintf("0x%04x", probe.vendor),
		"product", fmt.Sprintf("0x%04x", probe.product),
		"version", fmt.Sprintf("0x%04x", probe.productVersion),
		"type", probe.gamepadType.Name(),
		"realType", probe.realType.Name(),
	)

	if reason, ok := ds.matchDirectViiperOutput(probe); ok {
		if reason != "matching_output_slot" && !ds.noSteamMode &&
			probe.steamHandle == 0 &&
			probe.vendor != 0 {
			ds.tracker.recordPendingSteamEcho(id, vidPid{vendor: probe.vendor, product: probe.product})
		}
		gp.Close()
		slog.Info("Ignoring VIIPER virtual gamepad",
			"id", id,
			"name", probe.name,
			"vendor", fmt.Sprintf("0x%04x", probe.vendor),
			"product", fmt.Sprintf("0x%04x", probe.product),
			"reason", reason,
		)
		return nil, nil
	}

	var dev *Device
	if ds.noSteamMode {
		dev = &Device{}
		dev.SetRealGamepad(gp, id, probe.vendor, probe.product)
		dev.SetSteamVirtualGamepad(gp, id)

		if ds.gyroPassthrough {
			enableSensors(gp, id)
		}

		ds.devices[id] = dev
		ds.appendOrderLocked(id)
		return dev, nil
	}

	if probe.steamHandle != 0 {
		dev = ds.findUnpairedRealDeviceLocked(probe, true)
		if dev == nil {
			// Steam may wrap a local Xbox endpoint before the raw HID
			// notification, or hide the raw device entirely. Never create
			// another output from an unmatched copy of a live output.
			if ds.tracker.consumePendingSteamEcho(probe.vendor, probe.product) ||
				ds.tracker.hasPendingOrActiveVIDPID(probe.vendor, probe.product) {
				gp.Close()
				slog.Info("Ignoring Steam virtual gamepad echo for VIIPER output",
					"id", id,
					"name", probe.name,
					"vendor", fmt.Sprintf("0x%04x", probe.vendor),
					"product", fmt.Sprintf("0x%04x", probe.product),
					"steamHandle", probe.steamHandle,
				)
				return nil, nil
			}
			dev = ds.findUnpairedRealDeviceLocked(probe, false)
		}
		if dev == nil {
			// Some controllers have just one Steam/XInput handle.
			dev = &Device{}
			dev.SetRealGamepad(gp, id, probe.vendor, probe.product)
		}
		dev.Lock()
		defer dev.Unlock()

		dev.SetSteamVirtualGamepad(gp, id)
		slog.Info("Found Steam Virtual Gamepad",
			"id", id,
			"name", probe.name,
			"steamhandle", probe.steamHandle,
			"paired with", dev.RealGamepadID(),
			"paired with name", dev.RealGamepad.Name(),
		)
	} else {
		dev = &Device{}
		dev.SetRealGamepad(gp, id, probe.vendor, probe.product)
		slog.Debug("Opened real gamepad", "id", id, "name", probe.name)
		if ds.gyroPassthrough {
			enableSensors(gp, id)
		}
	}
	ds.devices[id] = dev
	ds.appendOrderLocked(id)

	return dev, nil
}

// findUnpairedRealDeviceLocked locates the most recently added unpaired
// RealGamepad. When exactVIDPID is true, only devices with matching non-generic
// VID/PID are considered. When false, compatible fallback matching is used
// without mis-pairing two distinct known VID/PIDs.
// Caller must hold ds.mtx.
func (ds *deviceStore) findUnpairedRealDeviceLocked(probe gamepadProbe, exactVIDPID bool) *Device {
	probeGeneric := isGenericOrUnknownVIDPID(probe.vendor, probe.product)
	if exactVIDPID && probeGeneric {
		return nil
	}
	for _, devID := range slices.Backward(ds.deviceIdxOrder) {
		candidate, exists := ds.devices[devID]
		if !exists || candidate == nil {
			continue
		}
		candidate.Lock()
		unpaired := candidate.RealGamepad != nil && candidate.SteamVirtualGamepad == nil
		candVendor, candProduct := candidate.realVendor, candidate.realProduct
		candidate.Unlock()
		if !unpaired {
			continue
		}
		if exactVIDPID {
			if candVendor != 0 && candVendor == probe.vendor && candProduct == probe.product {
				return candidate
			}
			continue
		}
		if probeGeneric || candVendor == 0 || (candVendor == probe.vendor && candProduct == probe.product) {
			return candidate
		}
	}
	return nil
}

func (ds *deviceStore) CloseGamePad(id sdl.GamepadID) error {
	ds.tracker.clearPendingSteamEchoForRawID(id)

	var detachedViiper *viiperdevice.Device

	ds.mtx.Lock()
	dev, ok := ds.devices[id]
	if !ok {
		ds.removeOrderLocked(id)
		ds.mtx.Unlock()
		return nil
	}

	dev.Lock()
	realMatches := dev.RealGamepad != nil && dev.RealGamepadID() == id
	steamMatches := dev.SteamVirtualGamepad != nil && dev.SteamVirtualGamepadID() == id
	if realMatches && steamMatches {
		slog.Info(
			"Closing gamepad",
			"id", id,
			"name", dev.RealGamepad.Name(),
			"type", "both (real + steam virtual; likely Xbox controller)",
			"steamHandle", dev.SteamVirtualGamepad.GetSteamHandle(),
		)
		dev.RealGamepad.Close()
		dev.SetRealGamepad(nil, 0, 0, 0)
		dev.SetSteamVirtualGamepad(nil, 0)
		detachedViiper = dev.detachViiperDevice()
	} else {
		if realMatches {
			slog.Info(
				"Closing gamepad",
				"id", id,
				"name", dev.RealGamepad.Name(),
				"type", "real",
			)
			dev.RealGamepad.Close()
			dev.SetRealGamepad(nil, 0, 0, 0)
		}
		if steamMatches {
			slog.Info(
				"Closing gamepad",
				"id", id,
				"name", dev.SteamVirtualGamepad.Name(),
				"type", "steam_virtual",
				"steamHandle", dev.SteamVirtualGamepad.GetSteamHandle(),
			)
			dev.SteamVirtualGamepad.Close()
			dev.SetSteamVirtualGamepad(nil, 0)
			detachedViiper = dev.detachViiperDevice()
		}
	}

	delete(ds.devices, id)
	ds.removeOrderLocked(id)
	if dev.RealGamepad == nil && dev.SteamVirtualGamepad == nil {
		slog.Info("Device has no more gamepads, cleaning up...", "id", id)
		if detachedViiper == nil {
			detachedViiper = dev.detachViiperDevice()
		}
	}
	dev.Unlock()
	ds.mtx.Unlock()

	if detachedViiper != nil {
		slog.Debug("Closing VIIPER device", "info", detachedViiper.Info())
		if err := detachedViiper.Close(); err != nil {
			slog.Error("Failed to close VIIPER device", "error", err)
		}
	}
	return nil
}

func (ds *deviceStore) DeviceForID(id sdl.GamepadID) (*Device, bool) {
	ds.mtx.Lock()
	defer ds.mtx.Unlock()

	dev, ok := ds.devices[id]
	return dev, ok
}

func (ds *deviceStore) Devices() []*Device {
	ds.mtx.Lock()
	defer ds.mtx.Unlock()

	devices := make([]*Device, 0, len(ds.devices))
	for _, dev := range ds.devices {
		if dev != nil && !slices.Contains(devices, dev) {
			devices = append(devices, dev)
		}
	}
	return devices
}

func (ds *deviceStore) quit() {
	ds.mtx.Lock()
	devs := make([]*Device, 0, len(ds.devices))
	for id, dev := range ds.devices {
		if dev != nil && !slices.Contains(devs, dev) {
			devs = append(devs, dev)
		}
		delete(ds.devices, id)
	}
	ds.deviceIdxOrder = nil
	ds.mtx.Unlock()

	ds.tracker.reset()

	for _, dev := range devs {
		dev.Lock()
		dev.Close()
		dev.Unlock()
	}
}

func (ds *deviceStore) Empty() bool {
	ds.mtx.Lock()
	defer ds.mtx.Unlock()
	return len(ds.devices) == 0
}

func (ds *deviceStore) appendOrderLocked(id sdl.GamepadID) {
	if slices.Contains(ds.deviceIdxOrder, id) {
		return
	}
	ds.deviceIdxOrder = append(ds.deviceIdxOrder, id)
}

func (ds *deviceStore) removeOrderLocked(id sdl.GamepadID) {
	if idx := slices.Index(ds.deviceIdxOrder, id); idx >= 0 {
		ds.deviceIdxOrder = slices.Delete(ds.deviceIdxOrder, idx, idx+1)
	}
}

func enableSensors(gp *sdl.Gamepad, id sdl.GamepadID) {
	hasGyro := gp.HasSensor(sdl.SensorTypeGyroscope)
	if hasGyro {
		enabled := gp.SetSensorEnabled(sdl.SensorTypeGyroscope, true)
		slog.Debug("Set gamepad gyro sensor enabled", "id", id, "enabled", enabled)
	}

	hasAccel := gp.HasSensor(sdl.SensorTypeAccelerometer)
	if hasAccel {
		enabled := gp.SetSensorEnabled(sdl.SensorTypeAccelerometer, true)
		slog.Debug("Set gamepad accelerometer sensor enabled", "id", id, "enabled", enabled)
	}
}
