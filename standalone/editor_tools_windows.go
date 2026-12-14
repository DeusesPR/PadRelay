package standalone

import (
	"bytes"
	"encoding/json"
	"sync/atomic"
	"unsafe"

	"golang.org/x/sys/windows"
)

// The SDL thread supplies the requested game only on a controller restore.
// Tray restores and unfinished drafts keep their original context.
var restoreGame atomic.Pointer[string]

func (e *editor) followGame(path string) {
	next := e.profiles.profileIndex(path)
	if next == e.profile || e.creatingSet || e.commitPage() != nil || e.hasChanges() {
		return
	}
	e.exitTest(false)
	e.setDetail(false)
	e.profile, e.justSaved = next, false
	e.loadProfiles()
	e.syncDraft()
}

const (
	undoEdit = 1601 + iota
	redoEdit
	toolGuide
	toolCalibration
	toolBackups
	toolHealth
	toolPlayers
)

type editHistory struct {
	states [][]byte
	at     int
}

// Store only accepted changes, never live reports or partially filled sets.
// The saved snapshot stays independent so Save and Undo all keep their meaning.
func (e *editor) recordDraft() bool {
	current, err := json.Marshal(e.profiles)
	if err != nil {
		return true
	}
	h := &e.history
	if len(h.states) == 0 {
		h.states = [][]byte{e.saved}
	}
	if !e.creatingSet && !bytes.Equal(h.states[h.at], current) {
		clear(h.states[h.at+1:])
		h.states = append(h.states[:h.at+1], current)
		var size int
		for i := len(h.states) - 1; i >= 0; i-- {
			size += len(h.states[i])
			if i < len(h.states)-1 && (size > 8<<20 || len(h.states)-i > 40) {
				clear(h.states[:i+1])
				h.states = h.states[i+1:]
				break
			}
		}
		h.at = len(h.states) - 1
	}
	return !bytes.Equal(current, e.saved)
}

func (e *editor) stepHistory(redo bool) {
	if e.creatingSet || e.listening || e.asking || !e.apply() {
		return
	}
	e.recordDraft()
	h := &e.history
	next := h.at - 1
	if redo {
		next = h.at + 1
	}
	if next < 0 || next >= len(h.states) {
		return
	}
	var restored profileSet
	if err := json.Unmarshal(h.states[next], &restored); err != nil {
		profileError(e.hwnd.Load(), err)
		return
	}
	path := e.profiles.at(e.profile).Executable
	set := e.set
	e.exitTest(false)
	e.setDetail(false)
	h.at = next
	e.profiles, e.profile, e.justSaved = restored, restored.profileIndex(path), false
	e.loadProfiles()
	if set > 0 && set <= len(e.profiles.at(e.profile).Sets) {
		e.set = set
		e.loadSets()
	}
	e.syncDraft()
}

func isTextField(hwnd uintptr) bool {
	var buf [16]uint16
	user32.NewProc("GetClassNameW").Call(hwnd, uintptr(unsafe.Pointer(&buf[0])), uintptr(len(buf)))
	return windows.UTF16ToString(buf[:]) == "Edit"
}

func (e *editor) toolsMenu() {
	e.stopPick()
	e.stopCapture()
	e.syncDraft()
	menu, _, _ := user32.NewProc("CreatePopupMenu").Call()
	if menu == 0 {
		return
	}
	defer user32.NewProc("DestroyMenu").Call(menu)
	add := func(id uintptr, name string, enabled bool) {
		flags := uintptr(0)
		if !enabled {
			flags = 1
		}
		if id == 0 {
			flags = 0x800
		}
		label, _ := windows.UTF16PtrFromString(name)
		user32.NewProc("AppendMenuW").Call(menu, flags, id, uintptr(unsafe.Pointer(label)))
	}
	add(toolGuide, "Getting started", true)
	add(toolCalibration, "Calibration && diagnostics", !e.creatingSet)
	add(toolHealth, "Check setup", true)
	add(toolPlayers, "Player profiles", true)
	add(0, "", true)
	add(undoEdit, "Undo\tCtrl+Z", !e.creatingSet && e.history.at > 0)
	add(redoEdit, "Redo\tCtrl+Y", !e.creatingSet && e.history.at+1 < len(e.history.states))
	add(toolBackups, "Restore a backup…", !e.creatingSet)
	var r editorRect
	editorGetWindowRect.Call(e.style.control(guideButton), uintptr(unsafe.Pointer(&r)))
	n, _, _ := user32.NewProc("TrackPopupMenuEx").Call(menu, 0x102, uintptr(r.left), uintptr(r.bottom), e.hwnd.Load(), 0)
	switch n {
	case toolCalibration:
		if e.apply() {
			e.exitTest(false)
			e.setDetail(false)
			e.openCalibration()
		}
	case toolHealth:
		e.openHealth()
	case toolPlayers:
		ShowPlayerProfiles()
	case toolBackups:
		e.openBackups()
	case toolGuide:
		e.openGuide(false)
	case undoEdit, redoEdit:
		e.stepHistory(n == redoEdit)
	}
}
