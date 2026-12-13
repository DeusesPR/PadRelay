package padrelay

import (
	"context"
	"errors"
	"log/slog"
	"os"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
)

// The installer also checks this mutex before replacing the running program.
const instanceName = `Local\PadRelay.9D3AF7D3-1AC5-4942-81B8-57FB06A5772C`

type appInstance struct {
	mutex, activate, quit windows.Handle
	setupQuit             chan struct{}
	stop                  func()
}

func instanceEvent(name string) (windows.Handle, error) {
	ptr, err := windows.UTF16PtrFromString(name)
	if err != nil {
		return 0, err
	}
	event, err := windows.CreateEvent(nil, 0, 0, ptr)
	if errors.Is(err, windows.ERROR_ALREADY_EXISTS) {
		err = nil
	}
	return event, err
}

// Create the auto-reset event before competing for the mutex. A second
// launch can then signal the owner even while it is still initializing SDL.
// Multiple requests pending at startup coalesce into one activation.
func acquireInstance(name string, request bool, grantForeground func()) (*appInstance, error) {
	mutexName, err := windows.UTF16PtrFromString(name)
	if err != nil {
		return nil, err
	}
	event, err := instanceEvent(name + ".OpenEditor")
	if err != nil {
		return nil, err
	}
	mutex, err := windows.CreateMutex(nil, false, mutexName)
	if errors.Is(err, windows.ERROR_ALREADY_EXISTS) {
		// A secondary instance must not keep the mutex alive through a restart.
		_ = windows.CloseHandle(mutex)
		defer windows.CloseHandle(event)
		if request {
			grantForeground()
			return nil, windows.SetEvent(event)
		}
		return nil, nil
	}
	if err != nil {
		_ = windows.CloseHandle(event)
		return nil, err
	}
	quit, err := instanceEvent(name + ".QuitForSetup")
	if err != nil {
		_ = windows.CloseHandle(event)
		_ = windows.CloseHandle(mutex)
		return nil, err
	}
	instance := &appInstance{mutex: mutex, activate: event, quit: quit, setupQuit: make(chan struct{}, 1)}
	if request {
		if err := windows.SetEvent(event); err != nil {
			instance.close()
			return nil, err
		}
	}
	return instance, nil
}

// listen starts once the owner's editor callback or Steam tray is ready.
// The wait is dormant until an explicit launch or shutdown wakes it.
func (i *appInstance) listen(parent context.Context, activate func()) {
	ctx, cancel := context.WithCancel(parent)
	done := make(chan struct{})
	i.stop = func() {
		cancel()
		_ = windows.SetEvent(i.activate)
		<-done
	}
	go func() {
		defer close(done)
		events := []windows.Handle{i.activate, i.quit}
		for {
			which, err := windows.WaitForMultipleObjects(events, false, windows.INFINITE)
			if err != nil {
				slog.Warn("Waiting for a PadRelay shortcut failed", "error", err)
				return
			}
			if ctx.Err() != nil {
				return
			}
			if which == windows.WAIT_OBJECT_0 {
				activate()
				continue
			}
			// Use the normal tray action. A draft can still cancel Quit.
			select {
			case i.setupQuit <- struct{}{}:
			default:
			}
		}
	}()
}

func (i *appInstance) close() {
	if i.stop != nil {
		i.stop()
	}
	_ = windows.CloseHandle(i.activate)
	_ = windows.CloseHandle(i.quit)
	_ = windows.CloseHandle(i.mutex)
}

// A Start menu launch may have foreground permission that the background
// process lacks. Pass it only to a tray owned by this executable. Activation
// still works if the tray is starting up or Windows declines the request.
func allowTrayForeground() {
	exe, err := os.Executable()
	if err != nil {
		return
	}
	user32 := windows.NewLazySystemDLL("user32.dll")
	find := user32.NewProc("FindWindowExW")
	class, _ := windows.UTF16PtrFromString("SystrayClass")
	var hwnd uintptr
	for {
		hwnd, _, _ = find.Call(0, hwnd, uintptr(unsafe.Pointer(class)), 0)
		if hwnd == 0 {
			return
		}
		var pid uint32
		if _, err := windows.GetWindowThreadProcessId(windows.HWND(hwnd), &pid); err != nil || pid == 0 {
			continue
		}
		process, err := windows.OpenProcess(windows.PROCESS_QUERY_LIMITED_INFORMATION, false, pid)
		if err != nil {
			continue
		}
		var buf [32768]uint16
		n := uint32(len(buf))
		err = windows.QueryFullProcessImageName(process, 0, &buf[0], &n)
		if err == nil && strings.EqualFold(exe, windows.UTF16ToString(buf[:n])) {
			user32.NewProc("AllowSetForegroundWindow").Call(uintptr(pid))
			_ = windows.CloseHandle(process)
			return
		}
		_ = windows.CloseHandle(process)
	}
}
