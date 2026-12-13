package main

import (
	"os"
	"testing"

	"padrelay.local/padrelay/cli"
	"padrelay.local/padrelay/settings"
)

func TestStartupMarkerLookup(t *testing.T) {
	for _, tc := range []struct {
		name, steamAppID    string
		standalone, noSteam bool
		wantLookups         int
	}{
		{"Standalone", "", true, false, 0},
		{"explicit no Steam", "", false, true, 0},
		{"launched from Steam", "1234", false, false, 0},
		{"Steam Input missing marker", "", false, false, 1},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv("SteamAppId", tc.steamAppID)
			var c cli.CLI
			c.PadRelay.NoSteam = tc.noSteam
			c.PadRelay.WaitForLogin = true
			saved := settings.Default()
			saved.Standalone = tc.standalone
			lookups := 0
			missing := func(string, uint32) (uint32, string, error) {
				lookups++
				return 0, "", os.ErrNotExist
			}
			incomplete := setupIncomplete(&c, saved, missing)
			if lookups != tc.wantLookups || incomplete != (tc.wantLookups == 1) {
				t.Fatalf("missing Steam, setup incomplete=%t, marker lookups=%d", incomplete, lookups)
			}
		})
	}
}
