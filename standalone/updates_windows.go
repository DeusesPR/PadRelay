package standalone

import (
	"runtime"
	"runtime/cgo"
	"sync/atomic"
	"unsafe"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/internal/about"
	"padrelay.local/padrelay/internal/firmware"
	"padrelay.local/padrelay/meta"
)

const (
	updateAppTitle = 840 + iota
	updateAppHint
	updateDeviceTitle
	updateDeviceHint
	checkAppButton
	openSteamButton
	updateAboutButton
)

var updatesProc = windows.NewCallback(updatesDialog)

var availableVersion atomic.Pointer[string]

// NotifyUpdate runs on the tray's check worker. The UI owns its controls.
func NotifyUpdate(version string) {
	availableVersion.Store(&version)
	if hwnd := liveEditor.Load(); hwnd != 0 {
		postMessage.Call(hwnd, wmUpdateAvailable, 0, 0)
	}
}

func updatesLayout(version string) dialogLayout {
	const push = 0x1000b
	return dialogLayout{"PadRelay  •  Updates", 394, 184, 394, 37, 106, []dialogControl{
		{brandLabel, 0x82, 0x280, 48, 0, 190, 36, "Updates"},
		{windowClose, 0x80, 0xb, 361, 4, 27, 27, "Close"},
		{updateAppTitle, 0x82, 0x280, 18, 51, 212, 18, "PadRelay " + version},
		{updateAppHint, 0x82, 0x80, 18, 74, 212, 28, "Check GitHub for a new version of the app."},
		{checkAppButton, 0x80, push, 244, 59, 132, 25, "Check for updates"},
		{updateDeviceTitle, 0x82, 0x280, 18, 121, 214, 18, "Controller and puck"},
		{updateDeviceHint, 0x82, 0x80, 18, 144, 212, 34, "In Steam Settings, choose Controller to see available firmware updates."},
		{openSteamButton, 0x80, push, 244, 132, 132, 25, "Open Steam Settings"},
		{updateAboutButton, 0x80, push, 252, 6, 102, 24, "About PadRelay"},
	}}
}

func (e *editor) openUpdates() {
	e.stopPick()
	e.stopCapture()
	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		profileError(e.hwnd.Load(), err)
		return
	}
	h := cgo.NewHandle(&editor{ctx: e.ctx})
	defer h.Delete()
	template := updatesLayout(meta.Version).template()
	choice, _, err := dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&template[0])), e.hwnd.Load(), updatesProc, uintptr(h))
	runtime.KeepAlive(template)
	if choice == ^uintptr(0) {
		profileError(e.hwnd.Load(), err)
		return
	}
	e.handleUpdateChoice(choice, firmware.OpenSettings, about.Show)
}

// Route app checks through the tray so the editor and periodic checks share
// one pending release. Only a click on Open Steam Settings launches Steam.
func (e *editor) handleUpdateChoice(choice uintptr, openSteam, showAbout func(uintptr)) {
	if e.ctx.Err() != nil {
		return
	}
	switch choice {
	case checkAppButton:
		select {
		case e.updateRequests <- struct{}{}:
		default:
		}
	case openSteamButton:
		openSteam(e.hwnd.Load())
	case updateAboutButton:
		showAbout(e.hwnd.Load())
	}
}

func updatesDialog(hwnd, msg, w, l uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, l)
		d := cgo.Handle(l).Value().(*editor)
		d.hwnd.Store(hwnd)
		d.style = newEditorStyle(hwnd, updatesLayout(meta.Version))
		if v := availableVersion.Load(); v != nil {
			d.text(updateAppHint, "PadRelay v"+*v+" is available.")
			d.text(checkAppButton, "Review update")
		}
		return 1
	}
	h, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if h == 0 {
		return 0
	}
	d := cgo.Handle(h).Value().(*editor)
	if d.style != nil {
		if r, ok := d.style.message(msg, w, l); ok {
			return r
		}
	}
	switch msg {
	case editorNCDestroy:
		if d.style != nil {
			d.style.close()
			d.style = nil
		}
		d.hwnd.Store(0)
	case wmClose:
		endDialog.Call(hwnd, 0)
		return 1
	case wmCommand:
		if w>>16 != 0 {
			return 0
		}
		switch id := uintptr(uint16(w)); id {
		case cancelButton, windowClose:
			endDialog.Call(hwnd, 0)
		case checkAppButton, openSteamButton, updateAboutButton:
			endDialog.Call(hwnd, id)
		default:
			return 0
		}
		return 1
	}
	return 0
}
