package setup

import (
	"context"

	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/helper"
	"padrelay.local/padrelay/steam"
)

// RealSteamControl implements SteamControl.
type RealSteamControl struct {
	Config *config.Steam
}

func (RealSteamControl) ClientRunning() bool { return steam.ClientRunning() }

// Exit remembers Steam's launch options, then asks it to shut down.
func (RealSteamControl) Exit() error {
	steam.RememberClientArgs()
	return helper.OpenURL("steam://exit")
}
func (r RealSteamControl) Start() error { return steam.StartClient(r.Config) }
func (RealSteamControl) LoggedIn() bool {
	id, err := steam.ActiveUserID()
	return err == nil && id != 0
}
func (RealSteamControl) AllowCEFLaunch() error { return steam.AllowPadRelayCEFLaunch() }

// CEFReady is true when the CEF enable file exists and the port answers.
func (r RealSteamControl) CEFReady(ctx context.Context) bool {
	present, err := steam.CEFRemoteDebugEnableFilePresent(r.Config)
	return err == nil && present && steam.CEFRemoteDebugReachable(ctx, r.Config)
}
