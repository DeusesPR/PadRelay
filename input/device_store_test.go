package input

import (
	"context"
	"fmt"
	"net"
	"sync"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/dualsense"
	"github.com/Alia5/VIIPER/device/dualshock4"
	"github.com/Alia5/VIIPER/device/ns2pro"
	"github.com/Alia5/VIIPER/viiperclient"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

func newTestDeviceStore(noSteam bool, probes map[sdl.GamepadID]gamepadProbe, pnp map[string][]string) *deviceStore {
	ds := &deviceStore{
		devices:        make(map[sdl.GamepadID]*Device),
		deviceIdxOrder: make([]sdl.GamepadID, 0),
		noSteamMode:    noSteam,
		tracker:        NewOutputTracker(),
		openGamepad: func(id sdl.GamepadID) (*sdl.Gamepad, gamepadProbe, error) {
			p, ok := probes[id]
			if !ok {
				return nil, gamepadProbe{}, fmt.Errorf("unknown test gamepad %d", id)
			}
			p.id = id
			return &sdl.Gamepad{}, p, nil
		},
		pnpAncestors: func(path string) []string {
			if pnp == nil {
				return nil
			}
			return pnp[path]
		},
	}
	return ds
}

func newLoopbackViiperDevice(t *testing.T, info viiperclient.Device, onClose func()) (*viiperdevice.Device, func()) {
	t.Helper()
	ln, err := net.Listen("tcp4", "127.0.0.1:0")
	if err != nil {
		t.Fatal(err)
	}
	ctx, cancel := context.WithTimeout(t.Context(), 3*time.Second)
	defer cancel()

	client := viiperclient.New(ln.Addr().String())
	stream, err := client.OpenStream(ctx, info.BusID, info.DevID)
	if err != nil {
		_ = ln.Close()
		t.Fatal(err)
	}
	peer, err := ln.Accept()
	if err != nil {
		_ = stream.Close()
		_ = ln.Close()
		t.Fatal(err)
	}
	infoCopy := info
	vd := viiperdevice.New(stream, &infoCopy, onClose)
	cleanup := func() {
		_ = vd.Close()
		_ = peer.Close()
		_ = ln.Close()
	}
	return vd, cleanup
}

func TestSDLCRC16KnownVectors(t *testing.T) {
	if got := sdlCRC16("123456789"); got != 0xBB3D {
		t.Fatalf("sdlCRC16(123456789) = 0x%04x, want 0xbb3d", got)
	}
	realFull := sdlCRC16("©Microsoft Corporation Controller")
	realWin := sdlCRC16("Controller (XBOX 360 For Windows)")
	if isViiperXboxGUIDCRC16(realFull) || isViiperXboxGUIDCRC16(realWin) {
		t.Fatalf("real Xbox 360 CRC collided with VIIPER CRC (realFull=0x%04x realWin=0x%04x)", realFull, realWin)
	}
	if !isViiperXboxGUIDCRC16(viiperXboxCRCFull) || !isViiperXboxGUIDCRC16(viiperXboxCRCProduct) {
		t.Fatal("VIIPER Xbox 360 CRC did not match itself")
	}
}

func TestDeviceStoreXbox360ViiperSuppressionEarlyAndConcurrent(t *testing.T) {
	const (
		sc1RawID      sdl.GamepadID = 10
		sc1SteamID    sdl.GamepadID = 11
		earlySerialID sdl.GamepadID = 20
		earlySibID    sdl.GamepadID = 21
		earlyCRCID    sdl.GamepadID = 22
		earlyPnPID    sdl.GamepadID = 23
		earlyPnPSibID sdl.GamepadID = 24
		earlyUSBIPID  sdl.GamepadID = 25
		earlyNameID   sdl.GamepadID = 26
		sc2RawID      sdl.GamepadID = 30
		sc2SteamID    sdl.GamepadID = 31
		realXboxID    sdl.GamepadID = 40
	)

	probes := map[sdl.GamepadID]gamepadProbe{
		sc1RawID: {
			name:    "Steam Controller",
			vendor:  0x28DE,
			product: 0x1304,
			serial:  "SC2-0001",
		},
		sc1SteamID: {
			name:        "Steam Controller",
			vendor:      0x28DE,
			product:     0x1304,
			steamHandle: 1001,
			path:        `\\.\pipe\HID#VID_045E&PID_028E&IG_00#1#2#3#0#100`,
		},
		earlySerialID: {
			name:           "Xbox 360 Controller",
			vendor:         0x045E,
			product:        0x028E,
			productVersion: 0x0114,
			serial:         "296013F",
		},
		earlySibID: {
			name:           "Xbox 360 Controller",
			vendor:         0x045E,
			product:        0x028E,
			productVersion: 0x0114,
			serial:         "296013F-1-2",
		},
		earlyCRCID: {
			name:           "Xbox 360 Controller",
			vendor:         0x045E,
			product:        0x028E,
			productVersion: 0x0114,
			guidCRC16:      viiperXboxCRCFull,
		},
		earlyPnPID: {
			name:           "Xbox 360 Controller",
			vendor:         0x045E,
			product:        0x028E,
			productVersion: 0x0114,
			path:           `\\?\HID#VID_045E&PID_028E&IG_00#viiper1#{4d1e55b2-f16f-11cf-88cb-001111000030}`,
		},
		earlyPnPSibID: {
			name:           "Xbox 360 Controller",
			vendor:         0x045E,
			product:        0x028E,
			productVersion: 0x0114,
			path:           `\\?\HID#VID_045E&PID_028E&IG_00#viiper2#{4d1e55b2-f16f-11cf-88cb-001111000030}`,
		},
		earlyUSBIPID: {
			name:           "Xbox 360 Controller",
			vendor:         0x045E,
			product:        0x028E,
			productVersion: 0x0114,
			path:           `\\?\HID#VID_045E&PID_028E&IG_00#usbipcustom#{4d1e55b2-f16f-11cf-88cb-001111000030}`,
		},
		earlyNameID: {
			name:        "VIIPER Controller",
			vendor:      0x045E,
			product:     0x028E,
			steamHandle: 9999,
		},
		sc2RawID: {
			name:    "Steam Controller",
			vendor:  0x28DE,
			product: 0x1304,
			serial:  "SC2-0002",
		},
		sc2SteamID: {
			name:        "Steam Controller",
			vendor:      0x28DE,
			product:     0x1304,
			steamHandle: 1002,
			path:        `\\.\pipe\HID#VID_045E&PID_028E&IG_00#1#2#3#1#100`,
		},
		realXboxID: {
			name:           "Xbox 360 Controller",
			vendor:         0x045E,
			product:        0x028E,
			productVersion: 0x0114,
			guidCRC16:      sdlCRC16("©Microsoft Corporation Controller"),
			path:           `\\?\HID#VID_045E&PID_028E&IG_00#realxbox#{4d1e55b2-f16f-11cf-88cb-001111000030}`,
		},
	}

	pnp := map[string][]string{
		probes[earlyPnPID].path: {
			`HID\VID_045E&PID_028E&IG_00\7&1111&0&0000`,
			`USB\VID_045E&PID_028E\296013F`,
			`USB\ROOT_HUB30\5&1234&0&0`,
			`ROOT\USBIP2_UDE\0000`,
		},
		probes[earlyPnPSibID].path: {
			`HID\VID_045E&PID_028E&IG_00\7&2222&0&0000`,
			`USB\VID_045E&PID_028E\296013F-1-2`,
			`ROOT\USBIP2_UDE\0000`,
		},
		probes[earlyUSBIPID].path: {
			`HID\VID_045E&PID_028E&IG_00\7&3333&0&0000`,
			`USB\VID_045E&PID_028E\CUSTOMEXT`,
			`ROOT\USBIP2_UDE\0000`,
		},
		probes[realXboxID].path: {
			`HID\VID_045E&PID_028E&IG_00\7&9999&0&0000`,
			`USB\VID_045E&PID_028E\0A1B2C3`,
			`USB\ROOT_HUB30\4&abcd&0&0`,
			`PCI\VEN_8086&DEV_A12F&SUBSYS_00000000&REV_31\3&11583659&0&A0`,
		},
	}

	ds := newTestDeviceStore(false, probes, pnp)

	// Open controller 1 and start attaching a virtual Xbox pad.
	dev1Raw, err := ds.OpenGamePad(sc1RawID)
	if err != nil || dev1Raw == nil {
		t.Fatalf("OpenGamePad(sc1Raw) = %v, %v", dev1Raw, err)
	}
	dev1Steam, err := ds.OpenGamePad(sc1SteamID)
	if err != nil || dev1Steam != dev1Raw {
		t.Fatalf("OpenGamePad(sc1Steam) did not pair with dev1: %v, %v", dev1Steam, err)
	}

	endCreate := ds.tracker.trackCreate("xbox360")
	defer endCreate()

	// All early VIIPER Xbox 360 signals must be ignored without consuming any counter.
	for _, id := range []sdl.GamepadID{
		earlySerialID, earlySibID, earlyCRCID, earlyPnPID, earlyPnPSibID, earlyUSBIPID, earlyNameID,
	} {
		dev, err := ds.OpenGamePad(id)
		if err != nil || dev != nil {
			t.Fatalf("VIIPER output id=%d was not ignored: dev=%v err=%v", id, dev, err)
		}
	}

	// Concurrent second Steam Controller and real physical Xbox 360 must all be accepted.
	dev2Raw, err := ds.OpenGamePad(sc2RawID)
	if err != nil || dev2Raw == nil || dev2Raw == dev1Raw {
		t.Fatalf("concurrent physical controller sc2Raw dropped or mispaired: %v, %v", dev2Raw, err)
	}
	dev2Steam, err := ds.OpenGamePad(sc2SteamID)
	if err != nil || dev2Steam != dev2Raw {
		t.Fatalf("concurrent sc2Steam did not pair with dev2: %v, %v", dev2Steam, err)
	}
	devRealXbox, err := ds.OpenGamePad(realXboxID)
	if err != nil || devRealXbox == nil {
		t.Fatalf("real physical Xbox 360 controller was falsely suppressed: %v, %v", devRealXbox, err)
	}

	if got := len(ds.Devices()); got != 3 {
		t.Fatalf("len(Devices()) = %d, want 3", got)
	}
	if len(ds.deviceIdxOrder) != 5 {
		t.Fatalf("ignored VIIPER IDs polluted deviceIdxOrder: %v", ds.deviceIdxOrder)
	}
}

func TestDeviceStoreNonXboxViiperOutputsAndSteamEchoes(t *testing.T) {
	const (
		viiperDS4Raw    sdl.GamepadID = 100
		viiperDS4Steam  sdl.GamepadID = 101
		viiperDS5Raw    sdl.GamepadID = 110
		realDS5Raw      sdl.GamepadID = 111
		realDS5Steam    sdl.GamepadID = 112
		viiperDS5Steam  sdl.GamepadID = 113
		viiperEdgeRaw   sdl.GamepadID = 120
		viiperEdgeSteam sdl.GamepadID = 121
		viiperNS2Raw    sdl.GamepadID = 130
		viiperNS2Steam  sdl.GamepadID = 131
	)

	probes := map[sdl.GamepadID]gamepadProbe{
		viiperDS4Raw: {
			name:    "PS4 Controller",
			vendor:  dualshock4.DefaultVID,
			product: dualshock4.DefaultPID,
			serial:  "02-0b-f6-19-a5-00",
		},
		viiperDS4Steam: {
			name:        "PS4 Controller",
			vendor:      dualshock4.DefaultVID,
			product:     dualshock4.DefaultPID,
			steamHandle: 2001,
			path:        `\\.\pipe\HID#VID_045E&PID_028E&IG_00#1#2#3#0#200`,
		},
		viiperDS5Raw: {
			name:    "PS5 Controller",
			vendor:  dualsense.DefaultVID,
			product: dualsense.DefaultPIDDS,
			serial:  "a5-fa-9c-cf-92-01",
		},
		realDS5Raw: {
			name:    "PS5 Controller",
			vendor:  dualsense.DefaultVID,
			product: dualsense.DefaultPIDDS,
			serial:  "dc-0c-2d-11-22-33",
		},
		realDS5Steam: {
			name:        "PS5 Controller",
			vendor:      dualsense.DefaultVID,
			product:     dualsense.DefaultPIDDS,
			steamHandle: 2002,
			path:        `\\.\pipe\HID#VID_045E&PID_028E&IG_00#1#2#3#1#200`,
		},
		viiperDS5Steam: {
			name:        "PS5 Controller",
			vendor:      dualsense.DefaultVID,
			product:     dualsense.DefaultPIDDS,
			steamHandle: 2003,
			path:        `\\.\pipe\HID#VID_045E&PID_028E&IG_00#1#2#3#2#200`,
		},
		viiperEdgeRaw: {
			name:    "DualSense Edge Wireless Controller",
			vendor:  dualsense.DefaultVID,
			product: dualsense.DefaultPIDDSEdge,
			serial:  "a5-fe-9c-cf-92-00",
		},
		viiperEdgeSteam: {
			name:        "DualSense Edge Wireless Controller",
			vendor:      dualsense.DefaultVID,
			product:     dualsense.DefaultPIDDSEdge,
			steamHandle: 2004,
		},
		viiperNS2Raw: {
			name:    "Nintendo Switch Pro Controller",
			vendor:  ns2pro.DefaultVID,
			product: ns2pro.DefaultPID,
			serial:  "VIIPER-NS2PRO-00",
		},
		viiperNS2Steam: {
			name:        "Nintendo Switch Pro Controller",
			vendor:      ns2pro.DefaultVID,
			product:     ns2pro.DefaultPID,
			steamHandle: 2005,
		},
	}

	ds := newTestDeviceStore(false, probes, nil)

	// DS4 raw + Steam echo suppressed.
	if dev, err := ds.OpenGamePad(viiperDS4Raw); err != nil || dev != nil {
		t.Fatalf("viiper DS4 raw not ignored: %v, %v", dev, err)
	}
	if dev, err := ds.OpenGamePad(viiperDS4Steam); err != nil || dev != nil {
		t.Fatalf("viiper DS4 Steam echo not ignored: %v, %v", dev, err)
	}

	// DualSense: VIIPER raw ignored, then REAL DualSense raw + Steam arrive concurrently with VIIPER Steam echo!
	if dev, err := ds.OpenGamePad(viiperDS5Raw); err != nil || dev != nil {
		t.Fatalf("viiper DS5 raw not ignored: %v, %v", dev, err)
	}
	realDev, err := ds.OpenGamePad(realDS5Raw)
	if err != nil || realDev == nil {
		t.Fatalf("real DS5 raw falsely dropped: %v, %v", realDev, err)
	}
	paired, err := ds.OpenGamePad(realDS5Steam)
	if err != nil || paired != realDev {
		t.Fatalf("real DS5 Steam virtual gamepad did not pair with real DS5: %v, %v", paired, err)
	}
	// Now no unpaired real DS5 remains; VIIPER DS5 Steam echo is suppressed.
	if dev, err := ds.OpenGamePad(viiperDS5Steam); err != nil || dev != nil {
		t.Fatalf("viiper DS5 Steam echo not ignored: %v, %v", dev, err)
	}

	// DualSense Edge raw + Steam echo suppressed.
	if dev, err := ds.OpenGamePad(viiperEdgeRaw); err != nil || dev != nil {
		t.Fatalf("viiper Edge raw not ignored: %v, %v", dev, err)
	}
	if dev, err := ds.OpenGamePad(viiperEdgeSteam); err != nil || dev != nil {
		t.Fatalf("viiper Edge Steam echo not ignored: %v, %v", dev, err)
	}

	// NS2Pro raw ignored, then unplugged BEFORE Steam echo arrives -> echo entry must be cleared!
	if dev, err := ds.OpenGamePad(viiperNS2Raw); err != nil || dev != nil {
		t.Fatalf("viiper NS2Pro raw not ignored: %v, %v", dev, err)
	}
	if err := ds.CloseGamePad(viiperNS2Raw); err != nil {
		t.Fatalf("CloseGamePad(viiperNS2Raw) = %v", err)
	}
	if ds.tracker.consumePendingSteamEcho(ns2pro.DefaultVID, ns2pro.DefaultPID) {
		t.Fatal("stale pending Steam echo survived CloseGamePad of ignored raw VIIPER device")
	}

	if got := len(ds.Devices()); got != 1 {
		t.Fatalf("len(Devices()) = %d, want 1 (only the real DualSense)", got)
	}
}

func TestDeviceStoreNoSteamModePreservesRealAndSuppressesViiper(t *testing.T) {
	const (
		realDS5A    sdl.GamepadID = 1
		viiperDS5   sdl.GamepadID = 2
		realDS5B    sdl.GamepadID = 3
		viiperXbox  sdl.GamepadID = 4
		realXbox360 sdl.GamepadID = 5
	)

	probes := map[sdl.GamepadID]gamepadProbe{
		realDS5A: {
			name:    "PS5 Controller",
			vendor:  dualsense.DefaultVID,
			product: dualsense.DefaultPIDDS,
			serial:  "dc-0c-2d-aa-bb-01",
		},
		viiperDS5: {
			name:    "PS5 Controller",
			vendor:  dualsense.DefaultVID,
			product: dualsense.DefaultPIDDS,
			serial:  "a5-fa-9c-cf-92-00",
		},
		realDS5B: {
			name:    "PS5 Controller",
			vendor:  dualsense.DefaultVID,
			product: dualsense.DefaultPIDDS,
			serial:  "dc-0c-2d-aa-bb-02",
		},
		viiperXbox: {
			name:           "Xbox 360 Controller",
			vendor:         0x045E,
			product:        0x028E,
			productVersion: 0x0114,
			guidCRC16:      viiperXboxCRCFull,
		},
		realXbox360: {
			name:           "Xbox 360 Controller",
			vendor:         0x045E,
			product:        0x028E,
			productVersion: 0x0114,
			guidCRC16:      sdlCRC16("©Microsoft Corporation Controller"),
		},
	}

	ds := newTestDeviceStore(true, probes, nil)

	devA, err := ds.OpenGamePad(realDS5A)
	if err != nil || devA == nil || devA.SteamVirtualGamepad == nil {
		t.Fatalf("noSteam realDS5A = %v, %v", devA, err)
	}
	if dev, err := ds.OpenGamePad(viiperDS5); err != nil || dev != nil {
		t.Fatalf("noSteam viiperDS5 should be ignored: %v, %v", dev, err)
	}
	// Previously ignoreNext=2 in no-Steam mode dropped realDS5B right after a non-xbox VIIPER output!
	devB, err := ds.OpenGamePad(realDS5B)
	if err != nil || devB == nil {
		t.Fatalf("noSteam realDS5B was dropped after VIIPER DS5: %v, %v", devB, err)
	}
	if dev, err := ds.OpenGamePad(viiperXbox); err != nil || dev != nil {
		t.Fatalf("noSteam viiperXbox should be ignored: %v, %v", dev, err)
	}
	devXbox, err := ds.OpenGamePad(realXbox360)
	if err != nil || devXbox == nil {
		t.Fatalf("noSteam realXbox360 was dropped: %v, %v", devXbox, err)
	}
	if got := len(ds.Devices()); got != 3 {
		t.Fatalf("len(Devices()) = %d, want 3", got)
	}
}

func TestDeviceStoreDoesNotRelayItsOwnUnidentifiedOutput(t *testing.T) {
	const (
		genericSteamXbox sdl.GamepadID = 50
		xinputFallback   sdl.GamepadID = 51
	)

	probes := map[sdl.GamepadID]gamepadProbe{
		genericSteamXbox: {
			name:        "Xbox 360 Controller",
			vendor:      0x045E,
			product:     0x028E,
			steamHandle: 5001,
			path:        `\\.\pipe\HID#VID_045E&PID_028E&IG_00#1#2#3#0#500`,
		},
		xinputFallback: {
			name:           "Xbox 360 Controller",
			vendor:         0x045E,
			product:        0x028E,
			productVersion: 0x0114,
			path:           "XInput#0",
			guidCRC16:      sdlCRC16("XInput Controller #1"),
		},
	}

	for _, noSteam := range []bool{true, false} {
		ds := newTestDeviceStore(noSteam, probes, nil)
		check := func(want bool) {
			t.Helper()
			for _, id := range []sdl.GamepadID{genericSteamXbox, xinputFallback} {
				dev, err := ds.OpenGamePad(id)
				if err != nil || (dev != nil) != want {
					t.Fatalf("unidentified slot %d (noSteam=%v): got %v, %v, want accepted=%v", id, noSteam, dev, err, want)
				}
				if err := ds.CloseGamePad(id); err != nil {
					t.Fatal(err)
				}
			}
		}
		check(true)
		endCreate := ds.tracker.trackCreate("xbox360")
		check(false)
		unregister := ds.tracker.registerDevice(viiperclient.Device{BusID: 1, DevID: "1", Vid: "0x045e", Pid: "0x028e", Type: "xbox360"})
		endCreate()
		check(false)
		unregister()
		check(true)
	}
}

func TestPendingOutputDoesNotHideASecondPhysicalPad(t *testing.T) {
	probes := map[sdl.GamepadID]gamepadProbe{
		1: {name: "Xbox 360 Controller", vendor: 0x045e, product: 0x028e, serial: "296013F"},
		2: {name: "Xbox 360 Controller", vendor: 0x045e, product: 0x028e, steamHandle: 4001},
		3: {name: "Steam Controller", vendor: 0x28de, product: 0x1304},
		4: {name: "Steam Controller", vendor: 0x28de, product: 0x1304, steamHandle: 4002},
	}
	ds := newTestDeviceStore(false, probes, nil)
	for _, id := range []sdl.GamepadID{1, 2} {
		if dev, err := ds.OpenGamePad(id); err != nil || dev != nil {
			t.Fatalf("loopback %d accepted: %v, %v", id, dev, err)
		}
	}
	real, err := ds.OpenGamePad(3)
	if err != nil || real == nil {
		t.Fatal("real Steam Controller was dropped", err)
	}
	if dev, err := ds.OpenGamePad(4); err != nil || dev != real {
		t.Fatal("second controller failed to pair", dev, err)
	}
}

func TestDeviceStoreMultiControllerOutOfOrderPairing(t *testing.T) {
	const (
		ds5Raw    sdl.GamepadID = 1
		scRaw     sdl.GamepadID = 2
		xboxSteam sdl.GamepadID = 3
		ds5Steam  sdl.GamepadID = 4
		scSteam   sdl.GamepadID = 5
	)

	probes := map[sdl.GamepadID]gamepadProbe{
		ds5Raw:    {name: "PS5 Controller", vendor: 0x054C, product: 0x0CE6, serial: "dc-0c-2d-00-00-01"},
		scRaw:     {name: "Steam Controller", vendor: 0x28DE, product: 0x1304, serial: "SC2-1"},
		xboxSteam: {name: "Xbox Series X Controller", vendor: 0x045E, product: 0x0B12, steamHandle: 3001},
		ds5Steam:  {name: "PS5 Controller", vendor: 0x054C, product: 0x0CE6, steamHandle: 3002},
		scSteam:   {name: "Steam Controller", vendor: 0x28DE, product: 0x1304, steamHandle: 3003},
	}

	ds := newTestDeviceStore(false, probes, nil)

	devDS5, err := ds.OpenGamePad(ds5Raw)
	if err != nil || devDS5 == nil {
		t.Fatal(err)
	}
	devSC, err := ds.OpenGamePad(scRaw)
	if err != nil || devSC == nil {
		t.Fatal(err)
	}
	// Xbox Series Steam virtual arrives while DS5 and SC raw gamepads are unpaired.
	devXbox, err := ds.OpenGamePad(xboxSteam)
	if err != nil || devXbox == nil || devXbox == devDS5 || devXbox == devSC {
		t.Fatalf("Xbox Series Steam virtual mis-paired onto another controller: %v", devXbox)
	}
	// DS5 Steam virtual arrives next (older than SC raw in deviceIdxOrder) -> must pair with DS5!
	pairedDS5, err := ds.OpenGamePad(ds5Steam)
	if err != nil || pairedDS5 != devDS5 {
		t.Fatalf("DS5 Steam virtual paired with wrong device: got %p want %p (err=%v)", pairedDS5, devDS5, err)
	}
	pairedSC, err := ds.OpenGamePad(scSteam)
	if err != nil || pairedSC != devSC {
		t.Fatalf("SC Steam virtual paired with wrong device: got %p want %p (err=%v)", pairedSC, devSC, err)
	}
}

func TestDeviceStoreCloseGamePadCancelsCreateAndClosesViiperOutsideLocks(t *testing.T) {
	const (
		rawID   sdl.GamepadID = 70
		steamID sdl.GamepadID = 71
	)
	probes := map[sdl.GamepadID]gamepadProbe{
		rawID:   {name: "Steam Controller", vendor: 0x28DE, product: 0x1304, serial: "SC2-70"},
		steamID: {name: "Steam Controller", vendor: 0x28DE, product: 0x1304, steamHandle: 7001},
	}
	ds := newTestDeviceStore(false, probes, nil)

	dev, err := ds.OpenGamePad(rawID)
	if err != nil || dev == nil {
		t.Fatal(err)
	}
	if paired, err := ds.OpenGamePad(steamID); err != nil || paired != dev {
		t.Fatalf("pair failed: %v, %v", paired, err)
	}

	// Prove vd.Close() runs outside ds.mtx and dev.mtx by re-entering DeviceForID and dev.Lock in onClose.
	closeCallbackRan := make(chan struct{}, 1)
	vd, cleanup := newLoopbackViiperDevice(t, viiperclient.Device{BusID: 1, DevID: "7", Type: "xbox360"}, func() {
		_, _ = ds.DeviceForID(rawID)
		dev.Lock()
		dev.Unlock()
		closeCallbackRan <- struct{}{}
	})
	defer cleanup()

	createCtx, cancel := context.WithCancel(t.Context())
	defer cancel()

	dev.Lock()
	token, ok := dev.BeginViiperCreate(steamID)
	if !ok {
		dev.Unlock()
		t.Fatal("BeginViiperCreate failed")
	}
	dev.SetViiperCreateCancel(token, cancel)
	dev.ViiperDevice = vd
	dev.Unlock()

	if err := ds.CloseGamePad(steamID); err != nil {
		t.Fatalf("CloseGamePad(steamID) = %v", err)
	}

	select {
	case <-createCtx.Done():
	default:
		t.Fatal("CloseGamePad did not cancel pending create context")
	}
	select {
	case <-closeCallbackRan:
	case <-time.After(2 * time.Second):
		t.Fatal("CloseGamePad did not close detached VIIPER device outside locks")
	}
	if !vd.IsClosed() {
		t.Fatal("VIIPER device was not closed")
	}

	// Exercise concurrent DeviceForID with quit() under -race.
	var wg sync.WaitGroup
	wg.Go(func() {
		for range 50 {
			_, _ = ds.DeviceForID(rawID)
		}
	})
	ds.quit()
	wg.Wait()
	if !ds.Empty() {
		t.Fatal("DeviceStore not empty after quit")
	}
}
