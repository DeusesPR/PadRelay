package standalone

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"runtime"
	"runtime/cgo"
	"slices"
	"strconv"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
	"padrelay.local/padrelay/helper"
)

type layoutEntry struct {
	path, label string
	rank        int
	controls    *profile
}

func findLayouts(dir, steam string) []layoutEntry {
	return scanLayouts(context.Background(), dir, steam)
}

func localSubdirs(ctx context.Context, dir string) []string {
	if ctx.Err() != nil || !localDirectory(dir) {
		return nil
	}
	files, _ := os.ReadDir(dir)
	var dirs []string
	for _, f := range files {
		if ctx.Err() != nil {
			return nil
		}
		if f.Type() != os.ModeDir {
			continue
		}
		sub := filepath.Join(dir, f.Name())
		if localDirectory(sub) {
			dirs = append(dirs, sub)
		}
	}
	return dirs
}

func scanLayouts(ctx context.Context, dir, steam string) []layoutEntry {
	if ctx.Err() != nil {
		return nil
	}
	var entries []layoutEntry
	seen := map[string]bool{}
	games := map[string]string{}
	add := func(path string, local bool) {
		path = filepath.Clean(path)
		key := strings.ToLower(path)
		if seen[key] {
			return
		}
		seen[key] = true
		rank := 2
		name := "Steam"
		var title string
		if local {
			data, modTime, err := readLocalLayoutFile(path, 2*maxVDF)
			if err != nil {
				return
			}
			rank = 0
			name = "Saved    " + modTime.Format("Jan 2, 2006  15:04:05")
			if l, err := decodeLayout(data); err == nil {
				title = l.Title
			}
		} else {
			f, _, err := readLocalLayoutFile(path, maxVDF)
			if err != nil {
				return
			}
			root, err := parseKV(f)
			if err != nil || root.key != "controller_mappings" {
				return
			}
			if root.get("controller_type") == "controller_triton" {
				rank = 1
				name = "Steam Controller"
			}
			app := filepath.Base(filepath.Dir(path))
			if games[app] != "" {
				app = games[app]
			}
			name = app + "   /   " + name
			title = root.get("title")
			if title == "" || strings.HasPrefix(title, "#") {
				title = root.child("localization").child("english").get("title")
			}
		}
		if title == "" || !layoutLabel(title) {
			title = filepath.Base(path)
		}
		entries = append(entries, layoutEntry{path: path, label: name + "   ·   " + title, rank: rank})
	}
	scanVDFs := func(folder string) {
		if ctx.Err() != nil || !localDirectory(folder) {
			return
		}
		files, _ := os.ReadDir(folder)
		for _, f := range files {
			if ctx.Err() != nil {
				return
			}
			if f.Type().IsRegular() && strings.EqualFold(filepath.Ext(f.Name()), ".vdf") {
				add(filepath.Join(folder, f.Name()), false)
			}
		}
	}
	if dir != "" {
		dir = filepath.Clean(dir)
		if localDirectory(dir) {
			files, _ := os.ReadDir(dir)
			for _, f := range files {
				if ctx.Err() != nil {
					return nil
				}
				if f.Type().IsRegular() && strings.EqualFold(filepath.Ext(f.Name()), ".json") {
					add(filepath.Join(dir, f.Name()), true)
				}
			}
		}
	}
	if steam != "" {
		steam = filepath.Clean(steam)
		if localDirectory(steam) {
			libraries := []string{steam}
			apps := filepath.Join(steam, "steamapps")
			if localDirectory(apps) {
				if raw, _, err := readLocalLayoutFile(filepath.Join(apps, "libraryfolders.vdf"), maxVDF); err == nil {
					if root, err := parseKV(raw); err == nil && root.key == "libraryfolders" {
						for _, v := range root.children {
							path := v.get("path")
							if path == "" {
								if _, err := strconv.ParseUint(v.key, 10, 32); err == nil {
									path = v.value
								}
							}
							if path == "" {
								continue
							}
							path = filepath.Clean(path)
							if localDirectory(path) && !slices.ContainsFunc(libraries, func(existing string) bool { return strings.EqualFold(existing, path) }) {
								libraries = append(libraries, path)
							}
						}
					}
				}
			}
			for _, lib := range libraries {
				if ctx.Err() != nil {
					return nil
				}
				libApps := filepath.Join(lib, "steamapps")
				if !localDirectory(libApps) {
					continue
				}
				manifests, _ := os.ReadDir(libApps)
				for _, f := range manifests {
					if ctx.Err() != nil {
						return nil
					}
					if !f.Type().IsRegular() {
						continue
					}
					name := strings.ToLower(f.Name())
					if !strings.HasPrefix(name, "appmanifest_") || !strings.HasSuffix(name, ".acf") {
						continue
					}
					if raw, _, err := readLocalLayoutFile(filepath.Join(libApps, f.Name()), maxVDF); err == nil {
						if app, err := parseKV(raw); err == nil && app.key == "appstate" {
							if id, title := app.get("appid"), strings.TrimSpace(app.get("name")); id != "" && title != "" && layoutLabel(title) {
								games[id] = title
							}
						}
					}
				}
			}
			for _, lib := range libraries {
				if ctx.Err() != nil {
					return nil
				}
				configs := filepath.Join(lib, "steamapps", "common", "Steam Controller Configs")
				for _, userDir := range localSubdirs(ctx, configs) {
					for _, appDir := range localSubdirs(ctx, filepath.Join(userDir, "config")) {
						scanVDFs(appDir)
					}
				}
			}
			for _, userDir := range localSubdirs(ctx, filepath.Join(steam, "userdata")) {
				for _, sub := range []string{
					filepath.Join("241100", "remote"),
					filepath.Join("config", "controller_configs"),
					filepath.Join("config", "controller_config"),
				} {
					if ctx.Err() != nil {
						return nil
					}
					base := filepath.Join(userDir, sub)
					if !localDirectory(base) {
						continue
					}
					scanVDFs(base)
					for _, childDir := range localSubdirs(ctx, base) {
						scanVDFs(childDir)
					}
				}
			}
		}
	}
	if ctx.Err() != nil {
		return nil
	}
	slices.SortStableFunc(entries, func(a, b layoutEntry) int {
		if a.rank != b.rank {
			return a.rank - b.rank
		}
		return strings.Compare(a.label, b.label)
	})
	return entries
}

const (
	layoutList = 600 + iota
	layoutBrowse
	layoutReport
	layoutCopy
	layoutFolder
	layoutPath
	layoutCurrent
	layoutOffline
	layoutGames
	layoutSteam
	layoutSearch
	layoutCount
	layoutTitle
	layoutName
	layoutNameLabel
	layoutSaveHelp
	layoutExport
	layoutCommunity
	wmLayoutsReady = 0x8000 + 74
)

var layoutProc = windows.NewCallback(layoutDialog)

type library struct {
	editor
	dir          string
	files        map[int][]layoutEntry
	entries      []layoutEntry
	added        []layoutEntry
	selected     layoutFile
	draft        layoutFile
	lines        []layoutLine
	cancel       context.CancelFunc
	pending      <-chan []layoutEntry
	changing     bool
	missingAudio bool
	scroll       layoutScroll
}

func (e *editor) layoutLibrary(dir string) *library {
	p := e.profiles.at(e.profile)
	l := &library{
		dir: dir, files: make(map[int][]layoutEntry),
		draft: layoutFile{Format: layoutFormat, Title: p.displayName(), Profile: p.portable()},
	}
	l.ctx = e.ctx
	for i, name := range e.profiles.profileNames() {
		if i == e.profile {
			continue
		}
		src := e.profiles.at(i)
		sub := filepath.Base(src.Executable)
		if i == 0 {
			sub = "General controls"
		}
		l.files[layoutGames] = append(l.files[layoutGames], layoutEntry{
			label: sub + "   ·   " + name, controls: src,
		})
	}
	defaults := newProfile("")
	l.files[layoutGames] = append(l.files[layoutGames], layoutEntry{
		label: "PadRelay   ·   Original controls", controls: &defaults,
	})
	return l
}

func libraryTemplate() []byte { return libraryLayout().template() }

func libraryLayout() dialogLayout {
	const push = 0x1000b
	const list = 0x00210141 // list box, strings, vertical scroll, notifications
	return dialogLayout{"PadRelay  •  Layouts & sharing", 632, 376, 235, 76, 330, []dialogControl{
		{brandLabel, 0x82, 0x280, 48, 0, 199, 36, "Layouts & sharing"},
		{layoutCommunity, 0x80, push, 250, 8, 113, 21, "Community…"},
		{layoutFolder, 0x80, push, 373, 8, 100, 21, "Open folder"},
		{layoutBrowse, 0x80, push, 483, 8, 92, 21, "Import…"},
		{windowClose, 0x80, push, 599, 4, 27, 27, "Close"},
		{layoutCurrent, 0x80, push, 18, 43, 95, 23, "Save a copy"},
		{layoutOffline, 0x80, push, 113, 43, 87, 23, "My layouts"},
		{layoutGames, 0x80, push, 200, 43, 101, 23, "Other profiles"},
		{layoutSteam, 0x80, push, 301, 43, 97, 23, "Steam layouts"},
		{layoutPath, 0x82, 0x4282, 407, 43, 207, 23, ""},
		{layoutNameLabel, 0x82, 0, 18, 88, 198, 15, "Layout name"},
		{layoutName, 0x81, 0x10080, 22, 111, 191, 12, ""},
		{layoutSaveHelp, 0x82, 0x80, 18, 140, 199, 118, ""},
		{layoutCount, 0x82, 0, 18, 88, 58, 14, "Search"},
		{layoutSearch, 0x81, 0x10080, 83, 88, 132, 12, ""},
		{layoutList, 0x83, list | 0x10, 12, 111, 212, 208, ""},
		{layoutTitle, 0x82, 0x4280, 254, 85, 228, 20, ""},
		{layoutExport, 0x80, push, 489, 84, 125, 21, "Export layout…"},
		{layoutReport, 0x83, list | 0x20 | 0x4000, 253, 112, 369, 207, ""},
		{statusLabel, 0x82, 0x80, 19, 340, 279, 28, ""},
		{layoutCopy, 0x80, push, 304, 339, 121, 24, "Save a copy…"},
		{cancelButton, 0x80, push, 432, 339, 64, 24, "Close"},
		{saveButton, 0x80, push, 501, 339, 113, 24, "Save copy"},
	}}
}

func (e *editor) openLayouts() {
	dir, err := helper.GetDataDir()
	if err != nil {
		profileError(e.hwnd.Load(), err)
		return
	}
	l := e.layoutLibrary(filepath.Join(dir, "layouts"))
	template := libraryTemplate()
	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		profileError(e.hwnd.Load(), err)
		return
	}
	handle := cgo.NewHandle(l)
	defer handle.Delete()
	result, _, err := dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&template[0])), e.hwnd.Load(), layoutProc, uintptr(handle))
	runtime.KeepAlive(template)
	if result == 1 && e.ctx.Err() == nil {
		e.useLayout(l.selected.Profile)
	} else if result == ^uintptr(0) {
		profileError(e.hwnd.Load(), err)
	}
}

func (e *editor) useLayout(controls profile) {
	p := e.profiles.at(e.profile)
	controls = controls.portable().clone()
	controls.Executable, controls.Aliases, controls.Title = p.Executable, p.Aliases, p.Title
	*p = controls
	e.detail = false
	e.loadProfiles()
	e.syncDraft()
}

// Opening the save screen never scans Steam or the filesystem. Discover
// files only when their tab is requested and keep the dialog responsive.
func (l *library) stopLoading() {
	if l.cancel != nil {
		l.cancel()
		l.pending, l.cancel = nil, nil
	}
}

func (l *library) loadFiles(tab int) {
	ctx, cancel := context.WithCancel(l.ctx)
	ch := make(chan []layoutEntry, 1)
	l.pending, l.cancel = ch, cancel
	dir, hwnd := l.dir, l.hwnd.Load()
	go func() {
		steam := ""
		if tab == layoutSteam {
			dir = ""
			if k, err := registry.OpenKey(registry.CURRENT_USER, "Software\\Valve\\Steam", registry.QUERY_VALUE); err == nil {
				steam, _, _ = k.GetStringValue("SteamPath")
				k.Close()
			}
		}
		entries := scanLayouts(ctx, dir, steam)
		if ctx.Err() == nil {
			ch <- entries
			postMessage.Call(hwnd, wmLayoutsReady, 0, 0)
		}
	}()
}

func (l *library) filesReady() {
	select {
	case files := <-l.pending:
		l.stopLoading()
		tab := l.style.selectedTab
		if tab == layoutOffline {
			for _, a := range l.added {
				files = withoutPath(files, a.path)
			}
			files = append(slices.Clone(l.added), files...)
		}
		l.files[tab] = files
		// Adding a layout already selected it. Loading the rest must
		// not reset a user's selection, focus or confirmation text.
		if len(l.added) > 0 && tab == layoutOffline && windowText(l.style.control(layoutSearch)) == "" {
			for _, v := range files[len(l.added):] {
				l.entries = append(l.entries, v)
				l.addLine(layoutList, v.label)
			}
			l.text(layoutCount, fmt.Sprintf("Find (%d)", len(l.entries)))
			return
		}
		l.filter()
	default:
	}
}

func (l *library) showTab(id int) {
	l.stopLoading()
	l.scroll.reset()
	l.lines = nil
	l.style.selectedTab = id
	for j := layoutCurrent; j <= layoutSteam; j++ {
		editorInvalidateRect.Call(l.style.control(j), 0, 1)
	}
	saving := id == layoutCurrent
	l.visible(saving, layoutName, layoutNameLabel, layoutSaveHelp)
	l.visible(!saving, layoutSearch, layoutCount, layoutList, layoutCopy)
	l.text(layoutPath, "Editing "+l.draft.Title)
	if saving {
		l.prepareSave(l.draft)
		return
	}
	l.changing = true
	l.text(layoutSearch, "")
	l.changing = false
	l.text(saveButton, "Use in editor")
	l.text(layoutExport, "Export selection…")
	if _, ok := l.files[id]; !ok {
		l.loadFiles(id)
	}
	l.filter()
}

func (l *library) prepareSave(source layoutFile) {
	l.missingAudio = false
	l.selected = source
	l.text(layoutName, source.Title)
	l.text(layoutSaveHelp, "Save a copy in My layouts to reuse these controls in another game.\r\n\r\nTo share the controls on the right, choose Export and send the JSON file to a friend. They can open it with Import.")
	l.text(layoutTitle, source.Title)
	l.setReport(source.details())
	l.text(saveButton, "Save copy")
	l.text(layoutExport, "Export layout…")
	l.enable(saveButton, strings.TrimSpace(windowText(l.style.control(layoutName))) != "")
	l.enable(layoutExport, source.usable())
	l.text(statusLabel, "Save copy keeps a reusable layout. Your game controls stay the same.")
	if len(source.SteamVDF) > 0 {
		l.text(statusLabel, "Saved copies keep the original Steam file. Use Export to share just the controls.")
	}
	l.send(layoutName, 0xb1, 0, ^uintptr(0)) // EM_SETSEL
	user32.NewProc("SetFocus").Call(l.style.control(layoutName))
}

func (l *library) filter() {
	id := l.style.selectedTab
	l.scroll.resetControl(layoutList)
	l.send(layoutList, lbResetContent, 0, 0)
	query := strings.ToLower(strings.TrimSpace(windowText(l.style.control(layoutSearch))))
	l.entries = nil
	l.selected = layoutFile{}
	l.missingAudio = false
	entries := l.files[id]
	if id == layoutOffline && l.pending != nil {
		entries = l.added
	}
	for _, v := range entries {
		if strings.Contains(strings.ToLower(v.label+" "+filepath.Base(v.path)), query) {
			l.entries = append(l.entries, v)
			l.addLine(layoutList, v.label)
		}
	}
	l.text(layoutCount, fmt.Sprintf("Find (%d)", len(l.entries)))
	l.enable(layoutList, len(l.entries) > 0)
	if len(l.entries) == 0 {
		l.enable(saveButton, false)
		l.enable(layoutCopy, false)
		l.enable(layoutExport, false)
		title, help := "No matching layouts", "Try a different search or choose Import to open a layout file."
		switch {
		case l.pending != nil:
			title, help = "Finding layouts…", "Looking for files on this PC."
		case query == "" && id == layoutOffline:
			title, help = "No saved layouts yet", "Choose Save a copy to keep a named copy of your current controls."
		case query == "" && id == layoutSteam:
			title, help = "No Steam layouts found", "Save a local copy in Steam or choose Import to select a VDF."
		}
		l.text(layoutTitle, title)
		l.setReport([]layoutLine{{label: help, note: true}})
		l.text(statusLabel, "")
		return
	}
	l.send(layoutList, lbSetCurSel, 0, 0)
	l.preview()
}

func (l *library) preview() {
	i := int(l.send(layoutList, lbGetCurSel, 0, 0))
	if i < 0 || i >= len(l.entries) {
		return
	}
	entry := l.entries[i]
	var err error
	l.missingAudio = false
	if entry.controls != nil {
		_, title, _ := strings.Cut(entry.label, "   ·   ")
		if entry.controls.Executable != "" {
			// Duplicate titles have a local path in the list for disambiguation.
			title = entry.controls.displayName()
		}
		l.selected = layoutFile{Format: layoutFormat, Title: title, Profile: entry.controls.portable()}
	} else {
		l.selected, err = readLayout(entry.path)
		if err == nil {
			l.missingAudio = l.selected.replaceMissingSounds()
		}
	}
	l.enable(saveButton, err == nil && l.selected.usable())
	l.enable(layoutExport, err == nil && l.selected.usable())
	l.enable(layoutCopy, err == nil)
	if err != nil {
		l.selected = layoutFile{}
		l.text(layoutTitle, "Unable to open layout")
		l.setReport([]layoutLine{{label: err.Error(), note: true}})
		l.text(statusLabel, "Choose a different layout.")
		return
	}
	l.text(layoutTitle, l.selected.Title)
	l.setReport(l.selected.details())
	hint := "Export saves the selection to a file. Use in editor loads it for testing."
	if len(l.selected.SteamVDF) > 0 {
		hint = "Check any skipped Steam actions before using this layout."
	}
	if len(l.selected.Sounds) != 0 {
		hint = "This layout includes custom audio. Using it saves the sounds on this PC."
	}
	if l.missingAudio {
		hint = "Some sounds are missing on this PC. The built-in chime will play instead."
	}
	if !l.selected.usable() {
		hint = "No playable mappings. You can still save a copy."
	}
	l.text(statusLabel, hint)
}

func (l layoutFile) usable() bool {
	for i := range sources {
		if l.Profile.binding(i).Output != "" {
			return true
		}
	}
	for i := range axisSources {
		if l.Profile.axis(i).Target != targetOff {
			return true
		}
	}
	return len(l.Profile.Sets) > 0
}
func (l *library) appendPath(path, label string) {
	// Bring the selected file to the top and keep the rest of the
	// library available, even if this is the first tab the user opened.
	entry := layoutEntry{path: path, label: label}
	l.added = append([]layoutEntry{entry}, withoutPath(l.added, path)...)
	if entries, ok := l.files[layoutOffline]; ok {
		l.files[layoutOffline] = append([]layoutEntry{entry}, withoutPath(entries, path)...)
	}
	l.showTab(layoutOffline)
}

func withoutPath(entries []layoutEntry, path string) []layoutEntry {
	return slices.DeleteFunc(entries, func(e layoutEntry) bool {
		return strings.EqualFold(filepath.Clean(path), filepath.Clean(e.path))
	})
}

func (l *library) saveNamedLayout() {
	name := strings.TrimSpace(windowText(l.style.control(layoutName)))
	if name == "" || l.selected.Format != layoutFormat {
		return
	}
	copy := l.selected
	copy.Title = name
	path, err := copy.saveCopy(l.dir)
	if err != nil {
		profileError(l.hwnd.Load(), err)
		return
	}
	l.appendPath(path, "Saved now   ·   "+name)
	l.text(statusLabel, "Saved to My layouts. You can use this copy with any game.")
}

func (l *library) exportTitle() string {
	// Game titles, executable names and Steam metadata should not become
	// shared filenames by default. The user can name the file in Save As.
	if l.style.selectedTab == layoutCurrent {
		if name := strings.TrimSpace(windowText(l.style.control(layoutName))); name != l.selected.Title {
			return name
		}
	}
	return ""
}

func (l *library) exportLayout() {
	selected := l.selected
	if selected.Format != layoutFormat || !selected.usable() {
		return
	}
	hwnd := l.hwnd.Load()
	path, err := chooseLayoutExport(hwnd, l.exportTitle())
	if err != nil {
		profileError(hwnd, err)
		return
	}
	if path == "" {
		return
	}
	includeAudio := false
	if len(selected.Profile.customSounds()) != 0 {
		title, _ := windows.UTF16PtrFromString("Include custom sounds?")
		body, _ := windows.UTF16PtrFromString("Anyone with this file can hear your custom sounds.\n\nChoose Yes to include the audio or No to use the built-in chime in the shared copy. Your own sounds will stay the same.")
		switch answer, _, _ := messageBox.Call(hwnd, uintptr(unsafe.Pointer(body)), uintptr(unsafe.Pointer(title)), 0x123); answer {
		case 6:
			includeAudio = true
		case 7:
		default:
			return
		}
	}
	if err := selected.export(path, includeAudio); err != nil {
		profileError(hwnd, err)
		return
	}
	l.text(statusLabel, "Exported. Send the JSON file to a friend. They can open it in Layouts & sharing → Import.")
}

func layoutDialog(hwnd, msg, w, p uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, p)
		l := cgo.Handle(p).Value().(*library)
		l.hwnd.Store(hwnd)
		l.style = newEditorStyle(hwnd, libraryLayout())
		l.style.afterResize = l.afterResize
		l.initBrowser()
		l.showTab(layoutCurrent)
		return 0 // prepareSave gave focus to the name field.
	}
	h, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if h == 0 {
		return 0
	}
	l := cgo.Handle(h).Value().(*library)
	if msg == editorDrawItem && l.drawRow(p) {
		return 1
	}
	if l.style != nil {
		if result, ok := l.style.message(msg, w, p); ok {
			return result
		}
	}
	switch msg {
	case wmMouseWheel:
		l.handleMouseWheel(w, p)
		setWindowLong.Call(hwnd, 0, 0)
		return 1
	case 0x82:
		l.stopLoading()
		l.closeScroll()
		if l.style != nil {
			l.style.close()
			l.style = nil
		}
		l.hwnd.Store(0)
		return 0
	case wmClose:
		endDialog.Call(hwnd, 0)
		return 1
	case wmLayoutsReady:
		l.filesReady()
		return 1
	}
	if msg != wmCommand || l.style == nil {
		return 0
	}
	id := int(uint16(w))
	if w>>16 == 0x300 && !l.changing {
		if id == layoutSearch && l.style.selectedTab != layoutCurrent {
			l.filter()
		}
		if id == layoutName {
			name := strings.TrimSpace(windowText(l.style.control(layoutName)))
			l.enable(saveButton, name != "")
			l.text(layoutTitle, name)
		}
		return 1
	}
	if id == layoutList && w>>16 == selectChanged {
		l.preview()
		return 1
	}
	if w>>16 != 0 {
		return 0
	}
	switch id {
	case layoutCurrent, layoutGames, layoutSteam, layoutOffline:
		l.showTab(id)
	case cancelButton, windowClose:
		endDialog.Call(hwnd, 0)
	case layoutBrowse:
		if path := chooseFile(hwnd, 1); path != "" {
			l.appendPath(path, "Preview   ·   "+filepath.Base(path))
		}
	case layoutExport:
		l.exportLayout()
	case layoutCommunity:
		url, _ := windows.UTF16PtrFromString("https://github.com/DeusesPR/PadRelay/issues?q=is%3Aissue%20label%3Alayout")
		if err := windows.ShellExecute(windows.Handle(hwnd), nil, url, nil, nil, 1); err != nil {
			profileError(hwnd, err)
		}
	case layoutFolder:
		if err := os.MkdirAll(l.dir, 0700); err != nil {
			profileError(hwnd, err)
			break
		}
		path, _ := windows.UTF16PtrFromString(l.dir)
		if err := windows.ShellExecute(windows.Handle(hwnd), nil, path, nil, nil, 1); err != nil {
			profileError(hwnd, err)
		}
	case layoutCopy:
		if l.selected.Format == layoutFormat && l.style.selectedTab != layoutCurrent {
			selection := l.selected
			l.showTab(layoutCurrent)
			l.prepareSave(selection)
		}
	case saveButton:
		if l.style.selectedTab == layoutCurrent {
			l.saveNamedLayout()
			return 1
		}
		if int(l.send(layoutList, lbGetCurSel, 0, 0)) < 0 || l.selected.Format != layoutFormat || !l.selected.usable() {
			return 1
		}
		title, _ := windows.UTF16PtrFromString("Use this layout?")
		text := fmt.Sprintf("Try %s in %s?\n\nThis replaces the draft controls and shortcuts. Test them before saving in the editor.", l.selected.Title, l.draft.Title)
		if len(l.selected.Sounds) != 0 {
			text += "\n\nIncluded custom sounds will be saved on this PC."
		}
		if l.missingAudio {
			text += "\n\nThe built-in chime will replace sounds missing from this PC."
		}
		if l.selected.Profile.hasDesktopActions() {
			text += "\n\nThis layout can send keyboard or mouse input. Only use layouts you trust."
		}
		body, _ := windows.UTF16PtrFromString(text)
		if answer, _, _ := messageBox.Call(hwnd, uintptr(unsafe.Pointer(body)), uintptr(unsafe.Pointer(title)), 0x124); answer == 6 {
			if err := l.selected.installSounds(); err != nil {
				profileError(hwnd, err)
				break
			}
			endDialog.Call(hwnd, 1)
		}
	default:
		return 0
	}
	return 1
}
