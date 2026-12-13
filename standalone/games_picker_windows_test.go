package standalone

import (
	"context"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

func hiddenGamePicker(t *testing.T, games []installedGame) *gamePicker {
	t.Helper()
	return hiddenGamePickerWithProfiles(t, profileSet{}, 0, games)
}

func hiddenGamePickerWithProfiles(t *testing.T, profiles profileSet, current int, games []installedGame) *gamePicker {
	t.Helper()
	p := &gamePicker{discover: func(context.Context) []installedGame { return games }}
	p.ctx, p.profiles, p.profile = t.Context(), profiles, current
	hiddenDialog(t, p, gamePickerTemplate(), gameProc)
	finishGameTasks(t, p)
	return p
}

func controlShown(p *gamePicker, id int) bool {
	style, _, _ := getWindowLong.Call(p.style.control(id), ^uintptr(15))
	return style&0x10000000 != 0
}

func controlEnabled(p *gamePicker, id int) bool {
	enabled, _, _ := editorIsWindowEnabled.Call(p.style.control(id))
	return enabled != 0
}

func comboItems(p *gamePicker, id int) []string {
	const cbGetCount, cbGetLBText, cbGetLBTextLen = 0x0146, 0x0148, 0x0149
	n := int(p.send(id, cbGetCount, 0, 0))
	if n <= 0 {
		return nil
	}
	items := make([]string, 0, n)
	for i := range n {
		length := int(p.send(id, cbGetLBTextLen, uintptr(i), 0))
		if length < 0 {
			continue
		}
		buf := make([]uint16, length+1)
		p.send(id, cbGetLBText, uintptr(i), uintptr(unsafe.Pointer(&buf[0])))
		items = append(items, windows.UTF16ToString(buf))
	}
	return items
}

func controlClientRect(p *gamePicker, id int) editorRect {
	var r editorRect
	editorGetWindowRect.Call(p.style.control(id), uintptr(unsafe.Pointer(&r)))
	editorMapWindowPoints.Call(0, p.hwnd.Load(), uintptr(unsafe.Pointer(&r)), 2)
	return r
}

func selectGameSource(p *gamePicker, index int) {
	p.send(gameSource, cbSetCurSel, uintptr(index), 0)
	editorSendMessage.Call(p.hwnd.Load(), wmCommand, gameSource|selectChanged<<16, 0)
}

func finishGameTasks(t *testing.T, p *gamePicker) {
	t.Helper()
	for p.pending != nil {
		select {
		case update := <-p.pending:
			p.stopTask()
			update()
		case <-time.After(5 * time.Second):
			t.Fatal("game discovery did not finish")
		}
	}
}

func TestGamePickerSearchAndSelect(t *testing.T) {
	one, two := t.TempDir(), t.TempDir()
	first := filepath.Join(one, "one.exe")
	base, variant := filepath.Join(two, "two.exe"), filepath.Join(two, "Binaries", "WinGDK", "two.exe")
	for _, file := range []string{first, base, variant} {
		gameFixture(t, file, "")
	}
	p := hiddenGamePicker(t, []installedGame{{title: "Once", store: "Steam", dir: one}, {title: "Two", store: "GOG", dir: two}})
	if len(p.rows) != 2 || p.selected != nil || len(p.files) != 0 {
		t.Fatal("unexpected selection before a game was chosen")
	}
	p.text(layoutSearch, "  stEam ")
	finishGameTasks(t, p)
	if len(p.rows) != 1 || !slices.Equal(p.files, []string{first}) {
		t.Fatalf("store search returned %d rows, files %v", len(p.rows), p.files)
	}
	p.text(layoutSearch, "two")
	finishGameTasks(t, p)
	if len(p.rows) != 1 || p.selected.title != "Two" || !slices.Contains(p.files, variant) || !slices.Contains(p.files, base) {
		t.Fatalf("game variants not covered: %v", p.files)
	}
	p.text(layoutSearch, "not in the library")
	if len(p.rows) != 0 || p.selected != nil || len(p.files) != 0 || p.pending != nil {
		t.Fatal("empty search retained a stale game")
	}
	p.text(layoutSearch, "once")
	p.acceptGame()
	p.text(layoutSearch, "two")
	finishGameTasks(t, p)
	if p.selected.title != "Two" || len(p.paths) != 0 || !slices.Contains(p.files, variant) {
		t.Fatal("an earlier search overwrote the current selection")
	}
	editorSendMessage.Call(p.hwnd.Load(), wmCommand, saveButton, 0)
	if p.title != "Two" || !slices.Equal(p.paths, p.files) || len(p.paths) == 0 {
		t.Fatalf("unexpected selection: %q %v", p.title, p.paths)
	}
}

func TestGamePickerBrowse(t *testing.T) {
	for _, manual := range []bool{true, false} {
		dir := t.TempDir()
		var games []installedGame
		if !manual {
			games = append(games, installedGame{title: "Frontier", store: "Steam", dir: dir})
		}
		p := hiddenGamePicker(t, games)
		if !manual {
			p.send(gameRows, lbSetCurSel, 0, 0)
			editorSendMessage.Call(p.hwnd.Load(), wmCommand, gameRows|selectChanged<<16, 0)
			finishGameTasks(t, p)
		}
		p.browse = func(owner uintptr, folder string) string {
			if owner != p.hwnd.Load() || manual && folder != "" || !manual && folder != dir {
				t.Errorf("unexpected browse destination: %q", folder)
			}
			return ""
		}
		p.browseGame()
		if len(p.paths) != 0 || p.title != "" {
			t.Fatal("cancelling browse chose a game")
		}
		path := filepath.Join(dir, "GameClient.EXE")
		p.browse = func(uintptr, string) string { return path }
		p.browseGame()
		title := "Frontier"
		if manual {
			title = "GameClient"
		}
		if p.title != title || !slices.Equal(p.paths, []string{path}) {
			t.Fatalf("unexpected browse selection: %q, %q", p.title, p.paths)
		}
	}
}

func TestGamePickerExistingProfile(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "existing.exe")
	gameFixture(t, path, "")
	p := hiddenGamePicker(t, []installedGame{{title: "Familiar", store: "Steam", dir: dir}})
	p.profiles.Games = []profile{newProfile(path)}
	p.send(gameRows, lbSetCurSel, 0, 0)
	p.selectGame()
	finishGameTasks(t, p)
	if !slices.Equal(p.files, []string{path}) || windowText(p.style.control(saveButton)) != "Open profile" {
		t.Fatal("an existing profile was offered as a new game")
	}
}

func TestGamePickerDoubleClickDuringRead(t *testing.T) {
	dir := t.TempDir()
	path := filepath.Join(dir, "play.exe")
	gameFixture(t, path, "")
	p := hiddenGamePicker(t, []installedGame{{title: "New", store: "GOG", dir: dir}})
	p.send(gameRows, lbSetCurSel, 0, 0)
	p.selectGame()
	editorSendMessage.Call(p.hwnd.Load(), wmCommand, gameRows|2<<16, 0)
	finishGameTasks(t, p)
	if !slices.Equal(p.paths, []string{path}) || p.title != "New" {
		t.Fatal("double-click lost while waiting for file discovery")
	}
}

func TestGamePickerRequiresExplicitLink(t *testing.T) {
	for _, action := range []string{"Link copies", "Link files"} {
		t.Run(action, func(t *testing.T) {
			dir := t.TempDir()
			existing := filepath.Join(dir, "Rally.exe")
			extra := filepath.Join(dir, "Binaries", "Win64", "Rally.exe")
			games := []installedGame{{title: "Rally", store: "Steam", dir: dir}}
			if action == "Link copies" {
				second := t.TempDir()
				extra = filepath.Join(second, "Rally.exe")
				games = append(games, installedGame{title: "Rally", store: "Epic Games", dir: second})
			}
			gameFixture(t, existing, "")
			gameFixture(t, extra, "")
			p := hiddenGamePicker(t, games)
			p.profiles.Games = []profile{newProfile(existing)}
			p.text(layoutSearch, "Rally")
			if p.pending == nil {
				t.Fatal("expected game discovery to be pending")
			}
			doubleClick := func() { editorSendMessage.Call(p.hwnd.Load(), wmCommand, gameRows|2<<16, 0) }
			doubleClick()
			finishGameTasks(t, p)
			if got := windowText(p.style.control(saveButton)); got != action {
				t.Fatalf("offered %q instead of %q", got, action)
			}
			if hint := windowText(p.style.control(statusLabel)); !strings.Contains(hint, "existing controls") {
				t.Fatalf("missing explanation for %q: %q", action, hint)
			}
			if len(p.paths) != 0 || p.openWhenReady {
				t.Fatal("queued double-click accepted a link")
			}
			doubleClick()
			if len(p.paths) != 0 || p.profiles.profileIndex(extra) != 0 {
				t.Fatal("double-click linked a new path without confirmation")
			}
			for _, id := range []int{layoutSearch, gameRows} {
				user32.NewProc("SetFocus").Call(p.style.control(id))
				editorSendMessage.Call(p.hwnd.Load(), wmCommand, saveButton, 0)
				if len(p.paths) != 0 {
					t.Fatal("pressing Enter linked another store from the search results")
				}
			}
			editorSendMessage.Call(p.hwnd.Load(), wmCommand, saveButton, 0)
			if len(p.paths) != 2 || !slices.Contains(p.paths, existing) || !slices.Contains(p.paths, extra) {
				t.Fatalf("explicit link lost a game file: %v", p.paths)
			}
			if i := p.profiles.addGamePaths(0, p.paths, p.title); i != 1 || p.profiles.profileIndex(extra) != 1 {
				t.Fatal("linked files should use the existing profile")
			}
		})
	}
}

func TestGamePickerSeparateOrOpenStoreCopy(t *testing.T) {
	one, two := t.TempDir(), t.TempDir()
	epic, steam := filepath.Join(one, "Rally.exe"), filepath.Join(two, "Rally.exe")
	gameFixture(t, epic, "")
	gameFixture(t, steam, "")
	p := hiddenGamePicker(t, []installedGame{
		{title: "Rally", store: "Epic Games", dir: one},
		{title: "Rally", store: "Steam", dir: two},
	})
	p.profiles.Games = []profile{newProfile(steam)}
	p.text(layoutSearch, "Rally")
	finishGameTasks(t, p)
	if windowText(p.style.control(saveButton)) != "Link copies" {
		t.Fatal("expected a choice to link store copies")
	}
	selectStore := func(i int) {
		p.send(gameStore, cbSetCurSel, uintptr(i), 0)
		editorSendMessage.Call(p.hwnd.Load(), wmCommand, gameStore|selectChanged<<16, 0)
	}
	selectStore(1)
	finishGameTasks(t, p)
	if windowText(p.style.control(saveButton)) != "Add game" || !slices.Equal(p.files, []string{epic}) {
		t.Fatal("the new store should still allow a separate profile")
	}
	selectStore(2)
	editorSendMessage.Call(p.hwnd.Load(), wmCommand, gameRows|2<<16, 0)
	finishGameTasks(t, p)
	if windowText(p.style.control(saveButton)) != "Open profile" || !slices.Equal(p.paths, []string{steam}) {
		t.Fatal("opening the saved store should leave the other copy alone")
	}
}

func TestGamePickerGroupedCopiesDoubleClick(t *testing.T) {
	one, two := t.TempDir(), t.TempDir()
	epic, steam := filepath.Join(one, "Rally.exe"), filepath.Join(two, "Rally.exe")
	gameFixture(t, epic, "")
	gameFixture(t, steam, "")
	games := []installedGame{
		{title: "Rally", store: "Epic Games", dir: one},
		{title: "Rally", store: "Steam", dir: two},
	}
	for _, linked := range []bool{false, true} {
		p := hiddenGamePicker(t, games)
		if linked {
			p.profiles.Games = []profile{{Executable: steam, Aliases: []string{epic}}}
		}
		p.text(layoutSearch, "Rally")
		editorSendMessage.Call(p.hwnd.Load(), wmCommand, gameRows|2<<16, 0)
		finishGameTasks(t, p)
		if !linked {
			if len(p.paths) != 0 || windowText(p.style.control(saveButton)) != "Add copies" {
				t.Fatal("a double-click combined new store copies without confirmation")
			}
			editorSendMessage.Call(p.hwnd.Load(), wmCommand, saveButton, 0)
		} else if windowText(p.style.control(saveButton)) != "Open profile" {
			t.Fatal("already linked copies should open as one profile")
		}
		if !slices.Equal(p.paths, []string{epic, steam}) {
			t.Fatalf("unexpected grouped paths, linked=%t: %v", linked, p.paths)
		}
	}
}

func TestGamePickerStores(t *testing.T) {
	one, two := t.TempDir(), t.TempDir()
	epic, steam := filepath.Join(one, "Warframe.exe"), filepath.Join(two, "Warframe.exe")
	gameFixture(t, epic, "")
	gameFixture(t, steam, "")
	p := hiddenGamePicker(t, []installedGame{
		{title: "Warframe", store: "Epic Games", dir: one},
		{title: "Warframe", store: "Steam", dir: two},
	})
	if len(p.rows) != 1 || p.rows[0].stores != "Epic Games · Steam" {
		t.Fatalf("duplicate title wasn't grouped: %v", p.rows)
	}
	p.text(layoutSearch, "war")
	finishGameTasks(t, p)
	if !slices.Equal(p.files, []string{epic, steam}) {
		t.Fatalf("missing store copy: %v", p.files)
	}
	store := func(i int) {
		p.send(gameStore, cbSetCurSel, uintptr(i), 0)
		editorSendMessage.Call(p.hwnd.Load(), wmCommand, gameStore|selectChanged<<16, 0)
		finishGameTasks(t, p)
	}
	store(2)
	if !slices.Equal(p.files, []string{steam}) {
		t.Fatalf("Steam filter included another store: %v", p.files)
	}
	p.profiles.Games = []profile{newProfile(steam), newProfile(epic)}
	store(0)
	if len(p.files) != 0 || windowText(p.style.control(saveButton)) != "Add game" {
		t.Fatalf("separate existing profiles should not be merged: %v", p.files)
	}
	p.acceptGame()
	if len(p.paths) != 0 {
		t.Fatal("ambiguous existing profiles were accepted")
	}
	store(1)
	if !slices.Equal(p.files, []string{epic}) || windowText(p.style.control(saveButton)) != "Open profile" {
		t.Fatalf("could not open Epic's existing profile: %v", p.files)
	}
}

func TestGamePickerIgnoresInstallersAndRecognizesRunningVariants(t *testing.T) {
	dir := t.TempDir()
	installer := filepath.Join(dir, "Installers", "AntiCheatInstaller.exe")
	setup := filepath.Join(dir, "Installers", "Elytra-Setup.exe")
	bootstrap := filepath.Join(dir, "PioneerGame.exe")
	client := filepath.Join(dir, "PioneerGame", "Binaries", "WinGDK", "PioneerGame.exe")
	for _, f := range []string{installer, setup, bootstrap, client} {
		gameFixture(t, f, "")
	}
	p := hiddenGamePicker(t, []installedGame{{title: "Pioneer", store: "Xbox", dir: dir, launch: []string{"PioneerGame.exe"}}})
	p.text(layoutSearch, "Pioneer")
	finishGameTasks(t, p)
	p.acceptGame()
	if len(p.paths) != 2 || p.paths[0] != client || p.paths[1] != bootstrap {
		t.Fatalf("automatic game match: %v", p.paths)
	}
	s := profileSet{Default: newProfile("")}
	if i := s.addGamePaths(0, p.paths, p.title); i != 1 || s.profileIndex(client) != 1 || s.profileIndex(bootstrap) != 1 {
		t.Fatalf("a running game variant failed to match: %v", p.paths)
	}
	for _, other := range []string{setup, installer, filepath.Join(t.TempDir(), "PioneerGame.exe")} {
		if s.profileIndex(other) != 0 {
			t.Fatalf("unexpected game profile for %s", other)
		}
	}
}

func TestGamePickerPreview(t *testing.T) {
	dir := previewDirectory(t)
	var games []installedGame
	for i, title := range []string{"Alpine Run", "Cartographer", "Downshift", "Frontier", "Midnight Rally", "Northbound", "Skyline", "Westward"} {
		store := []string{"Steam", "GOG", "Xbox", "Epic Games"}[i%4]
		games = append(games, installedGame{title: title, store: store, dir: t.TempDir()})
	}
	games = append(games, installedGame{title: "Northbound", store: "Steam", dir: t.TempDir()})
	p := hiddenGamePicker(t, games)
	capture := func(name string) { captureDialog(t, dir, name, p.style) }
	capture("games")
	p.send(gameRows, lbSetCurSel, 4, 0)
	p.selectGame()
	finishGameTasks(t, p)
	p.showFiles([]string{"C:\\Games\\MidnightRally\\Binaries\\Win64\\MidnightRally.exe"})
	capture("games-selected")
	p.showFiles(nil)
	capture("games-manual")

	p.text(layoutSearch, "unlisted")
	capture("games-none")
}

func TestGamePickerStartWithChoicesAndPreselection(t *testing.T) {
	newDir, copyDir := t.TempDir(), t.TempDir()
	newExe := filepath.Join(newDir, "NewGame.exe")
	copyExe := filepath.Join(copyDir, "NewGame.exe")
	gameFixture(t, newExe, "")
	gameFixture(t, copyExe, "")

	t.Run("default-only", func(t *testing.T) {
		p := hiddenGamePickerWithProfiles(t, profileSet{Default: newProfile("")}, 0, []installedGame{
			{title: "New Game", store: "Steam", dir: newDir},
		})
		if got := comboItems(p, gameSource); !slices.Equal(got, []string{"Default profile"}) {
			t.Fatalf("unexpected source list: %v", got)
		}
		if p.selection(gameSource) != 0 || !controlShown(p, gameSourceLabel) || !controlShown(p, gameSource) || controlEnabled(p, gameSource) {
			t.Fatal("default-only source control should be visible, selected, and disabled")
		}
		p.text(layoutSearch, "New Game")
		finishGameTasks(t, p)
		if !controlShown(p, gameSourceLabel) || !controlShown(p, gameSource) {
			t.Fatal("source choice disappeared when picking a new game")
		}
		p.acceptGame()
		if p.source != 0 || !slices.Equal(p.paths, []string{newExe}) {
			t.Fatalf("unexpected result: source=%d paths=%v", p.source, p.paths)
		}
	})

	t.Run("multiple-profiles-and-clamping", func(t *testing.T) {
		firstDir, secondDir := t.TempDir(), t.TempDir()
		firstExe := filepath.Join(firstDir, "Drift.exe")
		firstAlias := filepath.Join(firstDir, "Bin", "Drift64.exe")
		secondExe := filepath.Join(secondDir, "Drift.exe")

		def := newProfile("")
		def.Bindings["a"] = binding{Output: "x", Mode: modeHeld}
		g1 := newProfile(firstExe)
		g1.Title = "Drift"
		g1.Aliases = []string{firstAlias}
		g1.Bindings["a"] = binding{Output: "y", Mode: modeHeld}
		g1.Sets = []actionSet{{Name: "Boost", Hold: "back", Bindings: map[string]binding{"b": {Output: "a", Mode: modeHeld}}}}
		g2 := newProfile(secondExe)
		g2.Title = "Drift"
		g2.Bindings["a"] = binding{Output: "b", Mode: modeHeld}

		profiles := profileSet{Default: def, Games: []profile{g1, g2}}
		p := hiddenGamePickerWithProfiles(t, profiles, 2, []installedGame{
			{title: "New Game", store: "Steam", dir: newDir},
			{title: "New Game", store: "GOG", dir: copyDir},
		})
		if got, want := comboItems(p, gameSource), profiles.profileNames(); !slices.Equal(got, want) {
			t.Fatalf("source choices = %v, want %v", got, want)
		}
		if p.selection(gameSource) != 2 || !controlEnabled(p, gameSource) {
			t.Fatalf("expected currently edited profile 2 preselected and enabled, got %d enabled=%t", p.selection(gameSource), controlEnabled(p, gameSource))
		}
		// Selecting a grouped new title keeps Start with visible.
		p.text(layoutSearch, "New Game")
		finishGameTasks(t, p)
		if windowText(p.style.control(saveButton)) != "Add copies" {
			t.Fatalf("expected Add copies, got %q", windowText(p.style.control(saveButton)))
		}
		if !controlShown(p, gameSourceLabel) || !controlShown(p, gameSource) {
			t.Fatal("Start with should remain visible for Add copies")
		}
		// Switch Start with to profile 1; pressing Enter from Start with still requires confirmation for Add copies.
		selectGameSource(p, 1)
		user32.NewProc("SetFocus").Call(p.style.control(gameSource))
		editorSendMessage.Call(p.hwnd.Load(), wmCommand, saveButton, 0)
		if len(p.paths) != 0 {
			t.Fatal("pressing Enter in Start with combined store copies without confirmation")
		}
		editorSendMessage.Call(p.hwnd.Load(), wmCommand, saveButton, 0)
		if p.source != 1 || len(p.paths) != 2 {
			t.Fatalf("expected source 1 and 2 paths, got source=%d paths=%v", p.source, p.paths)
		}
		updated := profiles.clone()
		added := updated.addGamePaths(p.source, p.paths, p.title)
		if added != 3 {
			t.Fatalf("expected new profile at index 3, got %d", added)
		}
		created := updated.at(added)
		if created.Bindings["a"].Output != "y" || len(created.Sets) != 1 || created.Sets[0].Name != "Boost" {
			t.Fatalf("new profile did not copy controls from chosen source: %+v", created)
		}
		if slices.Contains(created.Aliases, firstAlias) || strings.EqualFold(created.Executable, firstExe) {
			t.Fatalf("source paths leaked into new profile: exe=%q aliases=%v", created.Executable, created.Aliases)
		}
		// Verify source profile was not mutated.
		created.Bindings["a"] = binding{Output: "b", Mode: modeHeld}
		if updated.at(1).Bindings["a"].Output != "y" || !slices.Equal(updated.at(1).Aliases, []string{firstAlias}) {
			t.Fatal("mutating new profile affected source profile")
		}

		// Out-of-range profile index clamps safely to Default profile.
		clamped := hiddenGamePickerWithProfiles(t, profiles, 99, nil)
		if clamped.selection(gameSource) != 0 || clamped.chosenSource() != 0 {
			t.Fatalf("out-of-range profile did not clamp to 0: sel=%d chosen=%d", clamped.selection(gameSource), clamped.chosenSource())
		}
	})
}

func TestGamePickerStartWithVisibilityAndExistingProfiles(t *testing.T) {
	frontierDir := t.TempDir()
	rallySteamDir, rallyEpicDir := t.TempDir(), t.TempDir()
	horizonDir := t.TempDir()
	dualSteamDir, dualEpicDir := t.TempDir(), t.TempDir()

	frontierExe := filepath.Join(frontierDir, "Frontier.exe")
	rallySteamExe := filepath.Join(rallySteamDir, "Rally.exe")
	rallySteamExtra := filepath.Join(rallySteamDir, "Binaries", "Win64", "Rally.exe")
	rallyEpicExe := filepath.Join(rallyEpicDir, "Rally.exe")
	horizonExe := filepath.Join(horizonDir, "Horizon.exe")
	dualSteamExe := filepath.Join(dualSteamDir, "Dual.exe")
	dualEpicExe := filepath.Join(dualEpicDir, "Dual.exe")
	for _, f := range []string{frontierExe, rallySteamExe, rallySteamExtra, rallyEpicExe, horizonExe, dualSteamExe, dualEpicExe} {
		gameFixture(t, f, "")
	}

	def := newProfile("")
	def.Bindings["a"] = binding{Output: "x", Mode: modeHeld}
	rallyProf := newProfile(rallySteamExe)
	rallyProf.Title = "Rally"
	rallyProf.Bindings["a"] = binding{Output: "y", Mode: modeHeld}
	horizonProf := newProfile(horizonExe)
	horizonProf.Title = "Horizon"
	horizonProf.Bindings["a"] = binding{Output: "b", Mode: modeHeld}
	dualSteamProf := newProfile(dualSteamExe)
	dualSteamProf.Title = "Dual"
	dualEpicProf := newProfile(dualEpicExe)
	dualEpicProf.Title = "Dual"

	profiles := profileSet{Default: def, Games: []profile{rallyProf, horizonProf, dualSteamProf, dualEpicProf}}
	games := []installedGame{
		{title: "Dual", store: "Epic Games", dir: dualEpicDir},
		{title: "Dual", store: "Steam", dir: dualSteamDir},
		{title: "Frontier", store: "Steam", dir: frontierDir},
		{title: "Horizon", store: "Epic Games", dir: horizonDir},
		{title: "Rally", store: "Epic Games", dir: rallyEpicDir},
		{title: "Rally", store: "Steam", dir: rallySteamDir},
	}
	p := hiddenGamePickerWithProfiles(t, profiles, 1, games)

	// Layout sanity: no overlap between list, Start with, status, and footer.
	listR := controlClientRect(p, gameRows)
	labelR := controlClientRect(p, gameSourceLabel)
	comboR := controlClientRect(p, gameSource)
	statusR := controlClientRect(p, statusLabel)
	if listR.bottom > labelR.top || listR.bottom > comboR.top || labelR.right > comboR.left || comboR.bottom > statusR.top || statusR.bottom > p.style.footerTop {
		t.Fatalf("overlapping picker controls: list=%+v label=%+v combo=%+v status=%+v footer=%d", listR, labelR, comboR, statusR, p.style.footerTop)
	}

	// New game keeps Start with visible; user picks Default profile (0).
	p.text(layoutSearch, "Frontier")
	finishGameTasks(t, p)
	if windowText(p.style.control(saveButton)) != "Add game" || !controlShown(p, gameSourceLabel) || !controlShown(p, gameSource) {
		t.Fatal("Start with should stay visible when a new game is selected")
	}
	selectGameSource(p, 0)

	// Existing profile ("Open profile") hides Start with and moves status up cleanly.
	p.text(layoutSearch, "Horizon")
	finishGameTasks(t, p)
	if windowText(p.style.control(saveButton)) != "Open profile" {
		t.Fatalf("expected Open profile, got %q", windowText(p.style.control(saveButton)))
	}
	if controlShown(p, gameSourceLabel) || controlShown(p, gameSource) {
		t.Fatal("Start with should be hidden for Open profile")
	}
	if hiddenStatus := controlClientRect(p, statusLabel); hiddenStatus.top >= statusR.top || hiddenStatus.top < listR.bottom {
		t.Fatalf("status label did not move cleanly when Start with hid: before=%+v after=%+v list=%+v", statusR, hiddenStatus, listR)
	}

	// Separate existing profiles hides Start with.
	p.text(layoutSearch, "Dual")
	finishGameTasks(t, p)
	if controlShown(p, gameSourceLabel) || controlShown(p, gameSource) {
		t.Fatal("Start with should be hidden when a title has separate existing profiles")
	}

	// Link copies hides Start with and preserves consent.
	p.text(layoutSearch, "Rally")
	finishGameTasks(t, p)
	if windowText(p.style.control(saveButton)) != "Link copies" || controlShown(p, gameSourceLabel) || controlShown(p, gameSource) {
		t.Fatal("Start with should be hidden for Link copies")
	}

	selectStore := func(i int) {
		p.send(gameStore, cbSetCurSel, uintptr(i), 0)
		editorSendMessage.Call(p.hwnd.Load(), wmCommand, gameStore|selectChanged<<16, 0)
		finishGameTasks(t, p)
	}
	// Steam only: Link files hides Start with.
	selectStore(2)
	if windowText(p.style.control(saveButton)) != "Link files" || controlShown(p, gameSourceLabel) || controlShown(p, gameSource) {
		t.Fatal("Start with should be hidden for Link files")
	}
	// Epic only: unassigned copy is a new profile, so Start with reappears with the user's earlier choice (0) preserved.
	selectStore(1)
	if windowText(p.style.control(saveButton)) != "Add game" || !controlShown(p, gameSourceLabel) || !controlShown(p, gameSource) {
		t.Fatal("Start with should reappear for an unassigned store copy")
	}
	if p.selection(gameSource) != 0 {
		t.Fatalf("Start with choice was not preserved across existing-profile selections: got %d", p.selection(gameSource))
	}

	// Accepting Link files (back on Steam) requires explicit confirmation and never overwrites Rally's existing controls with Start with (0).
	selectStore(2)
	editorSendMessage.Call(p.hwnd.Load(), wmCommand, saveButton, 0)
	if len(p.paths) != 0 {
		t.Fatal("Link files accepted without explicit confirmation")
	}
	editorSendMessage.Call(p.hwnd.Load(), wmCommand, saveButton, 0)
	updated := profiles.clone()
	idx := updated.addGamePaths(p.source, p.paths, p.title)
	if idx != 1 || updated.at(1).Bindings["a"].Output != "y" || updated.profileIndex(rallySteamExtra) != 1 {
		t.Fatalf("linking files overwrote existing controls or missed alias: idx=%d out=%q aliasIdx=%d", idx, updated.at(1).Bindings["a"].Output, updated.profileIndex(rallySteamExtra))
	}
}

func TestGamePickerStartWithManualAndCancel(t *testing.T) {
	existingDir, manualDir := t.TempDir(), t.TempDir()
	existingExe := filepath.Join(existingDir, "Existing.exe")
	existingAlias := filepath.Join(existingDir, "ExistingAlt.exe")
	manualExe := filepath.Join(manualDir, "Custom.exe")

	def := newProfile("")
	def.Bindings["a"] = binding{Output: "x", Mode: modeHeld}
	existing := newProfile(existingExe)
	existing.Title = "Existing"
	existing.Aliases = []string{existingAlias}
	existing.Bindings["a"] = binding{Output: "y", Mode: modeHeld}
	profiles := profileSet{Default: def, Games: []profile{existing}}

	// Changing Start with and cancelling browse / invalid file / dialog leaves no mutation.
	p := hiddenGamePickerWithProfiles(t, profiles.clone(), 1, nil)
	if p.selection(gameSource) != 1 || !controlShown(p, gameSource) {
		t.Fatal("expected Start with visible and preselected to current profile 1")
	}
	selectGameSource(p, 0)
	p.browse = func(uintptr, string) string { return "" }
	p.browseGame()
	p.browse = func(uintptr, string) string { return filepath.Join(manualDir, "readme.txt") }
	p.browseGame()
	if len(p.paths) != 0 || p.title != "" || p.source != 0 || p.selection(gameSource) != 0 {
		t.Fatalf("failed browse mutated result or lost choice: paths=%v title=%q source=%d sel=%d", p.paths, p.title, p.source, p.selection(gameSource))
	}
	editorSendMessage.Call(p.hwnd.Load(), wmCommand, cancelButton, 0)
	if len(p.paths) != 0 || p.title != "" || p.source != 0 || len(p.profiles.Games) != 1 || p.profiles.at(1).Bindings["a"].Output != "y" {
		t.Fatal("cancelling mutated picker results or profiles")
	}

	// Manual browse for a new exe honors chosen Start with (Default = 0, or Game 1 = 1 without leaking aliases).
	for _, wantSource := range []int{0, 1} {
		wantOut := "x"
		if wantSource == 1 {
			wantOut = "y"
		}
		mp := hiddenGamePickerWithProfiles(t, profiles.clone(), 1, nil)
		selectGameSource(mp, wantSource)
		mp.browse = func(uintptr, string) string { return manualExe }
		mp.browseGame()
		if mp.source != wantSource || !slices.Equal(mp.paths, []string{manualExe}) || mp.title != "Custom" {
			t.Fatalf("manual browse source=%d: got source=%d title=%q paths=%v", wantSource, mp.source, mp.title, mp.paths)
		}
		copySet := profiles.clone()
		added := copySet.addGamePaths(mp.source, mp.paths, mp.title)
		if added != 2 || copySet.at(added).Bindings["a"].Output != wantOut || len(copySet.at(added).Aliases) != 0 {
			t.Fatalf("manual add with source=%d gave unexpected profile: idx=%d prof=%+v", wantSource, added, copySet.at(added))
		}
	}

	// Manual browse picking an existing exe never overwrites its controls even when Start with is Default (0).
	ep := hiddenGamePickerWithProfiles(t, profiles.clone(), 1, nil)
	selectGameSource(ep, 0)
	ep.browse = func(uintptr, string) string { return existingExe }
	ep.browseGame()
	copySet := profiles.clone()
	if idx := copySet.addGamePaths(ep.source, ep.paths, ep.title); idx != 1 || copySet.at(1).Bindings["a"].Output != "y" || !slices.Equal(copySet.at(1).Aliases, []string{existingAlias}) {
		t.Fatalf("manual selection of existing exe overwrote profile: idx=%d prof=%+v", idx, copySet.at(1))
	}

	// Cancelling leaves the original controls untouched.
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	ed := &editor{ctx: ctx, profiles: profiles.clone(), profile: 1}
	paths, title, source := ed.pickGameSource()
	if len(paths) != 0 || title != "" || source != 0 || ed.profile != 1 || len(ed.profiles.Games) != 1 {
		t.Fatalf("cancelled pickGameSource returned %v, %q, %d", paths, title, source)
	}
}
