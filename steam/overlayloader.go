package steam

import (
	"log/slog"
	"path"

	"padrelay.local/padrelay/helper"
)

func LoadOverlay(steamDir string) error {
	if launchedViaSteam, _ := LaunchedViaSteam(); launchedViaSteam {
		return ErrOverlayLoadLaunchedViaSteam
	}

	if !steamRunning() {
		return ErrSteamNotRunning
	}

	if steamDir == "" {
		var err error
		steamDir, err = steamPath()
		if err != nil {
			return err
		}
	}

	overlayPath := path.Join(steamDir, "GameOverlayRenderer64.dll")
	slog.Debug("Attempting to load steamoverlay", "path", overlayPath)
	err := helper.LoadLib(overlayPath)
	if err != nil {
		return err
	}

	slog.Info("Successfully loaded steam overlay")

	return nil
}
