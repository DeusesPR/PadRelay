package setup

import (
	"context"
	"path/filepath"

	"padrelay.local/padrelay/cefpayloads"
	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/helper"
	"padrelay.local/padrelay/steam"
)

// RealSteam implements Steam on top of the steam package.
type RealSteam struct {
	Config *config.Steam
}

func (r RealSteam) MarkerAppID() (uint32, error) {
	id, _, err := steam.ResolveMarker(r.Config.InstallDir, r.Config.UserID)
	return id, err
}

func (r RealSteam) ClientRunning() bool { return steam.ClientRunning() }

func (r RealSteam) CEFReachable(ctx context.Context) bool {
	return steam.CEFRemoteDebugReachable(ctx, r.Config)
}

func (r RealSteam) EnableCEF() (bool, error) { return steam.EnableCefRemoteDebug(r.Config) }

func (r RealSteam) CreateMarker(ctx context.Context) error {
	exe, err := helper.GetOwnExecutablePath()
	if err != nil {
		return err
	}
	_, err = cefpayloads.NewCreateMarkerShortcut(r.Config).Execute(ctx,
		&cefpayloads.CreateMarkerShortcutArgs{ExePath: filepath.ToSlash(exe)})
	return err
}
