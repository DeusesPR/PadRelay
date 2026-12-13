package padrelay

import (
	"context"
	"log/slog"
	"time"

	"padrelay.local/padrelay/input/steaminputbindings"
	"padrelay.local/padrelay/steam"
)

const (
	steamPollInterval = 5 * time.Second
	steamLoginTimeout = 3 * time.Minute
	steamSettleDelay  = 5 * time.Second
)

// watchSteam keeps PadRelay running when Steam exits or restarts. When Steam
// returns and a user is logged in, the Steam Input layout is forced again.
func (s *PadRelay) watchSteam(ctx context.Context, enforcer steaminputbindings.Enforcer, forceLayout bool) {
	running := steam.ClientRunning()
	ticker := time.NewTicker(steamPollInterval)
	defer ticker.Stop()
	for {
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
		now := steam.ClientRunning()
		switch {
		case running && !now:
			slog.Warn("Steam exited; PadRelay keeps running and waits for Steam to return")
		case !running && now:
			slog.Warn("Steam is running again")
			if !s.waitForSteamLogin(ctx) {
				running = now
				continue
			}
			if forceLayout {
				if err := enforcer.ForceOwnAppID(); err != nil {
					slog.Error("Failed to force SteamInput layout after Steam returned", "error", err)
				}
			}
		}
		running = now
	}
}

func (s *PadRelay) waitForSteamLogin(ctx context.Context) bool {
	ctx, cancel := context.WithTimeout(ctx, steamLoginTimeout)
	defer cancel()
	ticker := time.NewTicker(time.Second)
	defer ticker.Stop()
	for {
		if id, err := steam.ActiveUserID(); err == nil && id != 0 && steam.ClientRunning() {
			break
		}
		select {
		case <-ctx.Done():
			return false
		case <-ticker.C:
		}
	}
	select {
	case <-ctx.Done():
		return false
	case <-time.After(steamSettleDelay):
		return true
	}
}
