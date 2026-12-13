package padrelay

import (
	"context"
	"errors"
	"time"
)

type steamStarter interface {
	ClientRunning() bool
	Start() error
}

// A mode change is a request, not permission to open a closed Steam client.
// Keep the existing Standalone session alive until Steam has actually started.
func prepareSteamInput(ctx context.Context, client steamStarter, ask func(context.Context) (bool, error)) (bool, error) {
	if ctx.Err() != nil {
		return false, nil
	}
	if client.ClientRunning() {
		return true, nil
	}
	ok, err := ask(ctx)
	if err != nil || !ok || ctx.Err() != nil {
		return false, err
	}
	// Steam may have launched while the question was open.
	if client.ClientRunning() {
		return true, nil
	}
	if err := client.Start(); err != nil {
		return false, err
	}
	timeout := time.NewTimer(6 * time.Second)
	defer timeout.Stop()
	poll := time.NewTicker(150 * time.Millisecond)
	defer poll.Stop()
	for !client.ClientRunning() {
		select {
		case <-ctx.Done():
			return false, nil
		case <-timeout.C:
			return false, errors.New("Steam did not start")
		case <-poll.C:
		}
	}
	return ctx.Err() == nil, nil
}
