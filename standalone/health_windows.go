package standalone

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"runtime"
	"runtime/cgo"
	"strings"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
	"golang.org/x/sys/windows/registry"
)

const (
	usbipUninstallKey = `Software\Microsoft\Windows\CurrentVersion\Uninstall\{199505b0-b93d-4521-a8c7-897818e0205a}_is1`
	usbipServiceKey   = `SYSTEM\CurrentControlSet\Services\usbip2_ude`
)

const (
	healthDriverTitle = 1040 + iota
	healthDriverBody
	healthConflictTitle
	healthConflictBody
	healthInputTitle
	healthInputBody
	healthRecheckButton
	healthCopyButton
)

var (
	healthKernel32    = windows.NewLazySystemDLL("kernel32.dll")
	healthOpenClip    = user32.NewProc("OpenClipboard")
	healthCloseClip   = user32.NewProc("CloseClipboard")
	healthEmptyClip   = user32.NewProc("EmptyClipboard")
	healthSetClipData = user32.NewProc("SetClipboardData")
	healthGlobalAlloc = healthKernel32.NewProc("GlobalAlloc")
	healthGlobalLock  = healthKernel32.NewProc("GlobalLock")
	healthGlobalUnlk  = healthKernel32.NewProc("GlobalUnlock")
	healthGlobalFree  = healthKernel32.NewProc("GlobalFree")
	healthProc        = windows.NewCallback(healthDialog)
)

type healthSeverity uint8

const (
	healthOK healthSeverity = iota
	healthInfo
	healthWarn
)

func (s healthSeverity) label() string {
	switch s {
	case healthOK:
		return "Ready"
	case healthWarn:
		return "Needs attention"
	default:
		return "Note"
	}
}

type healthItem struct {
	Severity healthSeverity
	Title    string
	Detail   string
}

type driverStatus struct {
	Installed bool
	Version   string
}

type conflictApp struct {
	Name string
	Note string
}

type conflictSpec struct {
	name   string
	note   string
	images []string
}

// Curated list of controller remappers and input wrappers that commonly
// compete with PadRelay Standalone mode for Steam Controller input.
var knownConflicts = [...]conflictSpec{
	{
		name:   "Steam",
		note:   "Steam Input or Desktop Layout can grab your controller in Standalone mode.",
		images: []string{"steam.exe"},
	},
	{
		name:   "DS4Windows",
		note:   "Controller remapping tool.",
		images: []string{"ds4windows.exe"},
	},
	{
		name:   "reWASD",
		note:   "Controller remapping tool.",
		images: []string{"rewasd.exe", "rewasdgui.exe", "rewasdengine.exe"},
	},
	{
		name:   "JoyToKey",
		note:   "Controller-to-keyboard remapper.",
		images: []string{"joytokey.exe"},
	},
	{
		name:   "AntiMicroX",
		note:   "Controller-to-keyboard remapper.",
		images: []string{"antimicrox.exe", "antimicro.exe"},
	},
	{
		name:   "Xpadder",
		note:   "Controller-to-keyboard remapper.",
		images: []string{"xpadder.exe"},
	},
	{
		name:   "x360ce",
		note:   "Xbox controller emulator.",
		images: []string{"x360ce.exe", "x360ce_x64.exe"},
	},
	{
		name:   "GlosSI",
		note:   "Steam Input bridge.",
		images: []string{"glossi.exe", "glossc.exe"},
	},
	{
		name:   "Controller Companion",
		note:   "Desktop controller mapper.",
		images: []string{"controllercompanion.exe"},
	},
	{
		name:   "DualSenseX",
		note:   "Controller remapping tool.",
		images: []string{"dsx.exe", "dualsensex.exe"},
	},
	{
		name:   "BetterJoy",
		note:   "Controller driver wrapper.",
		images: []string{"betterjoy.exe", "betterjoyforcemu.exe"},
	},
	{
		name:   "HidHide",
		note:   "Device hiding utility; check that your Steam Controller isn't hidden.",
		images: []string{"hidhideclient.exe"},
	},
}

var conflictImageIndex map[string]int

func init() {
	conflictImageIndex = make(map[string]int, len(knownConflicts)*2)
	for i, spec := range knownConflicts {
		for _, img := range spec.images {
			conflictImageIndex[img] = i
		}
	}
}

// conflictMatcher matches process basenames in memory without storing or
// logging arbitrary process lists.
type conflictMatcher struct {
	found [len(knownConflicts)]bool
}

func (m *conflictMatcher) observe(imageName string) {
	if imageName == "" {
		return
	}
	if idx, ok := conflictImageIndex[strings.ToLower(strings.TrimSpace(imageName))]; ok {
		m.found[idx] = true
	}
}

func (m *conflictMatcher) results() []conflictApp {
	var out []conflictApp
	for i, hit := range m.found {
		if hit {
			out = append(out, conflictApp{
				Name: knownConflicts[i].name,
				Note: knownConflicts[i].note,
			})
		}
	}
	return out
}

func matchConflictingProcesses(names []string) []conflictApp {
	var m conflictMatcher
	for _, name := range names {
		m.observe(name)
	}
	return m.results()
}

func probeUSBIPDriver() driverStatus {
	if k, err := registry.OpenKey(registry.LOCAL_MACHINE, usbipUninstallKey, registry.QUERY_VALUE|registry.WOW64_64KEY); err == nil {
		defer k.Close()
		v, _, _ := k.GetStringValue("DisplayVersion")
		return driverStatus{Installed: true, Version: strings.TrimSpace(v)}
	}
	if k, err := registry.OpenKey(registry.LOCAL_MACHINE, usbipServiceKey, registry.QUERY_VALUE|registry.WOW64_64KEY); err == nil {
		defer k.Close()
		return driverStatus{Installed: true}
	}
	return driverStatus{}
}

// scanRunningConflicts performs a single on-demand snapshot of running Windows
// process names and returns only matched known controller tools.
func scanRunningConflicts() ([]conflictApp, error) {
	snapshot, err := windows.CreateToolhelp32Snapshot(windows.TH32CS_SNAPPROCESS, 0)
	if err != nil {
		return nil, err
	}
	defer windows.CloseHandle(snapshot)

	var proc windows.ProcessEntry32
	proc.Size = uint32(unsafe.Sizeof(proc))

	var m conflictMatcher
	err = windows.Process32First(snapshot, &proc)
	for err == nil {
		m.observe(windows.UTF16ToString(proc.ExeFile[:]))
		err = windows.Process32Next(snapshot, &proc)
	}
	if !errors.Is(err, windows.ERROR_NO_MORE_FILES) {
		return m.results(), err
	}
	return m.results(), nil
}

func probeLiveOutput() (connected bool, status uint32) {
	_, connected = liveInputs()
	return connected, liveOutput.Load()
}

type healthProbe struct {
	driver    func() driverStatus
	conflicts func() ([]conflictApp, error)
	output    func() (connected bool, status uint32)
	input     func() inputSendSnapshot
	now       func() time.Time
}

func defaultHealthProbe() healthProbe {
	return healthProbe{
		driver:    probeUSBIPDriver,
		conflicts: scanRunningConflicts,
		output:    probeLiveOutput,
		input:     desktopSend.snapshot,
		now:       time.Now,
	}
}

type healthReport struct {
	Driver         healthItem
	Conflicts      healthItem
	Input          healthItem
	DriverMissing  bool
	ConflictCount  int
	InputBlocked   bool
	InputFailCount uint64
}

func (r healthReport) HasWarnings() bool {
	return r.Driver.Severity == healthWarn || r.Conflicts.Severity == healthWarn || r.Input.Severity == healthWarn
}

func (r healthReport) items() [3]healthItem {
	return [3]healthItem{r.Driver, r.Conflicts, r.Input}
}

// SummaryText builds a privacy-safe plain-text summary suitable for copying
// to the clipboard. It never includes arbitrary process lists or file paths.
func (r healthReport) SummaryText() string {
	var b strings.Builder
	b.WriteString("PadRelay Setup Check\r\n")
	for _, row := range []struct {
		label string
		item  healthItem
	}{
		{"Virtual controller driver", r.Driver},
		{"Conflicting controller software", r.Conflicts},
		{"Keyboard & mouse input", r.Input},
	} {
		fmt.Fprintf(&b, "%s: %s — %s\r\n", row.label, row.item.Severity.label(), row.item.Detail)
	}
	return strings.TrimRight(b.String(), "\r\n")
}

func (p healthProbe) run() healthReport {
	var drv driverStatus
	if p.driver != nil {
		drv = p.driver()
	}
	var connected bool
	var outStatus uint32
	if p.output != nil {
		connected, outStatus = p.output()
	}
	var conflicts []conflictApp
	var conflictErr error
	if p.conflicts != nil {
		conflicts, conflictErr = p.conflicts()
	}
	var snap inputSendSnapshot
	if p.input != nil {
		snap = p.input()
	}
	now := time.Now()
	if p.now != nil {
		now = p.now()
	}

	var report healthReport
	report.DriverMissing = !drv.Installed
	report.ConflictCount = len(conflicts)
	report.InputBlocked = snap.Active
	report.InputFailCount = snap.TotalFailed

	report.Driver = evaluateDriverHealth(drv, connected, outStatus)
	report.Conflicts = evaluateConflictHealth(conflicts, conflictErr)
	report.Input = evaluateInputHealth(snap, now)
	return report
}

func evaluateDriverHealth(drv driverStatus, connected bool, outStatus uint32) healthItem {
	verNote := ""
	if drv.Version != "" {
		verNote = " (" + drv.Version + ")"
	}
	if !drv.Installed {
		return healthItem{
			Severity: healthWarn,
			Title:    "Virtual controller driver missing",
			Detail:   "The USB/IP driver isn't installed, so games won't see a virtual Xbox controller. Run PadRelay Setup to install it, then restart Windows if prompted.",
		}
	}
	if connected && outStatus == outputUnavailable {
		return healthItem{
			Severity: healthWarn,
			Title:    "Virtual Xbox output offline",
			Detail:   "USB/IP driver" + verNote + " is installed, but Windows couldn't attach the virtual Xbox controller. Restart Windows if you just installed it, or run PadRelay Setup again.",
		}
	}
	return healthItem{
		Severity: healthOK,
		Title:    "Virtual controller driver ready",
		Detail:   "USB/IP driver" + verNote + " is installed. Games can receive virtual Xbox controller input.",
	}
}

func evaluateConflictHealth(conflicts []conflictApp, err error) healthItem {
	if err != nil {
		return healthItem{
			Severity: healthInfo,
			Title:    "Couldn't check running apps",
			Detail:   "Windows didn't return running apps right now. If controls act strangely, exit Steam or other controller remappers and try again.",
		}
	}
	switch len(conflicts) {
	case 0:
		return healthItem{
			Severity: healthOK,
			Title:    "No conflicting controller apps found",
			Detail:   "No common controller remappers were detected running alongside PadRelay.",
		}
	case 1:
		c := conflicts[0]
		return healthItem{
			Severity: healthWarn,
			Title:    "Potential conflict: " + c.Name,
			Detail:   c.Name + " is running. " + c.Note + " Exit it if your controller stops responding or sends double input.",
		}
	default:
		return healthItem{
			Severity: healthWarn,
			Title:    "Potential conflicting controller apps",
			Detail:   "Running: " + formatConflictNames(conflicts) + ". These apps can grab your controller or cause double input in Standalone mode. Exit them if controls act strangely.",
		}
	}
}

func evaluateInputHealth(snap inputSendSnapshot, now time.Time) healthItem {
	if snap.TotalFailed == 0 {
		return healthItem{
			Severity: healthOK,
			Title:    "Keyboard & mouse input working",
			Detail:   "No blocked keyboard or mouse sends were recorded in this session.",
		}
	}
	noun := "sends"
	if snap.TotalFailed == 1 {
		noun = "send"
	}
	ago := formatHealthAgo(now, snap.LastFailure)
	if snap.Active {
		if sendFailureBlocked(snap.LastCode) {
			return healthItem{
				Severity: healthWarn,
				Title:    "Keyboard & mouse input blocked",
				Detail:   fmt.Sprintf("Windows blocked %d keyboard or mouse %s (last %s: %s). This happens when an administrator window or security prompt has focus.", snap.TotalFailed, noun, ago, snap.LastKind.String()),
			}
		}
		return healthItem{
			Severity: healthWarn,
			Title:    "Keyboard & mouse input failed",
			Detail:   fmt.Sprintf("Windows rejected %d keyboard or mouse %s (last %s: %s, error %d). Focus a standard window and try again.", snap.TotalFailed, noun, ago, snap.LastKind.String(), snap.LastCode),
		}
	}
	return healthItem{
		Severity: healthInfo,
		Title:    "Keyboard & mouse input recovered",
		Detail:   fmt.Sprintf("Working again. Earlier in this session Windows blocked %d keyboard or mouse %s (last %s), usually during an administrator window or security prompt.", snap.TotalFailed, noun, ago),
	}
}

func formatConflictNames(apps []conflictApp) string {
	const limit = 4
	names := make([]string, 0, min(len(apps), limit))
	for i := 0; i < len(apps) && i < limit; i++ {
		names = append(names, apps[i].Name)
	}
	if len(apps) > limit {
		return fmt.Sprintf("%s, +%d more", strings.Join(names, ", "), len(apps)-limit)
	}
	return strings.Join(names, ", ")
}

func formatHealthAgo(now, then time.Time) string {
	if then.IsZero() {
		return "just now"
	}
	age := now.Sub(then)
	if age < 5*time.Second {
		return "just now"
	}
	if age < time.Minute {
		return fmt.Sprintf("%ds ago", int(age.Seconds()))
	}
	if age < time.Hour {
		return fmt.Sprintf("%dm ago", int(age.Minutes()))
	}
	return fmt.Sprintf("%dh ago", int(age.Hours()))
}

// checkStartupHealth is an optional one-shot startup hook for Standalone mode.
// It resets per-session input-send counters and logs only safe summary flags
// (never process lists or arbitrary executable names), with no polling or network.
func checkStartupHealth() {
	desktopSend.reset()
	checkStartupHealthWith(defaultHealthProbe(), nil)
}

func checkStartupHealthWith(probe healthProbe, logFn func(slog.Level, string, ...any)) healthReport {
	report := probe.run()
	emit := logFn
	if emit == nil {
		emit = func(level slog.Level, msg string, args ...any) {
			slog.Log(context.Background(), level, msg, args...)
		}
	}
	if report.DriverMissing {
		emit(slog.LevelWarn, "USB/IP virtual controller driver is not installed; open Tools > Check setup for details")
	}
	if report.ConflictCount > 0 {
		// Log only the count of matched known tools, never process names or lists.
		emit(slog.LevelInfo, "Potential conflicting controller software detected; open Tools > Check setup for details", "count", report.ConflictCount)
	}
	return report
}

const (
	healthDialogWidth = 436
	healthHeader      = 37
	healthFoot        = 274
)

var healthRowY = [3]uint16{48, 122, 198}

func healthLayout() dialogLayout {
	const label, button, push = 0x82, 0x80, 0x1000b
	const w, foot = uint16(healthDialogWidth), uint16(healthFoot)
	const textW = w - 66
	controls := []dialogControl{
		{brandLabel, label, 0x280, 48, 0, w - 86, 36, "Check setup"},
		{windowClose, button, 0xb, w - 33, 4, 27, 27, "Close"},

		{healthDriverTitle, label, 0x280, 48, healthRowY[0], textW, 18, ""},
		{healthDriverBody, label, 0x80, 48, healthRowY[0] + 19, textW, 48, ""},

		{healthConflictTitle, label, 0x280, 48, healthRowY[1], textW, 18, ""},
		{healthConflictBody, label, 0x80, 48, healthRowY[1] + 19, textW, 50, ""},

		{healthInputTitle, label, 0x280, 48, healthRowY[2], textW, 18, ""},
		{healthInputBody, label, 0x80, 48, healthRowY[2] + 19, textW, 48, ""},

		{setHint, label, 0x280, 18, foot + 10, 162, 24, "Local check only."},
		{healthCopyButton, button, push, 186, foot + 10, 88, 24, "Copy summary"},
		{healthRecheckButton, button, push, 280, foot + 10, 78, 24, "Check again"},
		{cancelButton, button, push, 364, foot + 10, 54, 24, "Close"},
	}
	return dialogLayout{"PadRelay  •  Check setup", w, foot + 44, w, healthHeader, foot, controls}
}

type healthForm struct {
	editor
	layout   dialogLayout
	probe    healthProbe
	report   healthReport
	copyText func(hwnd uintptr, text string) error
}

func newHealthForm(ctx context.Context, probe healthProbe) *healthForm {
	return &healthForm{
		editor:   editor{ctx: ctx},
		layout:   healthLayout(),
		probe:    probe,
		copyText: copyHealthClipboard,
	}
}

func (e *editor) openHealth() {
	if e.ctx.Err() != nil || e.ending.Load() {
		return
	}
	e.stopPick()
	e.stopCapture()
	e.refresh(true)
	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		profileError(e.hwnd.Load(), err)
		return
	}
	d := newHealthForm(e.ctx, defaultHealthProbe())
	handle := cgo.NewHandle(d)
	defer handle.Delete()
	stop := context.AfterFunc(e.ctx, func() {
		if hwnd := d.hwnd.Load(); hwnd != 0 {
			postMessage.Call(hwnd, wmClose, 0, 0)
		}
	})
	defer stop()
	template := d.layout.template()
	choice, _, err := dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&template[0])), e.hwnd.Load(), healthProc, uintptr(handle))
	runtime.KeepAlive(template)
	d.hwnd.Store(0)
	if choice == ^uintptr(0) && e.ctx.Err() == nil {
		profileError(e.hwnd.Load(), err)
	}
}

func (d *healthForm) applyFonts() {
	if d.style == nil {
		return
	}
	hwnd := d.hwnd.Load()
	for _, id := range [...]int{healthDriverTitle, healthConflictTitle, healthInputTitle} {
		sendDialogMessage.Call(hwnd, uintptr(id), editorSetFont, d.style.heading, 0)
	}
	sendDialogMessage.Call(hwnd, uintptr(setHint), editorSetFont, d.style.small, 0)
}

func (d *healthForm) populate() {
	d.report = d.probe.run()
	d.text(healthDriverTitle, d.report.Driver.Title)
	d.text(healthDriverBody, d.report.Driver.Detail)
	d.text(healthConflictTitle, d.report.Conflicts.Title)
	d.text(healthConflictBody, d.report.Conflicts.Detail)
	d.text(healthInputTitle, d.report.Input.Title)
	d.text(healthInputBody, d.report.Input.Detail)
}

func (d *healthForm) recheck() {
	d.populate()
	d.text(setHint, "Checked just now.")
	if hwnd := d.hwnd.Load(); hwnd != 0 {
		editorInvalidateRect.Call(hwnd, 0, 1)
	}
}

func (d *healthForm) copySummary() {
	copyFn := d.copyText
	if copyFn == nil {
		copyFn = copyHealthClipboard
	}
	if err := copyFn(d.hwnd.Load(), d.report.SummaryText()); err != nil {
		d.text(setHint, "Couldn't copy summary.")
		return
	}
	d.text(setHint, "Copied to clipboard.")
}

func (d *healthForm) paintBadges(dc uintptr) {
	s := d.style
	if s == nil {
		return
	}
	p := s.palette
	x, r := s.horizontal(27), s.px(12)
	for i, item := range d.report.items() {
		y := s.vertical(int32(healthRowY[i] + 9))
		box := editorRect{x - r, y - r, x + r, y + r}
		var bg, border, fg editorColor
		var glyph string
		switch item.Severity {
		case healthOK:
			bg, border, fg, glyph = p.field, p.live, p.live, "\u2713"
			if !s.dark {
				bg, border, fg = p.tab, p.tab, p.onAccent
			}
		case healthWarn:
			bg, border, fg, glyph = p.tab, p.accent, p.accent, "!"
			if !s.dark {
				bg, border, fg = p.tab, p.tab, p.onAccent
			}
		default:
			bg, border, fg, glyph = p.field, p.line, p.secondary, "i"
			if !s.dark {
				fg = p.text
			}
		}
		s.rounded(dc, box, bg, border, r)
		textAt(dc, s.medium, box, fg, glyph, 1)
	}
}

func (d *healthForm) paintActionButton(item *editorItem) bool {
	id := int(item.controlID)
	if id != healthCopyButton && id != healthRecheckButton && id != cancelButton {
		return false
	}
	s := d.style
	p := s.palette
	dc := item.dc
	r := item.rect
	base := s.controlBackground(item.hwnd)
	over := item.hwnd == s.hover
	pressed := item.state&1 != 0
	focus := item.state&0x10 != 0 && s.keyboardFocus()

	bg, border, fg := p.field, p.line, p.text
	if id == cancelButton {
		bg, border, fg = p.accent, p.accent, p.onAccent
	}
	if over || pressed {
		if bg == p.accent {
			bg = p.accentHover
			if pressed {
				bg = p.accentPress
			}
		} else {
			bg = p.hover
			if pressed {
				bg = p.pressed
			}
		}
		border = bg
	}
	if focus {
		border = p.accent
	}
	s.fill(dc, base, r)
	s.round(dc, r, bg, border)
	textAt(dc, s.medium, r, fg, windowText(item.hwnd), 1)
	return true
}

func healthDialog(hwnd, msg, w, l uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, l)
		d := cgo.Handle(l).Value().(*healthForm)
		d.hwnd.Store(hwnd)
		if d.ctx.Err() != nil {
			endDialog.Call(hwnd, 0)
			return 1
		}
		d.style = newEditorStyle(hwnd, d.layout)
		d.style.afterResize = d.applyFonts
		d.applyFonts()
		d.populate()
		editorSendMessage.Call(hwnd, 0x401, cancelButton, 0) // DM_SETDEFID
		user32.NewProc("SetFocus").Call(d.style.control(cancelButton))
		return 0
	}
	h, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if h == 0 {
		return 0
	}
	d := cgo.Handle(h).Value().(*healthForm)
	if d.style != nil {
		if msg == editorDrawItem {
			var item editorItem
			editorCopyMemory.Call(uintptr(unsafe.Pointer(&item)), l, unsafe.Sizeof(item))
			if item.controlType == 4 && d.paintActionButton(&item) {
				return 1
			}
		}
		if result, ok := d.style.message(msg, w, l); ok {
			if msg == editorEraseBackground {
				d.paintBadges(w)
			}
			return result
		}
	}
	switch msg {
	case editorNCDestroy:
		if d.style != nil {
			d.style.close()
			d.style = nil
		}
		d.hwnd.Store(0)
	case wmClose:
		endDialog.Call(hwnd, cancelButton)
		return 1
	case wmCommand:
		if w>>16 != 0 {
			return 0
		}
		switch uint16(w) {
		case cancelButton, windowClose, saveButton:
			endDialog.Call(hwnd, cancelButton)
		case healthRecheckButton:
			d.recheck()
		case healthCopyButton:
			d.copySummary()
		default:
			return 0
		}
		return 1
	}
	return 0
}

func copyHealthClipboard(hwnd uintptr, text string) error {
	utf16, err := windows.UTF16FromString(text)
	if err != nil {
		return err
	}
	if ok, _, err := healthOpenClip.Call(hwnd); ok == 0 {
		return err
	}
	defer healthCloseClip.Call()
	healthEmptyClip.Call()

	const gmemMoveable = 0x0002
	const cfUnicodeText = 13
	size := uintptr(len(utf16) * 2)
	mem, _, err := healthGlobalAlloc.Call(gmemMoveable, size)
	if mem == 0 {
		return err
	}
	ptr, _, err := healthGlobalLock.Call(mem)
	if ptr == 0 {
		healthGlobalFree.Call(mem)
		return err
	}
	editorCopyMemory.Call(ptr, uintptr(unsafe.Pointer(&utf16[0])), size)
	healthGlobalUnlk.Call(mem)

	if r, _, err := healthSetClipData.Call(cfUnicodeText, mem); r == 0 {
		healthGlobalFree.Call(mem)
		return err
	}
	return nil
}
