//go:build windows

// Optional GPL-3.0-or-later Windows Xbox 360 output bridge for PadRelay.
// Based on SISR and VIIPER (copyright 2025-2026 Peter Repukat / Alia5)
// and PadRelay modifications (copyright 2026 PadRelay contributors).
// Uses the separately installed usbip-win2 driver (Vadym Hrynchyshyn, BSD-2-Clause)
// in read-only discovery mode and never installs or starts system drivers.

package main

import (
	"errors"
	"fmt"
	"syscall"
	"unsafe"

	"golang.org/x/sys/windows"
)

var (
	setupapiDLL                      = windows.NewLazySystemDLL("setupapi.dll")
	procSetupDiGetClassDevsW         = setupapiDLL.NewProc("SetupDiGetClassDevsW")
	procSetupDiEnumDeviceInterfaces  = setupapiDLL.NewProc("SetupDiEnumDeviceInterfaces")
	procSetupDiDestroyDeviceInfoList = setupapiDLL.NewProc("SetupDiDestroyDeviceInfoList")
)

const (
	digcfPresent         = 0x00000002
	digcfDeviceInterface = 0x00000010
)

// usbipWin2DeviceGUID is the VHCI device interface GUID published by an
// already-installed usbip-win2 driver.
var usbipWin2DeviceGUID = windows.GUID{
	Data1: 0xB4030C06,
	Data2: 0xDC5F,
	Data3: 0x4FCC,
	Data4: [8]byte{0x87, 0xEB, 0xE5, 0x51, 0x5A, 0x09, 0x35, 0xC0},
}

type spDeviceInterfaceData struct {
	cbSize             uint32
	interfaceClassGUID windows.GUID
	flags              uint32
	reserved           uintptr
}

// checkUSBIPDriverAvailable performs a read-only SetupAPI probe for an
// existing, active usbip-win2 virtual host controller interface. It never
// installs, modifies, or starts any driver or service.
func checkUSBIPDriverAvailable() error {
	r0, _, e1 := syscall.SyscallN(
		procSetupDiGetClassDevsW.Addr(),
		uintptr(unsafe.Pointer(&usbipWin2DeviceGUID)),
		0,
		0,
		uintptr(digcfPresent|digcfDeviceInterface),
	)
	devInfo := windows.Handle(r0)
	if devInfo == windows.InvalidHandle {
		if e1 != 0 {
			return fmt.Errorf("usbip-win2 driver discovery failed: %w", e1)
		}
		return errors.New("usbip-win2 driver discovery failed")
	}
	defer syscall.SyscallN(procSetupDiDestroyDeviceInfoList.Addr(), uintptr(devInfo))

	var iface spDeviceInterfaceData
	iface.cbSize = uint32(unsafe.Sizeof(iface))
	r1, _, _ := syscall.SyscallN(
		procSetupDiEnumDeviceInterfaces.Addr(),
		uintptr(devInfo),
		0,
		uintptr(unsafe.Pointer(&usbipWin2DeviceGUID)),
		0,
		uintptr(unsafe.Pointer(&iface)),
	)
	if r1 == 0 {
		return errors.New("usbip-win2 driver is not available; install usbip-win2 separately to enable Windows Xbox output")
	}
	return nil
}
