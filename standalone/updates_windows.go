package standalone

import (
	"runtime"
	"runtime/cgo"
	"sync/atomic"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/internal/about"
	"padrelay.local/padrelay/internal/firmware"
	"padrelay.local/padrelay/meta"
	"padrelay.local/padrelay/settings"
	"padrelay.local/padrelay/update"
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

// Reuse helpLabel's secondary small-text style for the persisted check summary.
const (
	updateScheduleLabel = helpLabel
	updateTimeLayout    = "Jan 2, 2006, 3:04 PM"
)

var (
	updatesProc        = windows.NewCallback(updatesDialog)
	updateSettingsPath = settings.Path
	updateClock        = time.Now
)

var (
	availableVersion     atomic.Pointer[string]
	availableNextVersion atomic.Pointer[string]
)

func hasAvailableUpdate() bool {
	return availableVersion.Load() != nil || availableNextVersion.Load() != nil
}

// NotifyUpdate runs on the tray's check worker. The UI owns its controls.
func NotifyUpdate(version string) {
	if version == "" {
		availableVersion.Store(nil)
	} else {
		availableVersion.Store(&version)
	}
	if hwnd := liveEditor.Load(); hwnd != 0 {
		postMessage.Call(hwnd, wmUpdateAvailable, 0, 0)
	}
}

// NotifyNext runs on the tray's check worker when PadRelay 2 (Rust) is available.
func NotifyNext(version string) {
	if version == "" {
		availableNextVersion.Store(nil)
	} else {
		availableNextVersion.Store(&version)
	}
	if hwnd := liveEditor.Load(); hwnd != 0 {
		postMessage.Call(hwnd, wmUpdateAvailable, 0, 0)
	}
}

func formatAutoUpdateStatus(st settings.Settings, now time.Time) string {
	lastText := "Never"
	var last time.Time
	if st.LastUpdateCheck > 0 {
		last = time.Unix(st.LastUpdateCheck, 0).In(now.Location())
		lastText = last.Format(updateTimeLayout)
	}
	nextText := "Disabled"
	if st.AutoUpdate {
		if update.Due(last, now) {
			nextText = "Due now"
		} else {
			nextText = last.Add(update.CheckInterval).Format(updateTimeLayout)
		}
	}
	return "Last automatic check: " + lastText + "\nNext automatic check: " + nextText
}

func autoUpdateStatusText(now time.Time) string {
	path, err := updateSettingsPath()
	if err != nil {
		return "Automatic check status unavailable."
	}
	st, _, err := settings.Load(path)
	if err != nil {
		return "Automatic check status unavailable."
	}
	return formatAutoUpdateStatus(st, now)
}

func updatesLayout(version string) dialogLayout {
	const push = 0x1000b
	return dialogLayout{"PadRelay  •  Updates", 394, 218, 394, 37, 140, []dialogControl{
		{brandLabel, 0x82, 0x280, 48, 0, 190, 36, "Updates"},
		{windowClose, 0x80, 0xb, 361, 4, 27, 27, "Close"},
		{updateAppTitle, 0x82, 0x280, 18, 51, 212, 18, "PadRelay Legacy " + version},
		{updateAppHint, 0x82, 0x80, 18, 74, 212, 28, "Check GitHub for Legacy or PadRelay 2 updates."},
		{updateScheduleLabel, 0x82, 0x80, 18, 105, 358, 28, ""},
		{checkAppButton, 0x80, push, 244, 59, 132, 25, "Check for updates"},
		{updateDeviceTitle, 0x82, 0x280, 18, 155, 214, 18, "Controller and puck"},
		{updateDeviceHint, 0x82, 0x80, 18, 178, 212, 34, "In Steam Settings, choose Controller to see available firmware updates."},
		{openSteamButton, 0x80, push, 244, 166, 132, 25, "Open Steam Settings"},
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
		if v := availableVersion.Load(); v != nil && *v != "" {
			d.text(updateAppHint, "PadRelay v"+*v+" is available.")
			d.text(checkAppButton, "Review update")
		} else if v := availableNextVersion.Load(); v != nil && *v != "" {
			d.text(updateAppHint, "PadRelay "+*v+" (Rust rewrite) is available.")
			d.text(checkAppButton, "Review update")
		}
		d.text(updateScheduleLabel, autoUpdateStatusText(updateClock()))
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
