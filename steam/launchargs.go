package steam

import (
	"context"
	"log/slog"
	"strings"
	"sync"
	"time"
)

const cefDebugArg = "-cef-enable-debugging"

var (
	launchArgsMu            sync.Mutex
	launchArgs              []string
	haveArgs                bool
	readRunningClientArgs   = runningClientArgs
	readAutostartClientArgs = autostartClientArgs
)

// RememberClientArgs records the options the running Steam client was started
// with so that StartClient can start it again with the same options. Call it
// before asking Steam to exit. It does nothing when Steam is not running or its
// command line cannot be read.
func RememberClientArgs() {
	args, ok := readRunningClientArgs()
	if !ok {
		return
	}
	args = cleanClientArgs(args)
	slog.Debug("Remembering Steam launch options", "count", len(args))
	launchArgsMu.Lock()
	launchArgs, haveArgs = args, true
	launchArgsMu.Unlock()
}

// clientLaunchArgs returns the options to start Steam with: the remembered
// ones, else the ones from the Run registry entry, plus -cef-enable-debugging
// when requested and not already present.
func clientLaunchArgs(withCEF bool) []string {
	launchArgsMu.Lock()
	args, ok := launchArgs, haveArgs
	launchArgsMu.Unlock()
	if !ok {
		args = cleanClientArgs(readAutostartClientArgs())
	}
	return mergeCEFArg(args, withCEF)
}

func mergeCEFArg(args []string, withCEF bool) []string {
	out := append([]string(nil), args...)
	if !withCEF {
		return out
	}
	for _, a := range out {
		if strings.EqualFold(a, cefDebugArg) || strings.EqualFold(a, "--cef-enable-debugging") {
			return out
		}
	}
	return append(out, cefDebugArg)
}

// cleanClientArgs drops arguments that must not be repeated on a restart:
// steam:// URLs and one-shot commands.
func cleanClientArgs(args []string) []string {
	var out []string
	for _, a := range args {
		l := strings.ToLower(a)
		switch {
		case strings.HasPrefix(l, "steam://"), strings.HasPrefix(l, "steam:"):
		case l == "-shutdown", l == "-ifrunning", l == "-exitsteam":
		case !strings.HasPrefix(a, "-"):
		default:
			out = append(out, a)
		}
	}
	return out
}

// ClientExiting reports whether Steam is not running or stops running within
// the grace period.
func ClientExiting(ctx context.Context, grace time.Duration) bool {
	deadline := time.NewTimer(grace)
	defer deadline.Stop()
	ticker := time.NewTicker(500 * time.Millisecond)
	defer ticker.Stop()
	for {
		if !ClientRunning() {
			return true
		}
		select {
		case <-ctx.Done():
			return false
		case <-deadline.C:
			return false
		case <-ticker.C:
		}
	}
}
