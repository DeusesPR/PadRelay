package standalone

import (
	"context"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"unicode"
)

// Keep manifest paths and automatic file choices inside the game directory.
// GOG usually supplies an absolute path, while Epic and Xbox use relative ones.
func gameRelativeFile(dir, path string) string {
	if filepath.IsAbs(path) {
		rel, err := filepath.Rel(dir, path)
		if err != nil {
			return ""
		}
		path = rel
	}
	if !filepath.IsLocal(path) || strings.ContainsRune(path, 0) || !strings.EqualFold(filepath.Ext(path), ".exe") {
		return ""
	}
	return filepath.Clean(path)
}

type gameFiles struct {
	paths []string // Relative to installedGame.dir, most likely gameplay process first.
}

// Match spelling variants such as Anti-Cheat, AntiCheat and anti_cheat.
func gameFileKey(name string) string {
	return strings.Map(func(r rune) rune {
		if unicode.IsLetter(r) || unicode.IsDigit(r) {
			return unicode.ToLower(r)
		}
		return -1
	}, name)
}

func gameSupportFolder(name string) bool {
	switch gameFileKey(name) {
	case "install", "installer", "installers", "setup", "setups", "prereq", "prereqs", "prerequisites",
		"commonredist", "redist", "redists", "redistributable", "redistributables", "directx", "vcredist",
		"support", "supportfiles", "launcher", "launchers", "updater", "crashreporter", "crashreportclient",
		"anticheat", "easyanticheat", "easyanticheateos", "battleye", "eac", "epiconlineservices",
		"tools", "utilities", "sdk", "thirdparty", "plugins", "dedicatedserver":
		return true
	}
	return false
}

func gameHelper(name string) bool {
	base := strings.ToLower(strings.TrimSuffix(name, filepath.Ext(name)))
	key := gameFileKey(base)
	switch key {
	case "", "install", "launch", "launchgame", "startgame", "bootstrap", "patch", "update", "repair", "config", "configure",
		"settings", "diagnostics", "dxwebsetup", "steam", "steamservice", "galaxyclient", "origin", "msiexec":
		return true
	}
	for _, part := range []string{
		"unins0", "uninstall", "installer", "setup", "vcredist", "prereq", "anticheat", "battleye",
		"startprotectedgame", "epiconlineservices", "launcher", "bootstrapper", "patcher", "updater",
		"crashreport", "crashhandler", "crashpad", "crashsender", "webhelper", "dedicatedserver",
	} {
		if strings.Contains(key, part) {
			return true
		}
	}
	return strings.HasSuffix(key, "helper") || strings.HasSuffix(base, "_be") ||
		strings.HasSuffix(base, "_eac") || strings.HasSuffix(base, "_eac_eos")
}

// Identify related builds within one installation. Matching a running game
// always uses its full executable path, never this shortened name.
func gameFamily(name string) string {
	key := gameFileKey(name)
	for {
		before := key
		for _, suffix := range []string{"shipping", "vulkan", "dx12", "dx11", "d3d12", "d3d11", "wingdk", "win64", "win32", "x64", "x86", "client", "game"} {
			if key != suffix {
				key = strings.TrimSuffix(key, suffix)
			}
		}
		if key == before {
			return key
		}
	}
}

func rankGameFiles(g installedGame, paths []string, declared int) []string {
	if len(paths) < 2 {
		return paths
	}
	// A store can name the bootstrap at the root of an Unreal game. Prefer
	// a related packaged build over that stub, while retaining both aliases.
	// An unrelated binary must never outrank a store's explicit target.
	type candidate struct {
		path, family string
		priority     int
	}
	files := make([]candidate, 0, len(paths))
	manifest, builds := make(map[string]bool), make(map[string]bool)
	title, titleMatch := gameFamily(g.title), false
	for i, path := range paths {
		base := filepath.Base(path)
		stem := strings.TrimSuffix(base, filepath.Ext(base))
		family := gameFamily(stem)
		dir := filepath.Dir(path)
		platform := strings.ToLower(filepath.Base(dir))
		packaged := platform == "win64" || platform == "wingdk" || platform == "win32"
		shipping := strings.HasSuffix(strings.ToLower(stem), "shipping")
		if i < declared {
			manifest[family] = true
		}
		if packaged || shipping {
			builds[family] = true
		}
		titleMatch = titleMatch || family == title
		priority := 0
		switch {
		case i < declared && dir != ".":
			priority = 5
		case platform == "wingdk" && g.store == "Xbox", platform == "win64" && g.store != "Xbox":
			priority = 4
		case packaged:
			priority = 3
		case shipping:
			priority = 2
		case i < declared:
			priority = 1
		}
		priority *= 2
		if shipping {
			priority++
		}
		files = append(files, candidate{path, family, priority})
	}
	// Without a store target, prefer a matching title, then a packaged
	// build with a matching root stub over other files in the same folder.
	aliases := manifest
	if len(aliases) == 0 && titleMatch {
		aliases[title] = true
	}
	if len(aliases) == 0 {
		for _, file := range files {
			if builds[file.family] && filepath.Dir(file.path) == "." {
				aliases[file.family] = true
			}
		}
	}
	if len(aliases) == 0 {
		aliases = builds
	}
	paths = paths[:0]
	// Ties preserve the order given by the store.
	slices.SortStableFunc(files, func(a, b candidate) int { return b.priority - a.priority })
	for _, file := range files {
		if len(aliases) == 0 || aliases[file.family] {
			paths = append(paths, file.path)
		}
	}
	return paths
}

// Resolve only the highlighted game. Steam's appmanifest names the install
// directory, not the executable. Inspect nearby binary folders, with hard
// bounds even for a very large installation. Never run a candidate.
func findGameFiles(ctx context.Context, g installedGame) gameFiles {
	const maxDirs, maxFiles = 64, 128
	var found gameFiles
	g.dir = filepath.Clean(g.dir)
	if ctx.Err() != nil || len(g.dir) <= 3 || !localDirectory(g.dir) {
		return found
	}
	root, err := os.OpenRoot(g.dir)
	if err != nil {
		return found
	}
	defer root.Close()
	seen := make(map[string]bool)
	preferred := map[string]bool{
		"bin": true, "binaries": true, "win64": true, "wingdk": true, "win32": true,
		"game": true, "client": true, gameFileKey(g.title): true,
	}
	add := func(rel string) {
		key := strings.ToLower(rel)
		if seen[key] || gameHelper(filepath.Base(rel)) || !filepath.IsLocal(rel) {
			return
		}
		seen[key] = true
		found.paths = append(found.paths, rel)
		if filepath.Dir(rel) == "." {
			preferred[gameFileKey(strings.TrimSuffix(rel, filepath.Ext(rel)))] = true
		}
	}
	for _, path := range g.launch[:min(len(g.launch), maxFiles)] {
		if ctx.Err() != nil {
			return gameFiles{}
		}
		rel := gameRelativeFile(g.dir, path)
		if rel == "" || slices.ContainsFunc(strings.Split(filepath.Dir(rel), "\\"), gameSupportFolder) {
			continue
		}
		if !localDirectory(filepath.Join(g.dir, filepath.Dir(rel))) {
			continue
		}
		if info, err := root.Lstat(rel); err == nil && info.Mode().IsRegular() {
			add(rel)
		}
	}
	declared := len(found.paths)
	// Scan breadth first, giving project and binary directories priority so
	// even a crowded game folder leaves room for Project\Binaries\Win64.
	dirs := []string{"."}
	remaining := 8192
	for i := 0; i < len(dirs) && len(found.paths) < maxFiles; i++ {
		if ctx.Err() != nil {
			return gameFiles{}
		}
		dir := dirs[i]
		if dir != "." && !localDirectory(filepath.Join(g.dir, dir)) {
			continue
		}
		f, err := root.Open(dir)
		if err != nil {
			continue
		}
		entries, _ := f.ReadDir(remaining)
		f.Close()
		remaining -= len(entries)
		for _, entry := range entries {
			if ctx.Err() != nil {
				return gameFiles{}
			}
			name := entry.Name()
			if entry.Type().IsRegular() && strings.EqualFold(filepath.Ext(name), ".exe") {
				add(filepath.Join(dir, name))
				if len(found.paths) >= maxFiles {
					break
				}
			}
		}
		if remaining <= 0 || len(found.paths) >= maxFiles {
			break
		}
		if strings.Count(dir, "\\") >= 3 || i+1 >= maxDirs {
			continue
		}
		for _, entry := range entries {
			if ctx.Err() != nil {
				return gameFiles{}
			}
			name := entry.Name()
			if !entry.IsDir() || strings.HasPrefix(name, ".") || gameSupportFolder(name) {
				continue
			}
			switch strings.ToLower(name) {
			case "engine", "assets", "content", "localization", "mods", "saves", "logs":
				continue
			}
			if preferred[gameFileKey(name)] {
				dirs = slices.Insert(dirs, i+1, filepath.Join(dir, name))
				dirs = dirs[:min(len(dirs), maxDirs)]
			} else if len(dirs) < maxDirs {
				dirs = append(dirs, filepath.Join(dir, name))
			}
		}
	}
	if ctx.Err() != nil {
		return gameFiles{}
	}
	found.paths = rankGameFiles(g, found.paths, declared)
	return found
}
