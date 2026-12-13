package standalone

import (
	"context"
	"encoding/binary"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"golang.org/x/sys/windows"
)

// All metadata and empty .exe fixtures live in t.TempDir. No real launcher,
// game, user registry or controller is involved.
func gameFixture(t *testing.T, path, content string) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(path, []byte(content), 0600); err != nil {
		t.Fatal(err)
	}
}

func TestGameCatalogSteam(t *testing.T) {
	temp := t.TempDir()
	root, second, old := filepath.Join(temp, "Steam"), filepath.Join(temp, "D [Games]"), filepath.Join(temp, "Old library")
	libraries := fmt.Sprintf("LibraryFolders { 0 { path %q } 1 { path %q } 2 %q 3 %q 4 \"../invalid\" }", root, second, old, strings.ToUpper(second))
	gameFixture(t, filepath.Join(root, "steamapps", "libraryfolders.vdf"), libraries)
	add := func(dir, id, title, folder, state string) {
		app := fmt.Sprintf("AppState { appid %s Name %q InstallDir %q StateFlags %s }", id, title, folder, state)
		gameFixture(t, filepath.Join(dir, "steamapps", "appmanifest_"+id+".acf"), app)
	}
	add(root, "1", "Zebra", "Z", "4")
	add(second, "2", "Åland", "Somewhere", "6")
	add(old, "3", "azure", "blue", "4")
	add(root, "4", "Loading", "Z", "512")
	add(root, "5", "Removed", "empty", "4")
	add(root, "6", "Escape", "..", "4")
	add(root, "7", "Relative", ".", "4")
	add(root, "8", "zEbRa", "Z", "4")
	add(root, "228980", "Redistributables", "Z", "4")
	add(root, "241100", "Controller configs", "Z", "4")
	gameFixture(t, filepath.Join(root, "steamapps", "appmanifest_9.acf"), "broken")
	gameFixture(t, filepath.Join(root, "steamapps", "common", "Z", "Z.exe"), "")
	gameFixture(t, filepath.Join(second, "steamapps", "common", "Somewhere", "game.exe"), "")
	gameFixture(t, filepath.Join(old, "steamapps", "common", "blue", "play.exe"), "")
	var catalog gameCatalog
	catalog.steamGames(t.Context(), root)
	got := catalog.sorted()
	if len(got) != 3 || got[0].title != "azure" || got[1].title != "Zebra" || got[2].title != "Åland" || got[2].store != "Steam" || got[2].dir != filepath.Join(second, "steamapps", "common", "Somewhere") {
		t.Fatalf("unexpected Steam games: %+v", got)
	}
}

func TestGameCatalogEpicAndGOG(t *testing.T) {
	temp := t.TempDir()
	manifests, epic, gog := filepath.Join(temp, "manifests"), filepath.Join(temp, "epic"), filepath.Join(temp, "gog")
	gameFixture(t, filepath.Join(epic, "bin", "match.exe"), "")
	gameFixture(t, filepath.Join(gog, "Alpine.exe"), "")
	add := func(name, main, flag string) {
		item := fmt.Sprintf("\xef\xbb\xbf{\"DisplayName\":%q,\"InstallLocation\":%q,\"LaunchExecutable\":\"bin/match.exe\",\"MainGameAppName\":%q,\"AppName\":\"main\",\"bIsIncompleteInstall\":%s}", name, epic, main, flag)
		gameFixture(t, filepath.Join(manifests, name+".item"), item)
	}
	add("Match", "main", "false")
	add("DLC", "other", "false")
	add("Still downloading", "main", "true")
	gameFixture(t, filepath.Join(manifests, "corrupt.item"), "{")
	var catalog gameCatalog
	catalog.epicGames(t.Context(), manifests)
	catalog.add("GOG", "Alpine", gog, filepath.Join(gog, "Alpine.exe"))
	catalog.add("GOG", "Bad\x00name", gog)
	got := catalog.sorted()
	if len(got) != 2 || got[1].store != "Epic Games" || got[1].title != "Match" {
		t.Fatalf("unexpected games: %+v", got)
	}
	for i, expected := range []string{"Alpine.exe", filepath.Join("bin", "match.exe")} {
		files := findGameFiles(t.Context(), got[i])
		if !slices.Equal(files.paths, []string{expected}) {
			t.Fatalf("wrong executable for %s: %+v", got[i].title, files)
		}
	}
}

func TestGameCatalogXbox(t *testing.T) {
	drive := t.TempDir()
	setRoot := func(folder string) {
		data := []byte("RGBX\x01\x00\x00\x00")
		for _, u := range windows.StringToUTF16(folder) {
			data = binary.LittleEndian.AppendUint16(data, u)
		}
		gameFixture(t, filepath.Join(drive, ".GamingRoot"), string(data))
	}
	setRoot("Xbox Games")
	for _, name := range []string{"Summit", "GameSave"} {
		dir := filepath.Join(drive, "Xbox Games", name, "Content")
		gameFixture(t, filepath.Join(dir, "MicrosoftGame.config"), "<Game><ShellVisuals DefaultDisplayName=\"ms-resource:Name\"/><ExecutableList><Executable Name=\"Run.exe\"/><Executable Name=\"Other.exe\"/></ExecutableList></Game>")
		gameFixture(t, filepath.Join(dir, "Run.exe"), "")
		gameFixture(t, filepath.Join(dir, "Other.exe"), "")
	}
	var catalog gameCatalog
	catalog.xboxGames(t.Context(), drive)
	got := catalog.sorted()
	if len(got) != 1 || got[0].title != "Summit" || got[0].store != "Xbox" {
		t.Fatalf("unexpected Xbox games: %+v", got)
	}
	if files := findGameFiles(t.Context(), got[0]); !slices.Equal(files.paths, []string{"Run.exe", "Other.exe"}) {
		t.Fatalf("lost multiple Xbox entries: %+v", files)
	}
	setRoot("../escape")
	var escaped gameCatalog
	escaped.xboxGames(t.Context(), drive)
	if len(escaped.games) != 0 {
		t.Fatal("Xbox descriptor selected a path outside the library")
	}
}

func TestGameFiles(t *testing.T) {
	dir := t.TempDir()
	g := installedGame{dir: dir}
	shipping := filepath.Join("Client", "Binaries", "Win64", "Arena-Win64-Shipping.exe")
	for _, name := range []string{shipping, "unins000.exe", "UnityCrashHandler64.exe", "Other.txt", "Engine/Binaries/Unrelated.exe", "EasyAntiCheat_Setup.exe"} {
		gameFixture(t, filepath.Join(dir, name), "")
	}
	files := findGameFiles(t.Context(), g)
	if !slices.Equal(files.paths, []string{shipping}) {
		t.Fatalf("wrong game file: %+v", files)
	}
	gameFixture(t, filepath.Join(dir, "Launcher.exe"), "")
	g.launch = []string{"Launcher.exe", "../outside.exe"}
	files = findGameFiles(t.Context(), g)
	if !slices.Equal(files.paths, []string{shipping}) {
		t.Fatalf("launcher obscured the game: %+v", files)
	}
	for _, path := range []string{"../../../outside.exe", filepath.Join(filepath.Dir(dir), "outside.exe"), "file.txt", "fake.exe:stream.exe", "C:game.exe", "\\\\server\\share\\remote.exe"} {
		if rel := gameRelativeFile(dir, path); rel != "" {
			t.Errorf("accepted %q as %q", path, rel)
		}
	}
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	var catalog gameCatalog
	catalog.steamGames(ctx, dir)
	catalog.epicGames(ctx, dir)
	if len(catalog.games) != 0 || len(findGameFiles(ctx, g).paths) != 0 {
		t.Fatal("a cancelled search returned results")
	}
}

func TestGameFilesPackagedBuilds(t *testing.T) {
	dir := t.TempDir()
	const root = "PioneerGame.exe"
	gdk := filepath.Join("PioneerGame", "Binaries", "WinGDK", root)
	win := filepath.Join("PioneerGame", "Binaries", "Win64", "PioneerGame-Win64-Shipping.exe")
	for _, path := range []string{
		root, gdk, "PioneerStats.exe", "PioneerLauncher.exe", "PioneerGame/Binaries/WinGDK/Unrelated.exe",
		"Installers/AntiCheatInstaller.exe", "Installers/Elytra-Setup.exe", "Installers/PioneerGame.exe",
		"Support/PioneerGame.exe", "Tools/Diagnostics.exe",
	} {
		gameFixture(t, filepath.Join(dir, path), "")
	}
	g := installedGame{dir: dir, title: "ARC Raiders", store: "Xbox"}
	check := func(want ...string) {
		t.Helper()
		if got := findGameFiles(t.Context(), g).paths; !slices.Equal(got, want) {
			t.Errorf("%s with declared paths %v: got %q, want %q", g.store, g.launch, got, want)
		}
	}
	check(gdk, root)
	g.launch = []string{root, strings.ToUpper(root), "Installers/PioneerGame.exe", "PioneerLauncher.exe"}
	check(gdk, root)
	gameFixture(t, filepath.Join(dir, win), "")
	check(gdk, win, root)
	g.store = "Steam"
	g.launch = nil
	check(win, gdk, root)
	// An explicit, nested target takes precedence over a store-based guess.
	g.launch = []string{filepath.Join(dir, gdk)}
	gameFixture(t, filepath.Join(dir, "Binaries", "Win64", "Unrelated.exe"), "")
	check(gdk, win, root)
}

func TestGameFilesPreferKnownGame(t *testing.T) {
	dir := t.TempDir()
	dx := filepath.Join("bin", "Two-DX12.exe")
	for _, name := range []string{"Two.exe", dx, "Documentation.exe", "Other/Binaries/Win64/Other-Win64-Shipping.exe"} {
		gameFixture(t, filepath.Join(dir, name), "")
	}
	g := installedGame{title: "Two", dir: dir}
	if got := findGameFiles(t.Context(), g).paths; !slices.Equal(got, []string{"Two.exe", dx}) {
		t.Fatalf("unexpected title aliases: %q", got)
	}
	deep := filepath.Join("a", "b", "c", "d", "e", "Actual.exe")
	gameFixture(t, filepath.Join(dir, deep), "")
	g.launch = []string{deep}
	if got := findGameFiles(t.Context(), g).paths; !slices.Equal(got, []string{deep}) {
		t.Fatalf("lost a trusted target outside the scan depth: %q", got)
	}
}

func TestGameFilesIgnoreHelperOnlyInstalls(t *testing.T) {
	g := installedGame{dir: t.TempDir(), title: "Game"}
	g.launch = []string{
		"__Installer/Game.exe", "iNsTaLlErS/Bootstrap.exe", "Support/Game.exe", ".egstore/Installers/Test.exe",
		"Setup.exe", "Elytra-Setup.exe", "AntiCheatInstaller.exe", "EasyAntiCheat_EOS.exe", "GameLauncher.exe",
		"Start_Protected_Game.exe", "Game_BE.exe", "Game_EAC.exe", "Launcher.exe", "Bootstrapper.exe",
		"CrashReportClient.exe", "UnityCrashHandler64.exe", "GameUpdater.exe", "Uninstall.exe",
	}
	for _, path := range g.launch {
		gameFixture(t, filepath.Join(g.dir, path), "")
	}
	if got := findGameFiles(t.Context(), g).paths; len(got) != 0 {
		t.Fatalf("assigned a helper to the game: %q", got)
	}
}

func TestGameFilesLimited(t *testing.T) {
	dir := t.TempDir()
	for i := range 70 {
		gameFixture(t, filepath.Join(dir, fmt.Sprint(i), "Game.exe"), "")
	}
	files := findGameFiles(t.Context(), installedGame{dir: dir})
	if len(files.paths) != 63 { // 64 directories including the installation root.
		t.Fatalf("visited an unexpected number of subfolders: %d", len(files.paths))
	}
	shipped := filepath.Join("Zurich", "Binaries", "Win64", "Zurich-Win64-Shipping.exe")
	gameFixture(t, filepath.Join(dir, "Zurich.exe"), "")
	gameFixture(t, filepath.Join(dir, shipped), "")
	if got := findGameFiles(t.Context(), installedGame{dir: dir}).paths; !slices.Equal(got, []string{shipped, "Zurich.exe"}) {
		t.Fatalf("crowded installation hid the packaged game: %q", got)
	}
	for i := range 135 {
		gameFixture(t, filepath.Join(dir, fmt.Sprintf("Game%d.exe", i)), "")
	}
	if got := len(findGameFiles(t.Context(), installedGame{dir: dir}).paths); got != 128 {
		t.Fatalf("expected the scan to stop at 128 game files, got %d", got)
	}
}

func TestGameDirectoriesStayLocal(t *testing.T) {
	dir := t.TempDir()
	for _, path := range []string{"", ".", "\\\\", "C:games", "\\\\server\\share\\games", "\\\\?\\C:\\Games", dir + ":stream", dir + "\x00fake"} {
		if localDirectory(path) {
			t.Errorf("accepted invalid auto-discovery path %q", path)
		}
	}
	// Windows only permits symlinks in certain developer configurations.
	target := filepath.Join(dir, "target")
	gameFixture(t, filepath.Join(target, "nested", "game.exe"), "")
	if err := os.Symlink(target, filepath.Join(dir, "alias")); err == nil {
		if localDirectory(filepath.Join(dir, "alias", "nested")) {
			t.Fatal("followed a link inside a manifest path")
		}
		g := installedGame{dir: dir, launch: []string{"alias/nested/game.exe"}}
		if got := findGameFiles(t.Context(), g).paths; !slices.Equal(got, []string{filepath.Join("target", "nested", "game.exe")}) {
			t.Fatalf("followed a redirected game path: %q", got)
		}
	}
}
