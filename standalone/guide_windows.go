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
	guideOpenTest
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
	height  uint16
}{
	{guideConnect, "Connect your controller", "Use a USB-C cable, a paired puck or Bluetooth.\nYou can also set up controls without a controller.", 26},
	{guideCustomize, "Customize your controls", "Click a control on the diagram to change it or switch sets.\nUse Add game for controls that switch with each game.", 26},
	{guideTest, "Check your changes", "In Test, press a button to check your draft before saving.\nWithout a controller, click the diagram to test it instead.", 26},
	{guidePlay, "Save and play", "When connected and ready, Save & play saves and minimizes.\nSave (or Save changes while offline) keeps the editor open.\nGame input is paused while you edit.", 38},
}

func guideLayout(automatic, testing bool) dialogLayout {
	const label, button, push = 0x82, 0x80, 0x1000b
	const width, foot = 412, uint16(guideFirstRow + (len(guideSteps)-1)*guideRowStep + 18 + 38 + 8)
	title := "PadRelay guide"
	if automatic {
		title = "Welcome to PadRelay"
	}
	controls := []dialogControl{
		{brandLabel, label, 0x280, 48, 0, width - 86, 36, title},
		{windowClose, button, 0xb, width - 33, 4, 27, 27, "Close"},
	}
	for i, step := range guideSteps {
		y := uint16(guideFirstRow + i*guideRowStep)
		textW := uint16(width - 66)
		if step.heading == guideConnect {
			textW = 240
		}
		controls = append(controls,
			dialogControl{step.heading, label, 0x280, 48, y, textW, 16, step.title},
			dialogControl{guideBody + uint16(i), label, 0x80, 48, y + 18, textW, step.height, step.body},
		)
		if step.heading == guideConnect {
			controls = append(controls, dialogControl{playButton, button, push, width - 18 - 94, y + 10, 94, 24, "How to connect"})
		}
	}
	switch {
	case testing:
		controls = append(controls,
			dialogControl{setHint, label, 0x280, 18, foot + 10, 266, 24, "Select Guide to see these steps again."},
			dialogControl{guideTryTest, button, push, width - 18 - 102, foot + 10, 102, 24, "Back to Test"},
		)
	case automatic:
		controls = append(controls,
			dialogControl{setHint, label, 0x280, 18, foot + 10, 164, 24, "Select Guide to see these steps again."},
			dialogControl{guideOpenTest, button, push, width - 18 - 128 - 6 - 72, foot + 10, 72, 24, "Open Test"},
			dialogControl{saveButton, button, push, width - 18 - 128, foot + 10, 128, 24, "Customize controls"},
		)
	default:
		controls = append(controls,
			dialogControl{setHint, label, 0x280, 18, foot + 10, 210, 24, "Select Guide to see these steps again."},
			dialogControl{cancelButton, button, push, width - 18 - 96 - 6 - 58, foot + 10, 58, 24, "Close"},
			dialogControl{guideTryTest, button, push, width - 18 - 96, foot + 10, 96, 24, "Open Test"},
		)
	}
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
	e.finishGuide(automatic, choice, e.connectionHelp)
}

func (e *editor) finishGuide(automatic bool, choice uintptr, connectHelp func()) {
	if e.ctx.Err() != nil || e.ending.Load() {
		return
	}
	switch choice {
	case cancelButton, saveButton, guideTryTest, guideOpenTest, playButton:
	default:
		return
	}
	if automatic {
		dismissGuide()
	}
	switch choice {
	case guideTryTest, guideOpenTest:
		if !e.testing {
			e.command(testButton, 0)
		}
	case playButton:
		if connectHelp != nil {
			connectHelp()
		}
	}
}

func guideDefaultButton(d *guideForm) uintptr {
	for _, id := range [...]int{saveButton, cancelButton, guideTryTest} {
		if d.style.control(id) != 0 {
			return uintptr(id)
		}
	}
	return cancelButton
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
		def := guideDefaultButton(d)
		editorSendMessage.Call(hwnd, 0x401, def, 0) // DM_SETDEFID
		user32.NewProc("SetFocus").Call(d.style.control(int(def)))
		return 0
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
		switch id := uintptr(uint16(w)); id {
		case cancelButton, windowClose: // Escape or title bar close
			endDialog.Call(hwnd, cancelButton)
		case saveButton: // Customize controls or default Enter
			if d.style.control(saveButton) != 0 {
				endDialog.Call(hwnd, saveButton)
			} else {
				endDialog.Call(hwnd, cancelButton)
			}
		case guideTryTest, guideOpenTest, playButton:
			endDialog.Call(hwnd, id)
		default:
			return 0
		}
		return 1
	}
	return 0
}
