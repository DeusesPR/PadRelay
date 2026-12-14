package standalone

import (
	"slices"
	"strconv"
	"strings"
)

// Browsing a family of actions never assigns its first entry. An explicit
// click, captured key or Clear changes the draft.
type buttonPanel struct {
	choice           int
	more             bool
	trigger          int
	travel           axisTarget
	analogWhenOpened axisTarget
	replaceTravel    bool
	shortcut         int
	reserved         bool
}

const (
	switchControlsButton = 940 + iota
	editSwitchedButtons
	buttonMore
	buttonLess
	normalPress
	togglePress
	rapidPress
	triggerMix
	padDirections
	saveAndPlay
	quickA
	quickB
	quickX
	quickY
)

type actionTile struct {
	action, caption string
	x, y, w         uint16
}

// The letter and bumper rows use the names on the Xbox output. The D-pad
// and stick tiles keep their full accessible names on the native buttons.
var actionTiles = [...]actionTile{
	{"a", "A", 482, 187, 47}, {"b", "B", 534, 187, 47}, {"x", "X", 586, 187, 47}, {"y", "Y", 638, 187, 46},
	{"lb", "LB", 482, 210, 47}, {"rb", "RB", 534, 210, 47}, {"lt", "LT", 586, 210, 47}, {"rt", "RT", 638, 210, 46},
	{"left", "←", 532, 233, 35}, {"up", "↑", 571, 233, 35}, {"down", "↓", 610, 233, 35}, {"right", "→", 649, 233, 35},
	{"ls", "LS", 482, 256, 34}, {"rs", "RS", 520, 256, 34}, {"back", "Back", 558, 256, 39}, {"start", "Start", 601, 256, 39}, {"guide", "Guide", 644, 256, 40},
	{"mouse-left", "Left click", 482, 187, 99}, {"mouse-right", "Right click", 585, 187, 99},
	{"mouse-middle", "Middle click", 482, 210, 202},
	{"wheel-up", "Scroll up", 482, 233, 99}, {"wheel-down", "Scroll down", 585, 233, 99},
	{"mouse-back", "Back", 482, 256, 99}, {"mouse-forward", "Forward", 585, 256, 99},
	{"open-editor", "Open PadRelay editor", 482, 192, 202},
}

const (
	lastTile       = quickA + len(actionTiles) - 1
	openEditorTile = lastTile
)

func actionControls() []dialogControl {
	const push, dropdown = 0x1000b, 0x00210213
	items := []dialogControl{
		{switchControlsButton, 0x80, push, 482, 135, 202, 21, "Switch sets  ·  Hold or toggle"},
		{editSwitchedButtons, 0x80, push, 482, 188, 202, 24, "Edit buttons"},
		{groupXbox, 0x80, push, 482, 162, 34, 20, "Xbox"},
		{groupKey, 0x80, push, 516, 162, 51, 20, "Keyboard"},
		{groupMouse, 0x80, push, 567, 162, 39, 20, "Mouse"},
		{groupApp, 0x80, push, 606, 162, 47, 20, "PadRelay"},
		{groupNone, 0x80, push, 653, 162, 31, 20, "Clear"},
		{padDirections, 0x82, 0x280, 482, 233, 47, 19, "D-pad"},
	}
	for i, tile := range actionTiles {
		label := strings.TrimSuffix(actions[actionIndex[tile.action]].label, " (full press)")
		h := uint16(19)
		if tile.action == "open-editor" {
			h = 27
		}
		items = append(items, dialogControl{uint16(quickA + i), 0x80, push, tile.x, tile.y, tile.w, h, label})
	}
	return append(items,
		dialogControl{captureButton, 0x80, push, 482, 192, 202, 27, "Press a key…"},
		dialogControl{outputLabel, 0x82, 0, 482, 227, 202, 13, "Or choose a key"},
		dialogControl{outputList, 0x85, dropdown, 482, 243, 202, 134, ""},
		dialogControl{normalPress, 0x80, push, 482, 281, 53, 20, "Normal"},
		dialogControl{togglePress, 0x80, push, 535, 281, 49, 20, "Toggle"},
		dialogControl{rapidPress, 0x80, push, 584, 281, 48, 20, "Rapid"},
		dialogControl{buttonMore, 0x80, push, 636, 281, 48, 20, "More…"},
		dialogControl{buttonLess, 0x80, push, 482, 162, 202, 21, "Choose action"},
		dialogControl{alsoLabel, 0x82, 0, 482, 190, 202, 13, "Also press"},
		dialogControl{alsoList, 0x85, dropdown, 482, 204, 202, 143, ""},
		dialogControl{behaviorLabel, 0x82, 0, 482, 227, 202, 12, "Press behavior"},
		dialogControl{behaviorList, 0x85, dropdown, 482, 240, 202, 150, ""},
		dialogControl{triggerMix, 0x80, push, 482, 139, 202, 19, "Analog output"},
	)
}

func (e *editor) hideButtonPanel() {
	e.stopCapture()
	e.visible(false, groupApp, switchControlsButton, editSwitchedButtons, buttonMore, buttonLess, normalPress, togglePress, rapidPress, triggerMix, padDirections)
	for id := quickA; id <= lastTile; id++ {
		e.show(id, false)
	}
	e.style.selectedAction, e.style.selectedMode = 0, 0
}

func (e *editor) alsoSelection() int {
	n := e.selection(alsoList)
	if n <= 0 || n >= len(e.alsoOutputs) {
		return 0
	}
	return e.alsoOutputs[n]
}

func (e *editor) setAlso(index int) {
	n := slices.Index(e.alsoOutputs, index)
	if n < 0 {
		n = 0
	}
	e.send(alsoList, cbSetCurSel, uintptr(n), 0)
}

func (e *editor) initActions() {
	e.add(outputList, "Choose a key…")
	e.outputs = append(e.outputs, 0)
	for i, a := range actions {
		if a.kind == outputKey {
			e.outputs = append(e.outputs, i)
			e.add(outputList, strings.TrimPrefix(a.label, "Keyboard "))
		}
	}
}

func (e *editor) loadButton() {
	p := e.current()
	b := p.binding(e.button)
	c := buttonPanel{choice: actionIndex[b.Output], trigger: -1}
	id := sources[e.button].id
	if part := parts[e.part].id; part == "lt" || part == "rt" {
		c.trigger = leftTrigger + int(truth(part == "rt"))
		c.travel = p.axis(c.trigger).Target
		c.analogWhenOpened = c.travel
		c.replaceTravel = c.travel != targetOff && p.binding(sourceIndex[part]).Output == "" && p.binding(sourceIndex[part+"-soft"]).Output == ""
	}
	for i, set := range e.profiles.at(e.profile).Sets {
		if set.Hold == id && set.Second == "" {
			c.shortcut = i + 1
			c.reserved = set.HoldMS == 0
			break
		}
	}
	e.panel = c
	group := actionGroup(actions[c.choice])
	if group > 3 {
		group = 0
	}
	e.setGroup(group)
	e.send(behaviorList, cbSetCurSel, uintptr(slices.Index(buttonModes, b.Mode)), 0)
	if b.Rate == 0 {
		b.Rate = defaultRate
	}
	if b.Delay == 0 {
		b.Delay = defaultDelay
	}
	e.text(rateEdit, strconv.Itoa(b.Rate))
	e.text(delayEdit, strconv.Itoa(b.Delay))
	e.setAlso(actionIndex[b.Also])
	e.send(outputList, cbSetCurSel, uintptr(max(0, slices.Index(e.outputs, c.choice))), 0)
	e.displayActions()
}

func (e *editor) assignAction(index int) {
	c := &e.panel
	if index < 0 || index >= len(actions) || c.reserved {
		return
	}
	if index == 0 || actions[index].kind == outputEditor {
		e.send(behaviorList, cbSetCurSel, 0, 0)
		e.setAlso(0)
		c.more = false
	}
	if index != 0 {
		e.setGroup(actionGroup(actions[index]))
		if index == e.alsoSelection() {
			e.setAlso(0)
		}
	}
	if c.trigger >= 0 && c.replaceTravel {
		// Keep travel below the threshold for a matching trigger action.
		// A new, unrelated button takes over from the default analog output.
		c.travel = c.analogWhenOpened
		if index != 0 && !actions[index].sendsTrigger(c.travel) {
			c.travel = targetOff
		}
	}
	c.choice = index
	e.send(outputList, cbSetCurSel, uintptr(max(0, slices.Index(e.outputs, index))), 0)
	e.displayActions()
}

// Resetting the only staged action should not leave a dead trigger.
// Keep custom thresholds and an intentionally different analog target.
func (e *editor) resetTriggerTravel(axes map[string]axisOptions) {
	i := e.panel.trigger
	key := axisSources[i].id
	a, ok := axes[key]
	if !ok || a.Target != targetOff {
		return
	}
	p := e.current()
	for _, idx := range triggerInputs[i-leftTrigger] {
		if p.binding(idx).Output != "" {
			return
		}
	}
	base := newProfile("")
	if e.set > 0 {
		base = e.profiles.at(e.profile).effective(0)
	}
	original := base.axis(i)
	a.Target = original.Target
	if a == original {
		delete(axes, key)
	} else {
		axes[key] = a
	}
}

func (e *editor) displayActions() {
	c := &e.panel
	isEditor := actions[c.choice].kind == outputEditor
	if isEditor {
		c.more = false
	}
	simple := !c.more && !c.reserved
	e.visible(simple, groupXbox, groupKey, groupMouse, groupApp, groupNone)
	e.enable(groupNone, c.choice != 0)
	e.visible(simple && e.group == 1, captureButton, outputList, outputLabel)
	e.show(padDirections, simple && e.group == 0)
	active := 0
	for i, tile := range actionTiles {
		index := actionIndex[tile.action]
		id := quickA + i
		if index == c.choice {
			active = id
		}
		e.show(id, simple && actionGroup(actions[index]) == e.group)
	}
	e.style.setActionTile(active)
	e.visible(simple && !isEditor, normalPress, togglePress, rapidPress, buttonMore)
	// An analog trigger can take a press behavior directly. Its matching
	// full-press button becomes the action, leaving other controls alone.
	for _, id := range []int{normalPress, togglePress, rapidPress} {
		e.enable(id, !isEditor && (c.choice != 0 || c.trigger >= 0))
	}
	e.enable(buttonMore, !isEditor)
	e.visible(c.more, buttonLess, behaviorLabel, behaviorList, alsoLabel, alsoList)
	e.enable(behaviorList, !isEditor && c.choice != 0)
	e.enable(alsoList, !isEditor && c.choice != 0)
	e.show(resetButton, !c.reserved)
	e.show(editSwitchedButtons, c.reserved)
	e.show(triggerMix, c.trigger >= 0 && simple)
	if c.trigger >= 0 {
		e.visible(c.more, triggerTravel, softEdit, softLabel, thresholdEdit, thresholdLabel)
		label := "Analog off  ·  Turn on"
		if c.travel != targetOff {
			label = "Analog " + axisLabel(c.travel) + " on  ·  Turn off"
		}
		e.text(triggerMix, label)
	}
	onePage := len(parts[e.part].pages) == 1
	showSwitch := canActivate(sources[e.button]) && (onePage || c.reserved || !c.more)
	e.show(switchControlsButton, showSwitch)
	if showSwitch {
		y := uint16(135)
		if !onePage {
			y = 308
		}
		e.style.moveControl(switchControlsButton, 482, y, 202, 21)
		txt := "Switch sets  ·  Hold or toggle"
		if c.shortcut > 0 {
			txt = "Edit switch shortcut"
		}
		e.text(switchControlsButton, txt)
	}
	if c.reserved {
		s := e.profiles.at(e.profile).Sets[c.shortcut-1]
		e.text(summaryLabel, "Switches to "+s.Name)
		e.text(editSwitchedButtons, "Edit buttons in "+s.Name)
		e.show(helpLabel, true)
		e.text(helpLabel, s.description()+".\nTo also assign a tap action, choose Edit switch shortcut and add a hold delay.")
		e.style.moveControl(helpLabel, 482, 222, 202, 76)
		return
	}
	e.updateRate()
}

func (s *editorStyle) setActionTile(id int) {
	if s.selectedAction != id {
		old := s.selectedAction
		s.selectedAction = id
		for _, n := range []int{old, id} {
			if n != 0 {
				editorInvalidateRect.Call(s.control(n), 0, 0)
			}
		}
	}
}

func (e *editor) buttonSummary() string {
	c := e.panel
	if c.choice == 0 {
		return "No action assigned"
	}
	a := strings.TrimSuffix(actions[c.choice].label, " (full press)")
	if actions[c.choice].kind == outputEditor {
		return a
	}
	if n := e.alsoSelection(); n > 0 {
		a += " + " + strings.TrimSuffix(actions[n].label, " (full press)")
	}
	if n := e.selection(behaviorList); n > 0 {
		a += "   ·   " + windowText(e.style.control(behaviorList))
	}
	return a
}

func (e *editor) updateRate() {
	c := e.panel
	mode := e.selection(behaviorList)
	if c.reserved {
		return
	}
	isEditor := actions[c.choice].kind == outputEditor
	e.summary()
	rapid := !isEditor && c.choice != 0 && (mode == 2 || mode == 3)
	timed := !isEditor && c.choice != 0 && mode >= 4 && mode <= 6
	switch {
	case c.choice == 0 || isEditor:
		e.style.selectedMode = 0
	case mode >= 0 && mode <= 2:
		e.style.selectedMode = normalPress + mode
	default:
		e.style.selectedMode = buttonMore
	}
	if c.more {
		choice := "Choose action"
		if c.choice != 0 {
			choice = "Change " + strings.TrimSuffix(actions[c.choice].label, " (full press)")
		}
		e.text(buttonLess, choice)
	}
	if e.alsoSelection() > 0 {
		e.text(buttonMore, "More +")
	} else {
		e.text(buttonMore, "More…")
	}
	for _, id := range []int{normalPress, togglePress, rapidPress, buttonMore} {
		editorInvalidateRect.Call(e.style.control(id), 0, 0)
	}
	e.visible(rapid, rateLabel, rateEdit, speedSlider)
	e.visible(timed, delayLabel, delayEdit, delaySlider)
	// The advanced form leaves space for thresholds and timing together.
	y := uint16(310)
	if c.more {
		y = 268
	}
	if rapid || timed {
		e.style.moveControl(rateLabel, 482, y, 87, 13)
		e.style.moveControl(speedSlider, 569, y-4, 72, 19)
		e.style.moveControl(rateEdit, 650, y-1, 30, 12)
		e.style.moveControl(delayLabel, 482, y, 108, 13)
		e.style.moveControl(delaySlider, 592, y-4, 43, 19)
		e.style.moveControl(delayEdit, 644, y-1, 36, 12)
	}
	if mode == 6 {
		e.text(delayLabel, "Press interval (ms)")
	} else if mode == 4 {
		e.text(delayLabel, "Maximum tap time (ms)")
	} else {
		e.text(delayLabel, "Hold time (ms)")
	}
	onePage := len(parts[e.part].pages) == 1
	showSwitch := canActivate(sources[e.button]) && (onePage || !c.more && !rapid && !timed)
	e.show(switchControlsButton, showSwitch)
	e.visible(isEditor || c.more || !rapid && !timed && (!showSwitch || onePage), helpLabel)
	help := []string{
		"Active while you hold the button.",
		"Press once to hold. Press again to release.",
		"Hold to repeat. Release to stop.",
		"Press once to repeat. Press again to stop.",
		"Let go within the tap time. Longer holds do nothing.",
		"The action starts after the hold time.",
		"One press sends two. Set the time between them.",
		"Activates once, even if you keep holding.",
		"Activates when you let go.",
		"Activates once on press and again on release.",
	}
	caption := ""
	if mode >= 0 && mode < len(help) {
		caption = help[mode]
	}
	if isEditor {
		caption = "Opens or restores the PadRelay editor."
		if sources[e.button].button != synthetic {
			caption = "Press to open the editor. Press again to return to your game."
		}
	}
	if c.choice == 0 {
		caption = "Choose an action above."
		if e.group == 3 && !c.more {
			caption = "Choose Open PadRelay editor above to open it while playing."
		}
	}
	if c.more && c.choice == 0 {
		caption = "Choose an action first to change its behavior."
	}
	if e.page >= 3 {
		target := e.current().Axes[parts[e.part].pages[0]].Target
		if target != targetDPad && target != targetClickPad {
			caption = "Choose Direction buttons under Move to use this direction."
		}
	}
	if c.trigger >= 0 && c.more {
		if c.travel != targetOff {
			caption = "Also sends " + axisLabel(c.travel) + " as you squeeze."
			also := e.alsoSelection()
			if rapid && (actions[c.choice].sendsTrigger(c.travel) || also > 0 && actions[also].sendsTrigger(c.travel)) {
				caption = "Rapid takes over from analog while this stage is active."
			}
		}
		if c.choice == 0 {
			caption = "Soft pull starts first. Full pull replaces it."
		}
	}
	if e.set > 0 && !c.more && c.choice != 0 && mode == 0 {
		caption = "Editing " + e.profiles.at(e.profile).Sets[e.set-1].Name + " only."
	}
	if c.shortcut > 0 && !c.more && !c.reserved {
		set := e.profiles.at(e.profile).Sets[c.shortcut-1]
		caption = "A short tap uses this action. Hold to switch to " + set.Name + "."
	}
	pos := int32(306)
	if isEditor {
		if e.group == 3 {
			pos = 229
		} else {
			pos = 281
		}
	} else if c.more {
		pos = 269
		if rapid || timed {
			pos = 290
		}
		if c.trigger >= 0 {
			pos = 315
		}
	}
	e.text(helpLabel, caption)
	e.setHelpPosition(pos)
}

func (e *editor) buttonCommand(id int) bool {
	if !e.detail || e.axis >= 0 || e.testing || e.activating {
		return false
	}
	c := &e.panel
	switch {
	case id == switchControlsButton:
		if e.apply() {
			e.switchFromButton()
		}
	case id == editSwitchedButtons:
		if c.shortcut > 0 && e.apply() {
			e.editControlSet(c.shortcut)
		}
	case c.reserved:
		return false
	case id >= quickA && id <= lastTile:
		e.assignAction(actionIndex[actionTiles[id-quickA].action])
	case id >= groupXbox && id <= groupApp:
		e.stopCapture()
		e.setGroup(id - groupXbox)
		e.displayActions()
	case id == groupNone:
		e.assignAction(0)
	case id == buttonMore || id == buttonLess:
		if actions[c.choice].kind == outputEditor {
			return true
		}
		if id == buttonLess && c.more && !e.apply() {
			return true
		}
		e.stopCapture()
		c.more = id == buttonMore
		e.displayActions()
		next := buttonMore
		if c.more {
			next = buttonLess
		}
		editorSendMessage.Call(e.style.hwnd, 0x28, e.style.control(next), 1)
	case id >= normalPress && id <= rapidPress:
		if actions[c.choice].kind == outputEditor {
			return true
		}
		if c.choice == 0 {
			if c.trigger < 0 {
				return true
			}
			target := c.travel
			if target == targetOff {
				target = axisSources[c.trigger].targets[0]
			}
			output := "lt"
			if target == targetRightTrig {
				output = "rt"
			}
			e.assignAction(actionIndex[output])
		}
		e.send(behaviorList, cbSetCurSel, uintptr(id-normalPress), 0)
		e.updateRate()
	case id == triggerMix && c.trigger >= 0:
		if c.travel == targetOff {
			c.travel = c.analogWhenOpened
			if c.travel == targetOff {
				c.travel = axisSources[c.trigger].targets[0]
			}
			c.replaceTravel = false
		} else {
			c.travel = targetOff
			c.replaceTravel = false
		}
		e.displayActions()
	default:
		return false
	}
	return true
}
