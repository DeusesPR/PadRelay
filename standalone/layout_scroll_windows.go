package standalone

import (
	"runtime/cgo"
	"unsafe"

	"golang.org/x/sys/windows"
)

const (
	wmKeyDown              = 0x0100
	wmVScroll              = 0x0115
	wmMouseWheel           = 0x020a
	lbGetCount             = 0x018b
	lbGetTopIndex          = 0x018e
	lbSetTopIndex          = 0x0197
	lbGetItemHeight        = 0x01a1
	wsVisible              = 0x10000000
	spiGetWheelScrollLines = 0x0068
	wheelDelta             = 120
	wheelDefaultLines      = 3
	wheelPageScroll        = ^uint32(0)
	layoutWheelSubclassID  = 2
)

var (
	layoutRedrawWindow  = user32.NewProc("RedrawWindow")
	layoutWheelCallback uintptr
)

func init() {
	layoutWheelCallback = windows.NewCallback(layoutWheelSubclass)
}

// layoutScroll manages native Win32 wheel routing and row-based scrolling for
// the Layouts dialog's left list and right variable-height preview.
type layoutScroll struct {
	subclasses        []uintptr
	target, remainder int
	lines             uint32
	scrollLines       func() uint32 // nil uses SPI_GETWHEELSCROLLLINES
}

func (s *layoutScroll) reset() {
	s.target, s.remainder = 0, 0
}

func (s *layoutScroll) resetControl(id int) {
	if s.target == id {
		s.reset()
	}
}

func (s *layoutScroll) wheelLines() uint32 {
	if s.scrollLines != nil {
		return s.scrollLines()
	}
	return systemWheelScrollLines()
}

func systemWheelScrollLines() uint32 {
	var lines uint32 = wheelDefaultLines
	ok, _, _ := editorSystemParameters.Call(spiGetWheelScrollLines, 0, uintptr(unsafe.Pointer(&lines)), 0)
	if ok == 0 {
		return wheelDefaultLines
	}
	return lines
}

func (l *library) initScroll() {
	if l.style == nil {
		return
	}
	ref, _, _ := getWindowLong.Call(l.hwnd.Load(), dialogUserData)
	if ref == 0 {
		return
	}
	for _, id := range []int{layoutList, layoutReport, layoutName, layoutSearch} {
		h := l.style.control(id)
		if h == 0 {
			continue
		}
		if ok, _, _ := editorSetSubclass.Call(h, layoutWheelCallback, layoutWheelSubclassID, ref); ok != 0 {
			l.scroll.subclasses = append(l.scroll.subclasses, h)
		}
	}
}

func (l *library) closeScroll() {
	for _, h := range l.scroll.subclasses {
		editorRemoveSubclass.Call(h, layoutWheelCallback, layoutWheelSubclassID)
	}
	l.scroll.subclasses = nil
	l.scroll.reset()
}

func layoutWheelSubclass(hwnd, msg, w, p, id, ref uintptr) uintptr {
	if msg == editorNCDestroy {
		editorRemoveSubclass.Call(hwnd, layoutWheelCallback, id)
		result, _, _ := editorDefaultSubclass.Call(hwnd, msg, w, p)
		return result
	}
	l := cgo.Handle(ref).Value().(*library)
	switch msg {
	case wmMouseWheel:
		l.handleMouseWheel(w, p)
		return 0
	case wmVScroll, wmKeyDown:
		if ctrlID, _, _ := editorGetControlID.Call(hwnd); ctrlID == layoutList || ctrlID == layoutReport {
			l.scroll.resetControl(int(ctrlID))
		}
	}
	result, _, _ := editorDefaultSubclass.Call(hwnd, msg, w, p)
	return result
}

func (l *library) handleMouseWheel(w, p uintptr) {
	if l.style == nil || l.hwnd.Load() == 0 {
		return
	}
	delta := int(int16(w >> 16))
	if delta == 0 {
		return
	}
	// Native wheel coordinates are signed even on monitors to the left.
	pt := linePoint{x: int32(int16(p)), y: int32(int16(p >> 16))}
	id := l.wheelTarget(pt)
	if id == 0 {
		l.scroll.reset()
		return
	}
	l.scrollByWheel(id, delta)
}

// The pointer chooses the pane, including its heading and margins. The left
// side of Save a copy has no list, so scrolling there must leave the preview
// alone even if it has keyboard focus.
func (l *library) wheelTarget(pt linePoint) int {
	s := l.style
	if ok, _, _ := mapScreenToClient.Call(s.hwnd, uintptr(unsafe.Pointer(&pt))); ok == 0 {
		return 0
	}
	var id int
	if pt.x >= 0 && pt.x < s.width && pt.y >= s.headerBottom && pt.y < s.footerTop {
		id = layoutList
		if pt.x >= s.sidebarLeft {
			id = layoutReport
		}
	} else {
		focus, _, _ := editorGetFocus.Call()
		switch focus {
		case s.control(layoutList):
			id = layoutList
		case s.control(layoutReport):
			id = layoutReport
		default:
			return 0
		}
	}
	h := s.control(id)
	style, _, _ := getWindowLong.Call(h, ^uintptr(15))
	enabled, _, _ := editorIsWindowEnabled.Call(h)
	if style&wsVisible == 0 || enabled == 0 {
		return 0
	}
	return id
}

// Keep partial wheel and touchpad motion until it reaches a row (or page).
// A reversal starts fresh, as does a change of pane or Windows wheel speed.
func (s *layoutScroll) steps(id, delta int, lines uint32, scale int) int {
	if id != s.target || lines != s.lines || (s.remainder < 0) != (delta < 0) {
		s.remainder = 0
	}
	s.target, s.lines = id, lines
	const unit = wheelDelta * wheelDefaultLines
	s.remainder += delta * scale
	n := s.remainder / unit
	s.remainder %= unit
	return n
}

func (l *library) scrollByWheel(id, delta int) {
	h := l.style.control(id)
	count, cur := listCount(h), listTopIndex(h)
	variable := id == layoutReport
	lines := l.scroll.wheelLines()
	last := listMaxTop(h, count, variable)
	if lines == 0 || last == 0 || delta > 0 && cur == 0 || delta < 0 && cur >= last {
		l.scroll.reset()
		return
	}

	// Three Windows text lines roughly match one tall layout row. Faster
	// settings still work, capped at one viewport per wheel detent.
	scale := wheelDefaultLines
	if lines > wheelDefaultLines && lines != wheelPageScroll {
		scale = min(int(lines), listVisibleRows(h, cur, count, variable)*wheelDefaultLines)
	}
	steps := l.scroll.steps(id, delta, lines, scale)
	if steps == 0 {
		return
	}
	target := min(last, max(0, cur-steps))
	if lines == wheelPageScroll {
		target = cur
		for steps < 0 && target < last {
			target = min(last, target+listVisibleRows(h, target, count, variable))
			steps++
		}
		for steps > 0 && target > 0 {
			target = listMaxTop(h, target, variable)
			steps--
		}
	}
	editorSendMessage.Call(h, lbSetTopIndex, uintptr(target), 0)
	if target == 0 || target == last || listTopIndex(h) != target {
		l.scroll.reset()
	}
}

func (l *library) afterResize() {
	l.setReport(l.lines)
	l.clampScroll(layoutList)
}

func (l *library) clampScroll(id int) {
	if l.style == nil {
		return
	}
	h := l.style.control(id)
	count := listCount(h)
	if count <= 0 {
		return
	}
	variable := id == layoutReport
	maxTop := listMaxTop(h, count, variable)
	cur := listTopIndex(h)
	if cur > maxTop {
		editorSendMessage.Call(h, lbSetTopIndex, uintptr(maxTop), 0)
	}
}

func listCount(hwnd uintptr) int {
	if hwnd == 0 {
		return 0
	}
	n, _, _ := editorSendMessage.Call(hwnd, lbGetCount, 0, 0)
	return max(0, int(int32(n)))
}

func listTopIndex(hwnd uintptr) int {
	if hwnd == 0 {
		return 0
	}
	top, _, _ := editorSendMessage.Call(hwnd, lbGetTopIndex, 0, 0)
	return max(0, int(int32(top)))
}

func listItemHeight(hwnd uintptr, index int, variable bool) int {
	arg := uintptr(0)
	if variable {
		arg = uintptr(index)
	}
	h, _, _ := editorSendMessage.Call(hwnd, lbGetItemHeight, arg, 0)
	return max(1, int(int32(h)))
}

func listClientHeight(hwnd uintptr) int {
	var r editorRect
	editorGetClientRect.Call(hwnd, uintptr(unsafe.Pointer(&r)))
	return int(r.bottom - r.top)
}

// Count complete rows from either end. A single row taller than the
// viewport still advances the list by one. No scan extends past one page.
func listPageSize(hwnd uintptr, start, limit, step int, variable bool) int {
	remaining := listClientHeight(hwnd)
	if !variable {
		return max(1, remaining/listItemHeight(hwnd, 0, false))
	}
	visible := 0
	for i := start; i != limit; i += step {
		remaining -= listItemHeight(hwnd, i, true)
		if remaining < 0 {
			break
		}
		visible++
	}
	return max(1, visible)
}

func listMaxTop(hwnd uintptr, count int, variable bool) int {
	if count <= 1 {
		return 0
	}
	return max(0, count-listPageSize(hwnd, count-1, -1, -1, variable))
}

func listVisibleRows(hwnd uintptr, top, count int, variable bool) int {
	if top >= count {
		return 1
	}
	return listPageSize(hwnd, top, count, 1, variable)
}
