package settings

import "github.com/alecthomas/kong"

// Resolver feeds the saved tray settings to kong as defaults. Flags and
// environment variables given explicitly still win, because kong only
// resolves flags that were not set.
type Resolver struct{ S Settings }

func (r Resolver) Validate(*kong.Application) error { return nil }

func (r Resolver) Resolve(_ *kong.Context, _ *kong.Path, flag *kong.Flag) (any, error) {
	switch flag.Name {
	case "default-controller-type":
		return r.S.ControllerType, nil
	case "gyro-passthrough":
		return r.S.GyroPassthrough, nil
	case "window.fullscreen":
		return r.S.Overlay, nil
	}
	return nil, nil
}
