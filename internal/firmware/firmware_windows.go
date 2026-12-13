// Package firmware directs players to Steam's own hardware update screen.
package firmware

import (
	"runtime"

	"golang.org/x/sys/windows"
)

const (
	// Steam's settings shortcut opens the settings window. Valve documents
	// the remaining step at https://help.steampowered.com/en/faqs/view/33E8-5EDF-24E6-4CFB.
	steamSettings = "steam://open/settings"
	destination   = "Settings → Controller"
)

// Show confirms the tray action before opening Steam.
func Show(owner uintptr) {
	steamDialog(owner).confirm()
}

// OpenSettings handles an explicit "Open Steam Settings" button. Steam
// checks for firmware and installs it only when the player asks.
func OpenSettings(owner uintptr) {
	steamDialog(owner).openSettings()
}

type dialog struct {
	message func(string, uint32) bool
	open    func(string) error
}

func steamDialog(owner uintptr) dialog {
	title, _ := windows.UTF16PtrFromString("Controller and puck firmware")
	message := func(body string, flags uint32) bool {
		text, _ := windows.UTF16PtrFromString(body)
		const idYes = 6
		result, err := windows.MessageBox(windows.HWND(owner), text, title, flags|windows.MB_SETFOREGROUND)
		return err == nil && result == idYes
	}
	open := func(uri string) error {
		// Shell extensions may need COM. S_FALSE means the calling thread
		// already has an apartment and still owes a matching uninitialize.
		runtime.LockOSThread()
		defer runtime.UnlockOSThread()
		err := windows.CoInitializeEx(0, windows.COINIT_APARTMENTTHREADED|windows.COINIT_DISABLE_OLE1DDE)
		if err == nil || err == windows.Errno(windows.S_FALSE) {
			defer windows.CoUninitialize()
		}
		target, _ := windows.UTF16PtrFromString(uri)
		return windows.ShellExecute(windows.Handle(owner), nil, target, nil, nil, windows.SW_SHOWNORMAL)
	}
	return dialog{message: message, open: open}
}

func (d dialog) confirm() {
	const body = "Open Steam Settings to check for controller and puck firmware updates?\n\nSelect Controller to see what’s available."
	if d.message(body, windows.MB_ICONINFORMATION|windows.MB_YESNO|windows.MB_DEFBUTTON2) {
		d.openSettings()
	}
}

func (d dialog) openSettings() {
	if err := d.open(steamSettings); err != nil {
		d.message("PadRelay couldn’t open Steam Settings. Open Steam from the Start menu, sign in and choose "+destination+".", windows.MB_ICONWARNING)
	}
}
