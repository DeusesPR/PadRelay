package standalone

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"
)

func TestEditorTestThenSaveAndUndo(t *testing.T) {
	e := hiddenEditor(t, profileSet{Default: newProfile("")})
	var saved profileSet
	saves := 0
	e.save = func(p profileSet) error {
		saves++
		saved = p.clone()
		return p.validate()
	}
	e.canvas.onSelect("b")
	if e.dirty {
		t.Fatal("selecting B changed the profile")
	}
	e.command(quickX, 0)
	e.syncDraft()
	if !e.dirty || saves != 0 || windowText(e.style.control(summaryLabel)) != "B is mapped to Xbox X." {
		t.Fatal("incorrect draft summary")
	}
	e.command(testButton, 0)
	e.simulatePress("b")
	if saves != 0 || !e.testing || !e.sample.simulated || e.sample.samples != 0 || e.sample.input != "B" || e.sample.output != "Xbox X" || e.canvas.active != 1<<sourceIndex["b"] {
		t.Fatalf("draft test did not reflect the new mapping: %+v, mask=%x", e.sample, e.canvas.active)
	}
	if caption := windowText(e.style.control(testPanel)); !strings.Contains(caption, "Simulated input B. Mapped action Xbox X.") {
		t.Errorf("test result is missing from the native control: %s", caption)
	}
	e.simulateRelease()
	if e.canvas.active != 0 || !e.sample.recent {
		t.Fatal("release should leave only the last result")
	}
	e.command(saveProfiles, 0)
	if saves != 1 || !e.testing || e.dirty || !e.justSaved || saved.Default.binding(sourceIndex["b"]).Output != "x" {
		t.Fatal("save lost the draft or left the test")
	}
	e.command(returnToEdit, 0)
	if !e.detail || parts[e.part].id != "b" || requestedTest.Load() != nil {
		t.Fatal("leaving test lost the selected control or kept a test alive")
	}
	e.command(quickY, 0)
	e.syncDraft()
	if !e.dirty || saved.Default.binding(sourceIndex["b"]).Output != "x" {
		t.Fatal("draft changed the saved snapshot")
	}
	e.revertChanges()
	if e.dirty || e.detail || e.canvas.labels["b"] != "Xbox X" || saves != 1 {
		t.Fatal("undo did not restore the most recent save")
	}
}

func TestEditorToolbarUsesMatchingEdges(t *testing.T) {
	e := hiddenEditor(t, profileSet{Default: newProfile("")})
	s := e.style
	rect := func(id int) editorRect { return s.fieldRect(s.control(id)).inset(s.px(6)) }
	for _, group := range [][2]int{{profileList, addGameButton}, {setList, newSet}} {
		a, b := rect(group[0]), rect(group[1])
		if a.right != b.left || a.top != b.top || a.bottom != b.bottom {
			t.Errorf("unaligned pair %v: %v/%v", group, a, b)
		}
		v := rect(frontButton)
		if d := (a.bottom + a.top) - (v.bottom + v.top); d > 1 || d < -1 {
			t.Errorf("wrong vertical center %d", d)
		}
	}
}

func TestPerGameDraftAndPortableCopy(t *testing.T) {
	p := newProfile("")
	p.Bindings["b"] = binding{Output: "x", Mode: modeHeld}
	p.Sets = []actionSet{{Name: "Drive", Hold: "back", Bindings: map[string]binding{"r5": {Output: "a", Mode: modeHeld}}, Axes: map[string]axisOptions{}}}
	e := &editor{ctx: context.Background(), profiles: profileSet{Default: p}}
	exe := filepath.Join(t.TempDir(), "A [game].exe")
	game := e.profiles.addGame(0, exe, "  Midnight Rally ")
	gp := e.profiles.at(game)
	gp.Sets[0].Bindings["r5"] = binding{Output: "b", Mode: modeHeld}
	delete(gp.Bindings, "b")
	gp.Axes[axisSources[leftStick].id] = gp.axis(leftStick)
	gp.Sets[0].Axes[axisSources[rightStick].id] = gp.axis(rightStick)
	if p.Bindings["b"].Output != "x" || p.Sets[0].Bindings["r5"].Output != "a" || len(p.Axes)+len(p.Sets[0].Axes) != 0 {
		t.Fatal("game shares mutable settings with the default")
	}
	if i := e.profiles.addGame(0, strings.ToUpper(exe), "New name"); i != game || len(e.profiles.Games) != 1 || gp.displayName() != "Midnight Rally" || gp.Sets[0].Bindings["r5"].Output != "b" {
		t.Fatal("adding an existing game overwrote it")
	}
	e.profile = game
	dir := filepath.Join(t.TempDir(), "[layouts]")
	l := e.layoutLibrary(dir)
	hiddenDialog(t, l, libraryTemplate(), layoutProc)
	if l.style.selectedTab != layoutCurrent || l.pending != nil {
		t.Fatal("saving started a background scan")
	}
	const title = "Test / Racing: 1"
	l.text(layoutName, title)
	l.saveNamedLayout()
	select {
	case x := <-l.pending:
		l.files[layoutOffline] = x
		l.stopLoading()
	case <-time.After(3 * time.Second):
		t.Fatal("saved layout did not load")
	}
	found := findLayouts(dir, "")
	if len(found) != 1 || !strings.Contains(found[0].label, title) || filepath.Dir(found[0].path) != dir {
		t.Fatalf("saved layouts %v", found)
	}
	copy, err := readLayout(found[0].path)
	if err != nil || copy.Title != title || copy.Profile.Title != "" || copy.Profile.Executable != "" || copy.Profile.Sets[0].Bindings["r5"].Output != "b" {
		t.Fatalf("portable copy %v, err %v", copy, err)
	}
	path, err := copy.saveCopy(dir)
	if err != nil || path == found[0].path {
		t.Fatal("duplicate name overwrote a file")
	}
	if _, err := os.Stat(found[0].path); err != nil {
		t.Fatal(err)
	}
	dst := hiddenEditor(t, e.profiles.clone())
	dst.profile = game
	dst.useLayout(p)
	dst.syncDraft()
	applied := dst.profiles.at(game)
	if !dst.dirty || applied.Executable != exe || applied.Title != "Midnight Rally" || applied.Sets[0].Bindings["r5"].Output != "a" {
		t.Fatalf("bad destination %+v", applied)
	}
	delete(applied.Sets[0].Bindings, "r5")
	if len(p.Sets[0].Bindings) != 1 {
		t.Fatal("use layout changed its source")
	}
}

func TestEditorScreenSetAndMonitorChange(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Racing", Hold: "back", Second: "a", HoldMS: 350, Bindings: map[string]binding{"b": {Output: "y", Mode: modeHeld}}}}
	e := hiddenEditor(t, profileSet{Default: p})
	s := e.style
	e.set = 1
	e.loadSets()
	e.canvas.onSelect("b")
	e.command(quickX, 0)
	e.syncDraft()
	if !e.dirty {
		t.Fatal("set edit didn't mark the draft")
	}
	e.command(testButton, 0)
	if e.selection(testSetList) != 1 {
		t.Fatal("Test didn't open the edited set")
	}
	e.simulatePress("b")
	if !e.sample.simulated || e.sample.output != "Xbox X" || e.sample.set != "Racing" || e.sample.samples != 0 {
		t.Fatalf("simulated set %+v", e.sample)
	}
	e.simulateRelease()
	area := editorRect{right: 3840, bottom: 2160}
	if !e.sample.recent || e.sample.input != "B" || e.sample.output != "Xbox X" {
		t.Fatalf("assisted release lost the last result: %+v", e.sample)
	}
	w, h := s.layout.fit(area, 96, false)
	s.resize(0, 0, w, h)
	origin := s.fieldRect(s.control(testPanel))
	for _, dpi := range []int32{120, 144, 192, 240, 96} {
		w, h := s.layout.fit(area, dpi, false)
		s.resize(0, 0, w, h)
		if !e.testing || e.tester == nil || !e.dirty || e.selection(testSetList) != 1 || e.tester.exampleSet != 1 {
			t.Fatalf("moving the editor lost the test at %d DPI", dpi)
		}
		if dpi == 96 && s.fieldRect(s.control(testPanel)) != origin {
			t.Fatal("layout drift after restoring the original monitor")
		}
	}
	e.send(testSetList, cbSetCurSel, 0, 0)
	e.command(testSetList, selectChanged)
	e.simulatePress("b")
	if e.sample.output != "Xbox B" || e.sample.set != "Base" {
		t.Fatalf("automatic shortcut %+v", e.sample)
	}
	e.simulateRelease()
	e.command(returnToEdit, 0)
	if !e.detail || !e.dirty || e.set != 1 || e.selection(setList) != 1 || e.current().binding(sourceIndex["b"]).Output != "x" {
		t.Fatal("testing a different set changed the draft")
	}
}

func TestSimulatedSetCannotSwitchPhysicalController(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Driving", Hold: "back", HoldMS: 300, Latch: true, Bindings: map[string]binding{"b": {Output: "x", Mode: modeHeld}}}}
	d := startTestFixture(t, p)
	s := previewSession()
	now := time.Now()
	s.previewDraft(now)
	d.chooseExample(1)
	d.pressAt("b", now)
	if got := d.sampleAt(now); got.output != "Xbox X" || got.set != "Driving" || !got.simulated {
		t.Fatalf("latched example: %+v", got)
	}
	d.releaseAt(now)
	s.test.setButton(sourceIndex["b"], true, now.Add(time.Second))
	s.previewDraft(now.Add(time.Second))
	if got := d.sampleAt(now.Add(time.Second)); got.output != "Xbox B" || got.set != "Base" || got.simulated {
		t.Fatalf("physical preview: %+v", got)
	}
	s.detachTest()
}
