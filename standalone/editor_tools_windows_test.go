package standalone

import (
	"path/filepath"
	"testing"
	"time"
)

func TestEditorHistoryAndGameRestore(t *testing.T) {
	const game = "C:\\Games\\Sample.exe"
	e := hiddenEditor(t, profileSet{Default: newProfile(""), Games: []profile{newProfile(game)}})
	e.followGame(game)
	if e.profile != 1 {
		t.Fatal("clean editor stayed on default")
	}
	check := func(want string) {
		t.Helper()
		if got := e.profiles.at(1).binding(sourceIndex["a"]).Output; got != want {
			t.Fatalf("got %q, want %q", got, want)
		}
	}
	change := func(id int) {
		e.canvas.onSelect("a")
		e.command(id, 0)
		e.command(doneButton, 0)
		e.syncDraft()
	}
	change(quickB)
	e.followGame("")
	if e.profile != 1 {
		t.Fatal("lost dirty game")
	}
	check("b")
	change(quickY)
	check("y")
	e.stepHistory(false)
	check("b")
	e.stepHistory(false)
	check("a")
	if e.hasChanges() {
		t.Fatal("undo to original should be clean")
	}
	e.stepHistory(true)
	check("b")
	change(quickX)
	e.stepHistory(true)
	check("x")
	e.stepHistory(false)
	e.stepHistory(false)
	e.followGame("")
	if e.profile != 0 {
		t.Fatal("failed to return to default")
	}
}

func TestEditorHistoryBound(t *testing.T) {
	e := editor{profiles: profileSet{Default: newProfile("")}}
	for i := 0; i < 80; i++ {
		e.profiles.Default.Bindings["a"] = binding{Output: []string{"b", "x"}[i%2]}
		e.recordDraft()
	}
	if len(e.history.states) != 40 || e.history.at != 39 {
		t.Fatal("unexpected history limit")
	}
}

func TestPlayerCalibrationRoundTripAndLiveTest(t *testing.T) {
	p := profileSet{Default: newProfile("")}
	p.Calibration[1].Sticks[0].X = .1
	path := filepath.Join(t.TempDir(), profilesFile)
	if err := p.save(path); err != nil {
		t.Fatal(err)
	}
	got, err := loadProfiles(path)
	if err != nil || got.Calibration != p.Calibration {
		t.Fatalf("calibration round trip: %v", err)
	}
	d, err := startCalibratedTest(got.Default, nil, got.Calibration)
	if err != nil {
		t.Fatal(err)
	}
	defer d.stop()
	for slot := range maxPlayers {
		s := previewSession()
		s.slot = slot
		s.previewDraft(time.Now())
		if s.test == nil || s.test.engine.cal != got.Calibration[slot] {
			t.Fatalf("wrong calibration on player %d", slot+1)
		}
		s.detachTest()
	}
	p.Calibration[0].Sticks[0].X = 1
	if p.validate() == nil {
		t.Fatal("unsafe calibration accepted")
	}
}
