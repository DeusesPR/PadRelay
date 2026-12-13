package steam

import (
	"errors"
	"log/slog"
	"os"
	"os/exec"
	"path/filepath"

	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/helper"
)

func ExecuteableDir() (string, error) {
	return steamPath()
}

func ClientRunning() bool {
	return steamRunning()
}

// AllowPadRelayCEFLaunch records consent to enable CEF when PadRelay starts Steam.
func AllowPadRelayCEFLaunch() error {
	path, err := cefLaunchConsentPath()
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o700); err != nil {
		return err
	}
	return os.WriteFile(path, nil, 0o600)
}

func cefLaunchConsentPath() (string, error) {
	dir, err := helper.GetDataDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(dir, "steam-cef-consent"), nil
}

func StartClient(cfg *config.Steam) error {
	steamDir := cfg.InstallDir
	if steamDir == "" {
		var err error
		steamDir, err = ExecuteableDir()
		if err != nil {
			return err
		}
	}
	path, err := cefLaunchConsentPath()
	if err != nil {
		return err
	}
	withCEF := false
	if _, err := os.Stat(path); err == nil {
		withCEF = true
	} else if !errors.Is(err, os.ErrNotExist) {
		return err
	}
	args := clientLaunchArgs(withCEF)
	slog.Info("Starting Steam", "cefDebugging", withCEF)
	return startClientProcess(steamDir, args)
}

var startClientProcess = func(steamDir string, args []string) error {
	cmd := exec.Command(filepath.Join(steamDir, "steam.exe"), args...)
	cmd.Dir = steamDir
	if err := cmd.Start(); err != nil {
		return err
	}
	go func() { _ = cmd.Wait() }()
	return nil
}
