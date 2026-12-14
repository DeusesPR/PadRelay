package standalone

import (
	"context"
	"fmt"
	"math"
	"runtime"
	"runtime/cgo"
	"slices"
	"strings"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/sdl"
)

const (
	calFirstID = 1100 + iota
	calHeaderStatus
	calTabSticks
	calTabTriggers
	calTabGyro
	calTabDiag

	// Sticks tab
	calStickCanvas
	calLeftDZLabel
	calLeftDZ
	calRightDZLabel
	calRightDZ
	calStickMeasure
	calStickApply
	calStickReset
	calStickHint

	// Triggers tab
	calTriggerCanvas
	calLeftTrigTitle
	calLeftTrigDZLabel
	calLeftTrigDZ
	calLeftTrigSoftLabel
	calLeftTrigSoft
	calLeftTrigFullLabel
	calLeftTrigFull
	calRightTrigTitle
	calRightTrigDZLabel
	calRightTrigDZ
	calRightTrigSoftLabel
	calRightTrigSoft
	calRightTrigFullLabel
	calRightTrigFull
	calTrigMeasure
	calTrigReset
	calTrigHint

	// Gyro tab
	calGyroCanvas
	calGyroPresetLabel
	calGyroPreset0
	calGyroPreset1
	calGyroPreset2
	calGyroPreset3
	calGyroMeasure
	calGyroReset
	calGyroDeadzoneLabel
	calGyroDeadzone
	calGyroHint

	// Diagnostics tab
	calDiagCanvas
	calDiagReset
	calDiagCopy
	calDiagHint
)

const (
	calTabIndexSticks = iota
	calTabIndexTriggers
	calTabIndexGyro
	calTabIndexDiag
)

const calTimer = 0x7115

var (
	calDialogProc = windows.NewCallback(calibrationDialog)
	calCanvasProc uintptr

	calKernel32       = windows.NewLazySystemDLL("kernel32.dll")
	calGlobalAlloc    = calKernel32.NewProc("GlobalAlloc")
	calGlobalLock     = calKernel32.NewProc("GlobalLock")
	calGlobalUnlock   = calKernel32.NewProc("GlobalUnlock")
	calGlobalFree     = calKernel32.NewProc("GlobalFree")
	calOpenClipboard  = user32.NewProc("OpenClipboard")
	calCloseClipboard = user32.NewProc("CloseClipboard")
	calEmptyClipboard = user32.NewProc("EmptyClipboard")
	calSetClipboard   = user32.NewProc("SetClipboardData")
)

func init() {
	calCanvasProc = windows.NewCallback(calibrationCanvasSubclass)
}

type stickTrail struct {
	pts   [24]vector
	head  int
	count int
}

func (t *stickTrail) push(v vector) {
	if t.count > 0 {
		last := t.pts[(t.head-1+len(t.pts))%len(t.pts)]
		if math.Abs(last.x-v.x) < 0.002 && math.Abs(last.y-v.y) < 0.002 {
			return
		}
	}
	t.pts[t.head] = v
	t.head = (t.head + 1) % len(t.pts)
	if t.count < len(t.pts) {
		t.count++
	}
}

func (t *stickTrail) clear() { *t = stickTrail{} }

type calibrationForm struct {
	editor
	draft       profile
	cal         deviceCalibration
	tab         int
	timerActive bool

	// Live telemetry snapshots updated on the UI timer.
	link      linkSnapshot
	diag      inputDiagSnapshot
	rawSticks [4]int16
	rawTrigs  [2]int16
	rawGyro   rawGyroReading
	trails    [2]stickTrail

	// Interactive calibration sessions.
	stickSampler stickDriftSampler
	stickResults [2]stickDriftResult
	hasStickRes  bool

	trigCal     triggerCalibrator
	trigResults [2]triggerCalResult
	hasTrigRes  bool

	gyroSampling bool
	gyroProgress float64
	gyroSamples  int
	gyroResult   gyroBiasResult
	hasGyroRes   bool

	// Combo option tables so custom existing profile values stay selectable.
	leftDZOpts   []int
	rightDZOpts  []int
	gyroDZOpts   []int
	trigDZOpts   [2][]int
	trigSoftOpts [2][]int
	trigFullOpts [2][]int

	// Offscreen paint buffers and accessible text throttle.
	frames         [4]mapBitmap
	lastAccessText [4]string
	nextAccessSync time.Time
	headerText     string
	nowFunc        func() time.Time
	ticksFunc      func() uint64
}

func (f *calibrationForm) now() time.Time {
	if f.nowFunc != nil {
		return f.nowFunc()
	}
	return time.Now()
}

func (f *calibrationForm) ticksNS() uint64 {
	if f.ticksFunc != nil {
		return f.ticksFunc()
	}
	return sdl.GetTicksNS()
}

func calLayout() dialogLayout {
	const (
		button   = 0x80
		label    = 0x82
		combo    = 0x85
		tab      = 0x10000
		push     = tab | 0xb
		dropdown = 0x00210213
		canvas   = tab | 0x100
	)
	const width, foot = 540, 310
	controls := []dialogControl{
		{brandLabel, label, 0x280, 48, 0, 230, 36, "Calibration & diagnostics"},
		{calHeaderStatus, label, 0x4282, 282, 0, 216, 36, ""},
		{windowClose, button, 0xb, width - 33, 4, 27, 27, "Close"},

		{calTabSticks, button, push, 18, 43, 126, 21, "&Sticks"},
		{calTabTriggers, button, push, 144, 43, 126, 21, "&Triggers"},
		{calTabGyro, button, push, 270, 43, 126, 21, "&Gyro"},
		{calTabDiag, button, push, 396, 43, 126, 21, "&Diagnostics"},

		// Sticks tab
		{calStickCanvas, label, canvas, 18, 72, 504, 152, "Stick drift and deadzone visualization"},
		{calLeftDZLabel, label, 0x200, 18, 232, 86, 19, "Left &deadzone"},
		{calLeftDZ, combo, dropdown, 108, 231, 76, 130, ""},
		{calRightDZLabel, label, 0x200, 202, 232, 92, 19, "Right d&eadzone"},
		{calRightDZ, combo, dropdown, 298, 231, 76, 130, ""},
		{calStickReset, button, push, 414, 231, 108, 21, "Reset sticks"},
		{calStickMeasure, button, push, 18, 258, 146, 22, "&Measure stick drift"},
		{calStickApply, button, push, 172, 258, 156, 22, "&Apply recommended"},
		{calStickHint, label, 0x80, 18, 284, 504, 22, ""},

		// Triggers tab
		{calTriggerCanvas, label, canvas, 18, 72, 504, 144, "Trigger travel and calibration visualization"},
		{calLeftTrigTitle, label, 0x280, 18, 224, 68, 19, "Left (L2)"},
		{calLeftTrigDZLabel, label, 0x200, 90, 224, 48, 19, "Deadzone"},
		{calLeftTrigDZ, combo, dropdown, 140, 223, 62, 130, ""},
		{calLeftTrigSoftLabel, label, 0x200, 212, 224, 46, 19, "Soft pull"},
		{calLeftTrigSoft, combo, dropdown, 260, 223, 62, 130, ""},
		{calLeftTrigFullLabel, label, 0x200, 332, 224, 46, 19, "Full pull"},
		{calLeftTrigFull, combo, dropdown, 380, 223, 62, 130, ""},
		{calRightTrigTitle, label, 0x280, 18, 250, 68, 19, "Right (R2)"},
		{calRightTrigDZLabel, label, 0x200, 90, 250, 48, 19, "Deadzone"},
		{calRightTrigDZ, combo, dropdown, 140, 249, 62, 130, ""},
		{calRightTrigSoftLabel, label, 0x200, 212, 250, 46, 19, "Soft pull"},
		{calRightTrigSoft, combo, dropdown, 260, 249, 62, 130, ""},
		{calRightTrigFullLabel, label, 0x200, 332, 250, 46, 19, "Full pull"},
		{calRightTrigFull, combo, dropdown, 380, 249, 62, 130, ""},
		{calTrigMeasure, button, push, 18, 276, 150, 22, "&Calibrate range"},
		{calTrigReset, button, push, 176, 276, 108, 22, "Reset triggers"},
		{calTrigHint, label, 0x80, 292, 276, 230, 28, ""},

		// Gyro tab
		{calGyroCanvas, label, canvas, 18, 72, 504, 144, "Gyroscope bias and live angular rate"},
		{calGyroPresetLabel, label, 0x280, 18, 224, 94, 19, "Sensitivity preset"},
		{calGyroPreset0, button, push, 116, 223, 98, 21, "Precision (60%)"},
		{calGyroPreset1, button, push, 216, 223, 98, 21, "Balanced (100%)"},
		{calGyroPreset2, button, push, 316, 223, 98, 21, "Fast (165%)"},
		{calGyroPreset3, button, push, 416, 223, 106, 21, "High (230%)"},
		{calGyroMeasure, button, push, 18, 252, 156, 22, "&Calibrate gyro bias"},
		{calGyroReset, button, push, 182, 252, 104, 22, "Reset bias"},
		{calGyroDeadzoneLabel, label, 0x200, 344, 254, 94, 19, "Gyro &deadzone"},
		{calGyroDeadzone, combo, dropdown, 442, 253, 80, 130, ""},
		{calGyroHint, label, 0x80, 18, 280, 504, 24, ""},

		// Diagnostics tab
		{calDiagCanvas, label, canvas, 18, 72, 504, 198, "Controller battery, signal, input rate, and gaps diagnostics"},
		{calDiagReset, button, push, 18, 278, 124, 22, "&Reset counters"},
		{calDiagCopy, button, push, 150, 278, 136, 22, "&Copy diagnostics"},
		{calDiagHint, label, 0x80, 294, 278, 228, 26, ""},

		// Footer
		{statusLabel, label, 0x80, 18, foot + 8, 326, 30, ""},
		{cancelButton, button, push, 352, foot + 11, 66, 23, "Cancel"},
		{saveButton, button, push, 424, foot + 11, 98, 23, "Use settings"},
	}
	return dialogLayout{"PadRelay  •  Calibration & diagnostics", width, foot + 46, width, 37, foot, controls}
}

func calTemplate() []byte { return calLayout().template() }

// Calibration follows a player slot and never travels with a shared layout.
func (e *editor) calibrationSlot() int {
	if p := e.players; p != nil && p.selected >= 0 && p.selected < maxPlayers {
		return p.selected
	}
	return 0
}
func loadEditorCalibration(e *editor) deviceCalibration {
	return e.profiles.Calibration[e.calibrationSlot()]
}
func saveEditorCalibration(e *editor, c deviceCalibration) {
	e.profiles.Calibration[e.calibrationSlot()] = c
}

// openCalibration opens the native Calibration & Diagnostics modal dialog
// from the main editor.
func (e *editor) openCalibration() {
	if e.ctx.Err() != nil || e.ending.Load() {
		return
	}
	e.stopPick()
	e.stopCapture()
	if !e.apply() {
		return
	}
	id := livePlayers.Load().current()
	p := e.profiles.at(e.profile)
	f := &calibrationForm{
		draft: p.clone(),
		cal:   loadEditorCalibration(e),
	}
	f.ctx = e.ctx

	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		profileError(e.hwnd.Load(), err)
		return
	}
	h := cgo.NewHandle(f)
	defer h.Delete()
	stop := context.AfterFunc(e.ctx, func() {
		if hwnd := f.hwnd.Load(); hwnd != 0 {
			postMessage.Call(hwnd, wmClose, 0, 0)
		}
	})
	defer stop()

	startCalibrationSession(true)
	defer stopCalibrationSession()

	tmpl := calTemplate()
	result, _, err := dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&tmpl[0])), e.hwnd.Load(), calDialogProc, uintptr(h))
	runtime.KeepAlive(tmpl)
	if result == ^uintptr(0) {
		profileError(e.hwnd.Load(), err)
		return
	}
	if result == 1 && e.ctx.Err() == nil {
		if id != livePlayers.Load().current() {
			profileError(e.hwnd.Load(), fmt.Errorf("The selected controller changed. Reopen calibration to try again."))
			return
		}
		e.applyCalibrationDraft(f.draft, f.cal)
	}
	e.refresh(true)
}

func (e *editor) applyCalibrationDraft(draft profile, cal deviceCalibration) {
	p := e.profiles.at(e.profile)
	if p.Axes == nil {
		p.Axes = make(map[string]axisOptions)
	}
	for _, idx := range []int{leftStick, rightStick, leftTrigger, rightTrigger, gyro} {
		id := axisSources[idx].id
		if updated, ok := draft.Axes[id]; ok {
			p.Axes[id] = updated
		} else {
			delete(p.Axes, id)
		}
	}
	saveEditorCalibration(e, cal)
	if e.detail && !e.activating && !e.testing && e.axis >= 0 {
		e.choose(e.part, e.page)
	}
	if e.testing && e.tester != nil {
		e.pauseTest()
		e.resumeTest()
	}
	e.syncDraft()
}

func (f *calibrationForm) init() {
	hwnd := f.hwnd.Load()
	f.style = newEditorStyle(hwnd, calLayout())
	f.style.afterResize = f.applyFonts
	f.applyFonts()

	handle, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	for i, id := range []int{calStickCanvas, calTriggerCanvas, calGyroCanvas, calDiagCanvas} {
		if c := f.style.control(id); c != 0 {
			editorSetSubclass.Call(c, calCanvasProc, uintptr(i+1), handle)
		}
	}

	f.populateCombos()
	f.text(statusLabel, "Save in the editor to apply these settings.")
	f.selectTab(f.tab)
	f.pollTelemetry(true)

	id, _, _ := startMotion.Call(hwnd, calTimer, 33, 0)
	f.timerActive = id != 0
}

func (f *calibrationForm) applyFonts() {
	if f.style == nil {
		return
	}
	hwnd := f.hwnd.Load()
	setFace := func(face uintptr, ids ...int) {
		for _, id := range ids {
			sendDialogMessage.Call(hwnd, uintptr(id), editorSetFont, face, 0)
		}
	}
	setFace(f.style.small, calHeaderStatus, calStickHint, calTrigHint, calGyroHint, calDiagHint)
	setFace(f.style.medium, calTabSticks, calTabTriggers, calTabGyro, calTabDiag,
		calLeftTrigTitle, calRightTrigTitle, calGyroPresetLabel,
		calStickMeasure, calStickApply, calStickReset,
		calTrigMeasure, calTrigReset,
		calGyroMeasure, calGyroReset,
		calGyroPreset0, calGyroPreset1, calGyroPreset2, calGyroPreset3,
		calDiagReset, calDiagCopy)
}

func percentOptions(base []int, current int) []int {
	opts := slices.Clone(base)
	if !slices.Contains(opts, current) {
		opts = append(opts, current)
		slices.Sort(opts)
	}
	return opts
}

func (f *calibrationForm) fillPercentCombo(id int, opts []int, current int) {
	f.send(id, cbResetContent, 0, 0)
	for _, v := range opts {
		f.add(id, fmt.Sprintf("%d%%", v))
	}
	if idx := slices.Index(opts, current); idx >= 0 {
		f.send(id, cbSetCurSel, uintptr(idx), 0)
	}
}

func (f *calibrationForm) populateCombos() {
	dzBase := []int{0, 2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 14, 16, 18, 20, 25, 30, 35, 40}
	softBase := []int{5, 10, 15, 20, 25, 30, 35, 40, 50, 60, 70}
	fullBase := []int{40, 50, 60, 65, 70, 75, 80, 85, 90, 95, 100}
	gyroDZBase := []int{0, 1, 2, 3, 4, 5, 6, 8, 10, 12, 15, 20}

	ls := f.draft.axis(leftStick)
	rs := f.draft.axis(rightStick)
	f.leftDZOpts = percentOptions(dzBase, ls.Deadzone)
	f.rightDZOpts = percentOptions(dzBase, rs.Deadzone)
	f.fillPercentCombo(calLeftDZ, f.leftDZOpts, ls.Deadzone)
	f.fillPercentCombo(calRightDZ, f.rightDZOpts, rs.Deadzone)

	for side, axisIdx := range [2]int{leftTrigger, rightTrigger} {
		a := f.draft.axis(axisIdx)
		dzID, softID, fullID := calLeftTrigDZ, calLeftTrigSoft, calLeftTrigFull
		if side == 1 {
			dzID, softID, fullID = calRightTrigDZ, calRightTrigSoft, calRightTrigFull
		}
		f.trigDZOpts[side] = percentOptions(dzBase, a.Deadzone)
		f.trigSoftOpts[side] = percentOptions(softBase, a.softThreshold())
		f.trigFullOpts[side] = percentOptions(fullBase, a.Threshold)
		f.fillPercentCombo(dzID, f.trigDZOpts[side], a.Deadzone)
		f.fillPercentCombo(softID, f.trigSoftOpts[side], a.softThreshold())
		f.fillPercentCombo(fullID, f.trigFullOpts[side], a.Threshold)
	}

	gy := f.draft.axis(gyro)
	f.gyroDZOpts = percentOptions(gyroDZBase, gy.Deadzone)
	f.fillPercentCombo(calGyroDeadzone, f.gyroDZOpts, gy.Deadzone)
}

func (f *calibrationForm) setAxisOption(axisIdx int, mutate func(*axisOptions)) {
	if f.draft.Axes == nil {
		f.draft.Axes = make(map[string]axisOptions)
	}
	a := f.draft.axis(axisIdx)
	mutate(&a)
	f.draft.Axes[axisSources[axisIdx].id] = a
}

func (f *calibrationForm) selectTab(tab int) {
	if tab < calTabIndexSticks || tab > calTabIndexDiag {
		tab = calTabIndexSticks
	}
	f.tab = tab
	f.visible(tab == calTabIndexSticks, calStickCanvas, calLeftDZLabel, calLeftDZ, calRightDZLabel, calRightDZ, calStickMeasure, calStickApply, calStickReset, calStickHint)
	f.visible(tab == calTabIndexTriggers, calTriggerCanvas,
		calLeftTrigTitle, calLeftTrigDZLabel, calLeftTrigDZ, calLeftTrigSoftLabel, calLeftTrigSoft, calLeftTrigFullLabel, calLeftTrigFull,
		calRightTrigTitle, calRightTrigDZLabel, calRightTrigDZ, calRightTrigSoftLabel, calRightTrigSoft, calRightTrigFullLabel, calRightTrigFull,
		calTrigMeasure, calTrigReset, calTrigHint)
	f.visible(tab == calTabIndexGyro, calGyroCanvas, calGyroPresetLabel, calGyroPreset0, calGyroPreset1, calGyroPreset2, calGyroPreset3,
		calGyroMeasure, calGyroReset, calGyroDeadzoneLabel, calGyroDeadzone, calGyroHint)
	f.visible(tab == calTabIndexDiag, calDiagCanvas, calDiagReset, calDiagCopy, calDiagHint)

	for _, id := range []int{calTabSticks, calTabTriggers, calTabGyro, calTabDiag} {
		if h := f.style.control(id); h != 0 {
			editorInvalidateRect.Call(h, 0, 0)
		}
	}
	f.updateHints()
	f.syncAccessibleText(true)
	f.invalidateActiveCanvas()
}

func (f *calibrationForm) invalidateActiveCanvas() {
	if f.style == nil {
		return
	}
	ids := [4]int{calStickCanvas, calTriggerCanvas, calGyroCanvas, calDiagCanvas}
	if h := f.style.control(ids[f.tab]); h != 0 {
		editorInvalidateRect.Call(h, 0, 0)
	}
}

func (f *calibrationForm) pollTelemetry(force bool) {
	if f.style == nil {
		return
	}
	now := f.now()
	f.link = readLinkSnapshot()
	if f.link.Connected {
		f.diag = readInputDiagnostics(f.ticksNS())
	} else {
		f.diag = inputDiagSnapshot{}
	}
	f.rawSticks = readRawSticks()
	f.rawTrigs = readRawTriggers()
	f.rawGyro = readLiveGyro()

	if f.link.Connected {
		f.trails[0].push(vector{normalize(f.rawSticks[0]), normalize(f.rawSticks[1])})
		f.trails[1].push(vector{normalize(f.rawSticks[2]), normalize(f.rawSticks[3])})
	} else {
		f.trails[0].clear()
		f.trails[1].clear()
	}

	// Header status
	header := f.draft.displayName() + "  ·  " + f.link.transportName()
	if header != f.headerText || force {
		f.headerText = header
		f.text(calHeaderStatus, header)
	}

	// Active stick drift measurement
	if f.stickSampler.active {
		if !f.link.Connected {
			f.stickSampler.active = false
			f.text(calStickMeasure, "&Measure stick drift")
			f.text(statusLabel, "Controller disconnected during stick drift measurement.")
		} else {
			f.stickSampler.add(f.rawSticks)
			if f.stickSampler.done(now) {
				f.stickResults = f.stickSampler.finish()
				f.hasStickRes = true
				f.text(calStickMeasure, "&Measure stick drift")
				f.describeStickMeasurement()
			}
		}
	}

	// Active trigger range calibration
	if f.trigCal.active {
		if !f.link.Connected {
			f.trigCal.active = false
			f.text(calTrigMeasure, "&Calibrate range")
			f.text(statusLabel, "Controller disconnected during trigger calibration.")
		} else {
			f.trigCal.add(f.rawTrigs, now)
		}
	}

	// Active gyro bias sampling
	active, prog, samples, done, res := pollGyroBiasSampling(now)
	wasSampling := f.gyroSampling
	f.gyroSampling, f.gyroProgress, f.gyroSamples = active, prog, samples
	if wasSampling && !active && done {
		f.gyroResult = res
		f.hasGyroRes = true
		f.text(calGyroMeasure, "&Calibrate gyro bias")
		switch {
		case res.Insufficient:
			f.text(statusLabel, "No gyroscope samples arrived. Make sure the controller is connected and steady.")
		case res.Moved:
			f.text(statusLabel, "Controller moved during calibration. Place it on a flat surface and try again.")
		default:
			f.cal.Gyro = res.Bias
			f.text(statusLabel, fmt.Sprintf("Gyro bias calibrated (yaw %+.1f°/s, pitch %+.1f°/s). Suggested deadzone %d%%.",
				res.Bias.X*radToDeg, res.Bias.Y*radToDeg, res.RecommendedDeadzone))
		}
	}

	f.enable(calStickMeasure, f.link.Connected)
	f.enable(calStickApply, f.hasStickRes && (!f.stickResults[0].Moved || !f.stickResults[1].Moved))
	f.enable(calTrigMeasure, f.link.Connected)
	f.enable(calGyroMeasure, f.link.Connected && (f.link.HasGyro || f.rawGyro.seq > 0 || f.gyroSampling))

	f.updateHints()
	f.syncAccessibleText(force)
	f.invalidateActiveCanvas()
}

func (f *calibrationForm) describeStickMeasurement() {
	l, r := f.stickResults[0], f.stickResults[1]
	switch {
	case l.Moved && r.Moved:
		f.text(statusLabel, "Both sticks moved during measurement. Release both sticks and try again.")
	case l.Moved:
		f.text(statusLabel, fmt.Sprintf("Left stick moved; right stick drift %.1f%% (recommended deadzone %d%%).",
			r.PeakDrift*100, r.RecommendedDeadzone))
	case r.Moved:
		f.text(statusLabel, fmt.Sprintf("Right stick moved; left stick drift %.1f%% (recommended deadzone %d%%).",
			l.PeakDrift*100, l.RecommendedDeadzone))
	default:
		f.text(statusLabel, fmt.Sprintf("Measured drift: L %.1f%% (rec. %d%%), R %.1f%% (rec. %d%%). Choose Apply recommended.",
			l.PeakDrift*100, l.RecommendedDeadzone, r.PeakDrift*100, r.RecommendedDeadzone))
	}
}

func (f *calibrationForm) updateHints() {
	if f.style == nil {
		return
	}
	switch f.tab {
	case calTabIndexSticks:
		if f.stickSampler.active {
			f.text(calStickHint, fmt.Sprintf("Keep hands off both sticks… %.0f%%", f.stickSampler.progress(f.now())*100))
		} else if !f.link.Connected {
			f.text(calStickHint, "Offline mode: you can still set stick deadzones. Connect a controller to measure live drift.")
		} else if f.hasStickRes {
			f.text(calStickHint, fmt.Sprintf("Measured L peak %.1f%% (rec %d%%) · R peak %.1f%% (rec %d%%). Apply updates offsets & deadzones.",
				f.stickResults[0].PeakDrift*100, f.stickResults[0].RecommendedDeadzone,
				f.stickResults[1].PeakDrift*100, f.stickResults[1].RecommendedDeadzone))
		} else {
			f.text(calStickHint, "Release both sticks and choose Measure stick drift to detect resting offset and deadzone.")
		}
	case calTabIndexTriggers:
		if f.trigCal.active {
			f.text(calTrigHint, "Release triggers, squeeze both fully, then choose Finish calibration.")
		} else if !f.link.Connected {
			f.text(calTrigHint, "Offline: edit deadzone, soft and full pull.")
		} else {
			f.text(calTrigHint, fmt.Sprintf("Calibrated range: L2 %d%%–%d%% · R2 %d%%–%d%%.",
				f.cal.Triggers[0].Min, f.cal.Triggers[0].effectiveMax(),
				f.cal.Triggers[1].Min, f.cal.Triggers[1].effectiveMax()))
		}
	case calTabIndexGyro:
		gy := f.draft.axis(gyro)
		presetName := "Custom"
		if idx := matchingGyroPreset(gy); idx >= 0 {
			presetName = gyroPresets[idx].Name
		}
		note := fmt.Sprintf("Current: %s (%d%% · %s · %d%% deadzone · %s).",
			presetName, gy.Sensitivity, gy.Curve, gy.Deadzone, axisLabel(gy.Target))
		if gy.Target == targetOff {
			note += " Presets still save for when gyro is enabled."
		}
		f.text(calGyroHint, note)
	case calTabIndexDiag:
		f.text(calDiagHint, "Real-time telemetry from the active controller.")
	}
}

func (f *calibrationForm) syncAccessibleText(force bool) {
	now := f.now()
	if !force && now.Before(f.nextAccessSync) {
		return
	}
	f.nextAccessSync = now.Add(450 * time.Millisecond)

	ids := [4]int{calStickCanvas, calTriggerCanvas, calGyroCanvas, calDiagCanvas}
	text := f.accessibleCanvasText(f.tab)
	if text != f.lastAccessText[f.tab] {
		f.lastAccessText[f.tab] = text
		f.text(ids[f.tab], text)
	}
}

func (f *calibrationForm) accessibleCanvasText(tab int) string {
	switch tab {
	case calTabIndexSticks:
		if !f.link.Connected {
			return fmt.Sprintf("No controller connected. Left stick deadzone %d%%. Right stick deadzone %d%%.",
				f.draft.axis(leftStick).Deadzone, f.draft.axis(rightStick).Deadzone)
		}
		lx, ly := normalize(f.rawSticks[0]), normalize(f.rawSticks[1])
		rx, ry := normalize(f.rawSticks[2]), normalize(f.rawSticks[3])
		lo := shape(vector{recalibrateStickAxis(lx, f.cal.Sticks[0].X), recalibrateStickAxis(ly, f.cal.Sticks[0].Y)}, f.draft.axis(leftStick))
		ro := shape(vector{recalibrateStickAxis(rx, f.cal.Sticks[1].X), recalibrateStickAxis(ry, f.cal.Sticks[1].Y)}, f.draft.axis(rightStick))
		return fmt.Sprintf("Left stick raw X %+.1f%%, Y %+.1f%%, output %.0f%%, deadzone %d%%. Right stick raw X %+.1f%%, Y %+.1f%%, output %.0f%%, deadzone %d%%.",
			lx*100, ly*100, math.Hypot(lo.x, lo.y)*100, f.draft.axis(leftStick).Deadzone,
			rx*100, ry*100, math.Hypot(ro.x, ro.y)*100, f.draft.axis(rightStick).Deadzone)
	case calTabIndexTriggers:
		lt, rt := f.draft.axis(leftTrigger), f.draft.axis(rightTrigger)
		lRaw, rRaw := triggerRawPercent(f.rawTrigs[0]), triggerRawPercent(f.rawTrigs[1])
		lOut := int(math.Round(100 * shapeAxis(float64(calibrateTriggerRaw(f.rawTrigs[0], f.cal.Triggers[0]))/math.MaxInt16, lt)))
		rOut := int(math.Round(100 * shapeAxis(float64(calibrateTriggerRaw(f.rawTrigs[1], f.cal.Triggers[1]))/math.MaxInt16, rt)))
		return fmt.Sprintf("Left trigger raw %d%%, output %d%%, deadzone %d%%, soft %d%%, full %d%%, range %d%% to %d%%. Right trigger raw %d%%, output %d%%, deadzone %d%%, soft %d%%, full %d%%, range %d%% to %d%%.",
			lRaw, lOut, lt.Deadzone, lt.softThreshold(), lt.Threshold, f.cal.Triggers[0].Min, f.cal.Triggers[0].effectiveMax(),
			rRaw, rOut, rt.Deadzone, rt.softThreshold(), rt.Threshold, f.cal.Triggers[1].Min, f.cal.Triggers[1].effectiveMax())
	case calTabIndexGyro:
		yaw, pitch := -float64(f.rawGyro.d1), -float64(f.rawGyro.d0)
		cy, cp := yaw-f.cal.Gyro.X, pitch-f.cal.Gyro.Y
		gy := f.draft.axis(gyro)
		return fmt.Sprintf("Gyroscope raw yaw %+.1f deg/s, pitch %+.1f deg/s. Corrected yaw %+.1f deg/s, pitch %+.1f deg/s. Stored bias yaw %+.1f deg/s, pitch %+.1f deg/s. Sensitivity %d%%, curve %s, deadzone %d%%.",
			yaw*radToDeg, pitch*radToDeg, cy*radToDeg, cp*radToDeg,
			f.cal.Gyro.X*radToDeg, f.cal.Gyro.Y*radToDeg, gy.Sensitivity, gy.Curve, gy.Deadzone)
	case calTabIndexDiag:
		return fmt.Sprintf("Connection %s, %s. Signal %s. Battery %s. Input rate %.0f Hz, gaps %d. %s",
			f.link.transportName(), f.link.outputName(), f.link.signalSummary(), f.link.batterySummary(),
			f.diag.RateHz, f.diag.TotalGaps, diagHealthSummary(f.link, f.diag))
	}
	return ""
}

func (f *calibrationForm) handleComboChange(id int) {
	sel := f.selection(id)
	if sel < 0 {
		return
	}
	switch id {
	case calLeftDZ:
		if sel < len(f.leftDZOpts) {
			v := f.leftDZOpts[sel]
			f.setAxisOption(leftStick, func(a *axisOptions) { a.Deadzone = v })
		}
	case calRightDZ:
		if sel < len(f.rightDZOpts) {
			v := f.rightDZOpts[sel]
			f.setAxisOption(rightStick, func(a *axisOptions) { a.Deadzone = v })
		}
	case calLeftTrigDZ, calRightTrigDZ:
		side := int(truth(id == calRightTrigDZ))
		if sel < len(f.trigDZOpts[side]) {
			v := f.trigDZOpts[side][sel]
			f.setAxisOption(leftTrigger+side, func(a *axisOptions) { a.Deadzone = v })
		}
	case calLeftTrigSoft, calRightTrigSoft:
		side := int(truth(id == calRightTrigSoft))
		if sel < len(f.trigSoftOpts[side]) {
			v := f.trigSoftOpts[side][sel]
			f.setAxisOption(leftTrigger+side, func(a *axisOptions) {
				if v >= a.Threshold {
					a.Threshold = min(100, v+1)
				}
				a.Soft = min(v, a.Threshold-1)
			})
			f.populateCombos()
		}
	case calLeftTrigFull, calRightTrigFull:
		side := int(truth(id == calRightTrigFull))
		if sel < len(f.trigFullOpts[side]) {
			v := f.trigFullOpts[side][sel]
			f.setAxisOption(leftTrigger+side, func(a *axisOptions) {
				a.Threshold = max(2, v)
				if a.softThreshold() >= a.Threshold {
					a.Soft = max(0, a.Threshold-1)
				}
			})
			f.populateCombos()
		}
	case calGyroDeadzone:
		if sel < len(f.gyroDZOpts) {
			v := f.gyroDZOpts[sel]
			f.setAxisOption(gyro, func(a *axisOptions) { a.Deadzone = v })
			f.invalidatePresetButtons()
		}
	}
	f.updateHints()
	f.syncAccessibleText(true)
	f.invalidateActiveCanvas()
}

func (f *calibrationForm) invalidatePresetButtons() {
	if f.style == nil {
		return
	}
	for _, id := range []int{calGyroPreset0, calGyroPreset1, calGyroPreset2, calGyroPreset3} {
		if h := f.style.control(id); h != 0 {
			editorInvalidateRect.Call(h, 0, 0)
		}
	}
}

func (f *calibrationForm) handleCommand(id int) bool {
	switch id {
	case calTabSticks:
		f.selectTab(calTabIndexSticks)
	case calTabTriggers:
		f.selectTab(calTabIndexTriggers)
	case calTabGyro:
		f.selectTab(calTabIndexGyro)
	case calTabDiag:
		f.selectTab(calTabIndexDiag)
	case calStickMeasure:
		if f.stickSampler.active {
			f.stickSampler.active = false
			f.text(calStickMeasure, "&Measure stick drift")
			f.text(statusLabel, "Stick drift measurement canceled.")
		} else if f.link.Connected {
			f.stickSampler.start(f.now(), 1500*time.Millisecond)
			f.hasStickRes = false
			f.text(calStickMeasure, "Cancel &measurement")
			f.text(statusLabel, "Measuring stick drift… keep hands off both sticks.")
		}
	case calStickApply:
		if !f.hasStickRes {
			return true
		}
		var applied []string
		for side, axisIdx := range [2]int{leftStick, rightStick} {
			res := f.stickResults[side]
			if res.Moved || res.Samples == 0 {
				continue
			}
			f.cal.Sticks[side] = res.Center
			f.setAxisOption(axisIdx, func(a *axisOptions) { a.Deadzone = res.RecommendedDeadzone })
			name := "Left"
			if side == 1 {
				name = "Right"
			}
			applied = append(applied, fmt.Sprintf("%s %d%%", name, res.RecommendedDeadzone))
		}
		f.populateCombos()
		if len(applied) > 0 {
			f.text(statusLabel, "Applied stick calibration: "+strings.Join(applied, ", ")+".")
		}
	case calStickReset:
		f.stickSampler.active = false
		f.hasStickRes = false
		f.cal.Sticks = [2]stickOffset{}
		f.setAxisOption(leftStick, func(a *axisOptions) { a.Deadzone = 0 })
		f.setAxisOption(rightStick, func(a *axisOptions) { a.Deadzone = 0 })
		f.populateCombos()
		f.text(calStickMeasure, "&Measure stick drift")
		f.text(statusLabel, "Stick offsets and deadzones reset.")
	case calTrigMeasure:
		if f.trigCal.active {
			f.trigResults = f.trigCal.finish()
			f.hasTrigRes = true
			f.text(calTrigMeasure, "&Calibrate range")
			var done []string
			for side, name := range [2]string{"L2", "R2"} {
				if f.trigResults[side].Calibrated {
					f.cal.Triggers[side] = f.trigResults[side].Cal
					done = append(done, fmt.Sprintf("%s %d%%–%d%%", name, f.trigResults[side].Cal.Min, f.trigResults[side].Cal.effectiveMax()))
				}
			}
			if len(done) == 0 {
				f.text(statusLabel, "Squeeze at least one trigger past 30% before finishing calibration.")
			} else {
				f.text(statusLabel, "Trigger range calibrated: "+strings.Join(done, ", ")+".")
			}
		} else if f.link.Connected {
			f.trigCal.start(f.now())
			f.hasTrigRes = false
			f.text(calTrigMeasure, "&Finish calibration")
			f.text(statusLabel, "Release both triggers, squeeze each fully, then choose Finish calibration.")
		}
	case calTrigReset:
		f.trigCal.active = false
		f.hasTrigRes = false
		f.cal.Triggers = [2]triggerCal{}
		for _, idx := range []int{leftTrigger, rightTrigger} {
			f.setAxisOption(idx, func(a *axisOptions) {
				a.Deadzone = 0
				a.Soft = 0
				a.Threshold = 70
			})
		}
		f.populateCombos()
		f.text(calTrigMeasure, "&Calibrate range")
		f.text(statusLabel, "Trigger range and thresholds reset.")
	case calGyroPreset0, calGyroPreset1, calGyroPreset2, calGyroPreset3:
		idx := id - calGyroPreset0
		f.setAxisOption(gyro, func(a *axisOptions) { *a = applyGyroPreset(*a, idx) })
		f.populateCombos()
		f.invalidatePresetButtons()
		p := gyroPresets[idx]
		f.text(statusLabel, fmt.Sprintf("Applied %s gyro preset (%d%%, %s, %d%% deadzone).", p.Name, p.Sensitivity, p.Curve, p.Deadzone))
	case calGyroMeasure:
		if f.gyroSampling {
			cancelGyroBiasSampling()
			f.gyroSampling = false
			f.text(calGyroMeasure, "&Calibrate gyro bias")
			f.text(statusLabel, "Gyro bias calibration canceled.")
		} else if f.link.Connected {
			beginGyroBiasSampling(f.now(), 1500*time.Millisecond)
			f.gyroSampling = true
			f.hasGyroRes = false
			f.text(calGyroMeasure, "Cancel &calibration")
			f.text(statusLabel, "Place controller on a flat surface… measuring gyro bias.")
		}
	case calGyroReset:
		cancelGyroBiasSampling()
		f.gyroSampling = false
		f.hasGyroRes = false
		f.cal.Gyro = gyroBias{}
		f.text(calGyroMeasure, "&Calibrate gyro bias")
		f.text(statusLabel, "Gyro bias cleared.")
	case calDiagReset:
		resetInputDiagnostics()
		f.diag = readInputDiagnostics(f.ticksNS())
		f.text(statusLabel, "Diagnostic rate, gap, and RSSI range counters reset.")
	case calDiagCopy:
		report := formatDiagnosticReport(f.draft.displayName(), f.link, f.diag, f.cal, f.draft)
		if copyTextToClipboard(f.hwnd.Load(), report) {
			f.text(statusLabel, "Diagnostic report copied to clipboard.")
		} else {
			f.text(statusLabel, "Could not copy diagnostic report to clipboard.")
		}
	default:
		return false
	}
	f.updateHints()
	f.syncAccessibleText(true)
	f.invalidateActiveCanvas()
	return true
}

func copyTextToClipboard(hwnd uintptr, text string) bool {
	utf16 := windows.StringToUTF16(text)
	bytes := uintptr(len(utf16) * 2)
	const gmemMoveable = 0x0002
	const cfUnicodeText = 13
	mem, _, _ := calGlobalAlloc.Call(gmemMoveable, bytes)
	if mem == 0 {
		return false
	}
	ptr, _, _ := calGlobalLock.Call(mem)
	if ptr == 0 {
		calGlobalFree.Call(mem)
		return false
	}
	editorCopyMemory.Call(ptr, uintptr(unsafe.Pointer(&utf16[0])), bytes)
	calGlobalUnlock.Call(mem)
	if ok, _, _ := calOpenClipboard.Call(hwnd); ok == 0 {
		calGlobalFree.Call(mem)
		return false
	}
	defer calCloseClipboard.Call()
	calEmptyClipboard.Call()
	if res, _, _ := calSetClipboard.Call(cfUnicodeText, mem); res == 0 {
		calGlobalFree.Call(mem)
		return false
	}
	return true
}

func (f *calibrationForm) closeResources() {
	if f.timerActive {
		endMotion.Call(f.hwnd.Load(), calTimer)
		f.timerActive = false
	}
	for i := range f.frames {
		f.frames[i].close()
	}
	if f.style != nil {
		f.style.close()
		f.style = nil
	}
	f.hwnd.Store(0)
}

func calibrationDialog(hwnd, msg, w, l uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, l)
		f := cgo.Handle(l).Value().(*calibrationForm)
		f.hwnd.Store(hwnd)
		if f.ctx != nil && f.ctx.Err() != nil {
			endDialog.Call(hwnd, 0)
			return 1
		}
		f.init()
		return 1
	}
	data, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if data == 0 {
		return 0
	}
	f := cgo.Handle(data).Value().(*calibrationForm)

	// Intercept WM_DRAWITEM for calibration-owned buttons so they inherit the
	// editor's dark/high-contrast theme without editing chrome_windows.go.
	if msg == editorDrawItem && f.style != nil {
		var item editorItem
		editorCopyMemory.Call(uintptr(unsafe.Pointer(&item)), l, unsafe.Sizeof(item))
		if item.controlType == 4 && int(item.controlID) >= calFirstID {
			f.paintButton(&item)
			return 1
		}
	}
	if f.style != nil {
		if r, ok := f.style.message(msg, w, l); ok {
			return r
		}
	}
	switch msg {
	case 0x113: // WM_TIMER
		if w == calTimer {
			f.pollTelemetry(false)
			return 1
		}
	case wmSignal, wmLiveInput:
		f.pollTelemetry(false)
		return 1
	case editorNCDestroy:
		f.closeResources()
	case wmClose:
		endDialog.Call(hwnd, 0)
		return 1
	case wmCommand:
		id := int(uint16(w))
		note := int(uint16(w >> 16))
		if note == selectChanged {
			f.handleComboChange(id)
			return 1
		}
		if note != 0 {
			return 0
		}
		switch id {
		case cancelButton, windowClose:
			endDialog.Call(hwnd, 0)
			return 1
		case saveButton:
			if err := f.cal.validate(); err != nil {
				profileError(hwnd, err)
				return 1
			}
			if err := f.draft.validate(); err != nil {
				profileError(hwnd, err)
				return 1
			}
			endDialog.Call(hwnd, 1)
			return 1
		default:
			if f.handleCommand(id) {
				return 1
			}
		}
	}
	return 0
}
