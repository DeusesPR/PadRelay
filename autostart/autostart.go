// Package autostart manages PadRelay's "start with Windows" Run key value.
package autostart

import (
	"fmt"
	"os"

	"golang.org/x/sys/windows/registry"
)

const (
	runKey    = `Software\Microsoft\Windows\CurrentVersion\Run`
	valueName = "PadRelay"
	// Args is what the installer passes as well.
	Args = "--steam.wait-for-login"
)

// Command is the Run key value for the executable exe.
func Command(exe string) string {
	return fmt.Sprintf(`"%s" %s`, exe, Args)
}

// Enabled reports whether the Run key value exists.
func Enabled() bool {
	k, err := registry.OpenKey(registry.CURRENT_USER, runKey, registry.QUERY_VALUE)
	if err != nil {
		return false
	}
	defer k.Close() //nolint:errcheck
	_, _, err = k.GetStringValue(valueName)
	return err == nil
}

// Set adds or removes the Run key value.
func Set(enabled bool) error {
	k, err := registry.OpenKey(registry.CURRENT_USER, runKey, registry.SET_VALUE)
	if err != nil {
		return err
	}
	defer k.Close() //nolint:errcheck
	if !enabled {
		if err := k.DeleteValue(valueName); err != nil && err != registry.ErrNotExist {
			return err
		}
		return nil
	}
	exe, err := os.Executable()
	if err != nil {
		return err
	}
	return k.SetStringValue(valueName, Command(exe))
}
