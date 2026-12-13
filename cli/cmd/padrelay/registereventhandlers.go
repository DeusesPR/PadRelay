package padrelay

import (
	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/event"
	"padrelay.local/padrelay/event/handler"
	"padrelay.local/padrelay/event/handler/gamepadupdated"
	"padrelay.local/padrelay/event/handler/sensorupdated"
	"padrelay.local/padrelay/event/handler/touchpadupdated"
	"padrelay.local/padrelay/sdl"
)

func registerEventHandlers(r event.Router, c *cmd.Context, window *sdl.Window) func() {
	event.RegisterHandler(r, handler.Quit(c))
	event.RegisterHandler(r, handler.GamepadAdded(c))
	event.RegisterHandler(r, handler.GamepadRemoved(c))
	event.RegisterHandler(r, gamepadupdated.GamepadUpdated(c))
	event.RegisterHandler(r, sensorupdated.SensorUpdated(c))
	event.RegisterHandler(r, touchpadupdated.TouchpadDown(c))
	event.RegisterHandler(r, touchpadupdated.TouchpadMotion(c))
	event.RegisterHandler(r, touchpadupdated.TouchpadUp(c))

	if c.Config.KeyboardMouseEmulation {
		return registerKBMForwardHandlers(r, c, window)
	}
	return func() {}
}
