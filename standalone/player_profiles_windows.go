package standalone

import (
	"context"
	"fmt"
	"runtime"
	"runtime/cgo"
	"slices"
	"sync/atomic"
	"unsafe"

	"golang.org/x/sys/windows"
	padwindows "padrelay.local/padrelay/windows"
)

const (
	playerSlotLabel0 = 1100 + iota
	playerSlotLabel1
	playerSlotLabel2
	playerSlotLabel3
	playerSlotCombo0
	playerSlotCombo1
	playerSlotCombo2
	playerSlotCombo3
)

const (
	wmPlayerProfilesChanged = 0x8000 + 75
	cbGetCount              = 0x0146
	cbGetDroppedState       = 0x0157
	cbnCloseUp              = 8
)

var (
	playerProfilesOpen   atomic.Bool
	playerProfilesWindow atomic.Uintptr
	playerProfilesProc   = windows.NewCallback(playerProfilesDialogProc)
)

// ShowPlayerProfiles opens (or focuses) a compact native dialog for switching
// each controller slot's profile during gameplay without opening the full editor.
func ShowPlayerProfiles() {
	snap := livePlayerProfiles.Load()
	if snap == nil || (snap.ctx != nil && snap.ctx.Err() != nil) {
		return
	}
	if !playerProfilesOpen.CompareAndSwap(false, true) {
		focusPlayerProfilesDialog()
		return
	}
	go runPlayerProfilesDialog(snap)
}

func focusPlayerProfilesDialog() {
	if hwnd := playerProfilesWindow.Load(); hwnd != 0 {
		if iconic, _, _ := user32.NewProc("IsIconic").Call(hwnd); iconic != 0 {
			user32.NewProc("ShowWindowAsync").Call(hwnd, 9)
		}
		user32.NewProc("SetForegroundWindow").Call(hwnd)
	}
}

func notifyPlayerProfilesDialog() {
	if hwnd := playerProfilesWindow.Load(); hwnd != 0 {
		postMessage.Call(hwnd, wmPlayerProfilesChanged, 0, 0)
	}
}

func closePlayerProfilesDialog() {
	if hwnd := playerProfilesWindow.Load(); hwnd != 0 {
		postMessage.Call(hwnd, wmClose, 0, 0)
	}
}

func isPlayerProfilesForeground() bool {
	hwnd := playerProfilesWindow.Load()
	if hwnd == 0 {
		return false
	}
	front, _, _ := noticeForeground.Call()
	return front == hwnd
}

func playerProfilesLayout() dialogLayout {
	const push, combo = 0x1000b, 0x00210213
	controls := []dialogControl{
		{brandLabel, 0x82, 0x280, 48, 0, 190, 36, "Player profiles"},
		{layoutPath, 0x82, 0x4282, 240, 0, 86, 36, "This session"},
		{windowClose, 0x80, 0xb, 331, 4, 27, 27, "Close"},
		{helpLabel, 0x82, 0x80, 18, 46, 328, 22, ""},
	}
	for i := range maxPlayers {
		y := uint16(74 + i*26)
		controls = append(controls,
			dialogControl{uint16(playerSlotLabel0 + i), 0x82, 0x280, 18, y, 132, 20, fmt.Sprintf("Pad %d", i+1)},
			dialogControl{uint16(playerSlotCombo0 + i), 0x85, combo, 156, y, 190, 140, ""},
		)
	}
	const foot = uint16(181)
	controls = append(controls,
		dialogControl{statusLabel, 0x82, 0x280, 18, foot + 10, 156, 23, "Saved profiles stay unchanged."},
		dialogControl{resetButton, 0x80, push, 180, foot + 10, 92, 23, "All Automatic"},
		dialogControl{playButton, 0x80, push, 278, foot + 10, 68, 23, "Close"},
	)
	return dialogLayout{"PadRelay  •  Player profiles", 364, foot + 45, 364, 37, foot, controls}
}

type playerProfilesDialog struct {
	editor
	snap           *playerProfilesSnapshot
	options        []string
	syncing        bool
	deferredSync   bool
	activate       bool
	trackGlobalWnd bool
	onSelect       func(slot int, choice playerProfileChoice)
	onReset        func()
}

func runPlayerProfilesDialog(initial *playerProfilesSnapshot) {
	defer playerProfilesOpen.Store(false)
	if initial == nil || (initial.ctx != nil && initial.ctx.Err() != nil) {
		return
	}
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	defer editorDPI()()
	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		return
	}
	state := &playerProfilesDialog{
		snap:           initial,
		activate:       true,
		trackGlobalWnd: true,
		onSelect:       requestSlotProfile,
		onReset:        requestResetSlotProfiles,
	}
	state.ctx = initial.ctx
	handle := cgo.NewHandle(state)
	defer handle.Delete()
	if state.ctx != nil {
		stop := context.AfterFunc(state.ctx, func() {
			if hwnd := state.hwnd.Load(); hwnd != 0 {
				postMessage.Call(hwnd, wmClose, 0, 0)
			}
		})
		defer stop()
	}
	template := playerProfilesLayout().template()
	_, _, _ = dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&template[0])), 0, playerProfilesProc, uintptr(handle))
	runtime.KeepAlive(template)
	playerProfilesWindow.CompareAndSwap(state.hwnd.Load(), 0)
	state.hwnd.Store(0)
}

func (d *playerProfilesDialog) init() {
	if d.onSelect == nil {
		d.onSelect = requestSlotProfile
	}
	if d.onReset == nil {
		d.onReset = requestResetSlotProfiles
	}
	_ = padwindows.SetApplicationWindowIcon(d.hwnd.Load())
	d.style = newEditorStyle(d.hwnd.Load(), playerProfilesLayout())
	snap := livePlayerProfiles.Load()
	if snap == nil {
		snap = d.snap
	}
	d.sync(snap, true)
	if d.activate {
		user32.NewProc("SetForegroundWindow").Call(d.hwnd.Load())
	}
}

func (d *playerProfilesDialog) sync(snap *playerProfilesSnapshot, initial bool) {
	if snap == nil {
		snap = d.snap
	}
	if snap == nil || d.style == nil {
		return
	}
	d.snap = snap
	d.syncing = true
	defer func() { d.syncing = false }()

	d.text(helpLabel, snap.autoSummary())
	opts := snap.options()
	optionsChanged := initial || !slices.Equal(d.options, opts)
	anyDropped := false
	for i := range maxPlayers {
		d.text(playerSlotLabel0+i, snap.slotLabel(i))
		comboID := playerSlotCombo0 + i
		if !initial && d.send(comboID, cbGetDroppedState, 0, 0) != 0 {
			anyDropped = true
			continue
		}
		if optionsChanged || int(d.send(comboID, cbGetCount, 0, 0)) != len(opts) {
			d.send(comboID, cbResetContent, 0, 0)
			for _, label := range opts {
				d.add(comboID, label)
			}
		}
		want := snap.choiceIndex(i)
		if d.selection(comboID) != want {
			d.send(comboID, cbSetCurSel, uintptr(want), 0)
		}
	}
	if !anyDropped {
		d.options = opts
		d.deferredSync = false
	} else {
		d.deferredSync = true
	}
	d.enable(resetButton, snap.hasOverride())
}

func (d *playerProfilesDialog) anyComboOverridden() bool {
	for i := range maxPlayers {
		if d.selection(playerSlotCombo0+i) > 0 {
			return true
		}
	}
	return false
}

func (d *playerProfilesDialog) selectSlot(slot int) {
	if d.syncing || d.snap == nil || slot < 0 || slot >= maxPlayers {
		return
	}
	row := d.selection(playerSlotCombo0 + slot)
	if row < 0 {
		return
	}
	choice := d.snap.choiceForRow(row)
	d.onSelect(slot, choice)
	if choice.mode == playerProfileAuto {
		d.text(statusLabel, fmt.Sprintf("Pad %d set to Automatic.", slot+1))
	} else {
		d.text(statusLabel, fmt.Sprintf("Pad %d: %s.", slot+1, d.snap.choiceName(choice)))
	}
	d.enable(resetButton, d.anyComboOverridden())
}

func (d *playerProfilesDialog) resetAll() {
	d.syncing = true
	for i := range maxPlayers {
		d.send(playerSlotCombo0+i, cbSetCurSel, 0, 0)
	}
	d.syncing = false
	d.onReset()
	d.text(statusLabel, "All slots set to Automatic.")
	d.enable(resetButton, false)
}

func playerProfilesDialogProc(hwnd, msg, w, l uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, l)
		d := cgo.Handle(l).Value().(*playerProfilesDialog)
		d.hwnd.Store(hwnd)
		if d.trackGlobalWnd {
			playerProfilesWindow.Store(hwnd)
			if (d.ctx != nil && d.ctx.Err() != nil) || livePlayerProfiles.Load() == nil {
				endDialog.Call(hwnd, 0)
				return 1
			}
		}
		d.init()
		return 1
	}
	data, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if data == 0 {
		return 0
	}
	d := cgo.Handle(data).Value().(*playerProfilesDialog)
	if d.style != nil {
		if r, ok := d.style.message(msg, w, l); ok {
			return r
		}
	}
	switch msg {
	case wmPlayerProfilesChanged:
		d.sync(livePlayerProfiles.Load(), false)
		return 1
	case editorNCDestroy:
		if d.trackGlobalWnd {
			playerProfilesWindow.CompareAndSwap(hwnd, 0)
		}
		if d.style != nil {
			d.style.close()
			d.style = nil
		}
		d.hwnd.Store(0)
	case wmClose:
		endDialog.Call(hwnd, 0)
		return 1
	case wmCommand:
		id := int(uint16(w))
		notify := w >> 16
		if id >= playerSlotCombo0 && id < playerSlotCombo0+maxPlayers {
			switch notify {
			case selectChanged:
				d.selectSlot(id - playerSlotCombo0)
				return 1
			case cbnCloseUp:
				if d.deferredSync {
					d.sync(livePlayerProfiles.Load(), false)
				}
				return 1
			}
			return 0
		}
		if notify != 0 {
			return 0
		}
		switch id {
		case cancelButton, windowClose, playButton:
			endDialog.Call(hwnd, 0)
		case resetButton:
			d.resetAll()
		default:
			return 0
		}
		return 1
	}
	return 0
}
