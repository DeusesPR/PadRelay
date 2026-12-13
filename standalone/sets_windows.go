package standalone

import (
	"errors"
	"fmt"
	"slices"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
)

func (e *editor) current() profile { return e.profiles.at(e.profile).effective(e.set) }

func (e *editor) edits() (map[string]binding, map[string]axisOptions) {
	p := e.profiles.at(e.profile)
	b, a := &p.Bindings, &p.Axes
	if e.set > 0 {
		s := &p.Sets[e.set-1]
		b, a = &s.Bindings, &s.Axes
	}
	if *b == nil {
		*b = make(map[string]binding)
	}
	if *a == nil {
		*a = make(map[string]axisOptions)
	}
	return *b, *a
}

func (e *editor) loadSets() {
	p := e.profiles.at(e.profile)
	e.send(setList, cbResetContent, 0, 0)
	e.add(setList, "Base controls")
	for _, s := range p.Sets {
		e.add(setList, s.Name)
	}
	e.send(setList, cbSetCurSel, uintptr(e.set), 0)
	e.show(activationButton, e.set > 0)
	if e.set > 0 {
		s := p.Sets[e.set-1]
		e.text(nameEdit, s.Name)
		e.send(holdList, cbSetCurSel, uintptr(slices.Index(e.modifiers, s.Hold)), 0)
		e.send(secondList, cbSetCurSel, uintptr(slices.Index(e.modifiers, s.Second)+1), 0)
		e.send(switchList, cbSetCurSel, truth(s.Latch), 0)
		e.text(holdEdit, fmt.Sprint(s.HoldMS))
		e.text(setFeedback, "Feedback    ·    "+s.feedbackSummary())
		e.text(resetButton, "Use base")
	} else {
		e.text(resetButton, "Reset mapping")
	}
	if e.detail && !e.activating {
		e.choose(e.part, e.page)
	} else {
		e.overview()
	}
}

func (e *editor) commitSet() error {
	if e.set == 0 {
		return nil
	}
	name := strings.TrimSpace(windowText(e.style.control(nameEdit)))
	if name == "" || strings.EqualFold(name, "Base") {
		return errors.New("Give this set a name other than Base.")
	}
	n := e.selection(holdList)
	if n < 0 || n >= len(e.modifiers) {
		return errors.New("Click or press a button to use as the set shortcut.")
	}
	p := e.profiles.at(e.profile)
	proposed := p.Sets[e.set-1]
	proposed.Hold = e.modifiers[n]
	proposed.Second = ""
	if j := e.selection(secondList); j > 0 {
		proposed.Second = e.modifiers[j-1]
	}
	if proposed.Hold == proposed.Second {
		return errors.New("Choose two different buttons or choose None.")
	}
	proposed.Latch = e.selection(switchList) == 1
	delay, err := e.number(holdEdit, "Hold time in milliseconds", 0, 3000)
	if err != nil {
		return err
	}
	proposed.HoldMS = delay
	for i, s := range p.Sets {
		if i+1 == e.set {
			continue
		}
		if s.mask() == proposed.mask() {
			return fmt.Errorf("That combination already activates %s. Choose another combination.", s.Name)
		}
		if strings.EqualFold(s.Name, name) {
			return errors.New("That set name is already in use.")
		}
	}
	s := &p.Sets[e.set-1]
	*s = proposed
	if name != s.Name {
		s.Name = name
		selected := e.selection(setList)
		e.send(setList, 0x144, uintptr(e.set), 0)
		str, _ := windows.UTF16PtrFromString(name)
		sendDialogMessage.Call(e.hwnd.Load(), setList, 0x14a, uintptr(e.set), uintptr(unsafe.Pointer(str)))
		e.send(setList, cbSetCurSel, uintptr(selected), 0)
	}
	return nil
}

func (e *editor) addSet() {
	p := e.profiles.at(e.profile)
	s := actionSet{Name: "Custom", Latch: true, HoldMS: 500}
	for _, id := range e.modifiers {
		if !slices.ContainsFunc(p.Sets, func(a actionSet) bool { return a.Hold == id && a.Second == "" }) {
			s.Hold = id
			break
		}
	}
	if s.Hold == "" {
		profileError(e.hwnd.Load(), errors.New("Choose another activation for an existing set first."))
		return
	}
	base := s.Name
	for n := 2; slices.ContainsFunc(p.Sets, func(a actionSet) bool { return strings.EqualFold(a.Name, s.Name) }); n++ {
		s.Name = fmt.Sprintf("%s %d", base, n)
	}
	p.Sets = append(p.Sets, s)
	e.set = len(p.Sets)
	e.detail = false
	e.loadSets()
	e.send(holdList, cbSetCurSel, ^uintptr(0), 0)
	e.openActivation()
	e.footer()
}

func (e *editor) tabs(p part) {
	e.visible(false, tabFirst, tabSecond, tabThird, tabUp, tabDown, tabLeft, tabRight)
	if len(p.pages) < 2 {
		return
	}
	names := []string{"Move", "Click", "Touch"}
	if p.id == "lt" || p.id == "rt" {
		names = []string{"Analog", "Soft pull", "Full pull"}
	}
	for i, name := range names {
		e.text(tabFirst+i, name)
		e.show(tabFirst+i, true)
	}
	if len(p.pages) > 3 {
		e.visible(true, tabUp, tabDown, tabLeft, tabRight)
	}
	e.style.selectedTab = tabFirst + e.page
	for i := tabFirst; i <= tabRight; i++ {
		editorInvalidateRect.Call(e.style.control(i), 0, 0)
	}
}

func (e *editor) setGroup(group int) {
	e.group = group
	e.style.selectedGroup = groupXbox + group
	for i := groupXbox; i <= groupNone; i++ {
		editorInvalidateRect.Call(e.style.control(i), 0, 0)
	}
}

func (e *editor) hideExtra() {
	e.visible(false, speedSlider, delaySlider, triggerTravel, positionLabel, tabFirst, tabSecond, tabThird, tabUp, tabDown, tabLeft, tabRight, groupXbox, groupKey, groupMouse, groupNone, delayLabel, delayEdit, captureButton, softEdit, softLabel, stageLabel, alsoLabel, alsoList)
}

func (s actionSet) description() string {
	combo := sources[sourceIndex[s.Hold]].label
	if s.Second != "" {
		combo += " + " + sources[sourceIndex[s.Second]].label
	}
	action := "Hold " + combo
	if s.HoldMS > 0 {
		action += fmt.Sprintf(" for %d ms", s.HoldMS)
	} else if s.Latch {
		action = "Press " + combo
	}
	if s.Latch {
		return action + " to toggle " + s.Name + " on or off"
	}
	return action + " for " + s.Name + "   ·   Release for Base"
}
func (e *editor) activationControls(show bool) {
	e.visible(show, nameLabel, nameEdit, deleteSet, holdSlider, shortcutHint, holdList, holdLabel, secondLabel, secondList, switchLabel, switchList, holdEdit, holdTimeLabel, setFeedback)
	e.activating = show
	if !show {
		e.dropdown = false
		e.listenShortcut(false)
	}
	e.highlightShortcut()
}
func (e *editor) openActivation() {
	e.setDetail(false)
	e.setDetail(true)
	e.switchView(bothButton)
	e.activationControls(true)
	e.setShortcutTarget(holdList)
	e.setHelpPosition(315)
	e.text(titleLabel, "Set shortcut")
	e.show(resetButton, false)
	e.text(helpLabel, "Use 0 ms for an immediate switch. With a delay, a short tap keeps its normal mapping.")
	e.refresh(true)
}
