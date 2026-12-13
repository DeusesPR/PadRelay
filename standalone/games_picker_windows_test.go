package standalone

import (
	"context"
	"path/filepath"
	"slices"
	"strings"
	"testing"
	"time"
)

func hiddenGamePicker(t *testing.T, games []installedGame) *gamePicker {
	t.Helper()
	p := &gamePicker{discover: func(context.Context) []installedGame { return games }}
	p.ctx = t.Context()
	hiddenDialog(t, p, gamePickerTemplate(), gameProc)
	finishGameTasks(t, p)
	return p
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
