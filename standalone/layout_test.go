package standalone

import (
	"bytes"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"padrelay.local/padrelay/sdl"
)

const steamSample = `// sample
controller_mappings {
 title "Offline test"
 actions { Alternate { title "Alternate" } }
 group { id 1 mode switches inputs {
 button_escape { activators {
 Full_Press {bindings {binding "xinput_button start, , "}}
 Long_Press {bindings {binding "controller_action CHANGE_PRESET 2 1 1, , "}}
 }}
 }}
 group { id 2 mode switches inputs {
 button_escape {activators { Long_Press {bindings {binding "controller_action CHANGE_PRESET 1 1 1, , "}} }}
 }}
 group {id 3 mode trigger inputs {
 click {activators {Full_Press { bindings {binding "xinput_button TRIGGER_LEFT"} settings {hold_repeats 1 repeat_rate 32}}}}
 edge {activators {Long_Press { bindings {binding "xinput_button TRIGGER_LEFT"} settings {long_press_time 0}}}}
 }}
 group {id 4 mode four_buttons inputs {
 button_a {activators {Full_Press {bindings {binding "key_press space" binding "mouse_button left"}}}}
 button_b {activators {Full_Press {bindings {binding "game_action foo jump"}}}}
 }}
 preset {id 0 name Default group_source_bindings {1 "switch active" 3 "left_trigger inactive" 4 "button_diamond active"}}
 preset {id 1 name Alternate group_source_bindings {2 "switch active" 3 "left_trigger active"}}
}`

func TestSteamLongDisplayNames(t *testing.T) {
	title := strings.Repeat("🚙", 135)
	raw := strings.Replace(steamSample, "Offline test", title, 1)
	raw = strings.Replace(raw, "title \"Alternate\"", "title \"Next\u202eset\tname\"", 1)
	l, err := convertSteam([]byte(raw))
	if err != nil {
		t.Fatal(err)
	}
	if l.Title != strings.Repeat("🚙", 128) || len(l.Profile.Sets) != 1 || l.Profile.Sets[0].Name != "Next set name" {
		t.Fatalf("loadable layout lost its display names: %q %+v", l.Title, l.Profile.Sets)
	}
	if string(l.SteamVDF) != raw {
		t.Fatal("display sanitization changed the original Steam document")
	}
}

func TestSteamPortable(t *testing.T) {
	raw := []byte(steamSample)
	l, err := convertSteam(raw)
	if err != nil {
		t.Fatal(err)
	}
	if l.Profile.Bindings["lt"].Output != "" || !strings.Contains(l.report(), "game_action") || l.Profile.Bindings["b"].Output != "" {
		t.Fatal(l.report())
	}
	if b := l.Profile.Bindings["a"]; b.Output != "key-32" || b.Also != "mouse-left" {
		t.Fatal(b)
	}
	dir := t.TempDir()
	l.Profile.Executable = "private.exe"
	file, err := l.saveCopy(dir)
	if err != nil {
		t.Fatal(err)
	}
	saved, err := readLayout(file)
	if err != nil {
		t.Fatal(err)
	}
	if !bytes.Equal(saved.SteamVDF, raw) || saved.Profile.Executable != "" || saved.report() != l.report() {
		t.Fatal("portable copy changed")
	}
	if len(findLayouts(dir, "")) != 1 {
		t.Fatal("offline discovery failed")
	}
	e := newEngine(saved.Profile)
	now := time.Now()
	menu := func(down bool) { e.setButton(sourceIndex["start"], down, now) }
	tick := func(ms int) report {
		now = now.Add(time.Duration(ms) * time.Millisecond)
		r, _ := e.output(now)
		return r
	}
	menu(true)
	tick(100)
	menu(false)
	if tick(0).pad.Buttons == 0 || tick(60).pad.Buttons != 0 {
		t.Fatal("short press")
	}
	menu(true)
	tick(500)
	menu(false)
	if e.activeSet != 1 {
		t.Fatal("long press")
	}
	e.setAxis(sdl.GamepadAxisLeftTrigger, 16000, now)
	if tick(0).pad.LT != 255 || tick(60).pad.LT != 255 {
		t.Fatal("soft press")
	}
	e.setAxis(sdl.GamepadAxisLeftTrigger, 32000, now)
	if tick(0).pad.LT != 255 || tick(50).pad.LT != 0 || tick(50).pad.LT != 255 {
		t.Fatal("full press")
	}
	menu(true)
	tick(500)
	menu(false)
	if e.activeSet != 0 || tick(0).pad.LT != 0 {
		t.Fatal("return to base")
	}
}
func TestRejectInvalidLayout(t *testing.T) {
	for _, v := range []string{"", steamSample[:len(steamSample)-1], "controller_mappings { title \"oops }", strings.Repeat("a {", 90), "controller_mappings { }"} {
		if _, err := convertSteam([]byte(v)); err == nil {
			t.Fatal(v)
		}
	}
	path := filepath.Join(t.TempDir(), "invalid.json")
	for _, raw := range []string{`{}`, `{"format":"padrelay-layout-1","Profile":{"executable":"a.exe"}}`, `{"format":"padrelay-layout-1","Profile":{"bindings":{"a":{"mode":"rapid-held","output":"x"}}}}`} {
		if err := os.WriteFile(path, []byte(raw), 0600); err != nil {
			t.Fatal(err)
		}
		if _, err := readLayout(path); err == nil {
			t.Fatal(raw)
		}
	}
}
func TestMouseStickAndClickDirections(t *testing.T) {
	p := newProfile("")
	for id, target := range map[string]axisTarget{"left-stick": targetDPad, "right-stick": targetMouse, "left-pad": targetClickPad} {
		p.Axes[id] = axisOptions{Target: target, Curve: curveLinear, Sensitivity: 100, Deadzone: 20}
	}
	p.Bindings["ls-up"] = binding{Output: steamOutput("key_press", "w"), Mode: modeHeld}
	p.Bindings["lb"] = binding{Output: steamOutput("mouse_wheel", "scroll_up"), Mode: modeEdges}
	if err := p.validate(); err != nil {
		t.Fatal(err)
	}
	e := newEngine(p)
	now := time.Now()
	e.setAxis(sdl.GamepadAxisLeftY, -32000, now)
	e.setAxis(sdl.GamepadAxisRightX, 32000, now)
	e.setPad(0, true, vector{x: 1}, now)
	e.setButton(sourceIndex["lb"], true, now)
	r, next := e.output(now)
	if r.pad.Buttons != 0 || r.keys[1] == 0 || r.mouse != 32 || next.IsZero() {
		t.Fatal(r)
	}
	e.setButton(sourceIndex["lpad-click"], true, next)
	r, _ = e.output(next)
	x, _ := e.takeMotion()
	if r.pad.Buttons == 0 || x <= 0 {
		t.Fatal(r, x)
	}
	now = now.Add(50 * time.Millisecond)
	e.setButton(sourceIndex["lpad-click"], false, now)
	e.setAxis(sdl.GamepadAxisLeftY, 0, now)
	e.setAxis(sdl.GamepadAxisRightX, 0, now)
	r, next = e.output(now)
	if r != (report{}) || !next.IsZero() {
		t.Fatal(r, next)
	}
	e.setButton(sourceIndex["lb"], false, now)
	r, _ = e.output(now)
	if r.mouse != 32 {
		t.Fatal("release pulse")
	}
}
