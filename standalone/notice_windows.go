package standalone

/*
#cgo LDFLAGS: -lgdi32 -luser32
#include <windows.h>
#include <stdint.h>

static LRESULT CALLBACK notice_proc(HWND w, UINT msg, WPARAM wp, LPARAM lp) {
	switch (msg) {
	case WM_NCHITTEST:
		return HTTRANSPARENT;
	case WM_MOUSEACTIVATE:
		return MA_NOACTIVATE;
	case WM_SETTINGCHANGE:
	case WM_SYSCOLORCHANGE:
	case WM_THEMECHANGED:
		PostMessageW(w, WM_APP + 52, 0, 0);
		return 0;
	case WM_TIMER:
	case WM_CLOSE:
	case WM_DISPLAYCHANGE:
		KillTimer(w, 1);
		ShowWindow(w, SW_HIDE);
		return 0;
	}
	return DefWindowProcW(w, msg, wp, lp);
}

static uintptr_t create_notice(void) {
	WNDCLASSW cls = {0};
	cls.lpfnWndProc = notice_proc;
	cls.hInstance = GetModuleHandleW(NULL);
	cls.lpszClassName = L"PadRelay.SetNotice";
	if (!RegisterClassW(&cls) && GetLastError() != ERROR_CLASS_ALREADY_EXISTS) return 0;
	DWORD style = WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_TOPMOST |
	              WS_EX_LAYERED | WS_EX_TOOLWINDOW;
	return (uintptr_t)CreateWindowExW(style, cls.lpszClassName, L"PadRelay", WS_POPUP,
		0, 0, 0, 0, NULL, NULL, cls.hInstance, NULL);
}

static int wait_notice(void) {
	MSG m;
	while (GetMessageW(&m, NULL, 0, 0) > 0) {
		if (m.message == WM_APP + 50) return 1;
		if (m.message == WM_APP + 51) break;
		if (m.message == WM_APP + 52) return 2;
		TranslateMessage(&m);
		DispatchMessageW(&m);
	}
	return 0;
}

// Present a complete premultiplied bitmap in one operation. No game hooks,
// redraw loop or repeating animation timer.
static void display_notice(uintptr_t handle, uintptr_t dc, int x, int y, int width, int height, UINT duration) {
	HWND w = (HWND)handle;
	KillTimer(w, 1);
	if (dc) {
		POINT at = {x, y}, src = {0, 0};
		SIZE size = {width, height};
		BLENDFUNCTION blend = {AC_SRC_OVER, 0, 255, AC_SRC_ALPHA};
		if (UpdateLayeredWindow(w, NULL, &at, &size, (HDC)dc, &src, 0, &blend, ULW_ALPHA) &&
		    SetTimer(w, 1, duration, NULL)) {
			SetWindowPos(w, HWND_TOPMOST, 0, 0, 0, 0,
				SWP_NOACTIVATE | SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW);
			return;
		}
	}
	ShowWindow(w, SW_HIDE);
}
*/
import "C"

import (
	"context"
	"fmt"
	"runtime"
	"sync"
	"time"
)

var noticeForeground = user32.NewProc("GetForegroundWindow")

// A DPI-unaware game reports 96 even on a scaled monitor. Measure our own
// per-monitor-aware window on the foreground display instead.
func noticeDisplay(hwnd uintptr) (editorRect, int32) {
	game, _, _ := noticeForeground.Call()
	work := monitorWorkArea(game, 0)
	current, _, _ := monitorOfWindow.Call(hwnd, 0)
	target, _, _ := monitorOfWindow.Call(game, 2)
	if current != target {
		const moveHidden = 0x10 | 0x4 | 0x80 // NOACTIVATE | NOZORDER | HIDEWINDOW
		setWindowPos.Call(hwnd, 0, uintptr(work.left), uintptr(work.top), 1, 1, moveHidden)
	}
	dpi, _, _ := getWindowDPI.Call(hwnd)
	return work, int32(dpi)
}

type noticeState uint8

const (
	noticeRestored noticeState = iota
	noticeActive
	noticeBattery
)

type setNotice struct {
	text   string
	corner int
	state  noticeState
}

func batteryNotice(percent int) setNotice {
	return setNotice{text: fmt.Sprintf("%d%% remaining", percent), state: noticeBattery}
}

// Coalesce each kind independently. One redraw consumes the latest switch
// and the latest low-battery summary, even when both arrive during startup.
// Only the copy of the next notice is locked. Drawing and Win32 calls all
// happen outside the lock, on the notification thread.
type notifier struct {
	mu              sync.Mutex
	window          uintptr
	started, queued bool
	next, battery   setNotice
}

func (n *notifier) show(ctx context.Context, notice setNotice) {
	if ctx.Err() != nil {
		return
	}
	n.mu.Lock()
	if !n.started && notice.corner == 4 {
		n.mu.Unlock()
		return
	}
	if notice.state == noticeBattery {
		n.battery = notice
	} else {
		n.next = notice
	}
	if n.queued {
		n.mu.Unlock()
		return
	}
	start, h := !n.started, n.window
	n.started, n.queued = true, true
	n.mu.Unlock()
	if start {
		go n.run(ctx)
	} else if h != 0 {
		postMessage.Call(h, 0x8000+50, 0, 0)
	}
}

func (n *notifier) take() (setNotice, setNotice) {
	n.mu.Lock()
	info, battery := n.next, n.battery
	n.next, n.battery, n.queued = setNotice{}, setNotice{}, false
	n.mu.Unlock()
	return info, battery
}

func (n *notifier) run(ctx context.Context) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	defer editorDPI()()
	h := C.create_notice()
	defer func() {
		n.mu.Lock()
		n.window, n.started, n.queued, n.next, n.battery = 0, false, false, setNotice{}, setNotice{}
		n.mu.Unlock()
	}()
	if h == 0 {
		return
	}
	defer user32.NewProc("DestroyWindow").Call(uintptr(h))
	n.mu.Lock()
	n.window = uintptr(h)
	n.mu.Unlock()
	stop := context.AfterFunc(ctx, func() { postMessage.Call(uintptr(h), 0x8000+51, 0, 0) })
	defer stop()
	var painter noticePainter
	defer painter.close()
	// Use one OS thread and one message loop. A second click-through
	// window is needed only if a controller actually gets low.
	var battery C.uintptr_t
	defer func() {
		if battery != 0 {
			user32.NewProc("DestroyWindow").Call(uintptr(battery))
		}
	}()
	var next time.Time
	for ctx.Err() == nil {
		// Display the first switch immediately. During a burst, coalesce only
		// the visual cue. The input thread never waits for this deadline.
		if delay := time.Until(next); delay > 0 {
			time.Sleep(delay)
		}
		info, low := n.take()
		if ctx.Err() != nil {
			return
		}
		if info.text != "" || info.corner == 4 {
			painter.present(ctx, h, info)
		}
		if low.state == noticeBattery {
			if battery == 0 {
				battery = C.create_notice()
			}
			if battery != 0 {
				painter.present(ctx, battery, low)
			}
		}
		next = time.Now().Add(16 * time.Millisecond)
		for {
			switch C.wait_notice() {
			case 0:
				return
			case 2:
				painter.close() // Re-read high contrast and system colors next time.
				continue
			}
			break
		}
	}
}

func (p *noticePainter) present(ctx context.Context, h C.uintptr_t, info setNotice) {
	var dc uintptr
	var bounds editorRect
	duration := C.UINT(2000)
	if info.corner != 4 {
		work, dpi := noticeDisplay(uintptr(h))
		if surface := p.draw(info, dpi); surface != nil {
			// Reserve the first row for a set change. Warnings stay legible
			// for four seconds even if the action set changes repeatedly.
			if info.state == noticeBattery {
				duration = 4000
				work.top += surface.height + (10*dpi+48)/96
			}
			bounds = noticeBounds(work, surface.width, surface.height, dpi, info.corner)
			dc = surface.dc
		}
	}
	if ctx.Err() != nil {
		return
	}
	C.display_notice(h, C.uintptr_t(dc), C.int(bounds.left), C.int(bounds.top),
		C.int(bounds.right-bounds.left), C.int(bounds.bottom-bounds.top), duration)
}

func noticeBounds(work editorRect, width, height, dpi int32, corner int) editorRect {
	margin := (20*dpi + 48) / 96
	x := work.right - width - margin
	if corner&1 != 0 {
		x = work.left + margin
	}
	y := work.top + margin
	if corner&2 != 0 {
		y = work.bottom - height - margin
	}
	x = max(work.left, min(x, work.right-width))
	y = max(work.top, min(y, work.bottom-height))
	return editorRect{x, y, x + width, y + height}
}
