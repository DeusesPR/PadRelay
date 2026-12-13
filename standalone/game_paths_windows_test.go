package standalone

import (
	"encoding/json"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
)

// Use the last file in a large library to exercise the full foreground scan.
func BenchmarkGameProfileLookup(b *testing.B) {
	var s profileSet
	for i := range 100 {
		dir := `C:\Games\Title` + strconv.Itoa(i)
		s.Games = append(s.Games, profile{
			Executable: dir + `\Play.exe`,
			Aliases:    []string{dir + `\Bin\PlayDX11.exe`, dir + `\Bin\PlayDX12.exe`},
		})
	}
	b.ReportAllocs()
	for b.Loop() {
		if s.profileIndex(`c:\games\title99\bin\playdx12.exe`) != 100 {
			b.Fatal("failed to match the last launch file")
		}
	}
}

func TestGamePathsReopenAndMatchOnlyExactFiles(t *testing.T) {
	const (
		primary = `C:\Games\Rally\Rally.exe`
		alias   = `C:\Games\Rally\Bin\Rally64.exe`
		another = `D:\Games\Rally\Rally.exe`
		update  = `C:\Games\Rally\Bin\RallyDX12.exe`
	)
	s := profileSet{Default: newProfile("")}
	paths := []string{primary, alias, strings.ToUpper(primary), `c:/games/rally/bin/./rally64.exe`}
	first := s.addGamePaths(0, paths, "  Rally  ")
	paths[1] = another // The scanner can reuse its slice.
	if first != 1 || s.gameIndex([]string{update, strings.ToUpper(alias)}) != first {
		t.Fatal("game not found by secondary launch file")
	}
	p := s.at(first)
	p.Bindings["b"] = binding{Output: "x", Mode: modeHeld}
	p.Sets = []actionSet{{Name: "Drive", Hold: "back", Bindings: map[string]binding{"a": {Output: "y", Mode: modeHeld}}}}
	if p.Executable != primary || !slices.Equal(p.Aliases, []string{alias}) {
		t.Fatalf("unexpected game paths: %s %q", p.Executable, p.Aliases)
	}
	for _, path := range []string{"", "Rally.exe", another, primary + ".bak", primary + `\`, `C:\Games\Rally\Other.exe`, `C:\Games\Rally\Rally64.exe`} {
		if s.profileIndex(path) != 0 {
			t.Fatalf("unrelated path %q matched", path)
		}
	}
	second := s.addGame(first, another, "Different game")
	if second != 2 || len(s.at(second).Aliases) != 0 {
		t.Fatal("copied settings inherited another game's paths")
	}
	delete(s.at(second).Bindings, "b")
	delete(s.at(second).Sets[0].Bindings, "a")
	candidates := []string{update, strings.ToLower(alias), another, strings.ToUpper(update)}
	if s.gameIndex(candidates) != first || s.addGamePaths(second, candidates, "Renamed") != first {
		t.Fatal("earlier unrecognized file hid the existing game")
	}
	p = s.at(first)
	if len(s.Games) != 2 || p.Title != "Rally" || p.Executable != primary || !slices.Equal(p.Aliases, []string{alias, update}) || s.profileIndex(another) != second {
		t.Fatal("rediscovery changed identity or claimed another game's file")
	}
	if p.Bindings["b"].Output != "x" || p.effective(1).Bindings["a"].Output != "y" || !slices.Equal(p.effective(1).Aliases, p.Aliases) {
		t.Fatal("rediscovery lost an existing mapping or action set")
	}
	snapshot := s.clone()
	s.at(first).Aliases[0] = `C:\Other.exe`
	if snapshot.profileIndex(alias) != first {
		t.Fatal("editor changed a saved snapshot")
	}
	path := filepath.Join(t.TempDir(), profilesFile)
	if err := snapshot.save(path); err != nil {
		t.Fatal(err)
	}
	stored, err := loadProfiles(path)
	if err != nil {
		t.Fatal(err)
	}
	for _, exe := range []string{primary, strings.ToUpper(alias), update} {
		index := stored.profileIndex(exe)
		engine := newEngine(*stored.at(index))
		now := time.Now()
		engine.setButton(sourceIndex["b"], true, now)
		out, _ := engine.output(now)
		if index != first || out.pad.Buttons != xbox360.ButtonX {
			t.Fatalf("wrong saved controls for %q", exe)
		}
	}
}

func TestGamePathsValidateAssignments(t *testing.T) {
	const primary, alias = `C:\A\A.exe`, `C:\A\B.exe`
	s := profileSet{Default: newProfile(""), Games: []profile{newProfile(primary)}}
	data, err := json.Marshal(s)
	if err != nil || strings.Contains(string(data), "aliases") || s.profileIndex(primary) != 1 {
		t.Fatal("legacy single-file profile changed")
	}
	for _, invalid := range []string{"", "relative.exe", `C:\A`, `C:\A\*.exe`, `C:\A\?.exe`, `C:\A\run.exe\`, "C:\\A\\\x00.exe"} {
		bad := s.clone()
		bad.Games[0].Aliases = []string{invalid}
		if bad.validate() == nil {
			t.Fatalf("accepted invalid alias %q", invalid)
		}
		if s.addGamePaths(1, []string{invalid}, "Bad") != 1 || len(s.Games) != 1 || len(s.Games[0].Aliases) != 0 {
			t.Fatalf("invalid candidate %q changed a draft", invalid)
		}
	}
	for i, bad := range []profileSet{
		{Default: profile{Aliases: []string{alias}}},
		{Games: []profile{{Aliases: []string{alias}}}},
		{Games: []profile{{Executable: primary, Aliases: []string{strings.ToLower(primary)}}}},
		{Games: []profile{{Executable: `C:\Straße.exe`, Aliases: []string{`C:\STRAẞE.EXE`}}}},
		{Games: []profile{{Executable: primary, Aliases: []string{alias, `C:/A/./B.EXE`}}}},
		{Games: []profile{{Executable: primary, Aliases: []string{alias}}, {Executable: alias}}},
		{Games: []profile{{Executable: primary, Aliases: []string{alias}}, {Executable: `C:\C.exe`, Aliases: []string{alias}}}},
	} {
		if bad.validate() == nil {
			t.Fatalf("accepted duplicate or invalid assignment %d", i)
		}
	}
}

func TestGamePathsStayLocalToEditorProfile(t *testing.T) {
	const (
		primary = `C:\Private\Game.exe`
		alias   = `C:\Private\Play.exe`
		newFile = `C:\Private\New.exe`
	)
	s := profileSet{Default: newProfile("")}
	one := s.addGamePaths(0, []string{primary, alias}, "Rally")
	two := s.addGamePaths(0, []string{`D:\Private\Game.exe`, `D:\Private\Play.exe`}, "Rally")
	s.at(two).Bindings["a"] = binding{Output: "b", Mode: modeHeld}
	e := hiddenEditor(t, s.clone())
	e.profile = e.profiles.addGamePaths(0, []string{newFile, alias}, "Another title")
	e.loadProfiles()
	e.syncDraft()
	if e.profile != one || !e.dirty || e.profiles.profileIndex(newFile) != one {
		t.Fatal("newly discovered file was not a draft change")
	}
	e.revertChanges()
	if e.dirty || e.profile != one || e.profiles.profileIndex(newFile) != 0 || e.profiles.profileIndex(alias) != one {
		t.Fatal("undo did not restore the saved files")
	}
	var saved profileSet
	e.save = func(p profileSet) error {
		if err := p.validate(); err != nil {
			t.Fatal(err)
		}
		saved = p.clone()
		return nil
	}
	e.profile = e.profiles.addGamePaths(0, []string{newFile, alias}, "Rally")
	if !e.saveChanges() || e.dirty || saved.profileIndex(newFile) != one {
		t.Fatal("save did not persist the new launch file")
	}
	e.profiles.at(one).Aliases[0] = `C:\Other.exe`
	e.revertChanges()
	if e.profiles.profileIndex(newFile) != one || e.profiles.profileIndex(alias) != one {
		t.Fatal("undo lost the most recent save")
	}
	l := e.layoutLibrary(t.TempDir())
	hiddenDialog(t, l, libraryTemplate(), layoutProc)
	l.showTab(layoutGames)
	l.send(layoutList, lbSetCurSel, 1, 0) // Other Rally profile, after the default.
	l.preview()
	if l.selected.Title != "Rally" || l.selected.Profile.Executable != "" || len(l.selected.Profile.Aliases) != 0 {
		t.Fatal("the disambiguating path escaped into a layout")
	}
	copy := layoutFile{Format: layoutFormat, Title: l.selected.Title, Profile: *saved.at(two)}
	file, err := copy.saveCopy(l.dir)
	if err != nil {
		t.Fatal(err)
	}
	data, err := os.ReadFile(file)
	if err != nil || strings.Contains(string(data), "Private") || strings.Contains(string(data), "aliases") {
		t.Fatalf("layout contains a local path or failed to save: %v", err)
	}
	copy.Profile.Executable = ""
	data, err = json.Marshal(copy)
	if err != nil {
		t.Fatal(err)
	}
	if err = os.WriteFile(file, data, 0600); err != nil {
		t.Fatal(err)
	}
	if _, err := readLayout(file); err == nil {
		t.Fatal("accepted a shared layout containing game paths")
	}
	for _, index := range []int{one, 0} {
		e.profile = index
		e.useLayout(*saved.at(two))
		dst := e.profiles.at(index)
		if dst.Executable != saved.at(index).Executable || !slices.Equal(dst.Aliases, saved.at(index).Aliases) || dst.Bindings["a"].Output != "b" {
			t.Fatal("copying controls changed the destination game")
		}
	}
}
