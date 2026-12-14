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
	advanced := map[string]binding{
		"lg-touch":   {Output: "key-32", Also: "mouse-left", Mode: modeDouble, Delay: 360},
		"quick":      {Output: "open-editor", Mode: modeHeld},
		"rpad-touch": {Output: "key-65", Mode: modeLong, Delay: 400},
		"rt-soft":    {Output: "mouse-right", Mode: modeHeld},
		"rt":         {Output: "rt", Mode: modeRapidToggle, Rate: 18},
		"up":         {Output: "wheel-up", Mode: modeRelease},
	}
	if os.Getenv("PADRELAY_EXCHANGE_READ") != "1" {
		p := newProfile(filepath.Join(dir, "private.exe"))
		for key, b := range advanced {
			p.Bindings[key] = b
		}
		p.Axes["gyro"] = axisOptions{Target: targetMouse, Curve: curveLinear, Sensitivity: 125, Activation: "lb"}
		p.Axes["right-pad"] = axisOptions{Target: targetMouse, Curve: curveLinear, Sensitivity: 110}
		p.Axes["right-trigger"] = axisOptions{Target: targetOff, Curve: curveLinear, Sensitivity: 100, Soft: 20, Threshold: 75}
		p.Title = "Private game title"
		p.Bindings["l4"] = binding{Output: "b", Mode: modeHeld}
		p.Sets = []actionSet{{Name: "Shift", Hold: "back", Second: "rb", HoldMS: 300, Bindings: map[string]binding{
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
	for key, expected := range advanced {
		got := p.Bindings[key]
		if got.Output != expected.Output || got.Mode != expected.Mode || got.Also != expected.Also || got.Delay != expected.Delay || expected.Rate != 0 && got.Rate != expected.Rate {
			t.Errorf("%s changed from %+v to %+v", key, expected, got)
		}
	}
	if g := p.Axes["gyro"]; g.Target != targetMouse || g.Sensitivity != 125 || g.Activation != "lb" {
		t.Error("lost gyro settings")
	}
	if p.Axes["right-pad"].Target != targetMouse || p.Axes["right-trigger"].Soft != 20 || p.Axes["right-trigger"].Threshold != 75 || p.Sets[0].Second != "rb" || p.Sets[0].HoldMS != 300 {
		t.Error("lost trigger, mouse, chord or timing settings")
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
