//go:build windows

package input

import (
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
)

const (
	crSuccess             = 0
	crBufferSmall         = 0x1a
	devPropTypeString     = 0x00000012
	cmLocateDevNodeNormal = 0
	maxDeviceIDLen        = 200
	maxPnPAncestorDepth   = 8
	maxPropBufferBytes    = 4096
)

type devPropKey struct {
	fmtid windows.GUID
	pid   uint32
}

// DEVPKEY_Device_InstanceId = {78c34fc8-104a-4aca-9ea4-524d52996e57}, 256.
var devpkeyDeviceInstanceID = devPropKey{
	fmtid: windows.GUID{
		Data1: 0x78c34fc8,
		Data2: 0x104a,
		Data3: 0x4aca,
		Data4: [8]byte{0x9e, 0xa4, 0x52, 0x4d, 0x52, 0x99, 0x6e, 0x57},
	},
	pid: 256,
}

var (
	cfgmgr32DLL                   = windows.NewLazySystemDLL("cfgmgr32.dll")
	procCMGetDeviceInterfacePropW = cfgmgr32DLL.NewProc("CM_Get_Device_Interface_PropertyW")
	procCMLocateDevNodeW          = cfgmgr32DLL.NewProc("CM_Locate_DevNodeW")
	procCMGetParent               = cfgmgr32DLL.NewProc("CM_Get_Parent")
	procCMGetDeviceIDW            = cfgmgr32DLL.NewProc("CM_Get_Device_IDW")
)

// queryPnPAncestors returns read-only Windows PnP device instance IDs starting
// at the device interface's devnode and walking up its parent chain.
// It never opens a HID/USB handle and only inspects \\?\ device interface paths.
func queryPnPAncestors(interfacePath string) []string {
	if !strings.HasPrefix(interfacePath, `\\?\`) {
		return nil
	}
	if err := procCMGetDeviceInterfacePropW.Find(); err != nil {
		return nil
	}
	if err := procCMLocateDevNodeW.Find(); err != nil {
		return nil
	}
	if err := procCMGetParent.Find(); err != nil {
		return nil
	}
	if err := procCMGetDeviceIDW.Find(); err != nil {
		return nil
	}

	pathUTF16, err := windows.UTF16PtrFromString(interfacePath)
	if err != nil {
		return nil
	}

	var propType uint32
	var bufBytes uint32
	ret, _, _ := procCMGetDeviceInterfacePropW.Call(
		uintptr(unsafe.Pointer(pathUTF16)),
		uintptr(unsafe.Pointer(&devpkeyDeviceInstanceID)),
		uintptr(unsafe.Pointer(&propType)),
		0,
		uintptr(unsafe.Pointer(&bufBytes)),
		0,
	)
	if (ret != crSuccess && ret != crBufferSmall) || bufBytes < 2 || bufBytes > maxPropBufferBytes {
		return nil
	}

	instanceBuf := make([]uint16, (bufBytes+1)/2)
	ret, _, _ = procCMGetDeviceInterfacePropW.Call(
		uintptr(unsafe.Pointer(pathUTF16)),
		uintptr(unsafe.Pointer(&devpkeyDeviceInstanceID)),
		uintptr(unsafe.Pointer(&propType)),
		uintptr(unsafe.Pointer(&instanceBuf[0])),
		uintptr(unsafe.Pointer(&bufBytes)),
		0,
	)
	if ret != crSuccess || propType != devPropTypeString {
		return nil
	}

	var devInst uint32
	ret, _, _ = procCMLocateDevNodeW.Call(
		uintptr(unsafe.Pointer(&devInst)),
		uintptr(unsafe.Pointer(&instanceBuf[0])),
		cmLocateDevNodeNormal,
	)
	if ret != crSuccess || devInst == 0 {
		return nil
	}

	ancestors := make([]string, 0, 4)
	idBuf := make([]uint16, maxDeviceIDLen+1)
	for range maxPnPAncestorDepth {
		ret, _, _ = procCMGetDeviceIDW.Call(
			uintptr(devInst),
			uintptr(unsafe.Pointer(&idBuf[0])),
			uintptr(len(idBuf)),
			0,
		)
		if ret != crSuccess {
			break
		}
		if idStr := windows.UTF16ToString(idBuf); idStr != "" {
			ancestors = append(ancestors, idStr)
		}

		var parent uint32
		ret, _, _ = procCMGetParent.Call(
			uintptr(unsafe.Pointer(&parent)),
			uintptr(devInst),
			0,
		)
		if ret != crSuccess || parent == 0 || parent == devInst {
			break
		}
		devInst = parent
	}
	return ancestors
}
