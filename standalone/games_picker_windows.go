package standalone

import (
	"context"
	"fmt"
	"path/filepath"
	"runtime"
	"runtime/cgo"
	"slices"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
	padwindows "padrelay.local/padrelay/windows"
)

const (
	gameRows = 720 + iota
	gameStore
	gameEmpty
	gameSearchLabel
	gameSourceLabel
	gameSource
	wmGamesReady = 0x8000 + 73
)

const newGameHint = "New profiles copy the controls chosen above."

var gameProc = windows.NewCallback(gameDialog)

// A title can be installed through more than one store. The default view
// groups those copies; the store filter lets players pick just one.
type gameRow struct {
	title, stores string
	copies        []installedGame
}

type gamePicker struct {
	editor
	discover                func(context.Context) []installedGame
	browse                  func(uintptr, string) string
	all                     []installedGame
	stores                  []string
	rows                    []*gameRow
	selected                *gameRow
	files                   []string // exact paths for the selected title
	cancel                  context.CancelFunc
	pending                 <-chan func()
	scanning, openWhenReady bool
	requiresLink            bool
	paths                   []string // accepted results
	title                   string
	source                  int
}

func gamePickerTemplate() []byte { return gamePickerLayout().template() }

func gamePickerLayout() dialogLayout {
	const push, list, combo = 0x1000b, 0x00210151, 0x00210213
	return dialogLayout{"PadRelay  •  Add a game", 440, 368, 440, 37, 320, []dialogControl{
		{brandLabel, 0x82, 0x280, 48, 0, 178, 36, "Add a game"},
		{layoutCount, 0x82, 0x4282, 232, 0, 163, 36, "Searching…"},
		{windowClose, 0x80, 0xb, 407, 4, 27, 27, "Close"},
		{gameSearchLabel, 0x82, 0x200, 18, 48, 41, 21, "&Search"},
		{layoutSearch, 0x81, 0x10080, 66, 53, 220, 12, ""},
		{gameStore, 0x85, combo, 301, 49, 121, 124, ""},
		{gameRows, 0x83, list, 12, 82, 416, 167, ""},
		{gameEmpty, 0x82, 1, 20, 151, 400, 33, "Looking for installed games…"},
		{gameSourceLabel, 0x82, 0x200, 18, 257, 54, 21, "Start &with"},
		{gameSource, 0x85, combo, 76, 258, 346, 124, ""},
		{statusLabel, 0x82, 0x80, 18, 285, 404, 30, ""},
		{layoutBrowse, 0x80, push, 17, 332, 110, 24, "Add manually…"},
		{cancelButton, 0x80, push, 241, 332, 73, 24, "Cancel"},
		{saveButton, 0x80, push, 319, 332, 104, 24, "Add game"},
	}}
}

func (e *editor) pickGameSource() ([]string, string, int) {
	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		profileError(e.hwnd.Load(), err)
		return nil, "", 0
	}
	p := &gamePicker{discover: discoverGames, browse: chooseGameIn}
	p.ctx, p.profiles, p.profile = e.ctx, e.profiles, e.profile
	handle := cgo.NewHandle(p)
	defer handle.Delete()
	stop := context.AfterFunc(e.ctx, func() {
		if h := p.hwnd.Load(); h != 0 {
			postMessage.Call(h, wmClose, 0, 0)
		}
	})
	defer stop()
	template := gamePickerTemplate()
	result, _, err := dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&template[0])), e.hwnd.Load(), gameProc, uintptr(handle))
	runtime.KeepAlive(template)
	if result == ^uintptr(0) {
		profileError(e.hwnd.Load(), err)
	}
	if result != 1 || e.ctx.Err() != nil {
		return nil, "", 0
	}
	return p.paths, p.title, p.source
}

// The dialog thread owns the controls and the selected row. A replacement
// search gets a fresh channel, so a late disk read can never select another
// game's file. PostMessage carries no Go pointer and requires no polling.
func gameTask[T any](p *gamePicker, work func(context.Context) T, done func(T)) {
	p.stopTask()
	ctx, cancel := context.WithCancel(p.ctx)
	reply := make(chan func(), 1)
	p.pending, p.cancel = reply, cancel
	hwnd := p.hwnd.Load()
	go func() {
		value := work(ctx)
		if ctx.Err() == nil {
			reply <- func() { done(value) }
			postMessage.Call(hwnd, wmGamesReady, 0, 0)
		}
	}()
}

func (p *gamePicker) stopTask() {
	if p.cancel != nil {
		p.cancel()
		p.cancel, p.pending = nil, nil
	}
}

func (p *gamePicker) initGamePicker() {
	hwnd := p.hwnd.Load()
	_ = padwindows.SetApplicationWindowIcon(hwnd)
	p.style = newEditorStyle(hwnd, gamePickerLayout())
	s := p.style
	if s.dark {
		s.theme(s.control(gameRows), "DarkMode_Explorer")
	}
	p.send(layoutSearch, 0xc5, 128, 0) // EM_SETLIMITTEXT
	p.show(gameRows, false)
	p.add(gameStore, "All stores")
	p.send(gameStore, cbSetCurSel, 0, 0)
	p.enable(gameStore, false)
	p.loadSources()
	p.fileHint(newGameHint)
	p.scanning = true
	gameTask(p, p.discover, func(games []installedGame) {
		p.scanning = false
		p.all = games
		for _, g := range games {
			if !slices.Contains(p.stores, g.store) {
				p.stores = append(p.stores, g.store)
			}
		}
		slices.Sort(p.stores)
		for _, store := range p.stores {
			p.add(gameStore, store)
		}
		p.enable(gameStore, len(p.stores) > 1)
		p.filterGames()
	})
	user32.NewProc("SetFocus").Call(s.control(layoutSearch))
}

func groupGames(games []installedGame, query, store string) []*gameRow {
	query = strings.ToLower(strings.TrimSpace(query))
	var rows []*gameRow
	seen := make(map[string]*gameRow)
	for _, g := range games {
		if store != "" && store != g.store || query != "" && !strings.Contains(strings.ToLower(g.title+" "+g.store), query) {
			continue
		}
		key := strings.ToLower(g.title)
		row := seen[key]
		if row == nil {
			row = &gameRow{title: g.title, stores: g.store}
			rows = append(rows, row)
			seen[key] = row
		} else if !slices.ContainsFunc(row.copies, func(c installedGame) bool { return c.store == g.store }) {
			row.stores += " · " + g.store
		}
		row.copies = append(row.copies, g)
	}
	return rows
}

func (p *gamePicker) filterGames() {
	if p.scanning {
		return
	}
	p.stopTask()
	store := ""
	if i := p.selection(gameStore) - 1; i >= 0 && i < len(p.stores) {
		store = p.stores[i]
	}
	query := strings.TrimSpace(windowText(p.style.control(layoutSearch)))
	p.send(gameRows, 0xb, 0, 0) // WM_SETREDRAW
	p.send(gameRows, lbResetContent, 0, 0)
	p.rows = p.rows[:0]
	index := -1
	for _, row := range groupGames(p.all, query, store) {
		label, err := windows.UTF16PtrFromString(row.title + ", " + row.stores)
		if err != nil || int(p.send(gameRows, lbAddString, 0, uintptr(unsafe.Pointer(label)))) < 0 {
			continue
		}
		if p.selected != nil && strings.EqualFold(p.selected.title, row.title) {
			index = len(p.rows)
		}
		p.rows = append(p.rows, row)
	}
	p.selected = nil
	p.send(gameRows, 0xb, 1, 0)
	p.show(gameRows, len(p.rows) > 0)
	p.show(gameEmpty, len(p.rows) == 0)
	editorInvalidateRect.Call(p.style.control(gameRows), 0, 1)
	p.text(layoutCount, fmt.Sprintf("%d games", len(p.rows)))
	switch len(p.rows) {
	case 0:
		hint := "No installed games found."
		if query != "" || store != "" {
			hint = "No matches. Try another name or store."
		}
		p.text(gameEmpty, hint)
		p.fileHint("Choose Add manually to find a game on your PC.")
		return
	case 1:
		p.text(layoutCount, "1 game")
		if query != "" || store != "" {
			index = 0
		}
	}
	if index < 0 {
		p.fileHint(newGameHint)
		return
	}
	p.send(gameRows, lbSetCurSel, uintptr(index), 0)
	p.selectGame()
}

func clampSource(index int, profiles profileSet) int {
	if index < 0 || index > len(profiles.Games) {
		return 0
	}
	return index
}

func (p *gamePicker) loadSources() {
	p.send(gameSource, cbResetContent, 0, 0)
	names := p.profiles.profileNames()
	for _, name := range names {
		p.add(gameSource, name)
	}
	p.send(gameSource, cbSetCurSel, uintptr(clampSource(p.profile, p.profiles)), 0)
	p.enable(gameSource, len(names) > 1)
}

func (p *gamePicker) chosenSource() int {
	i := p.selection(gameSource)
	if i < 0 || i > len(p.profiles.Games) {
		return clampSource(p.profile, p.profiles)
	}
	return i
}

func (p *gamePicker) showSource(visible bool) {
	if !visible && p.style != nil {
		focus, _, _ := editorGetFocus.Call()
		if focus == p.style.control(gameSource) {
			user32.NewProc("SetFocus").Call(p.style.control(gameRows))
		}
	}
	p.show(gameSourceLabel, visible)
	p.show(gameSource, visible)
	if p.style != nil {
		y := uint16(258)
		if visible {
			y = 285
		}
		p.style.moveControl(statusLabel, 18, y, 404, 30)
	}
}

func (p *gamePicker) resetSelection(hint string) {
	p.files = nil
	p.openWhenReady = false
	p.requiresLink = false
	p.text(saveButton, "Add game")
	p.enable(saveButton, false)
	p.text(statusLabel, hint)
}

func (p *gamePicker) fileHint(hint string) {
	p.resetSelection(hint)
	p.showSource(true)
}

func (p *gamePicker) selectGame() {
	idx := int(p.send(gameRows, lbGetCurSel, 0, 0))
	if idx < 0 || idx >= len(p.rows) || p.selected == p.rows[idx] {
		return
	}
	p.selected = p.rows[idx]
	row := p.selected
	p.resetSelection("Checking this game…")
	gameTask(p, func(ctx context.Context) []string {
		var paths []string
		for _, g := range row.copies {
			if ctx.Err() != nil {
				return nil
			}
			for _, rel := range findGameFiles(ctx, g).paths {
				paths = append(paths, filepath.Join(g.dir, rel))
			}
		}
		return paths
	}, p.showFiles)
}

func (p *gamePicker) showFiles(paths []string) {
	if len(paths) == 0 {
		p.fileHint("No game file found. Choose Add manually to locate it.")
		return
	}
	index, unassigned := 0, false
	for _, path := range paths {
		i := p.profiles.profileIndex(path)
		switch {
		case i == 0:
			unassigned = true
		case index != 0 && i != index:
			p.resetSelection("This game has separate profiles. Pick a store above or choose Add manually.")
			p.showSource(false)
			return
		default:
			index = i
		}
	}
	multipleStores := slices.ContainsFunc(p.selected.copies, func(c installedGame) bool {
		return c.store != p.selected.copies[0].store
	})
	action := "Add game"
	hint := "PadRelay will switch to these controls when you play."
	p.requiresLink = unassigned && (index != 0 || multipleStores)
	switch {
	case index == 0 && multipleStores:
		action = "Add copies"
		hint = "Add these copies to one profile. Pick one store above to keep their controls separate."
	case p.requiresLink && multipleStores:
		action = "Link copies"
		hint = "Link copies to use your existing controls across stores. Pick one store to keep them separate."
	case p.requiresLink:
		action = "Link files"
		hint = "New game files found. Link them to use your existing controls when you play."
	case index != 0:
		action = "Open profile"
		hint = "You already have a profile for this game. Open it to edit your controls."
	}
	p.files = paths
	p.showSource(index == 0)
	p.text(saveButton, action)
	p.text(statusLabel, hint)
	p.enable(saveButton, true)
	if p.openWhenReady {
		p.openWhenReady = false
		p.activateRow()
	}
}

// A double-click can arrive before file discovery finishes. Let the player
// review the choice before combining stores or extending a profile.
func (p *gamePicker) activateRow() {
	if p.requiresLink {
		user32.NewProc("SetFocus").Call(p.style.control(saveButton))
		return
	}
	p.acceptGame()
}

func (p *gamePicker) acceptGame() {
	if p.selected == nil {
		return
	}
	if p.pending != nil {
		p.openWhenReady = true
	} else if len(p.files) > 0 {
		p.paths, p.title, p.source = p.files, p.selected.title, p.chosenSource()
		endDialog.Call(p.hwnd.Load(), 1)
	}
}

func (p *gamePicker) browseGame() {
	p.openWhenReady = false
	dir := ""
	g := p.selected
	if g != nil && len(g.copies) == 1 {
		dir = g.copies[0].dir
	}
	path := p.browse(p.hwnd.Load(), dir)
	if path == "" {
		return
	}
	if !filepath.IsAbs(path) || !strings.EqualFold(filepath.Ext(path), ".exe") {
		p.text(statusLabel, "Select the game’s .exe file.")
		return
	}
	p.paths = []string{filepath.Clean(path)}
	p.title = strings.TrimSuffix(filepath.Base(path), filepath.Ext(path))
	if g != nil {
		for _, c := range g.copies {
			if gameRelativeFile(c.dir, path) != "" {
				p.title = g.title
				break
			}
		}
	}
	p.source = p.chosenSource()
	endDialog.Call(p.hwnd.Load(), 1)
}

func (p *gamePicker) drawGame(ptr uintptr) bool {
	var item editorItem
	editorCopyMemory.Call(uintptr(unsafe.Pointer(&item)), ptr, unsafe.Sizeof(item))
	if item.controlID != gameRows {
		return false
	}
	s, dc, r := p.style, item.dc, item.rect
	pal := s.palette
	s.fill(dc, pal.base, r)
	if int(item.itemID) >= len(p.rows) {
		return true
	}
	g := p.rows[item.itemID]
	fg, meta := pal.text, pal.secondary
	focus := item.state&16 != 0 && s.keyboardFocus()
	if item.state&1 != 0 {
		border := pal.tab
		if focus {
			border = pal.accent
		}
		s.round(dc, r.inset(s.px(1)), pal.tab, border)
		fg = pal.accent
		if !s.dark {
			fg, meta = pal.onAccent, pal.onAccent
		}
	} else if focus {
		s.round(dc, r.inset(s.px(1)), pal.base, pal.accent)
	}
	r.left += s.px(12)
	r.right -= s.px(12)
	textAt(dc, s.small, r, meta, g.stores, 2)
	r.right -= textWidth(dc, s.small, g.stores) + s.px(16)
	textAt(dc, s.medium, r, fg, g.title, 0)
	return true
}

func gameDialog(hwnd, msg, w, l uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, l)
		p := cgo.Handle(l).Value().(*gamePicker)
		p.hwnd.Store(hwnd)
		if p.ctx.Err() != nil {
			endDialog.Call(hwnd, 0)
			return 1
		}
		p.initGamePicker()
		return 0
	}
	handle, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if handle == 0 {
		return 0
	}
	p := cgo.Handle(handle).Value().(*gamePicker)
	if p.style != nil {
		if msg == editorDrawItem && p.drawGame(l) {
			return 1
		}
		if r, ok := p.style.message(msg, w, l); ok {
			return r
		}
	}
	switch msg {
	case wmGamesReady:
		select {
		case update := <-p.pending:
			p.stopTask()
			update()
		default:
		}
		return 1
	case editorNCDestroy:
		p.stopTask()
		p.hwnd.Store(0)
		if p.style != nil {
			p.style.close()
			p.style = nil
		}
	case wmClose:
		endDialog.Call(hwnd, 0)
		return 1
	case wmCommand:
		id, event := int(uint16(w)), w>>16
		switch {
		case id == layoutSearch && event == 0x300: // EN_CHANGE
			p.filterGames()
		case id == gameRows && event == selectChanged:
			p.selectGame()
		case id == gameStore && event == selectChanged:
			p.filterGames()
		case id == gameSource && event == selectChanged:
			// Selection is read when accepting a new game or manual executable.
		case id == gameRows && event == 2: // LBN_DBLCLK
			p.activateRow()
		case id == saveButton && event == 0:
			// Enter in Search or the list arrives as IDOK too. Let
			// players review a link before merging game installations.
			focus, _, _ := user32.NewProc("GetFocus").Call()
			if p.requiresLink && focus != p.style.control(saveButton) {
				p.activateRow()
			} else {
				p.acceptGame()
			}
		case id == layoutBrowse && event == 0:
			p.browseGame()
		case (id == windowClose || id == cancelButton) && event == 0:
			endDialog.Call(hwnd, 0)
		default:
			return 0
		}
		return 1
	}
	return 0
}
