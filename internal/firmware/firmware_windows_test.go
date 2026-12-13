package firmware

import (
	"errors"
	"strings"
	"testing"

	"golang.org/x/sys/windows"
)

func TestSteamSettings(t *testing.T) {
	for _, tc := range []struct {
		name                   string
		tray, consent, missing bool
	}{
		{name: "tray decline", tray: true},
		{name: "tray accept", tray: true, consent: true},
		{name: "tray without Steam", tray: true, consent: true, missing: true},
		{name: "direct button"},
		{name: "direct button without Steam", missing: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var asked, opened, helped bool
			d := dialog{
				message: func(body string, flags uint32) bool {
					if flags == windows.MB_ICONWARNING {
						if !opened || helped || !strings.Contains(body, "Settings → Controller") {
							t.Fatalf("unexpected fallback %q", body)
						}
						helped = true
						return false
					}
					if !tc.tray || asked || flags != windows.MB_ICONINFORMATION|windows.MB_YESNO|windows.MB_DEFBUTTON2 {
						t.Fatalf("expected just one tray confirmation defaulting to No, got %x", flags)
					}
					if !strings.HasPrefix(body, "Open Steam Settings") || !strings.Contains(body, "controller and puck firmware") ||
						!strings.Contains(body, "Select Controller") || strings.Contains(body, "Standalone") || strings.Contains(body, "quit") {
						t.Fatalf("unexpected firmware instructions %q", body)
					}
					asked = true
					return tc.consent
				},
				open: func(uri string) error {
					if opened || tc.tray && (!asked || !tc.consent) || uri != "steam://open/settings" {
						t.Fatalf("unexpected launch %q", uri)
					}
					opened = true
					if tc.missing {
						return errors.New("no Steam handler")
					}
					return nil
				},
			}
			if tc.tray {
				d.confirm()
			} else {
				d.openSettings()
			}
			if asked != tc.tray || opened != (!tc.tray || tc.consent) || helped != tc.missing {
				t.Fatalf("asked=%v, opened=%v, helped=%v", asked, opened, helped)
			}
		})
	}
}
