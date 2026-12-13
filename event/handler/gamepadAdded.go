package handler

import (
	"context"
	"log/slog"

	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/sdl"
)

func GamepadAdded(c *cmd.Context) Operation[*sdl.GamepadDeviceEvent] {
	return Operation[*sdl.GamepadDeviceEvent]{
		Event: sdl.EventTypeGamepadAdded,
		Handler: HandleFunc(func(ctx context.Context, ev *sdl.GamepadDeviceEvent) error {
			gpID := sdl.GamepadID(ev.Which)
			dev, err := c.DeviceStore.OpenGamePad(gpID)
			if err != nil {
				slog.Error("Failed to open gamepad", "error", err)
				return err
			}
			if dev == nil {
				slog.Debug("No device for sdlId, skipped")
				return nil
			}

			dev.Lock()
			defer dev.Unlock()

			if dev.SteamVirtualGamepad != nil {
				CreateViiperDevice(ctx, c, gpID, dev)
			}

			return nil
		}),
	}
}
