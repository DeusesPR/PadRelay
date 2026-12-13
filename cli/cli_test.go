package cli

import (
	"testing"

	"github.com/alecthomas/kong"
	"padrelay.local/padrelay/settings"
)

// Saved tray settings must reach the real flags, and explicit flags must win.
func TestSavedSettingsFeedFlags(t *testing.T) {
	saved := settings.Settings{ControllerType: "dualsense", GyroPassthrough: true, Overlay: true}
	parse := func(args ...string) CLI {
		var c CLI
		p, err := kong.New(&c, kong.Resolvers(settings.Resolver{S: saved}))
		if err != nil {
			t.Fatal(err)
		}
		if _, err := p.Parse(args); err != nil {
			t.Fatal(err)
		}
		return c
	}

	c := parse()
	if c.PadRelay.DefaultControllerType != "dualsense" || !c.PadRelay.GyroPassthrough || !c.PadRelay.Fullscreen {
		t.Fatalf("saved settings not applied: %+v", c.PadRelay.ControllerEmulation)
	}

	c = parse("--default-controller-type=ns2pro")
	if c.PadRelay.DefaultControllerType != "ns2pro" {
		t.Fatalf("explicit flag lost: %s", c.PadRelay.DefaultControllerType)
	}
}
