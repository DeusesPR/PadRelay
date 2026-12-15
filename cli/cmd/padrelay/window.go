package padrelay

import (
	"log/slog"

	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/sdl"
	"padrelay.local/padrelay/sdl/extras"
	"padrelay.local/padrelay/windows"
)

// createWindow creates the hidden, transparent window and renderer. The window
// only becomes visible (as a fullscreen overlay host) when the Steam overlay
// is enabled.
func (s *PadRelay) createWindow() (*sdl.Window, sdl.Renderer, error) {
	if err := sdl.Init(sdl.InitFlagVideo); err != nil {
		slog.Error("Failed to init SDL", "error", err)
		return nil, nil, err
	}

	// Let SDL choose the renderer. The Windows build excludes Vulkan.
	flags := sdl.WindowFlagTransparent | sdl.WindowFlagHidden | sdl.WindowFlagBorderless
	window, renderer, err := sdl.CreateWindowAndRenderer("PadRelay", 1280, 720, flags)
	if err != nil {
		slog.Error("Failed to create window", "error", err)
		sdl.Quit()
		return nil, nil, err
	}

	if err := windows.SetDWMPassiveUpdateMode(window); err != nil {
		slog.Error("Failed to enable DWM passive update mode", "error", err)
	}
	logIf("set window icon", windows.SetApplicationWindowIcon(window.GetPointerProperty(sdl.WindowPointerPropertyWin32HWND)))

	if err := renderer.SetRenderDrawColor(0, 0, 0, 0); err != nil {
		slog.Error("Failed to set render draw color", "error", err)
		renderer.Destroy()
		window.Destroy()
		sdl.Quit()
		return nil, nil, err
	}
	return window, renderer, nil
}

// setOverlay shows or hides the transparent fullscreen window that hosts the
// Steam overlay. It is safe to call from any goroutine.
func (s *PadRelay) setOverlay(c *cmd.Context, enabled bool) {
	c.Config.Lock()
	kbm := c.Config.KeyboardMouseEmulation
	c.Config.Unlock()

	c.WindowDispatcher.Schedule(func(w *sdl.Window) {
		if !enabled {
			logIf("set window fullscreen", w.SetWindowFullscreen(false))
			logIf("set window always on top", w.SetWindowAlwaysOnTop(false))
			w.HideWindow()
			slog.Info("Steam overlay window disabled")
			return
		}
		w.ShowWindow()
		// Click-through unless keyboard/mouse forwarding needs the pointer.
		logIf("set cursor hit test", extras.SetCursorHitTest(w, kbm))
		c.WindowDispatcher.Schedule(func(w *sdl.Window) {
			logIf("set window fullscreen", w.SetWindowFullscreen(true))
			logIf("set window always on top", w.SetWindowAlwaysOnTop(true))
			logIf("set window resizable", w.SetWindowResizable(false))
			logIf("set window bordered", w.SetWindowBordered(false))
			slog.Info("Steam overlay window enabled")
		})
	})
}

func logIf(what string, err error) {
	if err != nil {
		slog.Debug("Window operation failed", "operation", what, "error", err)
	}
}
