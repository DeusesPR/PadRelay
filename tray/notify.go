package tray

import (
	"log/slog"
	"unsafe"

	"golang.org/x/sys/windows"
)

var (
	shell32          = windows.NewLazySystemDLL("shell32.dll")
	user32           = windows.NewLazySystemDLL("user32.dll")
	pShellNotifyIcon = shell32.NewProc("Shell_NotifyIconW")
	pFindWindow      = user32.NewProc("FindWindowExW")
)

// notifyIconData mirrors NOTIFYICONDATAW.
type notifyIconData struct {
	Size             uint32
	Wnd              windows.Handle
	ID, Flags, CBMsg uint32
	Icon             windows.Handle
	Tip              [128]uint16
	State, StateMask uint32
	Info             [256]uint16
	Timeout, Version uint32
	InfoTitle        [64]uint16
	InfoFlags        uint32
	GUID             windows.GUID
	BalloonIcon      windows.Handle
}

// Balloon shows a notification on the existing tray icon. The systray library
// registers its window with class "SystrayClass" and icon ID 100.
func Balloon(title, text string) {
	class, _ := windows.UTF16PtrFromString("SystrayClass")
	// Other apps using the same tray library share the class and icon ID.
	var hwnd uintptr
	for {
		hwnd, _, _ = pFindWindow.Call(0, hwnd, uintptr(unsafe.Pointer(class)), 0)
		if hwnd == 0 {
			slog.Debug("No tray window for notification", "title", title)
			return
		}
		var pid uint32
		if _, err := windows.GetWindowThreadProcessId(windows.HWND(hwnd), &pid); err == nil && pid == windows.GetCurrentProcessId() {
			break
		}
	}
	const (
		nimModify = 1
		nifInfo   = 0x10
		niifInfo  = 1
	)
	var nid notifyIconData
	nid.Size = uint32(unsafe.Sizeof(nid))
	nid.Wnd = windows.Handle(hwnd)
	nid.ID = 100
	nid.Flags = nifInfo
	nid.InfoFlags = niifInfo
	copy(nid.InfoTitle[:63], windows.StringToUTF16(title))
	copy(nid.Info[:255], windows.StringToUTF16(text))
	if r, _, err := pShellNotifyIcon.Call(nimModify, uintptr(unsafe.Pointer(&nid))); r == 0 {
		slog.Warn("Could not show tray notification", "error", err)
	}
}
