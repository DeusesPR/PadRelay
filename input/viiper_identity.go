package input

import (
	"fmt"
	"slices"
	"strconv"
	"strings"
	"sync"

	"github.com/Alia5/VIIPER/device/dualsense"
	"github.com/Alia5/VIIPER/device/dualshock4"
	"github.com/Alia5/VIIPER/device/ns2pro"
	"github.com/Alia5/VIIPER/device/xbox360"
	"github.com/Alia5/VIIPER/viiperclient"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

const (
	steamVirtualVendor  uint16 = 0x28DE
	steamVirtualProduct uint16 = 0x11FF
)

var (
	viiperXboxDesc        = xbox360.MakeDescriptor()
	viiperXboxVID         = viiperXboxDesc.Device.IDVendor
	viiperXboxPID         = viiperXboxDesc.Device.IDProduct
	viiperXboxVersion     = viiperXboxDesc.Device.BcdDevice
	viiperXboxBaseSerial  = strings.ToUpper(viiperXboxDesc.Strings[viiperXboxDesc.Device.ISerialNumber])
	viiperXboxProduct     = viiperXboxDesc.Strings[viiperXboxDesc.Device.IProduct]
	viiperXboxMfgProduct  = viiperXboxDesc.Strings[viiperXboxDesc.Device.IManufacturer] + " " + viiperXboxProduct
	viiperXboxCRCFull     = sdlCRC16(viiperXboxMfgProduct)
	viiperXboxCRCProduct  = sdlCRC16(viiperXboxProduct)
	viiperDS4SerialPrefix = normalizeHex(dualshock4.DefaultSerialString)[:14]    // "1111020bf619a5"
	viiperDS4SDLPrefix    = normalizeHex(dualshock4.DefaultSerialString)[4:14]   // "020bf619a5"
	viiperDSMACPrefix     = normalizeHex(dualsense.DefaultMACAddressDS)[:10]     // "a5fa9ccf92"
	viiperDSEdgeMACPrefix = normalizeHex(dualsense.DefaultMACAddressDSEdge)[:10] // "a5fe9ccf92"
	viiperNS2SerialPrefix = strings.ToUpper(strings.TrimSuffix(ns2pro.DefaultSerial, ns2pro.DefaultSerialEnding))
)

type vidPid struct {
	vendor  uint16
	product uint16
}

type trackedViiperDevice struct {
	deviceType string
	vendor     uint16
	product    uint16
	serials    []string
}

// OutputTracker lets the Steam Input device store recognize PadRelay's
// own outputs throughout attach, use and removal. Tracker methods never
// take bridge or controller locks.
type OutputTracker struct {
	mtx                sync.Mutex
	nextID             uint64
	pendingByType      map[string]int
	active             map[uint64]trackedViiperDevice
	pendingSteamEchoes map[sdl.GamepadID]vidPid
}

func NewOutputTracker() *OutputTracker {
	return &OutputTracker{
		pendingByType:      make(map[string]int),
		active:             make(map[uint64]trackedViiperDevice),
		pendingSteamEchoes: make(map[sdl.GamepadID]vidPid),
	}
}

func (t *OutputTracker) trackCreate(deviceType string) func() {
	if t == nil {
		return func() {}
	}
	norm := normalizeDeviceType(deviceType)
	t.mtx.Lock()
	t.pendingByType[norm]++
	t.mtx.Unlock()

	var once sync.Once
	return func() {
		once.Do(func() {
			t.mtx.Lock()
			if t.pendingByType[norm] <= 1 {
				delete(t.pendingByType, norm)
			} else {
				t.pendingByType[norm]--
			}
			t.mtx.Unlock()
		})
	}
}

func (t *OutputTracker) registerDevice(info viiperclient.Device) func() {
	if t == nil {
		return func() {}
	}
	rec := trackedDeviceFromInfo(info)
	t.mtx.Lock()
	t.nextID++
	id := t.nextID
	t.active[id] = rec
	t.mtx.Unlock()

	var once sync.Once
	return func() {
		once.Do(func() {
			t.mtx.Lock()
			delete(t.active, id)
			t.mtx.Unlock()
		})
	}
}

func (t *OutputTracker) reset() {
	t.mtx.Lock()
	clear(t.pendingByType)
	clear(t.active)
	clear(t.pendingSteamEchoes)
	t.mtx.Unlock()
}

func (t *OutputTracker) recordPendingSteamEcho(rawID sdl.GamepadID, vp vidPid) {
	if rawID == 0 || vp.vendor == 0 {
		return
	}
	t.mtx.Lock()
	t.pendingSteamEchoes[rawID] = vp
	t.mtx.Unlock()
}

func (t *OutputTracker) clearPendingSteamEchoForRawID(rawID sdl.GamepadID) {
	if rawID == 0 {
		return
	}
	t.mtx.Lock()
	delete(t.pendingSteamEchoes, rawID)
	t.mtx.Unlock()
}

func (t *OutputTracker) consumePendingSteamEcho(vendor, product uint16) bool {
	if vendor == 0 {
		return false
	}
	want := vidPid{vendor: vendor, product: product}
	t.mtx.Lock()
	defer t.mtx.Unlock()
	for rawID, vp := range t.pendingSteamEchoes {
		if vp == want {
			delete(t.pendingSteamEchoes, rawID)
			return true
		}
	}
	return false
}

func (t *OutputTracker) isCandidateViiperVIDPID(vendor, product uint16) bool {
	if isKnownViiperVIDPID(vendor, product) {
		return true
	}
	t.mtx.Lock()
	defer t.mtx.Unlock()
	for _, rec := range t.active {
		if rec.vendor == vendor && rec.product == product {
			return true
		}
	}
	return false
}

func (t *OutputTracker) hasPendingOrActiveVIDPID(vendor, product uint16) bool {
	if vendor == 0 {
		return false
	}
	t.mtx.Lock()
	defer t.mtx.Unlock()
	for _, rec := range t.active {
		if rec.vendor == vendor && rec.product == product {
			return true
		}
	}
	for devType, count := range t.pendingByType {
		if count <= 0 {
			continue
		}
		if v, p, ok := defaultVIDPIDForType(devType); ok && v == vendor && p == product {
			return true
		}
	}
	return false
}

func (t *OutputTracker) matchTrackedSerial(vendor, product uint16, serials ...string) bool {
	if len(serials) == 0 {
		return false
	}
	t.mtx.Lock()
	defer t.mtx.Unlock()
	for _, rec := range t.active {
		if rec.vendor != 0 && vendor != 0 && (rec.vendor != vendor || rec.product != product) {
			continue
		}
		for _, candidate := range serials {
			if candidate == "" {
				continue
			}
			normCand := normalizeSerialToken(candidate)
			hexCand := normalizeHex(candidate)
			for _, known := range rec.serials {
				if normCand != "" && normCand == known {
					return true
				}
				if hexCand != "" && hexCand == known {
					return true
				}
			}
		}
	}
	return false
}

func (ds *deviceStore) matchDirectViiperOutput(probe gamepadProbe) (string, bool) {
	if strings.Contains(strings.ToUpper(probe.name), "VIIPER") {
		return "viiper_name", true
	}
	// XInput-only devices lack a serial and a hardware path. Refeeding
	// a matching synthetic slot would recursively create more outputs.
	if (strings.HasPrefix(probe.path, "XInput#") || (ds.noSteamMode && probe.steamHandle != 0)) &&
		ds.tracker.hasPendingOrActiveVIDPID(probe.vendor, probe.product) {
		return "matching_output_slot", true
	}
	if probe.steamHandle != 0 {
		return "", false
	}

	pnpUSBSerials := extractUSBSerialsFromAncestors(probe.pnpAncestors, probe.vendor, probe.product)

	if ds.tracker.matchTrackedSerial(probe.vendor, probe.product, append([]string{probe.serial}, pnpUSBSerials...)...) {
		return "tracked_serial", true
	}

	switch {
	case isXbox360VIDPID(probe.vendor, probe.product):
		if isViiperXboxSerial(probe.serial) {
			return "xbox360_serial", true
		}
		if probe.productVersion == viiperXboxVersion && isViiperXboxGUIDCRC16(probe.guidCRC16) {
			return "xbox360_guid_crc", true
		}
		for _, s := range pnpUSBSerials {
			if isViiperXboxSerial(s) {
				return "xbox360_pnp_serial", true
			}
		}
	case probe.vendor == dualshock4.DefaultVID && probe.product == dualshock4.DefaultPID:
		if isViiperDS4Serial(probe.serial) {
			return "ds4_serial", true
		}
	case probe.vendor == dualsense.DefaultVID && probe.product == dualsense.DefaultPIDDS:
		if isViiperDualSenseSerial(probe.serial, false) {
			return "dualsense_serial", true
		}
	case probe.vendor == dualsense.DefaultVID && probe.product == dualsense.DefaultPIDDSEdge:
		if isViiperDualSenseSerial(probe.serial, true) {
			return "dualsenseedge_serial", true
		}
	case probe.vendor == ns2pro.DefaultVID && probe.product == ns2pro.DefaultPID:
		if isViiperNS2ProSerial(probe.serial) {
			return "ns2pro_serial", true
		}
	}

	if hasUSBIPAncestor(probe.pnpAncestors) && ds.tracker.hasPendingOrActiveVIDPID(probe.vendor, probe.product) {
		return "usbip_pnp_tracked", true
	}

	return "", false
}

func normalizeDeviceType(deviceType string) string {
	t := strings.ToLower(strings.TrimSpace(deviceType))
	if t == "" {
		return defaultDeviceType
	}
	return t
}

func defaultVIDPIDForType(deviceType string) (uint16, uint16, bool) {
	switch normalizeDeviceType(deviceType) {
	case string(viiperdevice.DeviceTypeXbox360):
		return viiperXboxVID, viiperXboxPID, true
	case string(viiperdevice.DeviceTypeDualShock4):
		return dualshock4.DefaultVID, dualshock4.DefaultPID, true
	case string(viiperdevice.DeviceTypeDualSense):
		return dualsense.DefaultVID, dualsense.DefaultPIDDS, true
	case string(viiperdevice.DeviceTypeDualSenseEdge):
		return dualsense.DefaultVID, dualsense.DefaultPIDDSEdge, true
	case string(viiperdevice.DeviceTypeNS2Pro):
		return ns2pro.DefaultVID, ns2pro.DefaultPID, true
	default:
		return 0, 0, false
	}
}

func isKnownViiperVIDPID(vendor, product uint16) bool {
	return isXbox360VIDPID(vendor, product) ||
		(vendor == dualshock4.DefaultVID && product == dualshock4.DefaultPID) ||
		(vendor == dualsense.DefaultVID && (product == dualsense.DefaultPIDDS || product == dualsense.DefaultPIDDSEdge)) ||
		(vendor == ns2pro.DefaultVID && product == ns2pro.DefaultPID)
}

func isXbox360VIDPID(vendor, product uint16) bool {
	return vendor == viiperXboxVID && product == viiperXboxPID
}

func isGenericOrUnknownVIDPID(vendor, product uint16) bool {
	return vendor == 0 || (vendor == steamVirtualVendor && product == steamVirtualProduct)
}

func trackedDeviceFromInfo(info viiperclient.Device) trackedViiperDevice {
	devType := normalizeDeviceType(info.Type)
	vendor, _ := parseHexOrUint16(info.Vid)
	product, _ := parseHexOrUint16(info.Pid)
	if vendor == 0 || product == 0 {
		if dv, dp, ok := defaultVIDPIDForType(devType); ok {
			if vendor == 0 {
				vendor = dv
			}
			if product == 0 {
				product = dp
			}
		}
	}

	var serials []string
	addSerial := func(s string) {
		if n := normalizeSerialToken(s); n != "" && !slices.Contains(serials, n) {
			serials = append(serials, n)
		}
		if h := normalizeHex(s); h != "" && !slices.Contains(serials, h) {
			serials = append(serials, h)
		}
	}

	if devType == string(viiperdevice.DeviceTypeXbox360) {
		addSerial(viiperXboxBaseSerial)
		if info.BusID != 0 && info.DevID != "" && (info.BusID != 1 || info.DevID != "1") {
			addSerial(fmt.Sprintf("%s-%d-%s", viiperXboxBaseSerial, info.BusID, info.DevID))
		}
	}
	if info.DeviceSpecific != nil {
		if raw, ok := info.DeviceSpecific["serial_number"].(string); ok && raw != "" {
			addSerial(raw)
			if devType == string(viiperdevice.DeviceTypeDualShock4) {
				if hexStr := normalizeHex(raw); len(hexStr) == 16 {
					// SDL formats DS4 wired serial from bytes [2..7] (last 12 hex digits).
					addSerial(hexStr[4:])
				}
			}
		}
		if mac, ok := info.DeviceSpecific["mac_address"].(string); ok && mac != "" {
			addSerial(mac)
		}
	}

	return trackedViiperDevice{
		deviceType: devType,
		vendor:     vendor,
		product:    product,
		serials:    serials,
	}
}

func parseHexOrUint16(s string) (uint16, bool) {
	s = strings.TrimSpace(s)
	if s == "" {
		return 0, false
	}
	v, err := strconv.ParseUint(s, 0, 16)
	if err != nil {
		return 0, false
	}
	return uint16(v), true
}

func normalizeSerialToken(s string) string {
	return strings.ToLower(strings.TrimSpace(s))
}

func normalizeHex(s string) string {
	var b strings.Builder
	b.Grow(len(s))
	for i := 0; i < len(s); i++ {
		c := s[i]
		switch {
		case c >= '0' && c <= '9':
			b.WriteByte(c)
		case c >= 'a' && c <= 'f':
			b.WriteByte(c)
		case c >= 'A' && c <= 'F':
			b.WriteByte(c + ('a' - 'A'))
		case c == ':' || c == '-' || c == ' ':
			continue
		default:
			return ""
		}
	}
	return b.String()
}

func isViiperXboxSerial(s string) bool {
	up := strings.ToUpper(strings.TrimSpace(s))
	if up == "" {
		return false
	}
	return up == viiperXboxBaseSerial || strings.HasPrefix(up, viiperXboxBaseSerial+"-")
}

func isViiperXboxGUIDCRC16(crc uint16) bool {
	return crc != 0 && (crc == viiperXboxCRCFull || crc == viiperXboxCRCProduct)
}

func isViiperDS4Serial(s string) bool {
	h := normalizeHex(s)
	return (len(h) == 12 && strings.HasPrefix(h, viiperDS4SDLPrefix)) ||
		(len(h) == 16 && strings.HasPrefix(h, viiperDS4SerialPrefix))
}

func isViiperDualSenseSerial(s string, edge bool) bool {
	h := normalizeHex(s)
	if len(h) != 12 {
		return false
	}
	if edge {
		return strings.HasPrefix(h, viiperDSEdgeMACPrefix)
	}
	return strings.HasPrefix(h, viiperDSMACPrefix)
}

func isViiperNS2ProSerial(s string) bool {
	up := strings.ToUpper(strings.TrimSpace(s))
	return up != "" && strings.HasPrefix(up, viiperNS2SerialPrefix)
}

func extractUSBSerialsFromAncestors(ancestors []string, vendor, product uint16) []string {
	if len(ancestors) == 0 || vendor == 0 {
		return nil
	}
	wantVidPid := fmt.Sprintf("VID_%04X&PID_%04X", vendor, product)
	var out []string
	for _, anc := range ancestors {
		parts := strings.Split(anc, `\`)
		if len(parts) != 3 {
			continue
		}
		if !strings.EqualFold(parts[0], "USB") {
			continue
		}
		if !strings.Contains(strings.ToUpper(parts[1]), wantVidPid) {
			continue
		}
		serial := strings.TrimSpace(parts[2])
		if serial == "" || strings.Contains(serial, "&") {
			continue
		}
		out = append(out, serial)
	}
	return out
}

func hasUSBIPAncestor(ancestors []string) bool {
	for _, anc := range ancestors {
		if strings.Contains(strings.ToUpper(anc), "USBIP") {
			return true
		}
	}
	return false
}

// sdlCRC16 matches SDL3's SDL_crc16 implementation (CRC-16/ARC, poly 0xA001).
func sdlCRC16(s string) uint16 {
	var crc uint16
	for i := 0; i < len(s); i++ {
		r := uint8(crc) ^ s[i]
		var c uint16
		for range 8 {
			if (c^uint16(r))&1 != 0 {
				c = (c >> 1) ^ 0xA001
			} else {
				c >>= 1
			}
			r >>= 1
		}
		crc = c ^ (crc >> 8)
	}
	return crc
}
