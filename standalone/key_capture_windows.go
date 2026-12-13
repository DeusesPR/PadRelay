package standalone

import (
	"golang.org/x/sys/windows"
	"runtime/cgo"
	"strconv"
)

var keyCallback uintptr

func init() { keyCallback = windows.NewCallback(keyCaptureProc) }

// Only the focused button receives keys. Losing focus cancels capture.
func (e *editor) capture() {
	hwnd := e.style.control(captureButton)
	if e.listening {
		e.stopCapture()
		return
	}
	data, _, _ := getWindowLong.Call(e.hwnd.Load(), dialogUserData)
	ok, _, _ := editorSetSubclass.Call(hwnd, keyCallback, 2, data)
	if ok == 0 {
		return
	}
	e.listening = true
	user32.NewProc("SetFocus").Call(hwnd)
	e.text(captureButton, "Press key · Esc cancels")
}
func (e *editor) stopCapture() {
	if !e.listening {
		return
	}
	e.listening = false
	editorRemoveSubclass.Call(e.style.control(captureButton), keyCallback, 2)
	e.text(captureButton, "Press a key…")
}

func keyCaptureProc(hwnd, msg, w, l, id, data uintptr) uintptr {
	e := cgo.Handle(data).Value().(*editor)
	switch msg {
	case 0x87:
		return 4 // WM_GETDLGCODE: include tab and arrow keys
	case 8, 0x82:
		e.stopCapture()
	case 0x100, 0x104:
		if w == 27 {
			e.stopCapture()
			return 0
		}
		if w == 0x10 {
			w = 0xa0
			if (l>>16)&255 == 0x36 {
				w++
			}
		}
		if w == 0x11 || w == 0x12 {
			w = 0xa2 + (w-0x11)*2 + (l>>24)&1
		}
		if index, ok := actionIndex["key-"+strconv.Itoa(int(w))]; ok {
			e.stopCapture()
			e.assignAction(index)
			e.scheduleDraft()
		} else {
			e.text(captureButton, "Try another key")
		}
		return 0
	}
	r, _, _ := editorDefaultSubclass.Call(hwnd, msg, w, l)
	return r
}
