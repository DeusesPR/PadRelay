package handler

import (
	"context"
	"log/slog"
	"time"

	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/sdl"
	"padrelay.local/padrelay/steam"
)

// steamExitGrace is how long a quit request is held back to see whether Steam
// is exiting, which also asks its overlay-hooked processes to quit.
const steamExitGrace = 30 * time.Second

func Quit(c *cmd.Context) Operation[sdl.Event] {
	return Operation[sdl.Event]{
		Event: sdl.EventTypeQuit,
		Handler: HandleFunc(
			func(ctx context.Context, _ sdl.Event) error {
				slog.Warn("SDL quit event received")
				if c.Config.NoSteam {
					slog.Warn("Shutting down: SDL quit event")
					c.QuitFn()
					return nil
				}
				// Decide off the SDL thread so input keeps flowing meanwhile.
				go func() {
					if steam.ClientExiting(ctx, steamExitGrace) {
						slog.Warn("Ignoring SDL quit event: Steam is exiting; PadRelay keeps running and waits for Steam to return")
						return
					}
					slog.Warn("Shutting down: SDL quit event while Steam is running")
					c.QuitFn()
				}()
				return nil
			},
		),
	}
}
