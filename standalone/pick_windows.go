package standalone

import (
	"math/bits"
	"slices"
)

func (e *editor) stopPick() {
	if e.picking {
		e.picking = false
		e.text(pickButton, "Press to edit")
	}
}

func (e *editor) readPick(mask uint64) bool {
	fresh := (mask &^ e.mask) & shortcutButtons
	if fresh == 0 {
		return false
	}
	id := sources[bits.TrailingZeros64(fresh)].id
	for i, p := range parts {
		if page := slices.Index(p.pages, id); page >= 0 {
			e.stopPick()
			e.choose(i, page)
			return true
		}
	}
	return false
}

// While the shortcut panel is in front, a physical press and a click
// select the same field. Holding two buttons also fills both fields in
// press order, even when the editor only sees one repaint for the pair.
type shortcutPicker struct {
	shortcutCapture
	chord                                 uint64
	first                                 int
	previous                              [2]int
	blocked, disabled, inactive, dropdown bool
}

func (e *editor) listenShortcut(connected bool) {
	q := &e.shortcutPicker
	if !e.activating || !connected || q.inactive || q.disabled || q.dropdown || e.canvas != nil && e.canvas.suspended {
		q.stop()
		q.chord, q.blocked = 0, false
		return
	}
	if q.queue == nil {
		q.start()
	}
}

func (e *editor) setShortcutTarget(id int) {
	if id == secondList && e.selection(holdList) >= 0 {
		e.style.selectedTab = secondLabel
	} else {
		e.style.selectedTab = holdLabel
	}
	for _, label := range []int{holdLabel, secondLabel} {
		editorInvalidateRect.Call(e.style.control(label), 0, 0)
	}
	e.shortcutHint()
}

func (e *editor) shortcutHint() {
	hint := "Click a control or press it on your controller. Hold two together to use a pair."
	if e.style.selectedTab == secondLabel {
		hint = "Click or press the second button. Choose None to go back to one button."
	}
	e.text(shortcutHint, hint)
}

func (e *editor) highlightShortcut() {
	var selected uint64
	if e.activating {
		first, second := e.selection(holdList), e.selection(secondList)-1
		e.enable(secondLabel, first >= 0)
		e.enable(secondList, first >= 0)
		for _, i := range [...]int{first, second} {
			if i < 0 || i >= len(e.modifiers) {
				continue
			}
			id := e.modifiers[i]
			switch id {
			case "lt-soft":
				id = "lt"
			case "rt-soft":
				id = "rt"
			}
			selected |= 1 << sourceIndex[id]
		}
	}
	for _, m := range e.views() {
		if m != nil && m.shortcut != selected {
			m.shortcut = selected
			m.invalidate()
		}
	}
}

func (e *editor) useShortcut(first, second int) {
	e.send(holdList, cbSetCurSel, uintptr(first), 0)
	e.send(secondList, cbSetCurSel, uintptr(second), 0)
	e.highlightShortcut()
	e.scheduleDraft()
}

func (e *editor) shortcutClick(id string) {
	i := slices.Index(e.modifiers, id)
	if i < 0 {
		e.text(shortcutHint, "Choose a button, a trigger or a touch control for this shortcut.")
		return
	}
	first, second := e.selection(holdList), e.selection(secondList)
	if e.style.selectedTab == secondLabel && first >= 0 {
		if i == first {
			e.text(shortcutHint, "Choose a different second button, or select None for a single button.")
			return
		}
		second = i + 1
	} else {
		first = i
		if second == i+1 {
			second = 0
		}
	}
	e.useShortcut(first, second)
	e.shortcutHint()
}

func (e *editor) readShortcut(down uint64) {
	q := &e.shortcutPicker
	if down == 0 {
		q.chord, q.blocked = 0, false
		return
	}
	if q.blocked || down&^q.chord == 0 {
		return
	}
	if q.chord == 0 {
		q.previous = [2]int{e.selection(holdList), e.selection(secondList)}
		q.first = bits.TrailingZeros64(down)
	}
	q.chord |= down
	switch bits.OnesCount64(q.chord) {
	case 1:
		e.shortcutClick(sources[q.first].id)
	case 2:
		next := bits.TrailingZeros64(q.chord &^ (uint64(1) << q.first))
		i := slices.Index(e.modifiers, sources[q.first].id)
		j := slices.Index(e.modifiers, sources[next].id)
		if i >= 0 && j >= 0 {
			e.useShortcut(i, j+1)
			e.setShortcutTarget(holdList)
		}
	default:
		q.blocked = true
		e.useShortcut(q.previous[0], q.previous[1])
		e.text(shortcutHint, "Use one or two buttons. Release them and try again.")
	}
}

func (e *editor) cancelShortcut() {
	if e.chord != 0 {
		e.useShortcut(e.previous[0], e.previous[1])
		e.text(shortcutHint, "Recording interrupted. Click or press a button to try again.")
	}
	e.chord, e.blocked = 0, false
	e.shortcutPicker.stop()
}
