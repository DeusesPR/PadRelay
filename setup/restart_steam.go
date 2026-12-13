package setup

import (
	"context"
	"errors"
	"log/slog"
	"time"
)

// SteamControl is what RestartSteam needs from the Steam client.
type SteamControl interface {
	ClientRunning() bool
	// Exit asks Steam to shut down.
	Exit() error
	// Start launches Steam, with CEF remote debugging enabled.
	Start() error
	LoggedIn() bool
	// AllowCEFLaunch records the user's consent to start Steam with CEF debugging.
	AllowCEFLaunch() error
	// CEFReady reports whether Steam's CEF enable file exists and the CEF
	// debugging port is reachable, in which case no restart is needed.
	CEFReady(ctx context.Context) bool
}

// RestartTimings controls the waits in RestartSteam.
type RestartTimings struct {
	Poll       time.Duration
	Attempts   int
	AfterStart time.Duration
	AfterLogin time.Duration
	SleepFunc  func(context.Context, time.Duration) bool
}

// DefaultRestartTimings matches the previous settings page behaviour.
func DefaultRestartTimings() RestartTimings {
	return RestartTimings{Poll: time.Second, Attempts: 30, AfterStart: 15 * time.Second, AfterLogin: 5 * time.Second}
}

func (t RestartTimings) sleep(ctx context.Context, d time.Duration) bool {
	if t.SleepFunc != nil {
		return t.SleepFunc(ctx, d)
	}
	select {
	case <-ctx.Done():
		return false
	case <-time.After(d):
		return true
	}
}

func (t RestartTimings) until(ctx context.Context, cond func() bool) bool {
	for range t.Attempts {
		if cond() {
			return true
		}
		if !t.sleep(ctx, t.Poll) {
			return false
		}
	}
	return cond()
}

// RestartSteam closes Steam, starts it again with CEF remote debugging and
// waits until a user is logged in. It is only called after the user clicked
// "Restart Steam to finish setup".
func RestartSteam(ctx context.Context, c SteamControl, t RestartTimings) error {
	if c.CEFReady(ctx) {
		slog.Info("Steam already has CEF debugging enabled, not restarting it")
		return nil
	}
	slog.Info("Restarting Steam to finish PadRelay setup")
	if err := c.AllowCEFLaunch(); err != nil {
		slog.Error("Could not record consent to start Steam with CEF debugging", "error", err)
		return err
	}
	if c.ClientRunning() {
		if err := c.Exit(); err != nil {
			slog.Error("Could not ask Steam to exit", "error", err)
			return err
		}
	}
	if !t.until(ctx, func() bool { return !c.ClientRunning() }) {
		err := errors.New("steam did not shut down within the expected time")
		slog.Error("Steam restart failed", "error", err)
		return err
	}
	if err := c.Start(); err != nil {
		slog.Error("Could not start Steam", "error", err)
		return err
	}
	if !t.until(ctx, c.ClientRunning) {
		err := errors.New("steam did not start within the expected time")
		slog.Error("Steam restart failed", "error", err)
		return err
	}
	t.sleep(ctx, t.AfterStart)
	if !t.until(ctx, c.LoggedIn) {
		err := errors.New("user did not log in within the expected time")
		slog.Error("Steam restart failed", "error", err)
		return err
	}
	t.sleep(ctx, t.AfterLogin)
	slog.Info("Steam is back")
	return nil
}
