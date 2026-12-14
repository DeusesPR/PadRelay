package standalone

import (
	"encoding/json"
	"fmt"
	"path/filepath"
	"runtime/cgo"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
)

func (s *profileSet) addGame(from int, path, title string) int {
	return s.addGamePaths(from, []string{path}, title)
}

// Look for every candidate before creating a profile. A rediscovered game
// keeps its primary file and controls, even if the launcher has changed.
func (s *profileSet) addGamePaths(from int, paths []string, title string) int {
	index := s.gameIndex(paths)
	for _, path := range paths {
		if !validExecutable(path) || s.profileIndex(path) != 0 {
			continue // Already assigned here or owned by another game.
		}
		path = filepath.Clean(path)
		if index == 0 {
			p := s.at(from).portable().clone()
			p.Executable, p.Title = path, strings.TrimSpace(title)
			s.Games = append(s.Games, p)
			index = len(s.Games)
		} else {
			p := s.at(index)
			p.Aliases = append(p.Aliases, path)
		}
	}
	if index == 0 {
		return from
	}
	return index
}

func (s profileSet) profileNames() []string {
	names := make([]string, len(s.Games)+1)
	counts := make(map[string]int)
	for i := range names {
		names[i] = s.at(i).displayName()
		counts[strings.ToLower(names[i])]++
	}
	for i, p := range s.Games {
		if counts[strings.ToLower(names[i+1])] > 1 {
			names[i+1] += "  ·  " + p.Executable
		}
	}
	return names
}

// SetWindowText sends EN_CHANGE even when a panel is being populated. Read
// the completed form once after the current batch of messages instead of
// treating transient values as edits. Never serialize on live input.
func (e *editor) scheduleDraft() {
	if !e.draftPending && e.style != nil && e.canvas != nil {
		ok, _, _ := postMessage.Call(e.hwnd.Load(), wmDraftChanged, 0, 0)
		e.draftPending = ok != 0
	}
}

func (e *editor) syncDraft() {
	if e.style == nil {
		return
	}
	err := e.commitPage()
	if e.detail && !e.testing && !e.activating && err == nil {
		e.refreshMappingLabels()
	}
	dirty := err != nil || e.recordDraft()
	if dirty {
		e.justSaved = false
	}
	e.dirty = dirty
	e.footer()
}

func (e *editor) footer() {
	if e.style == nil {
		return
	}
	p := e.profiles.at(e.profile)
	hint := "Click any control. Test works offline too."
	if e.connected {
		hint = "Minimize to play."
	}
	ready := e.connected && e.outputStatus == outputReady
	incomplete := e.activating && e.selection(holdList) < 0
	playAfterSave := e.dirty && ready && !e.creatingSet && !incomplete
	switch {
	case e.picking:
		hint = "Press a button to edit it. Esc stops listening."
	case !e.dirty && e.outputStatus == outputUnavailable:
		hint = "Retrying. You can still test controls."
	case !e.dirty && e.outputStatus == outputStarting:
		hint = "Connecting the Xbox controller…"
	case e.testing && e.dirty:
		hint = "Testing your draft. Nothing goes to the game."
	case e.testing && e.justSaved && e.connected:
		hint = "Saved. Minimize to play with these controls."
	case e.testing && e.justSaved:
		hint = "Saved. Connect your controller to play."
	case e.testing:
		hint = "Testing only. Nothing goes to the game."
	case incomplete:
		hint = "Choose a shortcut, then Edit buttons. Cancel removes this new set."
	case e.activating:
		hint = "Choose Edit buttons to customize this set."
	case e.dirty && e.set > 0:
		set := p.Sets[e.set-1]
		if !e.detail && !playAfterSave {
			hint = set.description()
		} else {
			hint = "Editing " + set.Name
		}
	case e.dirty:
		hint = "Unsaved changes"
	case e.justSaved && e.connected:
		hint = "Saved. Minimize to play."
	case e.justSaved:
		hint = "Changes saved. Connect your controller to play."
	case e.set > 0:
		hint = p.Sets[e.set-1].description()
	case e.detail:
		hint = "Choose Test to try this mapping."
	case e.players != nil && e.players.needsHelp > 0:
		hint = fmt.Sprintf("Select Pad %d for connection help.", e.players.needsHelp)
	case e.players != nil && e.players.count > 1:
		hint = fmt.Sprintf("%d pads · Tools → Player profiles", e.players.count)
	case e.profile > 0:
		hint = "These controls apply while this game is in front."
	}
	e.text(setHint, hint)
	if e.activating {
		e.enable(doneButton, !incomplete)
	}
	// Finish the shortcut before offering to save the whole profile.
	e.show(saveProfiles, !e.creatingSet)
	e.enable(saveProfiles, e.dirty && !incomplete)
	e.show(revertButton, e.dirty && !e.creatingSet && !incomplete)
	e.show(saveAndPlay, playAfterSave)
	if e.style.playAvailable != playAfterSave {
		e.style.playAvailable = playAfterSave
		if playAfterSave {
			e.text(saveProfiles, "Save")
			e.text(revertButton, "Undo all")
			e.style.moveControl(revertButton, 408, 383, 81, 23)
			e.style.moveControl(saveProfiles, 494, 383, 71, 23)
		} else {
			e.text(saveProfiles, "Save changes")
			e.text(revertButton, "Undo changes")
			e.style.moveControl(revertButton, 467, 383, 98, 23)
			e.style.moveControl(saveProfiles, 571, 383, 111, 23)
		}
	}
	play := "Minimize to play"
	switch {
	case !e.connected:
		play = "How to connect"
	case e.outputStatus == outputStarting:
		play = "Connecting…"
	case e.outputStatus == outputUnavailable:
		play = "Get help"
	}
	e.text(playButton, play)
	e.enable(playButton, e.outputStatus != outputStarting)
	e.show(playButton, !e.dirty && !e.creatingSet)
	e.visible(!e.activating, feedbackButton, updatesButton)
	allowPick := !e.testing && !e.activating && e.connected
	e.show(pickButton, allowPick)
	e.style.placeFooterHint(e.activating, allowPick)
}

func (s *editorStyle) placeFooterHint(activating, afterPick bool) {
	r := editorRect{210, 383, 458, 406}
	if s.playAvailable {
		r.right = 404
	}
	if activating {
		r.left = 18
	} else if afterPick {
		r.left = 307
	}
	s.moveControl(setHint, uint16(r.left), 383, uint16(r.right-r.left), 23)
}

func (e *editor) saveChanges() bool {
	if !e.apply() {
		return false
	}
	if err := e.save(e.profiles); err != nil {
		profileError(e.hwnd.Load(), err)
		return false
	}
	e.saved, _ = json.Marshal(e.profiles)
	e.dirty, e.justSaved = false, true
	if e.creatingSet {
		e.overview()
	}
	e.footer()
	return true
}

func (e *editor) revertChanges() {
	var saved profileSet
	if err := json.Unmarshal(e.saved, &saved); err != nil {
		profileError(e.hwnd.Load(), err)
		return
	}
	e.exitTest(false)
	path := e.profiles.at(e.profile).Executable
	e.profiles, e.profile = saved, saved.profileIndex(path)
	e.detail, e.justSaved = false, false
	e.loadProfiles()
	e.syncDraft()
}

func (e *editor) setHelpPosition(y int32) {
	e.style.moveControl(helpLabel, 482, uint16(y), 202, 24)
}

// Subclass only the editor's own controls. Shortcuts never register global
// hotkeys or capture keystrokes in other applications or modal dialogs.
var shortcutCallback uintptr

func init() { shortcutCallback = windows.NewCallback(editorShortcuts) }

var getKeyState = user32.NewProc("GetKeyState")

func (s *editorStyle) shortcuts() {
	for _, c := range s.layout.controls {
		if h := s.control(int(c.id)); h != 0 {
			s.subclass(h, shortcutCallback)
		}
	}
}

func editorShortcuts(hwnd, msg, w, l, id, ref uintptr) uintptr {
	s := cgo.Handle(ref).Value().(*editorStyle)
	switch msg {
	case 0x100, 0x102: // WM_KEYDOWN, WM_CHAR
		if down, _, _ := getKeyState.Call(0x11); down&0x8000 != 0 {
			// Leave native text undo to the active edit control.
			if (w == 'Z' || w == 'Y' || w == 26 || w == 25) && !isTextField(hwnd) {
				if msg == 0x100 && l&(1<<30) == 0 {
					command := undoEdit
					if w == 'Y' {
						command = redoEdit
					}
					postMessage.Call(s.hwnd, wmCommand, uintptr(command), 0)
				}
				return 0
			}
			if msg == 0x102 && (w == 6 || w == 19 || w == 20) {
				return 0
			}
			if msg == 0x100 && (w == 'S' || w == 'F' || w == 'T') {
				if l&(1<<30) == 0 {
					switch w {
					case 'S':
						postMessage.Call(s.hwnd, wmCommand, saveProfiles, 0)
					case 'T':
						postMessage.Call(s.hwnd, wmCommand, testButton, 0)
					case 'F':
						postMessage.Call(s.hwnd, 0x7b, s.control(mapView), ^uintptr(0))
					}
				}
				return 0
			}
		}
	case editorNCDestroy:
		editorRemoveSubclass.Call(hwnd, shortcutCallback, id)
	}
	r, _, _ := editorDefaultSubclass.Call(hwnd, msg, w, l)
	return r
}

// Keep a keyboard route to all physical controls without another permanent
// dropdown. Ctrl+F and right-click on the photo open the same native menu.
func (e *editor) controlMenu(at uintptr) {
	menu, _, _ := user32.NewProc("CreatePopupMenu").Call()
	if menu == 0 {
		return
	}
	defer user32.NewProc("DestroyMenu").Call(menu)
	appendItem := user32.NewProc("AppendMenuW")
	for i, p := range parts {
		label, _ := windows.UTF16PtrFromString(p.name)
		appendItem.Call(menu, 0, uintptr(i+1), uintptr(unsafe.Pointer(label)))
	}
	x, y := int32(int16(at)), int32(int16(at>>16))
	if x == -1 && y == -1 {
		var r editorRect
		editorGetWindowRect.Call(e.canvas.hwnd, uintptr(unsafe.Pointer(&r)))
		x, y = r.left+e.style.px(20), r.top+e.style.px(12)
	}
	n, _, _ := user32.NewProc("TrackPopupMenuEx").Call(menu, 0x102, uintptr(x), uintptr(y), e.hwnd.Load(), 0)
	if n != 0 && n <= uintptr(len(parts)) {
		e.canvas.onSelect(parts[n-1].id)
	}
}
