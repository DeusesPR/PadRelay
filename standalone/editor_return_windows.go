package standalone

import (
	"sync/atomic"

	"golang.org/x/sys/windows"
)

// Only discrete buttons can dismiss the editor. A resting finger, moving
// stick or trigger must never take the user away from the controls.
func (s *session) armEditorReturn(buttons []buttonState) {
	s.returnButtons, s.returnHeld = 0, 0
	consumed := consumedSwitchSources(s.profiles.at(s.active).Sets)
	for button, i := range sdlSource {
		if i >= len(buttons) || buttons[i].action.kind != outputEditor || consumed[sources[i].id] {
			continue
		}
		s.returnButtons |= 1 << i
		if s.device.RealGamepad.GetButton(button) {
			s.returnHeld |= 1 << i
		}
	}
}

func (s *session) returnButton(i int, down bool) {
	bit := uint64(1) << i
	if s.returnButtons&bit == 0 || (s.returnHeld&bit != 0) == down {
		return
	}
	s.returnHeld = setLiveBit(s.returnHeld, bit, down)
	// Only the controller currently selected in the editor may dismiss it.
	// Queue before live input so Press to edit can consume the press first.
	if down && s.selected() && s.test == nil && requestedTest.Load() == nil && s.group != nil && s.group.minimizeEditor != nil {
		s.group.minimizeEditor()
	}
}

type playTarget struct {
	hwnd windows.HWND
	pid  uint32
}

var playWindow atomic.Pointer[playTarget]

func rememberPlayWindow() {
	hwnd, _, _ := noticeForeground.Call()
	target := &playTarget{hwnd: windows.HWND(hwnd)}
	if _, err := windows.GetWindowThreadProcessId(target.hwnd, &target.pid); err != nil || target.pid == windows.GetCurrentProcessId() {
		playWindow.Store(nil)
		return
	}
	playWindow.Store(target)
}

func (e *editor) canReturnToPlay() bool {
	return !e.testing && !e.picking && !e.listening && !e.activating && !e.asking &&
		!e.inactive && !e.disabled && !e.dropdown && !e.ending.Load() && e.canvas != nil && !e.canvas.suspended
}

func (e *editor) returnToPlay(hwnd uintptr) {
	if !e.canReturnToPlay() {
		return
	}
	if front, _, _ := noticeForeground.Call(); front != hwnd || !e.confirmMinimize() {
		return
	}
	target := playWindow.Swap(nil)
	e.style.windowAction(windowMinimize)
	if target == nil {
		return
	}
	// The game may have exited while the editor was open.
	var pid uint32
	if _, err := windows.GetWindowThreadProcessId(target.hwnd, &pid); err != nil || pid != target.pid {
		return
	}
	if iconic, _, _ := user32.NewProc("IsIconic").Call(uintptr(target.hwnd)); iconic != 0 {
		user32.NewProc("ShowWindowAsync").Call(uintptr(target.hwnd), 9)
	}
	user32.NewProc("SetForegroundWindow").Call(uintptr(target.hwnd))
}
