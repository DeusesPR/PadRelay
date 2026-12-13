package padrelay

import (
	"log/slog"

	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/event"
	"padrelay.local/padrelay/event/handler"
	"padrelay.local/padrelay/event/handler/kbmforward"
	"padrelay.local/padrelay/sdl"
)

func registerKBMForwardHandlers(r event.Router, c *cmd.Context, window *sdl.Window) func() {
	devices := &handler.KBMDevices{}

	event.RegisterHandler(r, kbmforward.KeyboardDown(c, devices))
	event.RegisterHandler(r, kbmforward.KeyboardUp(c, devices))
	event.RegisterHandler(r, kbmforward.MouseMotion(c, devices))
	event.RegisterHandler(r, kbmforward.MouseButtonDown(c, devices))
	event.RegisterHandler(r, kbmforward.MouseButtonUp(c, devices))
	event.RegisterHandler(r, kbmforward.MouseWheel(c, devices))
	event.RegisterHandler(r, kbmforward.WindowFocusGained(c, window, devices))
	event.RegisterHandler(r, kbmforward.WindowFocusLost(c, window, devices))
	event.RegisterHandler(r, kbmforward.WindowHidden(c, window, devices))

	if err := window.SetWindowMouseGrab(true); err != nil {
		slog.Error("Failed to enable window mouse grab during KBM handler registration", "error", err)
	}
	if err := window.SetWindowRelativeMouseMode(true); err != nil {
		slog.Error("Failed to enable relative mouse mode during KBM handler registration", "error", err)
	}
	return devices.Close
}
