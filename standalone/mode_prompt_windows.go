package standalone

import (
	"context"
	"fmt"
	"runtime"
	"runtime/cgo"
	"unsafe"

	"golang.org/x/sys/windows"
	padwindows "padrelay.local/padrelay/windows"
)

func modePromptLayout() dialogLayout {
	const button, label, push = 0x80, 0x82, 0x1000b
	return dialogLayout{"PadRelay  •  Steam Input", 310, 158, 310, 37, 112, []dialogControl{
		{brandLabel, label, 0, 47, 10, 193, 21, "PadRelay"},
		{titleLabel, label, 0, 19, 51, 273, 20, "Switch to Steam Input?"},
		{summaryLabel, label, 0, 20, 77, 273, 32, "Steam needs to stay open in the background. PadRelay will restart, briefly disconnecting your controller."},
		{cancelButton, button, push, 16, 123, 126, 23, "Stay in Standalone"},
		{doneButton, button, push, 150, 123, 144, 23, "Open Steam and switch"},
		{windowClose, button, 0xb, 278, 4, 27, 27, "Close"},
	}}
}

// The tray owns this dialog. Do not enter editor mode or pause the live
// controller while the player decides whether to leave Standalone.
func ConfirmSteamInput(ctx context.Context) (bool, error) {
	if ctx.Err() != nil {
		return false, nil
	}
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	defer editorDPI()()
	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		return false, err
	}
	template := modePromptLayout().template()
	state := &editor{ctx: ctx}
	handle := cgo.NewHandle(state)
	defer handle.Delete()
	stop := context.AfterFunc(ctx, func() {
		if hwnd := state.hwnd.Load(); hwnd != 0 {
			postMessage.Call(hwnd, wmClose, 0, 0)
		}
	})
	defer stop()
	result, _, err := dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&template[0])), 0, modePromptProc, uintptr(handle))
	runtime.KeepAlive(template)
	state.hwnd.Store(0)
	if result == ^uintptr(0) {
		return false, fmt.Errorf("open Steam Input prompt: %w", err)
	}
	return result == doneButton && ctx.Err() == nil, nil
}

var modePromptProc = windows.NewCallback(modePromptDialog)

func modePromptDialog(hwnd, msg, w, p uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, p)
		e := cgo.Handle(p).Value().(*editor)
		e.hwnd.Store(hwnd)
		if e.ctx.Err() != nil {
			endDialog.Call(hwnd, 0)
			return 1
		}
		_ = padwindows.SetApplicationWindowIcon(hwnd)
		e.style = newEditorStyle(hwnd, modePromptLayout())
		editorSendMessage.Call(hwnd, 0x401, cancelButton, 0) // DM_SETDEFID
		user32.NewProc("SetForegroundWindow").Call(hwnd)
		user32.NewProc("SetFocus").Call(e.style.control(cancelButton))
		return 0
	}
	data, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if data == 0 {
		return 0
	}
	e := cgo.Handle(data).Value().(*editor)
	if e.style != nil {
		if r, ok := e.style.message(msg, w, p); ok {
			return r
		}
	}
	switch msg {
	case wmCommand:
		if w>>16 != 0 {
			return 0
		}
		switch uint16(w) {
		case doneButton:
			endDialog.Call(hwnd, doneButton)
			return 1
		case cancelButton, windowClose, saveButton:
			endDialog.Call(hwnd, 0)
			return 1
		}
	case wmClose:
		endDialog.Call(hwnd, 0)
		return 1
	case editorNCDestroy:
		e.hwnd.Store(0)
		if e.style != nil {
			e.style.close()
			e.style = nil
		}
	}
	return 0
}
