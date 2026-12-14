package standalone

import (
	"context"
	"fmt"
	"runtime"
	"runtime/cgo"
	"slices"
	"strings"
	"time"
	"unsafe"

	"golang.org/x/sys/windows"
)

const (
	feedbackGame = 800 + iota
	feedbackTryGame
	feedbackSets
	feedbackPopup
	feedbackPulse
	feedbackLength
	feedbackSoundOn
	feedbackSoundOff
	feedbackTryOn
	feedbackTryOff
	feedbackHeading
	feedbackHelp
	feedbackGameLabel
	feedbackPopupLabel
	feedbackVibrationLabel
	feedbackLengthLabel
	feedbackOnLabel
	feedbackOffLabel
	feedbackBatteryLabel
	feedbackBattery
	feedbackTryBattery
	feedbackPresetLabel
	feedbackPreset
	feedbackBalanceLabel
	feedbackBalance
)

var feedbackProc = windows.NewCallback(feedbackDialog)

type feedbackForm struct {
	editor
	draft         profile
	batteryAlert  int
	index         int
	previewNotice notifier
	sounds        []string
}

func feedbackTemplate(hasSets bool) []byte { return feedbackLayout(hasSets).template() }

func feedbackLayout(hasSets bool) dialogLayout {
	const button, combo = 0x1000b, 0x00210213
	controls := []dialogControl{
		{brandLabel, 0x82, 0x280, 48, 0, 170, 36, "Vibration & alerts"},
		{layoutPath, 0x82, 0x4282, 218, 0, 136, 36, ""},
		{windowClose, 0x80, 0xb, 367, 4, 27, 27, "Close"},
		{feedbackGameLabel, 0x82, 0x280, 18, 47, 111, 21, "Game vibration"},
		{feedbackGame, 0x85, combo, 136, 47, 145, 128, ""},
		{feedbackTryGame, 0x80, button, 290, 47, 92, 21, "Try vibration"},
		{feedbackBatteryLabel, 0x82, 0x280, 18, 77, 116, 21, "Battery alert (all games)"},
		{feedbackBattery, 0x85, combo, 136, 77, 145, 144, ""},
		{feedbackTryBattery, 0x80, button, 290, 77, 92, 21, "Preview alert"},
		{feedbackHeading, 0x82, 0x280, 18, 113, 156, 21, "Action set changes"},
	}
	foot := uint16(196)
	if hasSets {
		controls = append(controls,
			dialogControl{feedbackSets, 0x85, combo, 182, 113, 200, 145, ""},
			dialogControl{feedbackPopupLabel, 0x82, 0, 18, 143, 176, 13, "Screen pop-up"},
			dialogControl{feedbackPresetLabel, 0x82, 0, 206, 143, 176, 13, "Haptic preset"},
			dialogControl{feedbackPopup, 0x85, combo, 18, 157, 176, 145, ""},
			dialogControl{feedbackPreset, 0x85, combo, 206, 157, 176, 160, ""},
			dialogControl{feedbackVibrationLabel, 0x82, 0, 18, 189, 104, 13, "Vibration"},
			dialogControl{feedbackLengthLabel, 0x82, 0, 132, 189, 104, 13, "Length"},
			dialogControl{feedbackBalanceLabel, 0x82, 0, 246, 189, 136, 13, "Motor balance"},
			dialogControl{feedbackPulse, 0x85, combo, 18, 203, 104, 121, ""},
			dialogControl{feedbackLength, 0x85, combo, 132, 203, 104, 90, ""},
			dialogControl{feedbackBalance, 0x85, combo, 246, 203, 136, 160, ""},
			dialogControl{feedbackOnLabel, 0x82, 0, 18, 235, 176, 13, "Sound when enabled"},
			dialogControl{feedbackOffLabel, 0x82, 0, 206, 235, 176, 13, "Sound on return to Base"},
			dialogControl{feedbackSoundOn, 0x85, combo, 18, 249, 176, 160, ""},
			dialogControl{feedbackSoundOff, 0x85, combo, 206, 249, 176, 160, ""},
			dialogControl{feedbackHelp, 0x82, 0x80, 18, 276, 364, 30, "Sounds play through Windows. Choose a WAV up to 3 seconds long or use the built-in chime."},
			dialogControl{feedbackTryOn, 0x80, button, 18, 310, 176, 23, "Try switching on"},
			dialogControl{feedbackTryOff, 0x80, button, 206, 310, 176, 23, "Try switching off"},
		)
		foot = 349
	} else {
		controls = append(controls, dialogControl{feedbackHelp, 0x82, 0x80, 18, 140, 364, 45, "Choose New set in the editor to switch controls with a shortcut. Then come here to add a sound, a vibration or a pop-up."})
	}
	controls = append(controls,
		dialogControl{statusLabel, 0x82, 0x80, 18, foot + 9, 194, 34, ""},
		dialogControl{cancelButton, 0x80, button, 216, foot + 11, 60, 23, "Cancel"},
		dialogControl{saveButton, 0x80, button, 280, foot + 11, 102, 23, "Use settings"},
	)
	return dialogLayout{"PadRelay  •  Vibration & alerts", 400, foot + 45, 400, 37, foot, controls}
}

func (e *editor) openFeedback() {
	e.stopPick()
	e.stopCapture()
	p := e.profiles.at(e.profile)
	index := max(0, e.set-1)
	if e.testing && e.tester != nil && e.tester.exampleSet > 0 && e.tester.exampleSet <= len(p.Sets) {
		index = e.tester.exampleSet - 1
	}
	f := &feedbackForm{draft: p.clone(), index: index, batteryAlert: e.profiles.BatteryAlert}
	if e.activating {
		// Feedback is available while recording a new shortcut, even
		// before the player has assigned the shortcut button.
		if name := strings.TrimSpace(windowText(e.style.control(nameEdit))); name != "" {
			f.draft.Sets[f.index].Name = name
		}
	}
	var cancel context.CancelFunc
	f.ctx, cancel = context.WithCancel(e.ctx)
	defer cancel()
	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		profileError(e.hwnd.Load(), err)
		return
	}
	h := cgo.NewHandle(f)
	defer h.Delete()
	t := feedbackTemplate(len(p.Sets) > 0)
	result, _, err := dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&t[0])), e.hwnd.Load(), feedbackProc, uintptr(h))
	runtime.KeepAlive(t)
	if result == ^uintptr(0) {
		profileError(e.hwnd.Load(), err)
	}
	if result == 1 && e.ctx.Err() == nil {
		e.applyFeedback(f.draft, f.batteryAlert)
	}
	e.refresh(true)
}

func (e *editor) applyFeedback(draft profile, batteryAlert int) {
	p := e.profiles.at(e.profile)
	changed := p.GameRumbleReduction != draft.GameRumbleReduction || e.profiles.BatteryAlert != batteryAlert
	p.GameRumbleReduction = draft.GameRumbleReduction
	e.profiles.BatteryAlert = batteryAlert
	for i := 0; i < len(p.Sets) && i < len(draft.Sets); i++ {
		to, from := &p.Sets[i], draft.Sets[i]
		if to.Notice != from.Notice || to.OnSound != from.OnSound || to.OffSound != from.OffSound ||
			to.Vibration != from.Vibration || to.PulseMS != from.PulseMS {
			changed = true
		}
		to.Notice, to.OnSound, to.OffSound = from.Notice, from.OnSound, from.OffSound
		to.Vibration, to.PulseMS = from.Vibration, from.PulseMS
	}
	if e.set > 0 && e.set <= len(p.Sets) {
		e.text(setFeedback, p.Sets[e.set-1].feedbackButtonText())
	}
	e.syncDraft()
	if changed {
		e.refreshActiveTest()
	}
}

func (e *editor) refreshActiveTest() {
	if !e.testing || e.tester == nil {
		return
	}
	example := e.tester.exampleSet
	e.pauseTest()
	e.resumeTest()
	if e.tester != nil && example != e.tester.exampleSet && example >= 0 && example <= len(e.tester.draft.Sets) {
		e.send(testSetList, cbSetCurSel, uintptr(example), 0)
		e.tester.chooseExample(example)
		e.updateShortcutButton()
		e.sample = e.tester.sample()
		e.text(testPanel, e.sample.accessibleText())
		e.syncTestTimer()
	}
}

func (f *feedbackForm) init() {
	f.style = newEditorStyle(f.hwnd.Load(), feedbackLayout(len(f.draft.Sets) > 0))
	f.text(layoutPath, f.draft.displayName())
	f.text(statusLabel, "Save in the editor to apply these settings.")
	combo := func(id int, options ...string) {
		for _, v := range options {
			f.add(id, v)
		}
	}
	combo(feedbackGame, "Full (100%)", "75%", "50%", "25%", "Off")
	f.send(feedbackGame, cbSetCurSel, uintptr(f.draft.GameRumbleReduction/25), 0)
	f.add(feedbackBattery, "Off")
	for percent := 5; percent <= 50; percent += 5 {
		f.add(feedbackBattery, fmt.Sprintf("At %d%% or lower", percent))
	}
	f.send(feedbackBattery, cbSetCurSel, uintptr(f.batteryAlert/5), 0)
	f.enable(feedbackTryBattery, f.batteryAlert != 0)
	if len(f.draft.Sets) == 0 {
		return
	}
	combo(feedbackSets)
	f.sounds = []string{"", builtInSound}
	for _, set := range f.draft.Sets {
		f.add(feedbackSets, set.Name)
		for _, id := range []string{set.OnSound, set.OffSound} {
			if !slices.Contains(f.sounds, id) {
				f.sounds = append(f.sounds, id)
			}
		}
	}
	combo(feedbackPopup, "Top right", "Top left", "Bottom right", "Bottom left", "Off")
	for _, preset := range hapticPresets {
		f.add(feedbackPreset, preset.name)
	}
	combo(feedbackPulse, "Off", "Light", "Medium", "Strong")
	combo(feedbackLength, "Standard", "Short", "Long")
	for _, balance := range hapticBalances {
		f.add(feedbackBalance, balance.name)
	}
	combo(feedbackSoundOn)
	combo(feedbackSoundOff)
	f.fillSounds()
	f.loadSet()
}

func (f *feedbackForm) syncPreset(set actionSet) {
	const cbGetCount, cbDeleteString = 0x0146, 0x0144
	count := int(f.send(feedbackPreset, cbGetCount, 0, 0))
	index := matchHapticPreset(set.Vibration, set.PulseMS)
	if index < 0 {
		if count == len(hapticPresets) {
			f.add(feedbackPreset, "Custom")
		}
		f.send(feedbackPreset, cbSetCurSel, uintptr(len(hapticPresets)), 0)
		return
	}
	if count > len(hapticPresets) {
		f.send(feedbackPreset, cbDeleteString, uintptr(len(hapticPresets)), 0)
	}
	f.send(feedbackPreset, cbSetCurSel, uintptr(index), 0)
}

func (f *feedbackForm) loadSet() {
	set := f.draft.Sets[f.index]
	strength, balance, ok := decodeVibration(set.Vibration)
	if !ok {
		strength, balance = 0, 0
	}
	f.send(feedbackSets, cbSetCurSel, uintptr(f.index), 0)
	f.send(feedbackPopup, cbSetCurSel, uintptr(set.Notice), 0)
	f.send(feedbackPulse, cbSetCurSel, uintptr(strength), 0)
	f.send(feedbackLength, cbSetCurSel, uintptr(slices.Index(pulseLengths, set.PulseMS)), 0)
	f.send(feedbackBalance, cbSetCurSel, uintptr(balance), 0)
	f.enable(feedbackLength, strength > 0)
	f.enable(feedbackBalance, strength > 0)
	f.syncPreset(set)
	f.send(feedbackSoundOn, cbSetCurSel, uintptr(slices.Index(f.sounds, set.OnSound)), 0)
	f.send(feedbackSoundOff, cbSetCurSel, uintptr(slices.Index(f.sounds, set.OffSound)), 0)
}

// Keep imported sounds available for either direction and other sets,
// even when the user temporarily switches a sound off.
func (f *feedbackForm) fillSounds() {
	var names []string
	for _, sound := range f.sounds[2:] {
		name := feedbackSoundName(sound)
		if name == "Custom sound" {
			name = fmt.Sprintf("Custom sound %d", len(names)+1)
		}
		names = append(names, name)
	}
	for _, id := range []int{feedbackSoundOn, feedbackSoundOff} {
		f.send(id, cbResetContent, 0, 0)
		f.add(id, "Off")
		f.add(id, "Built-in chime")
		for _, name := range names {
			f.add(id, name)
		}
		f.add(id, "Choose WAV file…")
	}
}

func (f *feedbackForm) changeSound(id, n int) {
	v := &f.draft.Sets[f.index].OnSound
	if id == feedbackSoundOff {
		v = &f.draft.Sets[f.index].OffSound
	}
	if n < len(f.sounds) {
		*v = f.sounds[n]
		return
	}
	file, err := pickFeedbackSound(f.hwnd.Load())
	if err != nil {
		profileError(f.hwnd.Load(), err)
	} else if file != "" {
		*v = file
		if !slices.Contains(f.sounds, file) {
			f.sounds = append(f.sounds, file)
			f.fillSounds()
		}
	}
	f.loadSet()
}

func (f *feedbackForm) selectOption(id int) {
	n := f.selection(id)
	if n < 0 {
		return
	}
	if id == feedbackBattery {
		f.batteryAlert = n * 5
		f.enable(feedbackTryBattery, n > 0)
		return
	}
	if id == feedbackGame {
		f.draft.GameRumbleReduction = n * 25
		return
	}
	if len(f.draft.Sets) == 0 {
		return
	}
	set := &f.draft.Sets[f.index]
	switch id {
	case feedbackSets:
		f.index = n
		f.loadSet()
	case feedbackPopup:
		set.Notice = n
	case feedbackPreset:
		if n < len(hapticPresets) {
			preset := hapticPresets[n]
			set.Vibration = encodeVibration(preset.strength, preset.balance)
			set.PulseMS = preset.pulseMS
			f.loadSet()
		}
	case feedbackPulse:
		_, balance, _ := decodeVibration(set.Vibration)
		set.Vibration = encodeVibration(n, balance)
		if n == 0 {
			f.send(feedbackBalance, cbSetCurSel, 0, 0)
		}
		f.enable(feedbackLength, n > 0)
		f.enable(feedbackBalance, n > 0)
		f.syncPreset(*set)
	case feedbackLength:
		if n < len(pulseLengths) {
			set.PulseMS = pulseLengths[n]
			f.syncPreset(*set)
		}
	case feedbackBalance:
		if strength, _, ok := decodeVibration(set.Vibration); ok && strength > 0 && n < len(hapticBalances) {
			set.Vibration = encodeVibration(strength, n)
			f.syncPreset(*set)
		}
	case feedbackSoundOn, feedbackSoundOff:
		f.changeSound(id, n)
	}
}

func (f *feedbackForm) tryGameVibration() string {
	pct := 100 - f.draft.GameRumbleReduction
	if pct == 0 {
		return "Game vibration is off. Action set feedback still works."
	}
	power := uint16(32767 * pct / 100)
	if !editorDevice.Load().Vibrate(power, power, 180*time.Millisecond) {
		return "Connect a controller that supports vibration to try this."
	}
	return fmt.Sprintf("Sample game vibration at %d%% strength.", pct)
}

func feedbackDialog(hwnd, msg, w, l uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, l)
		f := cgo.Handle(l).Value().(*feedbackForm)
		f.hwnd.Store(hwnd)
		f.init()
		return 1
	}
	data, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if data == 0 {
		return 0
	}
	f := cgo.Handle(data).Value().(*feedbackForm)
	if f.style != nil {
		if r, ok := f.style.message(msg, w, l); ok {
			return r
		}
	}
	switch msg {
	case editorNCDestroy:
		if f.style != nil {
			f.style.close()
			f.style = nil
		}
		f.hwnd.Store(0)
	case wmClose:
		endDialog.Call(hwnd, 0)
		return 1
	case wmCommand:
		id := int(uint16(w))
		if w>>16 == selectChanged {
			f.selectOption(id)
			return 1
		}
		if w>>16 != 0 {
			return 0
		}
		switch id {
		case cancelButton, windowClose:
			endDialog.Call(hwnd, 0)
		case saveButton:
			endDialog.Call(hwnd, 1)
		case feedbackTryBattery:
			if f.batteryAlert > 0 {
				f.previewNotice.show(f.ctx, batteryNotice(f.batteryAlert))
				f.text(statusLabel, "Sample alert. The real one appears while playing on battery power.")
			}
		case feedbackTryGame:
			f.text(statusLabel, f.tryGameVibration())
		case feedbackTryOn, feedbackTryOff:
			cue := f.draft.Sets[f.index].cue(id == feedbackTryOn)
			f.text(statusLabel, cue.preview(f.ctx, &f.previewNotice, editorDevice.Load()))
		default:
			return 0
		}
		return 1
	}
	return 0
}
