package handler

import (
	"context"

	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/sdl"
)

func GamepadRemoved(c *cmd.Context) Operation[*sdl.GamepadDeviceEvent] {
	return Operation[*sdl.GamepadDeviceEvent]{
		Event: sdl.EventTypeGamepadRemoved,
		Handler: HandleFunc(func(_ context.Context, ev *sdl.GamepadDeviceEvent) error {
			err := c.DeviceStore.CloseGamePad(sdl.GamepadID(ev.Which))
			return err
		}),
	}
}
