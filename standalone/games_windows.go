package standalone

import (
	"bytes"
	"context"
	"encoding/binary"
	"encoding/json"
	"encoding/xml"
	"io"
	"os"
	"path/filepath"
	"slices"
	"strconv"
	"strings"
	"unicode"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
	"padrelay.local/padrelay/steam"
)

// Discovery runs only while Add game is open. Only the chosen executable and
// title leave the picker. No accounts, launcher processes or APIs are needed.
type installedGame struct {
	title, store, dir string
	launch            []string
}

type gameCatalog struct {
	games []installedGame
	seen  map[string]bool
}

func discoverGames(ctx context.Context) []installedGame {
	if ctx.Err() != nil {
		return nil
	}
	var c gameCatalog
	root, _ := steam.ExecuteableDir()
	if root == "" {
		if k, err := registry.OpenKey(registry.LOCAL_MACHINE, "SOFTWARE\\Valve\\Steam", registry.QUERY_VALUE|registry.WOW64_32KEY); err == nil {
			root, _, _ = k.GetStringValue("InstallPath")
			k.Close()
		}
	}
	c.steamGames(ctx, root)
	if dir, err := windows.KnownFolderPath(windows.FOLDERID_ProgramData, windows.KF_FLAG_DONT_VERIFY); err == nil {
		c.epicGames(ctx, filepath.Join(dir, "Epic", "EpicGamesLauncher", "Data", "Manifests"))
	}
	c.gogGames(ctx)
	drives, _ := windows.GetLogicalDrives()
	for i := 0; i < 26 && ctx.Err() == nil; i++ {
		if drives&(1<<i) != 0 {
			c.xboxGames(ctx, string(rune('A'+i))+":\\")
		}
	}
	return c.sorted()
}

func (c *gameCatalog) sorted() []installedGame {
	slices.SortFunc(c.games, func(a, b installedGame) int {
		if n := strings.Compare(strings.ToLower(a.title), strings.ToLower(b.title)); n != 0 {
			return n
		}
		if n := strings.Compare(a.store, b.store); n != 0 {
			return n
		}
		return strings.Compare(a.dir, b.dir)
	})
	return c.games
}

func (c *gameCatalog) add(store, title, dir string, launch ...string) {
	title = strings.TrimSpace(title)
	dir = filepath.Clean(dir)
	if title == "" || len(title) > 1024 || strings.IndexFunc(title, unicode.IsControl) >= 0 || len(dir) <= 3 || !localDirectory(dir) {
		return
	}
	if c.seen == nil {
		c.seen = make(map[string]bool)
	}
	key := strings.ToLower(dir + "\x00" + title)
	if !c.seen[key] {
		c.seen[key] = true
		c.games = append(c.games, installedGame{title, store, dir, launch})
	}
}

// Only inspect local folders during automatic discovery. A registry or
// manifest path may refer to a mapped drive, UNC share or junction.
func localDirectory(path string) bool {
	path = filepath.Clean(path)
	if len(path) < 3 || path[1] != ':' || !filepath.IsAbs(path) || strings.ContainsRune(path, 0) {
		return false
	}
	if len(path) > 3 && !filepath.IsLocal(path[3:]) {
		return false
	}
	root, err := windows.UTF16PtrFromString(path[:3])
	if err != nil {
		return false
	}
	switch windows.GetDriveType(root) {
	case windows.DRIVE_FIXED, windows.DRIVE_REMOVABLE, windows.DRIVE_RAMDISK:
	default:
		return false
	}
	// Check from the root out, so a nested directory cannot redirect a scan.
	const mask = windows.FILE_ATTRIBUTE_DIRECTORY | windows.FILE_ATTRIBUTE_REPARSE_POINT | windows.FILE_ATTRIBUTE_OFFLINE
	for i := 4; i <= len(path); i++ {
		if i != len(path) && path[i] != filepath.Separator {
			continue
		}
		p, _ := windows.UTF16PtrFromString(path[:i])
		attrs, err := windows.GetFileAttributes(p)
		if err != nil || attrs&mask != windows.FILE_ATTRIBUTE_DIRECTORY {
			return false
		}
	}
	return true
}

func gameMetadata(path string, limit int64) []byte {
	info, err := os.Lstat(path)
	if err != nil || !info.Mode().IsRegular() || info.Size() > limit {
		return nil
	}
	f, err := os.Open(path)
	if err != nil {
		return nil
	}
	defer f.Close()
	data, err := io.ReadAll(io.LimitReader(f, limit+1))
	if err != nil || int64(len(data)) > limit {
		return nil
	}
	return bytes.TrimPrefix(data, []byte("\xef\xbb\xbf"))
}

func (c *gameCatalog) steamGames(ctx context.Context, root string) {
	if ctx.Err() != nil || !localDirectory(filepath.Join(root, "steamapps")) {
		return
	}
	libraries := []string{root}
	raw := gameMetadata(filepath.Join(root, "steamapps", "libraryfolders.vdf"), maxVDF)
	if tree, err := parseKV(raw); err == nil && tree.key == "libraryfolders" {
		for _, node := range tree.children {
			if _, err := strconv.ParseUint(node.key, 10, 32); err != nil {
				continue
			}
			path := node.get("path")
			if path == "" {
				path = node.value // Older Steam clients stored a bare path.
			}
			libraries = append(libraries, path)
		}
	}
	seen := make(map[string]bool)
	for _, path := range libraries {
		if ctx.Err() != nil {
			return
		}
		key := strings.ToLower(filepath.Clean(path))
		apps := filepath.Join(path, "steamapps")
		if seen[key] || !localDirectory(apps) {
			continue
		}
		seen[key] = true
		files, _ := os.ReadDir(apps)
		for _, f := range files {
			if ctx.Err() != nil {
				return
			}
			name := strings.ToLower(f.Name())
			if !strings.HasPrefix(name, "appmanifest_") || !strings.HasSuffix(name, ".acf") {
				continue
			}
			app, err := parseKV(gameMetadata(filepath.Join(apps, f.Name()), maxVDF))
			if err != nil || app.key != "appstate" {
				continue
			}
			id, err := strconv.ParseUint(app.get("appid"), 10, 32)
			if err != nil || id == 0 || id == 228980 || id == 241100 || name != "appmanifest_"+app.get("appid")+".acf" {
				continue // Steamworks Common Redistributables and controller configs.
			}
			if flags := app.get("stateflags"); flags != "" {
				state, _ := strconv.ParseUint(flags, 10, 32)
				if state&4 == 0 { // k_EAppStateFullyInstalled
					continue
				}
			}
			dir := app.get("installdir")
			if filepath.IsLocal(dir) && filepath.Clean(dir) != "." {
				c.add("Steam", app.get("name"), filepath.Join(apps, "common", dir))
			}
		}
	}
}

func (c *gameCatalog) epicGames(ctx context.Context, dir string) {
	if ctx.Err() != nil || !localDirectory(dir) {
		return
	}
	files, _ := os.ReadDir(dir)
	for _, f := range files {
		if ctx.Err() != nil {
			return
		}
		if !strings.EqualFold(filepath.Ext(f.Name()), ".item") {
			continue
		}
		var item struct {
			DisplayName, InstallLocation, LaunchExecutable string
			AppName, MainGameAppName                       string
			Incomplete                                     bool `json:"bIsIncompleteInstall"`
		}
		if json.Unmarshal(gameMetadata(filepath.Join(dir, f.Name()), maxVDF), &item) != nil || item.Incomplete {
			continue
		}
		if item.MainGameAppName != "" && !strings.EqualFold(item.MainGameAppName, item.AppName) {
			continue // Add-ons point back to the main game.
		}
		if strings.EqualFold(filepath.Ext(item.LaunchExecutable), ".exe") {
			c.add("Epic Games", item.DisplayName, item.InstallLocation, item.LaunchExecutable)
		}
	}
}

func (c *gameCatalog) gogGames(ctx context.Context) {
	if ctx.Err() != nil {
		return
	}
	key, err := registry.OpenKey(registry.LOCAL_MACHINE, "SOFTWARE\\GOG.com\\Games", registry.ENUMERATE_SUB_KEYS|registry.WOW64_32KEY)
	if err != nil {
		return
	}
	defer key.Close()
	ids, _ := key.ReadSubKeyNames(-1)
	for _, id := range ids {
		if ctx.Err() != nil {
			return
		}
		k, err := registry.OpenKey(key, id, registry.QUERY_VALUE|registry.WOW64_32KEY)
		if err != nil {
			continue
		}
		title, _, _ := k.GetStringValue("gameName")
		dir, _, _ := k.GetStringValue("path")
		exe, _, _ := k.GetStringValue("exe")
		parent, _, _ := k.GetStringValue("dependsOn")
		k.Close()
		if parent == "" || parent == "0" || parent == id {
			c.add("GOG", title, dir, exe)
		}
	}
}

func (c *gameCatalog) xboxGames(ctx context.Context, drive string) {
	if ctx.Err() != nil || !localDirectory(drive) {
		return
	}
	// The Xbox app records its own install folder on each drive. Only read
	// that folder's game descriptors, never package storage or save files.
	data := gameMetadata(filepath.Join(drive, ".GamingRoot"), 65536)
	if len(data) < 12 || len(data)%2 != 0 || string(data[:4]) != "RGBX" || binary.LittleEndian.Uint32(data[4:]) != 1 {
		return
	}
	name := make([]uint16, (len(data)-8)/2)
	for i := range name {
		name[i] = binary.LittleEndian.Uint16(data[8+2*i:])
	}
	folder := windows.UTF16ToString(name)
	if !filepath.IsLocal(folder) || filepath.Clean(folder) == "." {
		return
	}
	dir := filepath.Join(drive, folder)
	if !localDirectory(dir) {
		return
	}
	entries, _ := os.ReadDir(dir)
	for _, entry := range entries {
		if ctx.Err() != nil {
			return
		}
		if !entry.IsDir() || strings.EqualFold(entry.Name(), "GameSave") {
			continue
		}
		content := filepath.Join(dir, entry.Name(), "Content")
		if !localDirectory(content) {
			continue
		}
		var config struct {
			XMLName xml.Name `xml:"Game"`
			Shell   struct {
				Title string `xml:"DefaultDisplayName,attr"`
			} `xml:"ShellVisuals"`
			Files []struct {
				Name string `xml:"Name,attr"`
			} `xml:"ExecutableList>Executable"`
		}
		if xml.Unmarshal(gameMetadata(filepath.Join(content, "MicrosoftGame.config"), maxVDF), &config) != nil || len(config.Files) == 0 {
			continue
		}
		title := config.Shell.Title
		if title == "" || strings.HasPrefix(strings.ToLower(title), "ms-resource:") {
			title = entry.Name()
		}
		var launch []string
		for _, f := range config.Files {
			launch = append(launch, f.Name)
		}
		c.add("Xbox", title, content, launch...)
	}
}
