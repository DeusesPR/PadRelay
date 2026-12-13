package standalone

import (
	"bytes"
	"context"
	"encoding/binary"
	"encoding/json"
	"errors"
	"fmt"
	"runtime"
	"runtime/cgo"
	"runtime/debug"
	"slices"
	"strconv"
	"strings"
	"sync/atomic"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
	padwindows "padrelay.local/padrelay/windows"
)

const (
	saveButton   = 1 // IDOK
	cancelButton = 2 // IDCANCEL
	// The editor's own save button is not IDOK, so Enter in a text field never
	// closes the dialog. The layouts dialog still uses saveButton.
	saveProfiles = 3

	profileList = 100 + iota
	addGameButton
	removeGameButton
	_
	stageLabel
	outputList
	behaviorList
	rateEdit
	rateLabel
	testButton
	_
	_
	_
	outputLabel
	behaviorLabel
	axisLabelID
	curveLabel
	deadzoneLabel
	sensitivityLabel
	frontButton
	rearButton
	gyroButton
	resetButton
	brandLabel
	titleLabel
	statusLabel
	_
	helpLabel
	mapView
	axisTargetList
	curveList
	deadzoneEdit
	sensitivityEdit
	invertXCheck
	invertYCheck
	thresholdLabel
	thresholdEdit
	activationLabel
	activationList
	quickLabel
	quickA
	quickB
	quickX
	quickY
	summaryLabel
	doneButton
	setList
	newSet
	_
	holdLabel
	holdList
	nameLabel
	nameEdit
	deleteSet
	setHint
	positionLabel
	tabFirst
	tabSecond
	tabThird
	tabUp
	tabDown
	tabLeft
	tabRight
	groupXbox
	groupKey
	groupMouse
	groupNone
	delayLabel
	delayEdit
	captureButton
	softEdit
	softLabel
	_
	activationButton
	secondList
	secondLabel
	switchLabel
	switchList
	holdEdit
	holdTimeLabel
	setFeedback
	alsoLabel
	alsoList
	layoutsButton
	pickButton
	shortcutHint
	editorHome
	windowClose
	windowMinimize
	triggerTravel
	speedSlider
	delaySlider
	holdSlider
	revertButton
	playButton
	signalLabel
	testPanel
	updatesButton
	returnToEdit
	feedbackButton
	windowExpand
	testSetLabel
	testSetList
	bothButton
	mapBackView
	guideButton
	playerPicker
)

const (
	wmClose       = 0x0010
	wmQueryEnd    = 0x0011
	wmEndSession  = 0x0016
	wmSetText     = 0x000c
	wmGetText     = 0x000d
	wmInitDialog  = 0x0110
	wmCommand     = 0x0111
	selectChanged = 1

	cbAddString    = 0x0143
	cbGetCurSel    = 0x0147
	cbSetCurSel    = 0x014e
	cbResetContent = 0x014b
	bmGetCheck     = 0x00f0
	bmSetCheck     = 0x00f1
)

const dialogUserData = ^uintptr(20) // GWLP_USERDATA

// wmAskLeave is sent by the tray before Quit or a mode switch. The reply is
// leaveCancel to stay in the editor and leaveGo otherwise.
const (
	wmAskLeave     = 0x8000 + 61
	wmDraftChanged = 0x8000 + 62
	wmWelcome      = 0x8000 + 63
	leaveGo        = 1
	leaveCancel    = 2
)

// askSaveChoice shows the unsaved-changes prompt and returns IDYES (save),
// IDNO (discard) or IDCANCEL. Tests replace it so they never block.
var askSaveChoice = func(hwnd uintptr, text string) int {
	title, _ := windows.UTF16PtrFromString("PadRelay")
	body, err := windows.UTF16PtrFromString(text)
	if err != nil {
		return 2
	}
	// MB_YESNOCANCEL | MB_ICONWARNING
	answer, _, _ := messageBox.Call(hwnd, uintptr(unsafe.Pointer(body)), uintptr(unsafe.Pointer(title)), 0x33)
	return int(answer)
}

var (
	user32            = windows.NewLazySystemDLL("user32.dll")
	dialogBox         = user32.NewProc("DialogBoxIndirectParamW")
	endDialog         = user32.NewProc("EndDialog")
	postMessage       = user32.NewProc("PostMessageW")
	sendMessage       = user32.NewProc("SendMessageW")
	getWindowLong     = user32.NewProc("GetWindowLongPtrW")
	setWindowLong     = user32.NewProc("SetWindowLongPtrW")
	sendDialogMessage = user32.NewProc("SendDlgItemMessageW")
	getDialogItem     = user32.NewProc("GetDlgItem")
	enableWindow      = user32.NewProc("EnableWindow")
	showWindow        = user32.NewProc("ShowWindow")
	messageBox        = user32.NewProc("MessageBoxW")
	editorCallback    = windows.NewCallback(profileDialog)
)

type editor struct {
	testView
	onMinimize func(bool)
	fullThumb  bool
	picking    bool
	shortcutPicker
	players            *playerList
	welcome            bool
	activating         bool
	listening          bool
	ctx                context.Context
	hwnd               atomic.Uintptr
	profiles           profileSet
	saved              []byte
	draftPending       bool
	dirty              bool
	justSaved          bool
	asking             bool
	ending             atomic.Bool
	save               func(profileSet) error
	updateRequests     chan<- struct{}
	profile            int
	set, group         int
	modifiers          []string
	positionText       string
	button             int
	axis               int
	part, page         int
	rear, connected    bool
	outputStatus       uint32
	detail             bool
	mask               uint64
	outputs            []int
	canvas, backCanvas *controllerMap
	style              *editorStyle
}

func editProfiles(ctx context.Context, profiles profileSet, updates chan<- struct{}, onMinimize func(bool), save func(profileSet) error) error {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	defer editorDPI()()

	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		return err
	}
	state := &editor{ctx: ctx, welcome: guidePending(), profiles: profiles, updateRequests: updates, save: save, onMinimize: onMinimize}
	handle := cgo.NewHandle(state)
	defer handle.Delete()
	stop := context.AfterFunc(ctx, func() {
		if hwnd := state.hwnd.Load(); hwnd != 0 {
			postMessage.Call(hwnd, wmClose, 0, 0)
		}
	})
	defer stop()
	template := profileTemplate()
	result, _, err := dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&template[0])), 0, editorCallback, uintptr(handle))
	runtime.KeepAlive(template)
	state.hwnd.Store(0)
	if result == ^uintptr(0) {
		return fmt.Errorf("could not open the profile editor: %w", err)
	}
	// Release the full-resolution PNG decoder buffers while input is still
	// paused. They would otherwise remain committed during gameplay.
	debug.FreeOSMemory()
	return nil
}

func profileDialog(hwnd, msg, wParam, lParam uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, lParam)
		e := cgo.Handle(lParam).Value().(*editor)
		e.hwnd.Store(hwnd)
		if e.ctx.Err() != nil {
			endDialog.Call(hwnd, 0)
			return 1
		}
		_ = padwindows.SetApplicationWindowIcon(hwnd)
		e.init()
		if e.welcome {
			postMessage.Call(hwnd, wmWelcome, 0, 0)
		}
		return 1
	}
	data, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if data == 0 {
		return 0
	}
	e := cgo.Handle(data).Value().(*editor)
	if e.style != nil {
		if result, ok := e.style.message(msg, wParam, lParam); ok {
			return result
		}
	}
	switch msg {
	case mapWMSize:
		e.setMinimized(wParam == 1)
	case 0x0006, 0x000a: // WM_ACTIVATE, WM_ENABLE (including modal dialogs)
		if msg == 0x0006 {
			e.inactive = uint16(wParam) == 0
		} else {
			e.disabled = wParam == 0
		}
		e.listenShortcut(e.connected)
	case wmWelcome:
		if e.welcome && e.ctx.Err() == nil {
			e.welcome = false
			e.openGuide(true)
		}
		return 1
	case wmDraftChanged:
		e.draftPending = false
		e.syncDraft()
		return 1
	case 0x113: // WM_TIMER
		if wParam == testerTimer {
			e.updateTest()
			return 1
		}
	case 0x7b: // WM_CONTEXTMENU
		if e.canvas != nil && (wParam == e.canvas.hwnd || e.backCanvas != nil && wParam == e.backCanvas.hwnd) {
			e.controlMenu(lParam)
			return 1
		}
	case wmSignal:
		e.invalidateSignal()
		return 1
	case wmLiveInput:
		livePending.Store(false)
		e.refresh(false)
		return 1
	case 0x82: // WM_NCDESTROY
		e.shortcutPicker.stop()
		e.pauseTest()
		liveEditor.CompareAndSwap(hwnd, 0)
		if e.style != nil {
			e.style.close()
			e.style = nil
		}
	case wmClose:
		return e.closeDraft()
	case wmQueryEnd:
		// Logoff or shutdown never waits for a prompt. Nothing is saved silently.
		setWindowLong.Call(hwnd, 0, 1)
		return 1
	case wmEndSession:
		if wParam != 0 {
			e.ending.Store(true)
		}
		return 0
	case wmAskLeave:
		answer := leaveGo
		if !e.leave(wParam != 0) {
			answer = leaveCancel
		}
		setWindowLong.Call(hwnd, 0, uintptr(answer)) // DWLP_MSGRESULT
		return 1
	case wmCommand:
		if e.style == nil {
			return 0
		}
		return e.command(int(uint16(wParam)), int(uint16(wParam>>16)))
	}
	return 0
}

func (e *editor) init() {
	hwnd := e.hwnd.Load()
	// Snapshot the persisted fields only. Comparing the serialized profile
	// also treats empty maps allocated by the form like omitted maps.
	e.saved, _ = json.Marshal(e.profiles)
	e.style = newEditorStyle(hwnd, profileLayout())
	e.style.shortcuts()
	e.style.test = &e.testView
	e.visible(false, playerPicker, testPanel, testSetList, testSetLabel, returnToEdit, revertButton)
	e.style.styleCheckboxes()
	e.installSliders()

	e.send(nameEdit, 0xc5, 24, 0)
	for _, a := range actions {
		label := strings.TrimSuffix(a.label, " (full press)")
		if a.id == "" {
			label = "None"
		}
		e.add(alsoList, label)
	}
	e.add(secondList, "None")
	e.add(switchList, "Only while held")
	e.add(switchList, "Toggle on / off")
	for _, s := range sources {
		if canActivate(s) {
			e.modifiers = append(e.modifiers, s.id)
			e.add(holdList, s.label)
			e.add(secondList, s.label)
		}
	}
	for _, s := range []string{"While pressed", "Toggle", "Rapid", "Rapid (toggle)", "Tap", "Long press", "Double press", "On press", "On release", "On press and release"} {
		e.add(behaviorList, s)
	}
	for _, s := range []string{"Linear", "Precision", "Aggressive"} {
		e.add(curveList, s)
	}
	e.add(activationList, "Always active")
	for _, s := range sources {
		e.add(activationList, s.label)
	}
	e.initViews()
	livePending.Store(false)
	liveEditor.Store(hwnd)
	e.loadProfiles()
	e.syncDraft()
}

func (e *editor) invalidateSignal() {
	if e.style == nil || e.canvas != nil && e.canvas.suspended {
		return
	}
	if signal := e.style.control(signalLabel); signal != 0 {
		editorInvalidateRect.Call(signal, 0, 0)
	}
}

func (e *editor) setMinimized(down bool) {
	if e.style == nil || e.canvas != nil && e.canvas.suspended == down {
		return
	}
	for _, m := range e.views() {
		if m != nil {
			m.suspended = down
		}
	}
	if down {
		e.listenShortcut(false)
		e.stopPick()
		e.stopCapture()
		e.pauseTest()
		release := false
		for _, m := range e.views() {
			if m == nil {
				continue
			}
			m.stopMotion()
			m.active, m.position, m.sticks = 0, 0, 0
			m.hovered, m.tracking = "", false
			release = release || m.frame.dc != 0 || m.art[0].dc != 0 || m.art[1].dc != 0
			m.dropFrames()
		}
		if release {
			// Both neutral backgrounds remain ready for a quick restore.
			debug.FreeOSMemory()
		}
	}
	if e.onMinimize != nil {
		e.onMinimize(down)
	}
	if !down {
		for _, m := range e.views() {
			if m != nil {
				m.invalidate()
			}
		}
		e.invalidateSignal()
		if e.testing && e.tester == nil {
			e.resumeTest()
		} else {
			e.refresh(true)
		}
	}
}

// The picker controls the live image, Test, battery and feedback preview.
// Edits stay in the same shared game profile when the user switches pads.
func (e *editor) syncPlayers() bool {
	list := livePlayers.Load()
	if list == e.players {
		return false
	}
	if e.players.current() != list.current() {
		e.stopPick()
		e.cancelShortcut()
		if e.testing {
			e.releasePresses()
			e.nextTiming = time.Time{}
			e.updateTest()
		}
		e.invalidateSignal()
	}
	e.players = list
	multiple := list != nil && list.count > 1
	e.show(statusLabel, !multiple)
	e.show(playerPicker, multiple)
	e.send(playerPicker, cbResetContent, 0, 0)
	if multiple {
		row := 0
		for slot, id := range list.ids {
			if id == 0 {
				continue
			}
			e.add(playerPicker, fmt.Sprintf("Pad %d", slot+1))
			if slot == list.selected {
				e.send(playerPicker, cbSetCurSel, uintptr(row), 0)
			}
			row++
		}
	}
	return true
}

func (e *editor) choosePlayer() {
	if e.players == nil {
		return
	}
	row := e.selection(playerPicker)
	for _, id := range e.players.ids {
		if id == 0 {
			continue
		}
		if row == 0 {
			e.stopPick()
			e.listenShortcut(false)
			playerRequest.Store(int32(id))
			wakeTest()
			return
		}
		row--
	}
}

func (e *editor) refresh(force bool) {
	if e.canvas != nil && e.canvas.suspended {
		return
	}
	force = e.syncPlayers() || force
	mask, connected := liveInputs()
	if e.activating {
		if !e.shortcutCapture.drain(e.readShortcut) {
			e.cancelShortcut()
		}
		e.listenShortcut(connected)
	}
	if !connected {
		e.stopPick()
	}
	if e.picking && !force && connected && e.readPick(mask) {
		return
	}
	if force || connected != e.connected {
		e.enable(pickButton, connected && !e.activating)
	}
	selected := ""
	if e.testing {
		selected = "test"
	} else if e.activating {
		selected = "activation"
	} else if e.detail {
		selected = parts[e.part].id
	}
	shown, pos, sticks, simulated := e.tester.simulationPose()
	if !simulated {
		shown, pos, sticks = mask, livePosition.Load(), liveSticks.Load()
	}
	e.updateViews(selected, shown, pos, sticks)
	if !e.testing {
		e.showPosition(selected, mask)
	}
	output := outputReady
	if connected {
		output = liveOutput.Load()
	}
	outputChanged := e.outputStatus != output
	if !force && mask == e.mask && e.connected == connected && !outputChanged {
		return
	}
	e.outputStatus = output
	connectionChanged := e.connected != connected
	e.mask, e.connected = mask, connected
	status := ""
	if connected {
		status = "Game input paused"
		if mask != 0 {
			var names []string
			for i, s := range sources {
				if mask&(1<<i) != 0 {
					name := s.label
					if s.id == "lt" {
						name = "L2"
					}
					if s.id == "rt" {
						name = "R2"
					}
					for _, set := range e.profiles.at(e.profile).Sets {
						if s.id == set.Hold && (set.Second == "" || mask&set.mask() == set.mask()) {
							name += " (" + set.Name + ")"
							break
						}
					}
					names = append(names, name)
				}
			}
			if len(names) > 2 {
				status = fmt.Sprintf("%d controls active", len(names))
			} else if len(names) != 0 {
				status = strings.Join(names, " + ")
			}
		}
	}
	if e.testing {
		status = "Game input paused"
		if !connected {
			status = "Offline test"
		}
	}
	switch output {
	case outputStarting:
		status = "Preparing game input…"
	case outputUnavailable:
		status = "Xbox output offline"
	}
	if e.picking {
		status = "Press a controller button…"
	}
	e.style.setStatus(connected, e.picking)
	if connectionChanged && e.testing {
		e.updateTest()
		if panel := e.style.control(testPanel); panel != 0 {
			editorInvalidateRect.Call(panel, 0, 0)
		}
	}
	e.text(statusLabel, status)
	if connectionChanged || outputChanged || force {
		e.footer()
	}
}

func (e *editor) visible(show bool, ids ...int) {
	for _, id := range ids {
		e.show(id, show)
	}
}

func firstPage(p part) int {
	if p.id == "lt" || p.id == "rt" {
		return 2
	}
	return 0
}

func (e *editor) choose(n, page int) {
	e.stopPick()
	p := parts[n]
	e.rear = p.side(e.rear)
	e.part, e.page = n, page
	if !e.detail || e.activating {
		e.setDetail(true)
	}
	e.followSide()
	e.show(resetButton, true)
	e.hideExtra()
	e.tabs(p)
	e.show(positionLabel, len(p.pages) > 1)
	e.show(summaryLabel, len(p.pages) == 1)
	title := p.name
	if len(p.name) == 1 || p.id == "l4" || p.id == "r4" || p.id == "l5" || p.id == "r5" {
		title += " button"
	}
	e.text(titleLabel, title)
	e.text(axisLabelID, "Movement output")
	e.show(helpLabel, true)
	key := p.pages[page]
	e.axis = slices.IndexFunc(axisSources, func(s axisSource) bool { return s.id == key })
	e.button = sourceIndex[key]
	analog := e.axis >= 0
	e.visible(false, outputList, outputLabel, behaviorLabel, behaviorList, rateLabel, rateEdit, speedSlider, delaySlider, axisLabelID, axisTargetList, curveLabel, curveList, deadzoneEdit, deadzoneLabel, sensitivityEdit, sensitivityLabel, invertXCheck, invertYCheck, thresholdEdit, thresholdLabel, activationList, activationLabel)
	if analog {
		e.visible(false, quickLabel, quickA, quickB, quickX, quickY)
		e.visible(true, axisLabelID, axisTargetList, curveLabel, curveList, deadzoneEdit, deadzoneLabel, sensitivityEdit, sensitivityLabel)
		e.loadAxis()
	} else {
		e.visible(true, groupXbox, groupKey, groupMouse, groupNone)
		e.loadButton()
	}
	if p.id == "lt" || p.id == "rt" {
		a := e.current().axis(leftTrigger + int(truth(p.id == "rt")))
		e.text(axisLabelID, "Analog output")
		e.visible(true, thresholdEdit, thresholdLabel, softLabel, softEdit)
		e.text(softEdit, strconv.Itoa(a.softThreshold()))
		e.text(thresholdEdit, strconv.Itoa(a.Threshold))
		e.fullThumb = page == 2
		e.show(triggerTravel, true)
		e.text(stageLabel, "Analog output    ·    "+axisLabel(a.Target))
	}
	if len(p.pages) == 1 {
		e.show(stageLabel, true)
		e.text(stageLabel, "Map to")
		for _, set := range e.profiles.at(e.profile).Sets {
			if set.Hold == p.id || set.Second == p.id {
				e.text(stageLabel, "Tap mapping   ·   Hold for "+set.Name)
				if set.Second == "" && set.HoldMS == 0 {
					e.text(stageLabel, "Reserved for "+set.Name)
					e.visible(false, groupXbox, groupKey, groupMouse, groupNone, alsoList, alsoLabel, outputList, outputLabel, behaviorList, behaviorLabel, rateEdit, rateLabel, delayEdit, delayLabel, speedSlider, delaySlider, captureButton, quickLabel, quickA, quickB, quickX, quickY, resetButton)
					e.text(summaryLabel, set.description())
					e.text(helpLabel, "Select "+set.Name+" and choose Shortcut to change these buttons.")
				}
			}
		}
	}
	e.refresh(true)
}

func (e *editor) loadProfiles() {
	e.send(profileList, cbResetContent, 0, 0)
	for _, label := range e.profiles.profileNames() {
		e.add(profileList, label)
	}
	e.send(profileList, cbSetCurSel, uintptr(e.profile), 0)
	e.show(removeGameButton, e.profile != 0 && !e.testing)
	e.set = 0
	e.loadSets()
}

func (e *editor) loadButton() {
	b := e.current().binding(e.button)
	selected := actionIndex[b.Output]
	e.setGroup(actionGroup(actions[selected]))
	e.send(behaviorList, cbSetCurSel, uintptr(slices.Index(buttonModes, b.Mode)), 0)
	if b.Rate == 0 {
		b.Rate = defaultRate
	}
	e.text(rateEdit, strconv.Itoa(b.Rate))
	if b.Delay == 0 {
		b.Delay = defaultDelay
	}
	e.text(delayEdit, strconv.Itoa(b.Delay))
	e.send(alsoList, cbSetCurSel, uintptr(actionIndex[b.Also]), 0)
	e.loadOutputs(selected)
}

func (e *editor) loadOutputs(selected int) {
	group := e.group
	e.outputs = e.outputs[:0]
	e.send(outputList, cbResetContent, 0, 0)
	for i, a := range actions {
		if actionGroup(a) != group {
			continue
		}
		e.outputs = append(e.outputs, i)
		e.add(outputList, strings.TrimSuffix(strings.TrimPrefix(a.label, "Keyboard "), " (full press)"))
	}
	e.send(outputList, cbSetCurSel, uintptr(max(0, slices.Index(e.outputs, selected))), 0)
	e.show(captureButton, group == 1)
	e.visible(group != 3, alsoList, alsoLabel, outputLabel, outputList, behaviorLabel, behaviorList)
	e.visible(group == 3, quickLabel, quickA, quickB, quickX, quickY)
	e.show(outputLabel, group != 1 && group != 3)
	e.updateRate()
}

func (e *editor) summary() {
	if len(parts[e.part].pages) != 1 {
		return
	}
	if e.axis >= 0 {
		e.text(summaryLabel, "Motion   →   "+axisLabel(axisSources[e.axis].targets[e.selection(axisTargetList)]))
		return
	}
	if n := e.selection(outputList); n >= 0 && n < len(e.outputs) {
		a := actions[e.outputs[n]]
		label := strings.TrimSuffix(a.label, " (full press)")
		if n := e.selection(alsoList); n > 0 && a.kind != outputNone {
			label += " and " + strings.TrimSuffix(actions[n].label, " (full press)")
		}
		source := parts[e.part].name
		if a.kind == outputNone {
			e.text(summaryLabel, source+" is unassigned.")
		} else {
			e.text(summaryLabel, source+" is mapped to "+label+".")
		}
	}
}

func (e *editor) updateRate() {
	e.summary()
	mode := e.selection(behaviorList)
	assigned := e.group != 3
	e.visible(assigned && (mode == 2 || mode == 3), rateLabel, rateEdit, speedSlider)
	e.visible(assigned && mode >= 4 && mode <= 6, delayLabel, delayEdit, delaySlider)
	if mode == 6 {
		e.text(delayLabel, "Press interval (ms)")
	} else if mode == 4 {
		e.text(delayLabel, "Maximum tap time (ms)")
	} else {
		e.text(delayLabel, "Hold time (ms)")
	}
	help := ""
	switch mode {
	case 7:
		help = "Triggers once, even if you keep holding."
	case 8:
		help = "Triggers when you let go."
	case 9:
		help = "Triggers once on press and again on release."
	case 1:
		help = "Press once to hold. Press again to release."
	case 2:
		help = "Hold to repeat. Release to stop."
	case 4:
		help = "Let go within the tap time. Longer holds do nothing."
	case 6:
		help = "Set the time between the two presses."
	case 5:
		help = "The action starts after the hold time."
	case 3:
		help = "Press once to repeat. Press again to stop."
	}
	if !assigned {
		help = "Choose an Xbox button or a different input type."
	}
	p := e.current()
	if target := p.Axes[parts[e.part].pages[0]].Target; e.page >= 3 && target != targetDPad && target != targetClickPad {
		help = "Choose Direction buttons under Move to use this direction."
	}
	if id := parts[e.part].id; id == "lt" || id == "rt" {
		analog := p.axis(leftTrigger+int(truth(id == "rt"))).Target != targetOff
		switch {
		case assigned && analog:
			help = "Turn off Analog output to use only this action."
		case !assigned && analog:
			help = "Analog is on. Choose a button to add an action."
		case !assigned:
			help = "Choose a button for this pull."
		}
	}
	e.text(helpLabel, help)
	e.placeButtonHelp(assigned && mode >= 2 && mode <= 6)
}

func (e *editor) loadAxis() {
	e.setHelpPosition(315)
	a := e.current().axis(e.axis)
	source := axisSources[e.axis]
	e.send(axisTargetList, cbResetContent, 0, 0)
	for _, target := range source.targets {
		e.add(axisTargetList, axisLabel(target))
	}
	e.send(axisTargetList, cbSetCurSel, uintptr(slices.Index(source.targets, a.Target)), 0)
	e.send(curveList, cbSetCurSel, uintptr(slices.Index(curves, a.Curve)), 0)
	e.text(deadzoneEdit, strconv.Itoa(a.Deadzone))
	e.text(sensitivityEdit, strconv.Itoa(a.Sensitivity))
	e.send(invertXCheck, bmSetCheck, truth(a.InvertX), 0)
	e.send(invertYCheck, bmSetCheck, truth(a.InvertY), 0)
	trigger := e.axis == leftTrigger || e.axis == rightTrigger
	e.show(invertXCheck, !trigger)
	e.show(invertYCheck, !trigger)
	e.show(thresholdLabel, trigger)
	e.show(thresholdEdit, trigger)
	e.text(thresholdEdit, strconv.Itoa(a.Threshold))
	e.show(activationLabel, e.axis == gyro)
	e.show(activationList, e.axis == gyro)
	activation := 0
	if i, ok := sourceIndex[a.Activation]; ok {
		activation = i + 1
	}
	e.send(activationList, cbSetCurSel, uintptr(activation), 0)
	e.text(helpLabel, "Deadzone ignores small movements. Sensitivity controls how far or fast you move.")
	if e.axis == leftPad || e.axis == rightPad {
		e.text(helpLabel, "Choose Mouse movement for a cursor or Direction buttons for a D-pad.")
	}
	if trigger {
		e.text(helpLabel, "Choose Off to use Soft pull and Full pull as buttons.")
	}
	if e.axis == gyro {
		e.show(helpLabel, false)
	}
	e.summary()
}

func axisLabel(target axisTarget) string {
	switch target {
	case targetLeftStick:
		return "Xbox left stick"

	case targetRightStick:

		return "Xbox right stick"
	case targetLeftTrig:
		return "Xbox LT"
	case targetRightTrig:
		return "Xbox RT"
	case targetMouse:
		return "Mouse movement"
	case targetClickPad:
		return "Directions on click"
	case targetDPad:
		return "Direction buttons"
	default:
		return "Off"
	}
}

func (e *editor) commitPage() error {
	if e.testing {

		return nil
	}
	if e.activating {
		return e.commitSet()
	}
	if e.detail {
		return e.applyFields()
	}

	return nil
}

// Check on navigation and close, never on the controller report path.
func (e *editor) hasChanges() bool {
	current, err := json.Marshal(e.profiles)
	return err != nil || !bytes.Equal(current, e.saved)
}

func (e *editor) confirmDiscard(question string) bool {
	title, _ := windows.UTF16PtrFromString("PadRelay")
	text, err := windows.UTF16PtrFromString(question + "\n\nChoose No to keep editing.")
	if err != nil {
		return false
	}
	// MB_YESNO | MB_ICONWARNING | MB_DEFBUTTON2. Keep the draft on failure.
	answer, _, _ := messageBox.Call(e.hwnd.Load(), uintptr(unsafe.Pointer(text)), uintptr(unsafe.Pointer(title)), 0x134)
	return answer == 6
}

func (e *editor) connectionHelp() {
	heading := "Connect your Steam Controller (2026)"
	message := "Start with the controller off. Choose one connection.\n\n" +
		"USB-C  •  Plug it straight into the PC with a data cable. Look for a green light.\n\n" +
		"Paired puck  •  Plug the puck into the PC. Hold A + R1 + Steam until the light turns white.\n\n" +
		"Bluetooth  •  Hold B + R1 + Steam through the second chime. When the light flashes blue, add Steam Ctrl in Windows Bluetooth settings.\n\n" +
		"PadRelay connects automatically. If it can’t find the controller, exit Steam and try USB-C."
	if e.connected {
		heading = "Xbox output is offline"
		message = "PadRelay can read your controller, but Windows couldn’t connect the virtual Xbox controller. You can still edit and test controls.\n\nPadRelay will keep trying. If you just installed the USB/IP driver, restart Windows. If the problem continues, run PadRelay Setup again to check the driver."
	}
	title, _ := windows.UTF16PtrFromString(heading)
	body, _ := windows.UTF16PtrFromString(message)
	messageBox.Call(e.hwnd.Load(), uintptr(unsafe.Pointer(body)), uintptr(unsafe.Pointer(title)), 0x40)
}

func (e *editor) leave(switching bool) bool {
	action := "quit"
	if switching {
		action = "switch modes"
	}
	return e.confirmLeave(action)
}

// All ways out of the editor use the same Save, Discard or Keep editing
// choice. Logoff, shutdown and context cancellation never wait on a prompt.
func (e *editor) confirmLeave(action string) bool {
	if e.ending.Load() || e.ctx.Err() != nil {
		return true
	}
	if e.asking {
		return false // another prompt is already waiting for an answer
	}
	e.asking = true
	defer func() { e.asking = false }()
	if e.commitPage() == nil && !e.hasChanges() {
		return true
	}
	switch askSaveChoice(e.hwnd.Load(), "Save your changes before you "+action+"?\n\nYes saves them. No discards them. Cancel keeps you in the editor.") {
	case 6: // IDYES
		return e.saveChanges()
	case 7: // IDNO
		return true
	}
	return false
}

func (e *editor) closeDraft() uintptr {
	if e.ctx.Err() != nil {
		// Shutting down: close any open prompt instead of waiting on it.
		if popup, _, _ := user32.NewProc("GetLastActivePopup").Call(e.hwnd.Load()); popup != 0 && popup != e.hwnd.Load() {
			postMessage.Call(popup, wmClose, 0, 0)
		}
	}
	if !e.confirmLeave("close the editor") {
		return 1
	}
	endDialog.Call(e.hwnd.Load(), 0)
	return 1
}

func (e *editor) apply() bool {
	if err := e.commitPage(); err != nil {
		e.send(setList, cbSetCurSel, uintptr(e.set), 0)
		e.send(profileList, cbSetCurSel, uintptr(e.profile), 0)

		profileError(e.hwnd.Load(), err)
		return false
	}
	return true
}

func (e *editor) applyFields() error {
	p := e.current()
	bindings, axes := e.edits()
	var err error
	partID := parts[e.part].id
	trigger := partID == "lt" || partID == "rt"
	var options axisOptions
	var idx int
	if trigger {
		idx = leftTrigger + int(truth(partID == "rt"))
		options = p.axis(idx)
		full, err := e.number(thresholdEdit, "Full pull", 1, 100)
		if err != nil {
			return err
		}
		soft, err := e.number(softEdit, "Soft pull", 1, 99)
		if full == 1 && options.Threshold == 1 && options.Soft == 0 && soft == 0 {
			err = nil
		}
		if err != nil {
			return err
		}
		if soft >= full {
			return errors.New("Soft pull must start below full pull.")
		}
		if soft != options.softThreshold() || full != options.Threshold {
			options.Soft, options.Threshold = soft, full
		}
	}
	if e.axis < 0 {
		output, mode := e.selection(outputList), e.selection(behaviorList)
		if output < 0 || output >= len(e.outputs) || mode < 0 {
			return errors.New("Choose an output and behavior.")
		}
		b := binding{Output: actions[e.outputs[output]].id, Mode: buttonModes[mode], Rate: defaultRate}
		if b.Output == "" {
			b.Mode = modeHeld
		}
		if isRapid(b.Mode) {
			b.Rate, err = e.number(rateEdit, "Presses per second", minRate, maxRate)
			if err != nil {
				return err
			}
		}
		if b.Mode == modeTap || b.Mode == modeLong || b.Mode == modeDouble {
			if b.Delay, err = e.number(delayEdit, "Time in milliseconds", minDelay, maxDelay); err != nil {
				return err
			}
		}
		if n := e.selection(alsoList); n > 0 && b.Output != "" {
			b.Also = actions[n].id
			if b.Also == b.Output {
				return errors.New("Choose a different second output or None.")
			}
		}
		// A portable layout may omit unused timing fields. Merely inspecting
		// an inherited binding must not pin a new override to this set.
		prev := p.binding(e.button)
		if !isRapid(prev.Mode) {
			prev.Rate = defaultRate
		}
		if prev.Mode != modeTap && prev.Mode != modeLong && prev.Mode != modeDouble {
			prev.Delay = 0
		} else if prev.Delay == 0 {
			prev.Delay = defaultDelay
		}
		if b != prev {
			bindings[sources[e.button].id] = b
		}
		if trigger && options != p.axis(idx) {
			axes[axisSources[idx].id] = options
		}
		return nil
	}
	target, curve := e.selection(axisTargetList), e.selection(curveList)
	if target < 0 || curve < 0 {
		return errors.New("Choose a movement mode and curve.")
	}
	a := p.axis(e.axis)
	axis := axisSources[e.axis]
	a.Target, a.Curve = axis.targets[target], curves[curve]
	if a.Deadzone, err = e.number(deadzoneEdit, "Deadzone", 0, 95); err != nil {
		return err
	}
	if a.Sensitivity, err = e.number(sensitivityEdit, "Sensitivity", 1, 300); err != nil {
		return err
	}
	a.InvertX, a.InvertY = e.send(invertXCheck, bmGetCheck, 0, 0) == 1, e.send(invertYCheck, bmGetCheck, 0, 0) == 1
	if trigger {
		a.Soft, a.Threshold = options.Soft, options.Threshold
	}
	if e.axis == gyro {
		a.Activation = ""
		if selected := e.selection(activationList); selected > 0 {
			a.Activation = sources[selected-1].id
		}
	}
	if a != p.axis(e.axis) {
		axes[axis.id] = a
	}
	return nil
}

func (e *editor) command(id, notification int) uintptr {
	if id == playerPicker {
		switch notification {
		case selectChanged:
			e.choosePlayer()
		case 7, 8: // CBN_DROPDOWN, CBN_CLOSEUP
			e.dropdown = notification == 7
			e.listenShortcut(e.connected)
		}
		return 1
	}
	if e.activating && (id == holdList || id == secondList) {
		switch notification {
		case 3: // CBN_SETFOCUS
			e.setShortcutTarget(id)
		case 7, 8: // Do not record behind an open drop-down.
			e.dropdown = notification == 7
			e.listenShortcut(e.connected)
		case selectChanged:
			if id == secondList && e.selection(secondList) == 0 {
				id = holdList
			}
			e.setShortcutTarget(id)
			e.highlightShortcut()
			e.scheduleDraft()
		}
		return 1
	}
	if notification == 0x300 { // EN_CHANGE
		e.redrawSlider(id)
		e.scheduleDraft()
		return 0
	}
	if notification == selectChanged || notification == 0 {
		defer e.scheduleDraft()
	}
	if notification == selectChanged {
		switch id {
		case outputList, alsoList:
			e.updateRate()
			return 1
		case axisTargetList:
			e.summary()
			if e.axis == leftTrigger || e.axis == rightTrigger {
				e.text(stageLabel, "Analog output    ·    "+axisLabel(axisSources[e.axis].targets[e.selection(axisTargetList)]))
			}
			return 1
		case behaviorList:
			e.updateRate()
			return 1
		case testSetList:
			if e.testing && e.tester != nil {
				e.releasePresses()
				e.tester.chooseExample(e.selection(testSetList))
				e.updateTest()
				e.refresh(true)
			}
			return 1
		case profileList, setList:
		default:
			return 0
		}
	} else if notification == 0 {
		switch id {
		case guideButton:
			e.openGuide(false)
			return 1
		case bothButton, frontButton, rearButton:
			e.switchView(id)
			return 1
		case updatesButton:
			e.openUpdates()
			return 1
		case feedbackButton, setFeedback:
			e.openFeedback()
			return 1
		case playButton:
			if !e.connected || e.outputStatus == outputUnavailable {
				e.connectionHelp()
				return 1
			}
			if e.outputStatus == outputStarting {
				return 1
			}
			return e.style.windowAction(windowMinimize)
		case revertButton:
			if e.confirmDiscard("Undo all unsaved changes to your profiles?") {
				e.revertChanges()
			}
			return 1
		case saveProfiles:
			e.saveChanges()
			return 1
		case testButton:
			if !e.testing && e.apply() {
				e.enterTest()
			}
			return 1
		case returnToEdit:
			e.exitTest(true)
			return 1
		case holdLabel, secondLabel:
			if e.activating {
				if id == secondLabel {
					e.setShortcutTarget(secondList)
				} else {
					e.setShortcutTarget(holdList)
				}
			}
			return 1
		case pickButton:
			if e.picking {
				e.stopPick()
			} else if !e.activating && e.apply() {
				e.picking = true
				e.text(id, "Stop listening")
			}
			e.refresh(true)
			return 1
		case saveButton:
			// Enter in a text field is IDOK. Only an explicit Save writes changes.
			return 1
		case editorHome:
			if e.testing {
				e.exitTest(true)
			} else if e.apply() {
				e.overview()
			}
			return 1
		case windowClose, windowMinimize, windowExpand:
			return e.style.windowAction(id)
		case cancelButton:
			if e.picking {
				e.stopPick()
				e.refresh(true)
				return 1
			}
			if e.testing {
				e.exitTest(true)
				return 1
			}
			if e.detail && !e.activating {
				if e.apply() {
					e.overview()
				}
				return 1
			}
			return e.closeDraft()
		case groupXbox, groupKey, groupMouse, groupNone:
			if e.group != id-groupXbox {
				e.setGroup(id - groupXbox)
				selected := -1
				if e.group == 0 {
					selected = actionIndex[parts[e.part].id]
					if selected == 0 {
						selected = -1
					}
				}
				e.loadOutputs(selected)
			}
			return 1
		case captureButton:
			e.capture()
			return 1
		case quickA, quickB, quickX, quickY:
			e.setGroup(0)
			e.loadOutputs(actionIndex[[]string{"a", "b", "x", "y"}[id-quickA]])
			return 1
		case resetButton:
			bindings, axes := e.edits()
			key := parts[e.part].pages[e.page]
			if e.axis >= 0 {
				delete(axes, key)
			} else {
				delete(bindings, key)
			}
			e.choose(e.part, e.page)
			return 1
		case deleteSet:
			if e.set > 0 {
				p := e.profiles.at(e.profile)
				if !e.confirmDiscard(fmt.Sprintf("Remove the action set %q and its mappings?", p.Sets[e.set-1].Name)) {
					return 1
				}
				p.Sets = slices.Delete(p.Sets, e.set-1, e.set)
				e.set = 0
				e.loadSets()
			}
			return 1
		case layoutsButton, activationButton, newSet, tabFirst, tabSecond, tabThird, tabUp, tabDown, tabLeft, tabRight, addGameButton, removeGameButton, gyroButton, doneButton:
		default:
			return 0
		}
	} else {
		return 0
	}
	e.stopPick()
	if !e.apply() {
		return 1
	}
	if e.testing {
		switch id {
		case profileList:
			if n := e.selection(profileList); n >= 0 && n != e.profile {
				e.pauseTest()
				e.profile, e.set = n, 0
				e.wasDetail, e.wasActivating = false, false
				e.resumeTest()
			}
			return 1
		case gyroButton:
			e.simulateTap("gyro")
			return 1
		case layoutsButton:
			e.exitTest(false)
		default:
			return 1
		}
	}
	switch id {
	case setList:
		e.set = e.selection(setList)
		e.loadSets()
	case layoutsButton:
		e.openLayouts()
	case activationButton:
		e.openActivation()
	case newSet:
		e.addSet()
	case tabFirst, tabSecond, tabThird, tabUp, tabDown, tabLeft, tabRight:
		e.choose(e.part, id-tabFirst)
	case profileList:
		e.profile = e.selection(profileList)
		e.loadProfiles()
	case doneButton:
		e.overview()
	case gyroButton:
		e.choose(slices.IndexFunc(parts, func(p part) bool { return p.id == "gyro" }), 0)
	case addGameButton:
		paths, title := e.pickInstalledGame()
		if len(paths) > 0 {
			e.profile = e.profiles.addGamePaths(e.profile, paths, title)
			e.detail = false
			e.loadProfiles()
		}
	case removeGameButton:
		if e.profile != 0 {
			if !e.confirmDiscard(fmt.Sprintf("Remove the profile for %s? The game will use the default profile.", e.profiles.at(e.profile).displayName())) {
				return 1
			}
			e.profiles.Games = slices.Delete(e.profiles.Games, e.profile-1, e.profile)
			e.profile = 0
			e.loadProfiles()
		}
	}
	return 1
}

func (e *editor) send(id int, msg, wParam, lParam uintptr) uintptr {
	result, _, _ := sendDialogMessage.Call(e.hwnd.Load(), uintptr(id), msg, wParam, lParam)
	return result
}

func (e *editor) add(id int, item string) {
	label, _ := windows.UTF16PtrFromString(item)
	sendDialogMessage.Call(e.hwnd.Load(), uintptr(id), cbAddString, 0, uintptr(unsafe.Pointer(label)))
}

func (e *editor) text(id int, value string) {
	label, _ := windows.UTF16PtrFromString(value)
	sendDialogMessage.Call(e.hwnd.Load(), uintptr(id), wmSetText, 0, uintptr(unsafe.Pointer(label)))
}

func (e *editor) selection(id int) int {
	return int(e.send(id, cbGetCurSel, 0, 0))
}

func (e *editor) number(id int, name string, low, high int) (int, error) {
	var buffer [32]uint16
	sendDialogMessage.Call(e.hwnd.Load(), uintptr(id), wmGetText, uintptr(len(buffer)), uintptr(unsafe.Pointer(&buffer[0])))
	n, err := strconv.Atoi(windows.UTF16ToString(buffer[:]))
	if err != nil || n < low || n > high {
		return 0, fmt.Errorf("%s must be between %d and %d", name, low, high)
	}
	return n, nil
}

func (e *editor) enable(id int, value bool) {
	control, _, _ := getDialogItem.Call(e.hwnd.Load(), uintptr(id))
	enableWindow.Call(control, truth(value))
}

func (e *editor) show(id int, value bool) {
	control, _, _ := getDialogItem.Call(e.hwnd.Load(), uintptr(id))
	const show = 5
	mode := uintptr(0)
	if value {
		mode = show
	}
	showWindow.Call(control, mode)
}

func truth(value bool) uintptr {
	if value {
		return 1
	}
	return 0
}

func profileError(hwnd uintptr, err error) {
	title, _ := windows.UTF16PtrFromString("PadRelay Controller Profiles")
	content, _ := windows.UTF16PtrFromString(err.Error())
	messageBox.Call(hwnd, uintptr(unsafe.Pointer(content)), uintptr(unsafe.Pointer(title)), 0x30)
}

type dialogControl struct {
	id         uint16
	class      uint16
	style      uint32
	x, y, w, h uint16
	title      string
}

const (
	editorWidth   = 700
	editorHeight  = 418
	editorToolbar = 81
	editorBottom  = 372
	editorPanel   = 466
)

func profileTemplate() []byte { return profileLayout().template() }

func profileLayout() dialogLayout {
	const (
		button   = 0x80
		edit     = 0x81
		label    = 0x82
		combo    = 0x85
		tab      = 0x10000
		dropdown = 0x00200213 | tab
		push     = tab | 0xb
		number   = 0x2081 | tab
		slider   = tab | 0x100
	)
	controls := []dialogControl{
		{brandLabel, label, 0x280, 48, 0, 69, 36, "PadRelay"},
		{editorHome, button, push, 122, 0, 80, 36, "Controller"},
		{testButton, button, push, 202, 0, 46, 36, "Test"},
		{layoutsButton, button, push, 248, 0, 65, 36, "Layouts"},
		{guideButton, button, push, 313, 0, 53, 36, "Guide"},
		{playerPicker, combo, dropdown, 379, 8, 76, 105, ""},
		{statusLabel, label, 0x4282, 368, 0, 97, 36, ""},
		{signalLabel, button, 0xb, 468, 6, 130, 24, "Connection, signal and controller battery"},
		{windowMinimize, button, push, 610, 4, 27, 27, "Minimize"},
		{windowExpand, button, push, 638, 4, 27, 27, "Expand"},
		{windowClose, button, push, 667, 4, 27, 27, "Close"},
		{profileList, combo, dropdown, 18, 48, 144, 154, ""},
		{addGameButton, button, push, 162, 48, 77, 21, "Add game"},
		{removeGameButton, button, push, 240, 48, 23, 21, "Remove game profile"},
		{setList, combo, dropdown, 268, 48, 110, 146, ""},
		{newSet, button, push, 378, 48, 68, 21, "New set"},
		{activationButton, button, push, 449, 48, 65, 21, "Shortcut"},
		{bothButton, button, push, 518, 48, 36, 21, "Both"},
		{frontButton, button, push, 554, 48, 38, 21, "Front"},
		{rearButton, button, push, 592, 48, 36, 21, "Back"},
		{gyroButton, button, push, 634, 48, 52, 21, "Gyro"},
		{mapView, label, 0x100, 0, editorToolbar, editorWidth / 2, editorBottom - editorToolbar, ""},
		{mapBackView, label, 0x100, editorWidth / 2, editorToolbar, editorWidth / 2, editorBottom - editorToolbar, ""},

		{titleLabel, label, 0x4280, 482, 91, 145, 22, ""},
		{positionLabel, label, 2, 627, 95, 57, 14, ""},
		{summaryLabel, label, 0x80, 482, 116, 202, 24, ""},
		{tabFirst, button, push, 482, 116, 67, 20, "Move"},
		{tabSecond, button, push, 549, 116, 67, 20, "Click"},
		{tabThird, button, push, 616, 116, 68, 20, "Touch"},
		{tabUp, button, push, 482, 139, 50, 18, "Up"},
		{tabDown, button, push, 532, 139, 51, 18, "Down"},
		{tabLeft, button, push, 583, 139, 50, 18, "Left"},
		{tabRight, button, push, 633, 139, 51, 18, "Right"},
		{stageLabel, label, 0x4080, 482, 143, 202, 13, ""},
		{triggerTravel, label, slider, 482, 139, 202, 19, "Trigger thresholds"},
		{groupXbox, button, push, 482, 162, 45, 20, "Xbox"},
		{groupKey, button, push, 527, 162, 65, 20, "Keyboard"},
		{groupMouse, button, push, 592, 162, 52, 20, "Mouse"},
		{groupNone, button, push, 644, 162, 40, 20, "Off"},
		{quickLabel, label, 0, 482, 196, 202, 13, "Quick Xbox buttons"},
		{quickA, button, push, 482, 213, 46, 26, "A"},
		{quickB, button, push, 534, 213, 46, 26, "B"},
		{quickX, button, push, 586, 213, 46, 26, "X"},
		{quickY, button, push, 638, 213, 46, 26, "Y"},
		{outputLabel, label, 0, 482, 188, 94, 12, "Action"},
		{captureButton, button, push, 482, 184, 97, 18, "Press a key…"},
		{outputList, combo, dropdown, 482, 202, 97, 150, ""},
		{alsoLabel, label, 0, 587, 188, 97, 12, "Second action"},
		{alsoList, combo, dropdown, 587, 202, 97, 150, ""},
		{behaviorLabel, label, 0, 482, 227, 202, 12, "Behavior"},
		{behaviorList, combo, dropdown, 482, 240, 202, 150, ""},
		{rateLabel, label, 0, 482, 268, 87, 13, "Presses per second"},
		{speedSlider, label, slider, 569, 264, 72, 19, "Presses per second"},
		{rateEdit, edit, number, 650, 267, 30, 12, ""},
		{delayLabel, label, 0, 482, 268, 108, 13, "Hold time (ms)"},
		{delaySlider, label, slider, 592, 264, 43, 19, "Time in milliseconds"},
		{delayEdit, edit, number, 644, 267, 36, 12, ""},
		{softLabel, label, 0, 482, 293, 55, 13, "Soft pull (%)"},
		{softEdit, edit, number, 546, 292, 27, 12, ""},
		{thresholdLabel, label, 0, 588, 293, 53, 13, "Full pull (%)"},
		{thresholdEdit, edit, number, 653, 292, 27, 12, ""},
		{helpLabel, label, 0, 482, 315, 202, 24, ""},

		{axisLabelID, label, 0, 482, 163, 202, 12, "Movement output"},
		{axisTargetList, combo, dropdown, 482, 177, 202, 120, ""},
		{curveLabel, label, 0, 482, 202, 202, 12, "Response curve"},
		{curveList, combo, dropdown, 482, 216, 202, 90, ""},
		{deadzoneLabel, label, 0, 482, 242, 97, 13, "Deadzone (%)"},
		{deadzoneEdit, edit, number, 486, 260, 89, 12, ""},
		{sensitivityLabel, label, 0, 587, 242, 97, 13, "Sensitivity (%)"},
		{sensitivityEdit, edit, number, 591, 260, 89, 12, ""},
		{invertXCheck, button, 3 | tab, 482, 283, 96, 17, "Invert X"},
		{invertYCheck, button, 3 | tab, 587, 283, 96, 17, "Invert Y"},
		{activationLabel, label, 0, 482, 301, 202, 12, "Activate with"},
		{activationList, combo, dropdown, 482, 314, 202, 122, ""},

		{nameLabel, label, 0, 482, 117, 95, 12, "Action set name"},
		{nameEdit, edit, tab | 0x80, 486, 135, 128, 12, ""},
		{deleteSet, button, push, 623, 131, 61, 20, "Delete set"},
		{holdLabel, button, push, 482, 155, 97, 19, "First button"},
		{holdList, combo, dropdown, 482, 176, 97, 152, ""},
		{secondLabel, button, push, 587, 155, 97, 19, "Second (optional)"},
		{secondList, combo, dropdown, 587, 176, 97, 152, ""},
		{shortcutHint, label, 0x80, 482, 199, 202, 25, ""},
		{switchLabel, label, 0, 482, 227, 202, 13, "Switch behavior"},
		{switchList, combo, dropdown, 482, 240, 202, 70, ""},
		{holdTimeLabel, label, 0, 482, 268, 78, 13, "Hold time (ms)"},
		{holdSlider, label, slider, 561, 264, 74, 19, "Hold time in milliseconds"},
		{holdEdit, edit, number, 644, 267, 36, 12, ""},
		{setFeedback, button, push, 482, 288, 202, 21, "Feedback"},

		{resetButton, button, push, 482, 342, 102, 21, "Reset mapping"},
		{doneButton, button, push, 596, 342, 88, 21, "Back to map"},
		{testPanel, label, tab | 0x80, 467, 81, 233, 254, "Controller test results"},
		{testSetLabel, label, 0x280, 174, 48, 64, 21, "On-screen set"},
		{testSetList, combo, dropdown, 239, 48, 99, 148, ""},
		{returnToEdit, button, push, 482, 341, 202, 22, "Back to editing"},
		{feedbackButton, button, push, 18, 383, 81, 23, "Feedback"},
		{updatesButton, button, push, 105, 383, 77, 23, "Updates"},
		{pickButton, button, push, 188, 383, 96, 23, "Press to edit"},
		{setHint, label, 0x4280, 211, 383, 247, 23, ""},
		{revertButton, button, push, 467, 383, 98, 23, "Undo changes"},
		{playButton, button, push, 467, 383, 98, 23, "Minimize to play"},
		{saveProfiles, button, push, 571, 383, 111, 23, "Save changes"},
	}
	return dialogLayout{"PadRelay  •  Controller profiles", editorWidth, editorHeight, editorPanel, editorToolbar, editorBottom, controls}
}
func (layout dialogLayout) template() []byte {
	width, height, controls, title := layout.width, layout.height, layout.controls, layout.title
	const visibleChild = 0x50000000
	// A standard DLGTEMPLATE followed by aligned DLGITEMTEMPLATE entries.
	style := uint32(0x900a0840)
	if layout.width != editorWidth {
		style &^= 0x20000
	} // No minimize on owned dialogs.
	d := binary.LittleEndian.AppendUint32(nil, style)
	d = binary.LittleEndian.AppendUint32(d, 0)
	d = appendWords(d, uint16(len(controls)), 0, 0, width, height, 0, 0)
	d = appendWords(d, windows.StringToUTF16(title)...)
	d = appendWords(d, 9)
	d = appendWords(d, windows.StringToUTF16("Segoe UI")...)
	for _, c := range controls {

		d = append(d, make([]byte, (-len(d))&3)...)
		d = binary.LittleEndian.AppendUint32(d, visibleChild|c.style)
		d = binary.LittleEndian.AppendUint32(d, 0)
		d = appendWords(d, c.x, c.y, c.w, c.h, c.id, 0xffff, c.class)
		d = appendWords(d, windows.StringToUTF16(c.title)...)
		d = appendWords(d, 0)
	}
	return d
}

func appendWords(dst []byte, values ...uint16) []byte {
	for _, value := range values {
		dst = binary.LittleEndian.AppendUint16(dst, value)
	}
	return dst
}
