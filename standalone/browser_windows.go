package standalone

import (
	"slices"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
)

const (
	lbAddString     = 0x180
	lbResetContent  = 0x184
	lbSetCurSel     = 0x186
	lbGetCurSel     = 0x188
	lbSetItemHeight = 0x1a0
)

func (l *library) initBrowser() {
	s := l.style
	l.send(layoutName, 0xc5, 64, 0)
	l.send(layoutSearch, 0xc5, 128, 0)
	for _, id := range []int{layoutList, layoutReport} {
		if s.dark {
			s.theme(s.control(id), "DarkMode_Explorer")
		}
	}
	l.initScroll()
}
func (l *library) addLine(id int, label string) int {
	text, err := windows.UTF16PtrFromString(label)
	if err != nil {
		return -1
	}
	return int(l.send(id, lbAddString, 0, uintptr(unsafe.Pointer(text))))
}

func (l *library) setReport(rows []layoutLine) {
	s := l.style
	h := s.control(layoutReport)
	sameRows := len(rows) > 0 && slices.Equal(l.lines, rows)
	savedTop := 0
	if sameRows && listCount(h) > 0 {
		savedTop = listTopIndex(h)
	} else {
		l.scroll.resetControl(layoutReport)
	}
	l.send(layoutReport, 0xb, 0, 0)
	l.send(layoutReport, lbResetContent, 0, 0)
	l.lines = rows
	var r editorRect
	editorGetClientRect.Call(h, uintptr(unsafe.Pointer(&r)))
	r.right -= s.px(31)
	dc, _, _ := user32.NewProc("GetDC").Call(h)
	defer user32.NewProc("ReleaseDC").Call(h, dc)
	for i, row := range rows {
		if l.addLine(layoutReport, row.String()) != i {
			break
		}
		height := s.px(34)
		switch {
		case row.note:
			height = max(s.px(26), wrapped(dc, s.small, r, s.palette.secondary, row.label, true)+s.px(10))
		case row.value == "":
			height = max(s.px(44), wrapped(dc, s.medium, r, s.palette.text, row.label, true)+s.px(16))
		default:
			right := r
			right.left = s.px(136)
			height = max(height, wrapped(dc, s.small, right, s.palette.text, row.value, true)+s.px(12))
		}
		l.send(layoutReport, lbSetItemHeight, uintptr(i), uintptr(min(255, height)))
	}
	restoredTop := 0
	if sameRows && savedTop > 0 {
		restoredTop = min(savedTop, listMaxTop(h, listCount(h), true))
		if restoredTop > 0 {
			l.send(layoutReport, lbSetTopIndex, uintptr(restoredTop), 0)
		}
	}
	l.send(layoutReport, 0xb, 1, 0)
	if restoredTop > 0 {
		l.send(layoutReport, lbSetTopIndex, uintptr(restoredTop), 0)
	}
	layoutRedrawWindow.Call(h, 0, 0, 0x485)
}
func wrapped(dc, face uintptr, r editorRect, color editorColor, label string, measure bool) int32 {
	text, err := windows.UTF16FromString(label)
	if err != nil {
		return 0
	}
	flags := uintptr(0x810) // DT_WORDBREAK | DT_NOPREFIX
	if measure {
		flags |= 0x400
	}
	if height := inkText(dc, face, r, text[:len(text)-1], color, flags); height >= 0 {
		return height
	}
	old, _, _ := editorSelectObject.Call(dc, face)
	editorSetTextColor.Call(dc, uintptr(color))
	editorSetBkMode.Call(dc, 1)
	height, _, _ := editorDrawText.Call(dc, uintptr(unsafe.Pointer(&text[0])), ^uintptr(0), uintptr(unsafe.Pointer(&r)), flags)
	editorSelectObject.Call(dc, old)
	return int32(height)
}
func (l *library) drawRow(ptr uintptr) bool {
	var item editorItem
	editorCopyMemory.Call(uintptr(unsafe.Pointer(&item)), ptr, unsafe.Sizeof(item))
	if item.controlType != 2 {
		return false
	}
	s := l.style
	p := s.palette
	dc, r, i := item.dc, item.rect, int(item.itemID)
	if item.controlID == layoutList {
		s.fill(dc, p.base, r)
		if i >= len(l.entries) {
			return true
		}
		entry := l.entries[i]
		source, title, ok := strings.Cut(entry.label, "   ·   ")
		if !ok {
			source, title = "Current profile", entry.label
		}
		selected := item.state&1 != 0
		if selected {
			border := p.tab
			if item.state&16 != 0 && s.keyboardFocus() {
				border = p.accent
			}
			s.round(dc, r.inset(s.px(2)), p.tab, border)
		}
		fg := p.text
		if selected {
			fg = p.accent
		}
		x, y := r.left+s.px(12), (r.top+r.bottom)/2
		end := r.right - s.px(12)
		textAt(dc, s.medium, editorRect{x, y - s.px(21), end, y}, fg, title, 0)
		textAt(dc, s.small, editorRect{x, y + 1, end, y + s.px(21)}, p.secondary, source, 0)
		return true
	}
	if item.controlID != layoutReport {
		return false
	}
	s.fill(dc, p.sidebar, r)
	if i >= len(l.lines) {
		return true
	}
	row := l.lines[i]
	r.right -= s.px(8)
	switch {
	case row.note:
		r.top += s.px(5)
		textAt(dc, s.smallIcons, editorRect{r.left, r.top, r.left + s.px(17), r.top + s.px(17)}, p.accent, "\ue946", 1)
		r.left += s.px(24)
		wrapped(dc, s.small, r, p.secondary, row.label, false)
	case row.value == "":
		r.top += s.px(10)
		wrapped(dc, s.medium, r, p.text, row.label, false)
	default:
		s.fill(dc, p.line, editorRect{r.left, r.bottom - 1, r.right, r.bottom})
		key := r
		key.right = r.left + s.px(127)
		textAt(dc, s.small, key, p.secondary, row.label, 0)
		r.left += s.px(134)
		height := wrapped(dc, s.small, r, p.text, row.value, true)
		r.top += max(0, (r.bottom-r.top-height)/2)
		wrapped(dc, s.small, r, p.text, row.value, false)
	}
	return true
}
