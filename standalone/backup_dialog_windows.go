package standalone

import (
	"context"
	"fmt"
	"log/slog"
	"path/filepath"
	"runtime"
	"runtime/cgo"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
	padwindows "padrelay.local/padrelay/windows"
)

const (
	backupList = 1100 + iota
	backupDetails
	backupEmpty
)

var backupProc = windows.NewCallback(backupDialog)

// Test seams for headless verification without blocking on modal Win32 loops.
var (
	chooseRecoveryBackup = showRecoveryDialog
	confirmBackupRestore = askBackupRestoreConfirm
)

type backupModal struct {
	editor
	layout       dialogLayout
	backups      []profileBackup
	currentSaved []byte
	recovery     bool
	hasUnsaved   bool
	lines        []layoutLine
	selected     int
	chosen       profileBackup
}

func backupDialogLayout(recovery bool) dialogLayout {
	const (
		button = 0x80
		label  = 0x82
		list   = 0x00210141 // WS_VSCROLL | WS_TABSTOP | LBS_NOTIFY | LBS_HASSTRINGS
		push   = 0x1000b
	)
	windowTitle := "PadRelay  •  Profile backups"
	heading := "Profile backups"
	intro := "Last 3 working saves on this PC."
	hint := "Loads into the editor. Save changes when you’re ready."
	cancelLabel := "Close"
	if recovery {
		windowTitle = "PadRelay  •  Recover profiles"
		heading = "Recover profiles"
		intro = "Your profiles file couldn’t be read. Pick a backup to restore."
		hint = "Your unreadable file will be kept in the local backups folder."
		cancelLabel = "Cancel"
	}
	return dialogLayout{windowTitle, 560, 310, 228, 37, 264, []dialogControl{
		{brandLabel, label, 0x280, 48, 0, 276, 36, heading},
		{layoutCount, label, 0x4282, 330, 0, 190, 36, ""},
		{windowClose, button, 0xb, 527, 4, 27, 27, "Close"},
		{helpLabel, label, 0x80, 16, 46, 200, 28, intro},
		{backupList, 0x83, list | 0x10, 12, 80, 206, 174, ""},
		{backupEmpty, label, 1, 18, 124, 194, 56, "No local backups yet.\nSave changes in the editor to create one."},
		{layoutTitle, label, 0x4280, 244, 46, 300, 20, ""},
		{backupDetails, 0x83, list | 0x20 | 0x4000, 244, 72, 302, 182, ""},
		{setHint, label, 0x80, 18, 273, 334, 28, hint},
		{cancelButton, button, push, 360, 275, 68, 24, cancelLabel},
		{saveButton, button, push, 434, 275, 110, 24, "Restore backup"},
	}}
}

// loadEditorProfiles loads the profiles database for the editor. If the file
// exists as a local regular file but is corrupted or unreadable, and at least
// one local known-good backup exists, it asks for explicit user consent before
// preserving the corrupted original and restoring the chosen backup.
func loadEditorProfiles(path string, onRecovery func(profileSet)) (profileSet, error) {
	set, err := loadProfiles(path)
	if err == nil {
		return set, nil
	}
	if !isLocalRegularProfileFile(path) {
		return profileSet{}, err
	}
	backups := listProfileBackups(path)
	if len(backups) == 0 {
		return profileSet{}, err
	}
	chosen, accepted, dlgErr := chooseRecoveryBackup(backups, err)
	if dlgErr != nil {
		return profileSet{}, dlgErr
	}
	if !accepted {
		return profileSet{}, errBackupRecoveryCancelled
	}
	restored, preserved, restoreErr := restoreProfileBackup(path, chosen)
	if restoreErr != nil {
		return profileSet{}, restoreErr
	}
	slog.Info("Restored local profile backup", "backup", filepath.Base(chosen.path), "preserved", filepath.Base(preserved))
	if onRecovery != nil {
		onRecovery(restored)
	}
	return restored, nil
}

func showRecoveryDialog(backups []profileBackup, _ error) (profileBackup, bool, error) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	defer editorDPI()()
	return runBackupDialog(context.Background(), 0, backups, nil, true, false)
}

func askBackupRestoreConfirm(hwnd uintptr, b profileBackup, hasUnsaved bool) bool {
	title, _ := windows.UTF16PtrFromString("Restore this backup?")
	text := fmt.Sprintf("Load the backup from %s into the editor?\n\nYou can inspect and test the restored controls before saving.", b.savedAt.Format("Jan 2, 2006  15:04:05"))
	if hasUnsaved {
		text += "\n\nYour unsaved edits will be replaced."
	}
	body, err := windows.UTF16PtrFromString(text)
	if err != nil {
		return false
	}
	// MB_YESNO | MB_ICONQUESTION | MB_DEFBUTTON2
	answer, _, _ := messageBox.Call(hwnd, uintptr(unsafe.Pointer(body)), uintptr(unsafe.Pointer(title)), 0x124)
	return answer == 6
}

func runBackupDialog(ctx context.Context, owner uintptr, backups []profileBackup, currentSaved []byte, recovery, hasUnsaved bool) (profileBackup, bool, error) {
	if ctx.Err() != nil {
		return profileBackup{}, false, nil
	}
	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		return profileBackup{}, false, err
	}
	d := &backupModal{
		layout:       backupDialogLayout(recovery),
		backups:      backups,
		currentSaved: currentSaved,
		recovery:     recovery,
		hasUnsaved:   hasUnsaved,
		selected:     -1,
	}
	d.ctx = ctx
	handle := cgo.NewHandle(d)
	defer handle.Delete()
	stop := context.AfterFunc(ctx, func() {
		if h := d.hwnd.Load(); h != 0 {
			postMessage.Call(h, wmClose, 0, 0)
		}
	})
	defer stop()
	template := d.layout.template()
	result, _, err := dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&template[0])), owner, backupProc, uintptr(handle))
	runtime.KeepAlive(template)
	d.hwnd.Store(0)
	if result == ^uintptr(0) {
		return profileBackup{}, false, fmt.Errorf("could not open profile backups: %w", err)
	}
	if result != 1 || ctx.Err() != nil {
		return profileBackup{}, false, nil
	}
	return d.chosen, true, nil
}

// openBackups opens the local profile backup browser from the editor.
func (e *editor) openBackups() {
	if e.ctx.Err() != nil || e.ending.Load() {
		return
	}
	e.stopPick()
	e.stopCapture()
	path, err := defaultProfilesPath()
	if err != nil {
		profileError(e.hwnd.Load(), err)
		return
	}
	e.openBackupsAt(path)
}

func (e *editor) openBackupsAt(path string) {
	if e.ctx.Err() != nil || e.ending.Load() {
		return
	}
	hasUnsaved := e.commitPage() != nil || e.hasChanges()
	backups := listProfileBackups(path)
	chosen, ok, err := runBackupDialog(e.ctx, e.hwnd.Load(), backups, e.saved, false, hasUnsaved)
	if err != nil {
		profileError(e.hwnd.Load(), err)
		return
	}
	if ok && e.ctx.Err() == nil {
		e.applyBackup(chosen.profiles)
	}
}

func (e *editor) applyBackup(restored profileSet) {
	e.exitTest(false)
	e.setDetail(false)
	path := e.profiles.at(e.profile).Executable
	e.profiles = restored.clone()
	e.profile = e.profiles.profileIndex(path)
	e.justSaved = false
	e.loadProfiles()
	e.syncDraft()
}

func (d *backupModal) initBackupDialog() {
	hwnd := d.hwnd.Load()
	_ = padwindows.SetApplicationWindowIcon(hwnd)
	d.style = newEditorStyle(hwnd, d.layout)
	d.style.afterResize = d.afterResize
	if d.style.dark {
		for _, id := range []int{backupList, backupDetails} {
			d.style.theme(d.style.control(id), "DarkMode_Explorer")
		}
	}
	d.sizeBackupList()
	switch len(d.backups) {
	case 0:
		d.text(layoutCount, "No backups")
	case 1:
		d.text(layoutCount, "1 local backup")
	default:
		d.text(layoutCount, fmt.Sprintf("%d local backups", len(d.backups)))
	}
	for _, b := range d.backups {
		label, err := windows.UTF16PtrFromString(backupListLabel(b, d.currentSaved))
		if err == nil {
			d.send(backupList, lbAddString, 0, uintptr(unsafe.Pointer(label)))
		}
	}
	hasBackups := len(d.backups) > 0
	d.show(backupList, hasBackups)
	d.show(backupEmpty, !hasBackups)
	d.enable(saveButton, hasBackups)
	if hasBackups {
		d.send(backupList, lbSetCurSel, 0, 0)
		d.selectBackup(0)
	} else {
		d.text(layoutTitle, "No local backups yet")
		d.setDetails([]layoutLine{
			{label: "PadRelay keeps your last 3 known-good saves locally on this PC whenever you save profile changes.", note: true},
		})
	}
	if d.recovery {
		// Recovery requires explicit user consent; keep Cancel as the default button.
		editorSendMessage.Call(hwnd, 0x401, cancelButton, 0) // DM_SETDEFID
		user32.NewProc("SetForegroundWindow").Call(hwnd)
		user32.NewProc("SetFocus").Call(d.style.control(cancelButton))
	} else if hasBackups {
		user32.NewProc("SetFocus").Call(d.style.control(backupList))
	} else {
		user32.NewProc("SetFocus").Call(d.style.control(cancelButton))
	}
}

func (d *backupModal) sizeBackupList() {
	if d.style == nil {
		return
	}
	if h := d.style.control(backupList); h != 0 {
		editorSendMessage.Call(h, lbSetItemHeight, 0, uintptr(min(255, d.style.px(54))))
	}
}

func (d *backupModal) afterResize() {
	d.sizeBackupList()
	if len(d.lines) > 0 {
		d.setDetails(d.lines)
	}
}

func (d *backupModal) selectBackup(index int) {
	if index < 0 || index >= len(d.backups) {
		d.selected = -1
		d.enable(saveButton, false)
		return
	}
	d.selected = index
	b := d.backups[index]
	d.text(layoutTitle, backupTitle(index, b))
	d.setDetails(backupDetailsLines(b, d.recovery))
	d.enable(saveButton, true)
}

func (d *backupModal) setDetails(rows []layoutLine) {
	if d.style == nil {
		return
	}
	s := d.style
	h := s.control(backupDetails)
	d.send(backupDetails, 0xb, 0, 0) // WM_SETREDRAW
	d.send(backupDetails, lbResetContent, 0, 0)
	d.lines = rows
	var r editorRect
	editorGetClientRect.Call(h, uintptr(unsafe.Pointer(&r)))
	r.right -= s.px(24)
	dc, _, _ := user32.NewProc("GetDC").Call(h)
	defer user32.NewProc("ReleaseDC").Call(h, dc)
	for i, row := range rows {
		text, err := windows.UTF16PtrFromString(row.String())
		if err != nil || int(d.send(backupDetails, lbAddString, 0, uintptr(unsafe.Pointer(text)))) != i {
			break
		}
		height := s.px(32)
		switch {
		case row.note:
			height = max(s.px(26), wrapped(dc, s.small, r, s.palette.secondary, row.label, true)+s.px(10))
		case row.value == "":
			height = max(s.px(38), wrapped(dc, s.medium, r, s.palette.text, row.label, true)+s.px(14))
		default:
			right := r
			right.left = s.px(122)
			height = max(height, wrapped(dc, s.small, right, s.palette.text, row.value, true)+s.px(12))
		}
		d.send(backupDetails, lbSetItemHeight, uintptr(i), uintptr(min(255, height)))
	}
	d.send(backupDetails, 0xb, 1, 0)
	editorInvalidateRect.Call(h, 0, 1)
}

func (d *backupModal) acceptSelected() bool {
	if d.selected < 0 || d.selected >= len(d.backups) {
		return false
	}
	b := d.backups[d.selected]
	// Re-verify the backup file on disk before accepting it.
	data, _, err := readLocalBackupData(b.path)
	if err != nil {
		profileError(d.hwnd.Load(), errBackupInvalid)
		return false
	}
	parsed, err := parseProfiles(data)
	if err != nil {
		profileError(d.hwnd.Load(), errBackupInvalid)
		return false
	}
	b.profiles, b.raw = parsed, data
	if !d.recovery && !confirmBackupRestore(d.hwnd.Load(), b, d.hasUnsaved) {
		return false
	}
	d.chosen = b
	return true
}

func (d *backupModal) drawBackupItem(ptr uintptr) bool {
	var item editorItem
	editorCopyMemory.Call(uintptr(unsafe.Pointer(&item)), ptr, unsafe.Sizeof(item))
	if item.controlType != 2 { // ODT_LISTBOX
		return false
	}
	s := d.style
	p := s.palette
	dc, r, i := item.dc, item.rect, int(item.itemID)
	if item.controlID == backupList {
		s.fill(dc, p.base, r)
		if i < 0 || i >= len(d.backups) {
			return true
		}
		b := d.backups[i]
		selected := item.state&1 != 0
		focus := item.state&16 != 0 && s.keyboardFocus()
		fg, meta := p.text, p.secondary
		if selected {
			border := p.tab
			if focus {
				border = p.accent
			}
			s.round(dc, r.inset(s.px(2)), p.tab, border)
			fg = p.accent
			if !s.dark {
				fg, meta = p.onAccent, p.onAccent
			}
		} else if focus {
			s.round(dc, r.inset(s.px(2)), p.base, p.accent)
		}
		x, y := r.left+s.px(12), (r.top+r.bottom)/2
		end := r.right - s.px(12)
		line1 := b.savedAt.Format("Jan 2, 2006  15:04:05")
		if i == 0 {
			line1 += "  ·  Latest"
		}
		line2 := backupSubtitle(b, d.currentSaved)
		textAt(dc, s.medium, editorRect{x, y - s.px(20), end, y}, fg, line1, 0)
		textAt(dc, s.small, editorRect{x, y + 1, end, y + s.px(20)}, meta, line2, 0)
		return true
	}
	if item.controlID != backupDetails {
		return false
	}
	s.fill(dc, p.sidebar, r)
	if i < 0 || i >= len(d.lines) {
		return true
	}
	row := d.lines[i]
	r.right -= s.px(8)
	switch {
	case row.note:
		r.top += s.px(5)
		textAt(dc, s.smallIcons, editorRect{r.left, r.top, r.left + s.px(17), r.top + s.px(17)}, p.accent, "\ue946", 1)
		r.left += s.px(24)
		wrapped(dc, s.small, r, p.secondary, row.label, false)
	case row.value == "":
		r.top += s.px(9)
		wrapped(dc, s.medium, r, p.text, row.label, false)
	default:
		s.fill(dc, p.line, editorRect{r.left, r.bottom - 1, r.right, r.bottom})
		key := r
		key.right = r.left + s.px(116)
		textAt(dc, s.small, key, p.secondary, sanitizeBackupLabel(row.label), 0)
		r.left += s.px(122)
		height := wrapped(dc, s.small, r, p.text, row.value, true)
		r.top += max(0, (r.bottom-r.top-height)/2)
		wrapped(dc, s.small, r, p.text, row.value, false)
	}
	return true
}

func sanitizeBackupLabel(s string) string {
	return strings.Map(func(r rune) rune {
		if r < 32 {
			return ' '
		}
		return r
	}, s)
}

func backupDialog(hwnd, msg, w, l uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, l)
		d := cgo.Handle(l).Value().(*backupModal)
		d.hwnd.Store(hwnd)
		if d.ctx.Err() != nil {
			endDialog.Call(hwnd, 0)
			return 1
		}
		d.initBackupDialog()
		return 0
	}
	h, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if h == 0 {
		return 0
	}
	d := cgo.Handle(h).Value().(*backupModal)
	if d.style != nil {
		if msg == editorDrawItem && d.drawBackupItem(l) {
			return 1
		}
		if r, ok := d.style.message(msg, w, l); ok {
			return r
		}
	}
	switch msg {
	case editorNCDestroy:
		d.hwnd.Store(0)
		if d.style != nil {
			d.style.close()
			d.style = nil
		}
	case wmClose:
		endDialog.Call(hwnd, 0)
		return 1
	case wmCommand:
		id, event := int(uint16(w)), w>>16
		switch {
		case id == backupList && event == selectChanged:
			d.selectBackup(int(d.send(backupList, lbGetCurSel, 0, 0)))
		case id == saveButton && event == 0:
			if d.acceptSelected() {
				endDialog.Call(hwnd, 1)
			}
		case (id == cancelButton || id == windowClose) && event == 0:
			endDialog.Call(hwnd, 0)
		default:
			return 0
		}
		return 1
	}
	return 0
}
