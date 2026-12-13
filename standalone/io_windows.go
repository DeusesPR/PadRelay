package standalone

/*
#cgo LDFLAGS: -luser32 -lcomdlg32
#include <windows.h>
#include <commdlg.h>
#include <stdint.h>

static DWORD choose_file_flags(BOOL layout) {
	DWORD flags = OFN_FILEMUSTEXIST | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR | OFN_EXPLORER;
	if (layout) {
		flags |= OFN_DONTADDTORECENT | OFN_NODEREFERENCELINKS;
	}
	return flags;
}

static BOOL choose_game(uintptr_t owner, WCHAR *path, DWORD size, BOOL layout, const WCHAR *dir) {
	OPENFILENAMEW dialog = {0};
	dialog.lStructSize = sizeof(dialog);
	dialog.hwndOwner = (HWND)owner;
	dialog.lpstrFilter = L"Windows programs (*.exe)\0*.exe\0";
	dialog.lpstrFile = path;
	dialog.lpstrInitialDir = dir;
	dialog.nMaxFile = size;
	dialog.Flags = choose_file_flags(layout);
	dialog.lpstrTitle = L"Choose the game executable";
	if (layout) {
		dialog.lpstrFilter = L"Controller layouts (*.json, *.vdf)\0*.json;*.vdf\0";
		dialog.lpstrTitle = L"Import a PadRelay or Steam layout";
	}
	return GetOpenFileNameW(&dialog);
}

static int export_layout_as(uintptr_t owner, WCHAR *path, DWORD size) {
	OPENFILENAMEW dialog = {0};
	dialog.lStructSize = sizeof(dialog);
	dialog.hwndOwner = (HWND)owner;
	dialog.lpstrTitle = L"Export a layout (the file name becomes its title)";
	dialog.lpstrFilter = L"PadRelay layout (*.json)\0*.json\0";
	dialog.lpstrDefExt = L"json";
	dialog.lpstrFile = path;
	dialog.nMaxFile = size;
	dialog.Flags = OFN_OVERWRITEPROMPT | OFN_PATHMUSTEXIST | OFN_NOCHANGEDIR |
		OFN_EXPLORER | OFN_DONTADDTORECENT | OFN_NODEREFERENCELINKS;
	if (GetSaveFileNameW(&dialog)) return 1;
	return CommDlgExtendedError() ? -1 : 0;
}

static DWORD foreground_pid(void) {
	DWORD pid = 0;
	GetWindowThreadProcessId(GetForegroundWindow(), &pid);
	return pid;
}

static void send_key(WORD vk, BOOL down) {
	INPUT input = {0};
	input.type = INPUT_KEYBOARD;
	input.ki.wVk = vk;
	if (!down) {
		input.ki.dwFlags |= KEYEVENTF_KEYUP;
	}
	switch (vk) {
	case VK_LEFT: case VK_RIGHT: case VK_UP: case VK_DOWN:
	case VK_INSERT: case VK_DELETE: case VK_HOME: case VK_END:
	case VK_PRIOR: case VK_NEXT: case VK_RCONTROL: case VK_RMENU:
	case VK_DIVIDE: case VK_NUMLOCK: case VK_APPS:
		input.ki.dwFlags |= KEYEVENTF_EXTENDEDKEY;
		break;
	}
	SendInput(1, &input, sizeof(input));
}

static void send_button(int button, BOOL down) {
	const DWORD flags[][2] = {
		{MOUSEEVENTF_LEFTUP, MOUSEEVENTF_LEFTDOWN},
		{MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_RIGHTDOWN},
		{MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MIDDLEDOWN},
		{MOUSEEVENTF_XUP, MOUSEEVENTF_XDOWN},
		{MOUSEEVENTF_XUP, MOUSEEVENTF_XDOWN},
	};
	INPUT input = {0};
	input.type = INPUT_MOUSE;
	if(button >= 5) {
 if (!down) return;
 input.mi.dwFlags = MOUSEEVENTF_WHEEL;
 input.mi.mouseData = button == 5 ? WHEEL_DELTA : -WHEEL_DELTA;
 SendInput(1,&input,sizeof(input));
 return;
 }
 input.mi.dwFlags = flags[button][down != 0];
	if (button == 3 || button == 4) {
		input.mi.mouseData = button == 3 ? XBUTTON1 : XBUTTON2;
	}
	SendInput(1, &input, sizeof(input));
}

static void move_mouse(LONG x, LONG y) {
	INPUT input = {0};
	input.type = INPUT_MOUSE;
	input.mi.dx = x;
	input.mi.dy = y;
	input.mi.dwFlags = MOUSEEVENTF_MOVE;
	SendInput(1, &input, sizeof(input));
}
*/
import "C"

import (
	"errors"
	"math/bits"
	"unsafe"

	"golang.org/x/sys/windows"
)

func chooseLayoutExport(hwnd uintptr, title string) (string, error) {
	var path [32768]uint16
	copy(path[:], windows.StringToUTF16(layoutExportName(title)))
	switch C.export_layout_as(C.uintptr_t(hwnd), (*C.WCHAR)(unsafe.Pointer(&path[0])), C.DWORD(len(path))) {
	case -1:
		return "", errors.New("Windows couldn’t open the save dialog. Please try again")
	case 0:
		return "", nil
	}
	return windows.UTF16ToString(path[:]), nil
}

func chooseFileFlags(layout bool) uint32 {
	return uint32(C.choose_file_flags(winBool(layout)))
}

func chooseFile(hwnd uintptr, layout int) string {
	return chooseFileIn(hwnd, layout, "")
}

func chooseGameIn(hwnd uintptr, dir string) string { return chooseFileIn(hwnd, 0, dir) }

func chooseFileIn(hwnd uintptr, layout int, dir string) string {
	var path [32768]uint16
	var initial *uint16
	if dir != "" {
		initial, _ = windows.UTF16PtrFromString(dir)
	}
	if C.choose_game(C.uintptr_t(hwnd), (*C.WCHAR)(unsafe.Pointer(&path[0])), C.DWORD(len(path)), C.BOOL(layout), (*C.WCHAR)(unsafe.Pointer(initial))) == 0 {
		return ""
	}
	return windows.UTF16ToString(path[:])
}

type foreground struct {
	pid  uint32
	path string
}

func (f *foreground) executable() string {
	pid := uint32(C.foreground_pid())
	if pid == f.pid {
		return f.path
	}
	f.pid, f.path = pid, ""
	if pid == 0 {
		return ""
	}
	process, err := windows.OpenProcess(windows.PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
	if err != nil {
		return ""
	}
	defer windows.CloseHandle(process)
	var path [32768]uint16
	size := uint32(len(path))
	if windows.QueryFullProcessImageName(process, 0, &path[0], &size) == nil {
		f.path = windows.UTF16ToString(path[:size])
	}
	return f.path
}

func updateKeyboardMouse(before, after report) {
	// Release old outputs before pressing a new combination.
	for _, down := range []bool{false, true} {
		// Press keyboard modifiers before their partners and release them last.
		for _, modifiers := range []bool{down, !down} {
			for i := range after.keys {
				changed := before.keys[i] &^ after.keys[i]
				if down {
					changed = after.keys[i] &^ before.keys[i]
				}
				var mask uint64
				if i == 2 {
					mask = 0x3f << 32
				} // VK_LSHIFT through VK_RMENU
				if modifiers {
					changed &= mask
				} else {
					changed &^= mask
				}
				for changed != 0 {
					bit := bits.TrailingZeros64(changed)
					C.send_key(C.WORD(i*64+bit), winBool(down))
					changed &= changed - 1
				}
			}
		}
		changed := before.mouse &^ after.mouse
		if down {
			changed = after.mouse &^ before.mouse
		}
		for changed != 0 {
			bit := bits.TrailingZeros8(changed)
			C.send_button(C.int(bit), winBool(down))
			changed &= changed - 1
		}
	}
}

func moveMouse(x, y int32) {
	C.move_mouse(C.LONG(x), C.LONG(y))
}

func winBool(value bool) C.BOOL {
	if value {
		return 1
	}
	return 0
}
