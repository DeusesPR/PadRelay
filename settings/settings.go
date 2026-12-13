// Package settings persists the options that can be changed from the tray menu.
package settings

import (
	"encoding/json"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"slices"

	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/helper"
)

const FileName = "padrelay.json"

// Settings is the small file kept in the data directory.
type Settings struct {
	ControllerType  string `json:"controllerType"`
	GyroPassthrough bool   `json:"gyroPassthrough"`
	Overlay         bool   `json:"overlay"`
	Standalone      bool   `json:"standalone"`
	// AutoUpdate enables the once-a-day update check. It defaults to on.
	AutoUpdate bool `json:"autoUpdate"`
	// LastUpdateCheck is the Unix time of the last automatic check attempt.
	LastUpdateCheck int64 `json:"lastUpdateCheck,omitempty"`
}

// Default returns the settings used when no file exists.
func Default() Settings {
	return Settings{ControllerType: "xbox360", Standalone: true, AutoUpdate: true}
}

// Path returns the settings file location in the data directory.
func Path() (string, error) {
	dir, err := helper.GetDataDir()
	if err != nil {
		return "", err
	}
	return filepath.Join(dir, FileName), nil
}

// Load reads path. A missing file yields the defaults and exists=false.
// Unknown or invalid values fall back to the defaults.
func Load(path string) (s Settings, exists bool, err error) {
	s = Default()
	data, err := os.ReadFile(path)
	if errors.Is(err, os.ErrNotExist) {
		return s, false, nil
	}
	if err != nil {
		return s, false, err
	}
	if err := json.Unmarshal(data, &s); err != nil {
		return Default(), true, fmt.Errorf("parse %s: %w", path, err)
	}
	if !slices.Contains(config.ControllerTypes, s.ControllerType) {
		s.ControllerType = Default().ControllerType
	}
	return s, true, nil
}

// Save writes path atomically.
func (s Settings) Save(path string) error {
	data, err := json.MarshalIndent(s, "", "  ")
	if err != nil {
		return err
	}
	if err := os.MkdirAll(filepath.Dir(path), 0o755); err != nil {
		return err
	}
	tmp := path + ".tmp"
	if err := os.WriteFile(tmp, data, 0o644); err != nil {
		return err
	}
	if err := os.Rename(tmp, path); err != nil {
		_ = os.Remove(tmp)
		return err
	}
	return nil
}
