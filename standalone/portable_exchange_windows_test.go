package standalone

import (
	"os"
	"path/filepath"
	"strings"
	"testing"
)

// A synthetic exchange with the Linux editor. Run via tools/Test-Exchange.ps1.
func TestPortableExchange(t *testing.T) {
	dir := os.Getenv("PADRELAY_EXCHANGE_DIR")
	if dir == "" {
		t.Skip("needs the Linux layout converter")
	}
	t.Setenv("APPDATA", t.TempDir())
	if os.Getenv("PADRELAY_EXCHANGE_READ") != "1" {
		p := newProfile(filepath.Join(dir, "private.exe"))
		p.Title = "Private game title"
		p.Bindings["l4"] = binding{Output: "b", Mode: modeHeld}
		p.Sets = []actionSet{{Name: "Shift", Hold: "back", Bindings: map[string]binding{
			"r4": {Output: "x", Mode: modeRapidHeld, Rate: 13},
		}}}
		p.Axes["right-stick"] = axisOptions{Target: targetRightStick, Curve: curvePrecision, Deadzone: 14, Sensitivity: 135}
		l := layoutFile{Format: layoutFormat, Profile: p}
		if err := l.export(filepath.Join(dir, "Windows.json"), false); err != nil {
			t.Fatal(err)
		}
		return
	}
	l, err := readLayout(filepath.Join(dir, "Linux.json"))
	if err != nil {
		t.Fatal(err)
	}
	p := l.Profile
	if p.Executable != "" || len(p.Aliases) != 0 || p.Title != "" || len(l.Sounds) > 0 || len(l.SteamVDF) > 0 {
		t.Fatal("non-portable metadata")
	}
	if len(p.Sets) != 1 || !strings.EqualFold(p.Sets[0].Name, "shift") || p.Sets[0].Hold != "back" || p.Sets[0].Latch {
		t.Fatal("set shortcut changed")
	}
	b := p.Sets[0].Bindings["r4"]
	if b.Mode != modeRapidHeld || b.Rate != 13 || b.Output != "x" || p.Bindings["l4"].Output != "b" || p.Bindings["r5"].Output != "a" {
		t.Fatalf("lost bindings: %+v", p)
	}
	a := p.Axes["right-stick"]
	if a.Deadzone != 14 || a.Sensitivity != 135 || a.Curve != curvePrecision {
		t.Fatal("changed stick tuning")
	}
}
