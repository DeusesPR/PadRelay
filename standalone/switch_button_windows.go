package standalone

import (
	"fmt"
	"runtime"
	"runtime/cgo"
	"slices"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
)

const (
	switchTargetLabel = 990 + iota
	switchTargetList
	switchStartLabel
	switchStartList
	switchSummary
	switchChange
)

var switchProc = windows.NewCallback(buttonSwitchDialog)

// Build a shortcut separately from the game draft. Cancelling the picker
// must leave even a pre-existing shortcut and its custom feedback intact.
type buttonSwitch struct {
	editor
	source   int
	sets     []actionSet
	existing int // 1-based, zero if free
	target   int // zero creates a set
	proposed actionSet
}

func (e *editor) switchFromButton() {
	if !canActivate(sources[e.button]) {
		return
	}
	e.stopCapture()
	e.stopPick()
	var instance windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &instance); err != nil {
		profileError(e.hwnd.Load(), err)
		return
	}
	d := &buttonSwitch{source: e.button, sets: e.profiles.at(e.profile).Sets, existing: e.panel.shortcut}
	h := cgo.NewHandle(d)
	defer h.Delete()
	template := d.layout().template()
	answer, _, err := dialogBox.Call(uintptr(instance), uintptr(unsafe.Pointer(&template[0])), e.hwnd.Load(), switchProc, uintptr(h))
	runtime.KeepAlive(template)
	if answer == ^uintptr(0) {
		profileError(e.hwnd.Load(), err)
		return
	}
	if answer == saveButton && e.ctx.Err() == nil {
		e.applySwitch(d)
	}
}

func (e *editor) applySwitch(d *buttonSwitch) {
	p := e.profiles.at(e.profile)
	i := d.target
	if i == 0 {
		p.Sets = append(p.Sets, d.proposed)
		i = len(p.Sets)
	} else {
		p.Sets[i-1] = d.proposed
	}
	e.editControlSet(i)
	e.syncDraft()
}

func (d *buttonSwitch) layout() dialogLayout {
	const push, dropdown = 0x1000b, 0x00210213
	return dialogLayout{"PadRelay  •  Switch controls", 326, 291, 326, 37, 247, []dialogControl{
		{brandLabel, 0x82, 0x280, 48, 0, 238, 36, "Switch controls"},
		{windowClose, 0x80, 0xb, 294, 4, 27, 27, "Close"},
		{switchTargetLabel, 0x82, 0x280, 18, 47, 290, 14, "Action set for " + sources[d.source].label},
		{switchTargetList, 0x85, dropdown, 18, 64, 290, 141, ""},
		{nameLabel, 0x82, 0, 18, 92, 97, 14, "New set name"},
		{nameEdit, 0x81, 0x10080, 22, 111, 282, 12, ""},
		{switchChange, 0x82, 0x80, 18, 93, 290, 32, ""},
		{tabFirst, 0x80, push, 18, 136, 145, 23, "While held"},
		{tabThird, 0x80, push, 163, 136, 145, 23, "Toggle"},
		{switchStartLabel, 0x82, 0x280, 18, 168, 68, 21, "Starts"},
		{switchStartList, 0x85, dropdown, 89, 168, 219, 117, ""},
		{switchSummary, 0x82, 0x80, 18, 199, 290, 42, ""},
		{cancelButton, 0x80, push, 103, 257, 72, 24, "Cancel"},
		{saveButton, 0x80, push, 183, 257, 125, 24, "Edit buttons"},
	}}
}

func (d *buttonSwitch) initSwitch() {
	d.style = newEditorStyle(d.hwnd.Load(), d.layout())
	d.add(switchTargetList, "Create a new set")
	for _, s := range d.sets {
		d.add(switchTargetList, s.Name)
	}
	d.send(switchTargetList, cbSetCurSel, uintptr(d.existing), 0)
	d.enable(switchTargetList, d.existing == 0 && len(d.sets) > 0)
	d.send(nameEdit, 0xc5, 24, 0)
	d.text(nameEdit, freshSetName(d.sets))
	d.selectTarget()
}

var switchDelays = [...]int{0, 250, 500, 750, 1000}

func (d *buttonSwitch) selectTarget() {
	d.target = d.selection(switchTargetList)
	d.visible(d.target == 0, nameLabel, nameEdit)
	d.show(switchChange, d.target > 0)
	d.proposed = actionSet{}
	if d.target > 0 {
		d.proposed = d.sets[d.target-1]
		msg := "Choose how this button switches controls. The set keeps its mappings and feedback."
		if d.target != d.existing {
			old := sources[sourceIndex[d.proposed.Hold]].label
			if d.proposed.Second != "" {
				old += " + " + sources[sourceIndex[d.proposed.Second]].label
			}
			msg = "This replaces " + old + " as the shortcut for this set. Your button mappings stay the same."
		}
		d.text(switchChange, msg)
	}
	d.proposed.Hold = sources[d.source].id
	d.proposed.Second = ""
	d.send(switchStartList, cbResetContent, 0, 0)
	d.add(switchStartList, "Immediately")
	for _, ms := range switchDelays[1:] {
		d.add(switchStartList, fmt.Sprintf("After holding for %d ms", ms))
	}
	n := slices.Index(switchDelays[:], d.proposed.HoldMS)
	if n < 0 {
		n = len(switchDelays)
		d.add(switchStartList, fmt.Sprintf("After holding for %d ms", d.proposed.HoldMS))
	}
	d.send(switchStartList, cbSetCurSel, uintptr(n), 0)
	d.explainSwitch()
}

func (d *buttonSwitch) explainSwitch() {
	d.style.selectedTab = tabFirst
	if d.proposed.Latch {
		d.style.selectedTab = tabThird
	}
	for _, id := range []int{tabFirst, tabThird} {
		editorInvalidateRect.Call(d.style.control(id), 0, 0)
	}
	source := sources[d.source].label
	d.proposed.HoldMS = 0
	if i := d.selection(switchStartList); i >= len(switchDelays) {
		d.proposed.HoldMS = d.sets[d.target-1].HoldMS
	} else if i > 0 {
		d.proposed.HoldMS = switchDelays[i]
	}
	hint := "Release " + source + " to return to your previous controls."
	if d.proposed.Latch {
		hint = "Press " + source + " again to switch back."
		if d.proposed.HoldMS > 0 {
			hint = "Hold " + source + " again to switch back."
		}
	}
	if d.proposed.HoldMS > 0 {
		hint += " A shorter tap keeps its usual action."
	} else {
		hint += " This replaces the button’s usual action."
	}
	d.text(switchSummary, hint)
}

func (d *buttonSwitch) validateChoice() error {
	if d.target == 0 {
		d.proposed.Name = strings.TrimSpace(windowText(d.style.control(nameEdit)))
	}
	return validateShortcut(d.sets, d.target, d.proposed)
}

func buttonSwitchDialog(hwnd, msg, w, l uintptr) uintptr {
	if msg == wmInitDialog {
		setWindowLong.Call(hwnd, dialogUserData, l)
		d := cgo.Handle(l).Value().(*buttonSwitch)
		d.hwnd.Store(hwnd)
		d.initSwitch()
		return 1
	}
	h, _, _ := getWindowLong.Call(hwnd, dialogUserData)
	if h == 0 {
		return 0
	}
	d := cgo.Handle(h).Value().(*buttonSwitch)
	if d.style != nil {
		if result, ok := d.style.message(msg, w, l); ok {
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
		endDialog.Call(hwnd, 0)
		return 1
	case wmCommand:
		id, code := int(uint16(w)), int(w>>16)
		switch {
		case code == selectChanged && id == switchTargetList:
			d.selectTarget()
		case code == selectChanged && id == switchStartList:
			d.explainSwitch()
		case code != 0:
			return 0
		case id == windowClose || id == cancelButton:
			endDialog.Call(hwnd, 0)
		case id == tabFirst || id == tabThird:
			d.proposed.Latch = id == tabThird
			d.explainSwitch()
		case id == saveButton:
			if err := d.validateChoice(); err != nil {
				profileError(hwnd, err)
				return 1
			}
			endDialog.Call(hwnd, saveButton)
		default:
			return 0
		}
		return 1
	}
	return 0
}

func (e *editor) editControlSet(index int) {
	e.detail = false
	e.set = index
	e.loadSets()
	e.footer()
}

func freshSetName(sets []actionSet) string {
	name := "Custom"
	for n := 2; slices.ContainsFunc(sets, func(s actionSet) bool { return strings.EqualFold(s.Name, name) }); n++ {
		name = fmt.Sprintf("Custom %d", n)
	}
	return name
}
