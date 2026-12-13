package windows

import (
	"fmt"

	sys "golang.org/x/sys/windows"
)

var (
	iconUser32           = sys.NewLazySystemDLL("user32.dll")
	loadIconImage        = iconUser32.NewProc("LoadImageW")
	iconMetrics          = iconUser32.NewProc("GetSystemMetrics")
	iconDPI              = iconUser32.NewProc("GetDpiForWindow")
	metricsForDPI        = iconUser32.NewProc("GetSystemMetricsForDpi")
	setWindowIconMessage = iconUser32.NewProc("SendMessageW")
)

// SetApplicationWindowIcon uses the PadRelay icon embedded in the executable.
func SetApplicationWindowIcon(hwnd uintptr) error {
	const (
		appIconID = 1 // cmd/padrelay/padrelay.rc
		imageIcon = 1
		shared    = 0x8000
		wmSetIcon = 0x0080
	)
	var module sys.Handle
	if err := sys.GetModuleHandleEx(sys.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &module); err != nil {
		return err
	}
	var dpi uintptr
	if iconDPI.Find() == nil && metricsForDPI.Find() == nil {
		dpi, _, _ = iconDPI.Call(hwnd)
	}
	metric := func(id uintptr) uintptr {
		if dpi != 0 {
			v, _, _ := metricsForDPI.Call(id, dpi)
			return v
		}
		v, _, _ := iconMetrics.Call(id)
		return v
	}
	for _, size := range []struct{ icon, cx, cy uintptr }{
		{0, 49, 50}, // ICON_SMALL, SM_CXSMICON, SM_CYSMICON
		{1, 11, 12}, // ICON_BIG, SM_CXICON, SM_CYICON
	} {
		width, height := metric(size.cx), metric(size.cy)
		icon, _, err := loadIconImage.Call(uintptr(module), appIconID, imageIcon, width, height, shared)
		if icon == 0 {
			return fmt.Errorf("load PadRelay icon: %w", err)
		}
		setWindowIconMessage.Call(hwnd, wmSetIcon, size.icon, icon)
	}
	return nil
}
