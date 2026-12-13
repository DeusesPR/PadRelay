package standalone

import (
	"os"
	"path/filepath"
	"runtime"
	"runtime/cgo"
	"strconv"
	"unsafe"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/helper"
)

// The guide is independent of profiles. Dismissing it never saves a draft or
// marks a newly installed copy as seen for other Windows users.
func guideMarker(create bool) string {
	data, err := helper.GetDataDir()
	if err != nil || !localDirectory(filepath.Dir(filepath.Dir(data))) {
		return ""
	}
	for _, dir := range []string{filepath.Dir(data), data} {
		if create {
			if err := os.Mkdir(dir, 0700); err != nil && !os.IsExist(err) {
				return ""
			}
		} else if _, err := os.Lstat(dir); os.IsNotExist(err) {
			break // A first-run check must not create the data directory.
		}
		if !localDirectory(dir) {
			return ""
		}
	}
	return filepath.Join(data, "standalone-guide.seen")
}

func guidePending() bool {
	path := guideMarker(false)
	if path == "" {
		return false
	}
	_, err := os.Lstat(path)
	return os.IsNotExist(err)
}

func dismissGuide() {
	if path := guideMarker(true); path != "" {
		// An empty file is enough. Never read, truncate or follow an existing
		// entry, and don't block the player if their folder is read-only.
		if f, err := os.OpenFile(path, os.O_WRONLY|os.O_CREATE|os.O_EXCL, 0600); err == nil {
			_ = f.Close()
		}
	}
}

const (
	guideConnect = 860 + iota
	guideCustomize
	guideTest
	guidePlay
	guideTryTest
	guideBody
)

const (
	guideFirstRow = 48
	guideRowStep  = 48
)

var guideSteps = [...]struct {
	heading uint16
	title   string
	body    string
}{
	{guideConnect, "Connect your controller", "Use a USB-C cable, a paired puck or Bluetooth.\nYou can also set up controls without a controller."},
	{guideCustomize, "Customize your controls", "Click a button on the diagram to change what it does.\nUse Add game for controls that switch with each game."},
	{guideTest, "Check your changes", "In Test, press a button to see what the game would receive.\nTo test offline, click the diagram instead."},
	{guidePlay, "Save and play", "Choose Save changes, then Minimize to play.\nPadRelay pauses game input while you edit."},
}

func guideLayout(automatic, testing bool) dialogLayout {
	const label, button, push = 0x82, 0x80, 0x1000b
	const width, foot = 364, uint16(guideFirstRow + len(guideSteps)*guideRowStep)
	title, closeLabel := "PadRelay guide", "Close"
	if automatic {
		title, closeLabel = "Welcome to PadRelay", "Skip"
	}
	controls := []dialogControl{
		{brandLabel, label, 0x280, 48, 0, width - 86, 36, title},
		{windowClose, button, 0xb, width - 33, 4, 27, 27, "Close"},
	}
	for i, step := range guideSteps {
		y := uint16(guideFirstRow + i*guideRowStep)
		controls = append(controls,
			dialogControl{step.heading, label, 0x280, 48, y, width - 66, 16, step.title},
			dialogControl{guideBody + uint16(i), label, 0x80, 48, y + 18, width - 66, 26, step.body},
		)
	}
	controls = append(controls, dialogControl{setHint, label, 0x280, 18, foot + 10, 162, 24, "Select Guide to see these steps again."})
	action := "Open Test"
	if testing {
		action = "Back to Test"
	} else {
		controls = append(controls, dialogControl{cancelButton, button, push, 186, foot + 10, 58, 24, closeLabel})
	}
	controls = append(controls, dialogControl{guideTryTest, button, push, 250, foot + 10, 96, 24, action})
	return dialogLayout{title, width, foot + 44, width, 37, foot, controls}
}

// The text remains native, accessible STATIC controls. Only the numbered
// markers beside the headings are decorative.
func (s *editorStyle) paintGuideSteps(dc uintptr) {
	p := s.palette
	ink := p.accent
	if !s.dark {
		ink = p.onAccent
	}
	x, r := s.horizontal(27), s.px(15)
	for i := range guideSteps {
		y := s.vertical(int32(guideFirstRow + i*guideRowStep + 8))
		box := editorRect{x - r, y - r, x + r, y + r}
		s.rounded(dc, box, p.tab, p.tab, r)
		textAt(dc, s.medium, box, ink, strconv.Itoa(i+1), 1)
	}
}

type guideForm struct {
	editor
	layout dialogLayout
}

var guideProc = windows.NewCallback(guideDialog)

func (e *editor) openGuide(automatic bool) {
	if e.ctx.Err() != nil || e.ending.Load() {
		return
	}
	e.stopPick()
	e.stopCapture()
	e.refresh(true)
	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		if !automatic {
			profileError(e.hwnd.Load(), err)
		}
		return
	}
	d := &guideForm{layout: guideLayout(automatic, e.testing)}
	d.ctx = e.ctx
	handle := cgo.NewHandle(d)
	defer handle.Delete()
	template := d.layout.template()
	choice, _, err := dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&template[0])), e.hwnd.Load(), guideProc, uintptr(handle))
	runtime.KeepAlive(template)
	if choice == ^uintptr(0) {
		if !automatic && e.ctx.Err() == nil {
			profileError(e.hwnd.Load(), err)
		}
		return
	}
	e.finishGuide(automatic, choice)
}

func (e *editor) finishGuide(automatic bool, choice uintptr) {
	if e.ctx.Err() != nil || e.ending.Load() || choice != cancelButton && choice != guideTryTest {
		return
	}
	if automatic {
		dismissGuide()
	}
	if choice == guideTryTest && !e.testing {
		e.command(testButton, 0)
	}
}

func guideDialog(hwnd, msg, w, l uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, l)
		d := cgo.Handle(l).Value().(*guideForm)
		d.hwnd.Store(hwnd)
		if d.ctx.Err() != nil {
			endDialog.Call(hwnd, 0)
			return 1
		}
		d.style = newEditorStyle(hwnd, d.layout)
		return 1
	}
	h, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if h == 0 {
		return 0
	}
	d := cgo.Handle(h).Value().(*guideForm)
	if d.style != nil {
		if result, ok := d.style.message(msg, w, l); ok {
			if msg == editorEraseBackground {
				d.style.paintGuideSteps(w)
			}
			return result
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
		endDialog.Call(hwnd, cancelButton)
		return 1
	case wmCommand:
		if w>>16 != 0 {
			return 0
		}
		switch uint16(w) {
		case cancelButton, windowClose, saveButton: // Escape, title bar or default Enter
			endDialog.Call(hwnd, cancelButton)
		case guideTryTest:
			endDialog.Call(hwnd, guideTryTest)
		default:
			return 0
		}
		return 1
	}
	return 0
}
