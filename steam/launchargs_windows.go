//go:build windows

package steam

import (
	"context"
	"strings"
	"time"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"

	"github.com/shirou/gopsutil/v4/process"
)

// runningClientArgs returns the arguments (without the executable) of the main
// running steam.exe, which is the oldest steam.exe process.
func runningClientArgs() ([]string, bool) {
	ctx, cancel := context.WithTimeout(context.Background(), 5*time.Second)
	defer cancel()
	procs, err := process.ProcessesWithContext(ctx)
	if err != nil {
		return nil, false
	}
	var best *process.Process
	var bestCreated int64
	for _, p := range procs {
		name, err := p.NameWithContext(ctx)
		if err != nil || !strings.EqualFold(name, "steam.exe") {
			continue
		}
		created, err := p.CreateTimeWithContext(ctx)
		if err != nil {
			continue
		}
		if best == nil || created < bestCreated {
			best, bestCreated = p, created
		}
	}
	if best == nil {
		return nil, false
	}
	cmdline, err := best.CmdlineWithContext(ctx)
	if err != nil || strings.TrimSpace(cmdline) == "" {
		return nil, false
	}
	return splitCommandLine(cmdline), true
}

// autostartClientArgs returns the arguments of the HKCU Run "Steam" value.
func autostartClientArgs() []string {
	k, err := registry.OpenKey(registry.CURRENT_USER, `Software\Microsoft\Windows\CurrentVersion\Run`, registry.QUERY_VALUE)
	if err != nil {
		return nil
	}
	defer k.Close() // nolint:errcheck
	v, _, err := k.GetStringValue("Steam")
	if err != nil {
		return nil
	}
	return splitCommandLine(v)
}

// splitCommandLine splits a Windows command line and drops the executable.
func splitCommandLine(cmdline string) []string {
	parts, err := windows.DecomposeCommandLine(cmdline)
	if err != nil || len(parts) == 0 {
		return nil
	}
	return parts[1:]
}
