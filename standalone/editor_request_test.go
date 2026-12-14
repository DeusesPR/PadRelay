package standalone

import (
	"testing"
	"time"

	"padrelay.local/padrelay/input"
)

func TestEditorRequest(t *testing.T) {
	p := newProfile("")
	p.Bindings["guide"] = binding{Output: "open-editor", Mode: modeHeld}
	if err := p.validate(); err != nil {
		t.Fatal(err)
	}
	data, err := (layoutFile{Format: layoutFormat, Title: "Menu", Profile: p}).encode()
	if err != nil {
		t.Fatal(err)
	}
	saved, err := decodeLayout(data)
	if err != nil || saved.Profile.Bindings["guide"] != p.Bindings["guide"] {
		t.Fatalf("editor binding did not round-trip: %v", err)
	}
	calls := 0
	group := &controllerGroup{openEditor: func() { calls++ }}
	s := session{engine: newEngine(saved.Profile), group: group, device: &input.Device{}}
	now := time.Now()
	button := sourceIndex["guide"]
	press := func(down bool) { s.engine.setButton(button, down, now) }
	check := func(want int) {
		t.Helper()
		s.play(t.Context(), now)
		out := s.last
		out.editor = false
		if calls != want || out != (report{}) {
			t.Fatalf("got %d requests, want %d, external output %+v", calls, want, out)
		}
	}
	press(true)
	check(1)
	press(true)
	check(1)
	press(false)
	check(1)
	press(true)
	press(false)
	check(2)

	// A delay leaves the tap available. Reaching it consumes the press.
	p.Sets = []actionSet{{Name: "Flight", Hold: "guide", HoldMS: 250, Notice: 4}}
	s.engine = newEngine(p)
	press(true)
	check(2)
	now = now.Add(100 * time.Millisecond)
	press(false)
	check(3)
	now = now.Add(time.Second)
	check(3)
	press(true)
	now = now.Add(250 * time.Millisecond)
	s.engine.output(now)
	if s.engine.activeSet != 1 {
		t.Fatal("hold should switch sets")
	}
	press(false)
	check(3)

	// Test renders the mapped action without dispatching a UI request.
	preview := newEngine(p)
	preview.setButton(button, true, now)
	preview.setButton(button, false, now.Add(time.Millisecond))
	out, _ := preview.output(now.Add(2 * time.Millisecond))
	if label := (testOutput{report: out}).label(); label != "Open PadRelay editor" || calls != 3 {
		t.Fatalf("preview %q, requests %d", label, calls)
	}
}

func TestEditorRequestOnlyOnFreshPress(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Flight", Hold: "lb", Bindings: map[string]binding{
		"a": {Output: "open-editor", Mode: modeHeld},
	}}}
	e := newEngine(p)
	now := time.Now()
	e.setButton(sourceIndex["a"], true, now)
	e.setButton(sourceIndex["lb"], true, now)
	if out, _ := e.output(now); e.editorRequested || out.editor {
		t.Fatal("held input opened editor on set change")
	}
	e.setButton(sourceIndex["a"], false, now)
	e.setButton(sourceIndex["a"], true, now)
	if !e.editorRequested {
		t.Fatal("fresh press ignored")
	}
	for _, b := range []binding{
		{Output: "open-editor", Mode: modeRapidHeld, Rate: 10},
		{Output: "open-editor", Mode: modeHeld, Also: "a"},
		{Output: "a", Mode: modeHeld, Also: "open-editor"},
	} {
		p.Bindings["b"] = b
		if p.validate() == nil {
			t.Fatalf("accepted %+v", b)
		}
	}
}

func TestReturnToPlayGuards(t *testing.T) {
	e := &editor{canvas: &controllerMap{}}
	if !e.canReturnToPlay() {
		t.Fatal("ordinary edit should allow returning to play")
	}
	for name, blocked := range map[string]*bool{
		"test": &e.testing, "pick": &e.picking, "key": &e.listening,
		"shortcut": &e.activating, "prompt": &e.asking, "inactive": &e.inactive,
		"modal": &e.disabled, "dropdown": &e.dropdown, "minimized": &e.canvas.suspended,
	} {
		*blocked = true
		if e.canReturnToPlay() {
			t.Errorf("unexpected minimize during %s", name)
		}
		*blocked = false
	}
	requests := 0
	i := sourceIndex["guide"]
	s := session{group: &controllerGroup{minimizeEditor: func() { requests++ }}, returnButtons: 1 << i, returnHeld: 1 << i}
	s.returnButton(i, true)
	s.returnButton(i, false)
	s.test = &testRun{}
	s.returnButton(i, true)
	s.test = nil
	s.returnButton(i, true)
	s.returnButton(i, false)
	if requests != 0 {
		t.Fatal("opening press or Test escaped to gameplay")
	}
	s.returnButton(i, true)
	s.returnButton(i, true)
	if requests != 1 {
		t.Fatalf("expected one return on a fresh press, got %d", requests)
	}
}
