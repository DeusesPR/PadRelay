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

// Return -1 on success, or the Win32 GetLastError() code (>= 0) on failure.
static int64_t send_one_input(INPUT *input) {
	SetLastError(0);
	if (SendInput(1, input, sizeof(*input)) == 1) {
		return -1;
	}
	return (int64_t)GetLastError();
}

static int64_t send_key(WORD vk, BOOL down) {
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
	return send_one_input(&input);
}

static int64_t send_button(int button, BOOL down) {
	const DWORD flags[][2] = {
		{MOUSEEVENTF_LEFTUP, MOUSEEVENTF_LEFTDOWN},
		{MOUSEEVENTF_RIGHTUP, MOUSEEVENTF_RIGHTDOWN},
		{MOUSEEVENTF_MIDDLEUP, MOUSEEVENTF_MIDDLEDOWN},
		{MOUSEEVENTF_XUP, MOUSEEVENTF_XDOWN},
		{MOUSEEVENTF_XUP, MOUSEEVENTF_XDOWN},
	};
	INPUT input = {0};
	input.type = INPUT_MOUSE;
	if (button < 0) {
		return -1;
	}
	if (button >= 5) {
		if (!down) return -1;
		input.mi.dwFlags = MOUSEEVENTF_WHEEL;
		input.mi.mouseData = button == 5 ? WHEEL_DELTA : -WHEEL_DELTA;
		return send_one_input(&input);
	}
	input.mi.dwFlags = flags[button][down != 0];
	if (button == 3 || button == 4) {
		input.mi.mouseData = button == 3 ? XBUTTON1 : XBUTTON2;
	}
	return send_one_input(&input);
}

static int64_t move_mouse(LONG x, LONG y) {
	INPUT input = {0};
	input.type = INPUT_MOUSE;
	input.mi.dx = x;
	input.mi.dy = y;
	input.mi.dwFlags = MOUSEEVENTF_MOVE;
	return send_one_input(&input);
}
*/
import "C"

import (
	"context"
	"errors"
	"log/slog"
	"math/bits"
	"sync"
	"sync/atomic"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/tray"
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

type inputSendKind uint8

const (
	sendKindNone inputSendKind = iota
	sendKindKeyboard
	sendKindMouseButton
	sendKindMouseMove
)

func (k inputSendKind) String() string {
	switch k {
	case sendKindKeyboard:
		return "keyboard"
	case sendKindMouseButton:
		return "mouse button"
	case sendKindMouseMove:
		return "mouse movement"
	default:
		return "input"
	}
}

const (
	sendLogCooldown   = 60 * time.Second
	sendAlertCooldown = 5 * time.Minute
)

type inputSendSnapshot struct {
	Active      bool
	TotalFailed uint64
	LastKind    inputSendKind
	LastCode    uint32
	LastFailure time.Time
}

type sendAlert struct {
	title, body string
}

// inputSendGuard tracks SendInput failures without blocking or allocating on
// healthy sends, and rate-limits both logs and tray notifications.
type inputSendGuard struct {
	active atomic.Bool

	mu          sync.Mutex
	totalFailed uint64
	suppressed  uint64
	lastKind    inputSendKind
	lastCode    uint32
	lastFailure time.Time
	nextLog     time.Time
	nextAlert   time.Time
	logCooldown time.Duration
	alertCool   time.Duration
	now         func() time.Time
	log         func(level slog.Level, msg string, args ...any)
	alert       func(title, body string)

	workerOnce sync.Once
	alertCh    chan sendAlert
	workerStop chan struct{}
	workerDone chan struct{}
	balloon    func(title, body string)
}

var desktopSend inputSendGuard

var (
	osSendKey = func(vk uint16, down bool) (bool, uint32) {
		r := C.send_key(C.WORD(vk), winBool(down))
		if r < 0 {
			return true, 0
		}
		return false, uint32(r)
	}
	osSendButton = func(button int, down bool) (bool, uint32) {
		r := C.send_button(C.int(button), winBool(down))
		if r < 0 {
			return true, 0
		}
		return false, uint32(r)
	}
	osMoveMouse = func(x, y int32) (bool, uint32) {
		r := C.move_mouse(C.LONG(x), C.LONG(y))
		if r < 0 {
			return true, 0
		}
		return false, uint32(r)
	}
)

func sendFailureBlocked(code uint32) bool {
	// Windows UIPI frequently drops SendInput with ERROR_ACCESS_DENIED or 0.
	return code == 0 || code == uint32(windows.ERROR_ACCESS_DENIED)
}

func sendFailureReason(code uint32) string {
	if sendFailureBlocked(code) {
		return "blocked by Windows (administrator window or security prompt)"
	}
	return windows.Errno(code).Error()
}

func sendAlertBody(code uint32) string {
	if sendFailureBlocked(code) {
		return "Windows blocked keyboard or mouse input. This happens in administrator windows or security prompts. Open Tools > Check setup for details."
	}
	return "Windows could not send keyboard or mouse input. Open Tools > Check setup for details."
}

func (g *inputSendGuard) nowTime() time.Time {
	if g.now != nil {
		return g.now()
	}
	return time.Now()
}

func (g *inputSendGuard) logPeriod() time.Duration {
	if g.logCooldown > 0 {
		return g.logCooldown
	}
	return sendLogCooldown
}

func (g *inputSendGuard) alertPeriod() time.Duration {
	if g.alertCool > 0 {
		return g.alertCool
	}
	return sendAlertCooldown
}

func (g *inputSendGuard) emitLog(level slog.Level, msg string, args ...any) {
	if g.log != nil {
		g.log(level, msg, args...)
		return
	}
	slog.Log(context.Background(), level, msg, args...)
}

func (g *inputSendGuard) dispatchAlert(title, body string) {
	if g.alert != nil {
		g.alert(title, body)
		return
	}
	// Start at most one shared worker so input handling never spawns a
	// goroutine per event and never blocks the SDL thread on Shell_NotifyIconW.
	g.workerOnce.Do(func() {
		notify := g.balloon
		if notify == nil {
			notify = tray.Balloon
		}
		ch := make(chan sendAlert, 1)
		stop := make(chan struct{})
		done := make(chan struct{})
		g.mu.Lock()
		g.alertCh = ch
		g.workerStop = stop
		g.workerDone = done
		g.mu.Unlock()
		go func() {
			defer close(done)
			for {
				select {
				case <-stop:
					return
				case item := <-ch:
					notify(item.title, item.body)
				}
			}
		}()
	})
	select {
	case g.alertCh <- sendAlert{title: title, body: body}:
	default:
	}
}

func (g *inputSendGuard) stopAlertWorker() {
	g.mu.Lock()
	stop, done := g.workerStop, g.workerDone
	g.workerStop, g.workerDone = nil, nil
	g.mu.Unlock()
	if stop != nil {
		close(stop)
		<-done
	}
}

func (g *inputSendGuard) record(kind inputSendKind, ok bool, code uint32) {
	if ok {
		if !g.active.Load() {
			return
		}
		g.mu.Lock()
		if !g.active.Load() {
			g.mu.Unlock()
			return
		}
		g.active.Store(false)
		suppressed := g.suppressed
		g.suppressed = 0
		g.mu.Unlock()
		g.emitLog(slog.LevelInfo, "Windows keyboard/mouse input resumed", "suppressed", suppressed)
		return
	}

	now := g.nowTime()
	g.mu.Lock()
	g.active.Store(true)
	g.totalFailed++
	g.lastKind = kind
	g.lastCode = code
	g.lastFailure = now

	shouldLog := g.nextLog.IsZero() || !now.Before(g.nextLog)
	var suppressed uint64
	if shouldLog {
		suppressed = g.suppressed
		g.suppressed = 0
		g.nextLog = now.Add(g.logPeriod())
	} else {
		g.suppressed++
	}

	shouldAlert := g.nextAlert.IsZero() || !now.Before(g.nextAlert)
	if shouldAlert {
		g.nextAlert = now.Add(g.alertPeriod())
	}
	g.mu.Unlock()

	if shouldLog {
		g.emitLog(slog.LevelWarn, "Windows keyboard/mouse send failed",
			"kind", kind.String(),
			"error_code", code,
			"reason", sendFailureReason(code),
			"suppressed", suppressed,
		)
	}
	if shouldAlert {
		g.dispatchAlert("PadRelay input blocked", sendAlertBody(code))
	}
}

func (g *inputSendGuard) snapshot() inputSendSnapshot {
	g.mu.Lock()
	defer g.mu.Unlock()
	return inputSendSnapshot{
		Active:      g.active.Load(),
		TotalFailed: g.totalFailed,
		LastKind:    g.lastKind,
		LastCode:    g.lastCode,
		LastFailure: g.lastFailure,
	}
}

func (g *inputSendGuard) reset() {
	g.mu.Lock()
	g.active.Store(false)
	g.totalFailed = 0
	g.suppressed = 0
	g.lastKind = sendKindNone
	g.lastCode = 0
	g.lastFailure = time.Time{}
	g.nextLog = time.Time{}
	g.nextAlert = time.Time{}
	g.mu.Unlock()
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
					ok, code := osSendKey(uint16(i*64+bit), down)
					desktopSend.record(sendKindKeyboard, ok, code)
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
			if bit < 5 || down {
				ok, code := osSendButton(bit, down)
				desktopSend.record(sendKindMouseButton, ok, code)
			}
			changed &= changed - 1
		}
	}
}

func moveMouse(x, y int32) {
	ok, code := osMoveMouse(x, y)
	desktopSend.record(sendKindMouseMove, ok, code)
}

func winBool(value bool) C.BOOL {
	if value {
		return 1
	}
	return 0
}
