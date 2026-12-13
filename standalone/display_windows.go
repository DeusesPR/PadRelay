package standalone

import (
	"golang.org/x/sys/windows"
	"math"
	"unsafe"
)

// The same bounds build the native dialog and reflow it on a new monitor.
// Always scale the original edges. Scaling rounded coordinates in place
// would move controls a pixel each time the user changed display scale.
type dialogLayout struct {
	title                                  string
	width, height, sidebar, header, footer uint16
	controls                               []dialogControl
}

type display struct {
	layout             dialogLayout
	width, height      int32
	expanded, resizing bool
	afterResize        func()
}

var (
	getWindowDPI    = user32.NewProc("GetDpiForWindow")
	monitorOfWindow = user32.NewProc("MonitorFromWindow")
	monitorOfRect   = user32.NewProc("MonitorFromRect")
	getMonitorInfo  = user32.NewProc("GetMonitorInfoW")
	setWindowPos    = user32.NewProc("SetWindowPos")
)

func monitorWorkArea(hwnd, suggested uintptr) editorRect {
	var info struct {
		size         uint32
		screen, work editorRect
		flags        uint32
	}
	info.size = uint32(unsafe.Sizeof(info))
	var monitor uintptr
	if suggested != 0 {
		monitor, _, _ = monitorOfRect.Call(suggested, 2)
	} else {
		monitor, _, _ = monitorOfWindow.Call(hwnd, 2)
	}
	if ok, _, _ := getMonitorInfo.Call(monitor, uintptr(unsafe.Pointer(&info))); ok == 0 {
		editorSystemParameters.Call(0x30, 0, uintptr(unsafe.Pointer(&info.work)), 0)
	}
	return info.work
}

func (d dialogLayout) fit(area editorRect, dpi int32, expand bool) (w, h int32) {
	// Approximate a 9 pt Segoe UI dialog at 100%. Fractional sizes keep
	// labels legible on short displays without dropping a whole point.
	baseW, baseH := float64(d.width)*1.70, float64(d.height)*1.875
	margin := max(int32(8), dpi/8)
	spaceW, spaceH := max(1, area.right-area.left-2*margin), max(1, area.bottom-area.top-2*margin)
	scale := min(float64(spaceW)/baseW, float64(spaceH)/baseH)
	if !expand {
		scale = min(scale, float64(dpi)/96)
	}
	return max(1, int32(math.Round(baseW*scale))), max(1, int32(math.Round(baseH*scale)))
}

func (s *editorStyle) fitToMonitor(dpi int32, suggested uintptr) {
	if s.resizing {
		return
	}
	if dpi == 0 && getWindowDPI.Find() == nil {
		d, _, _ := getWindowDPI.Call(s.hwnd)
		dpi = int32(d)
	}
	if dpi <= 0 {
		dpi = 96
	}
	area := monitorWorkArea(s.hwnd, suggested)
	if area.right <= area.left || area.bottom <= area.top {
		area = editorRect{right: 1280, bottom: 800}
	}
	w, h := s.layout.fit(area, dpi, s.expanded)
	x, y := (area.left+area.right-w)/2, (area.top+area.bottom-h)/2
	if suggested != 0 && !s.expanded {
		var r editorRect
		editorCopyMemory.Call(uintptr(unsafe.Pointer(&r)), suggested, unsafe.Sizeof(r))
		x = min(max(area.left, r.left), area.right-w)
		y = min(max(area.top, r.top), area.bottom-h)
	}
	s.resize(x, y, w, h)
	if !s.modal {
		maxW, _ := s.layout.fit(area, dpi, true)
		minW, _ := s.layout.fit(area, dpi, false)
		show := maxW > minW+4
		if !show {
			s.expanded = false
		}
		text := "Expand"
		if s.expanded {
			text = "Restore size"
		}
		b := s.control(windowExpand)
		name := windows.StringToUTF16(text)
		editorSendMessage.Call(b, wmSetText, 0, uintptr(unsafe.Pointer(&name[0])))
		showWindow.Call(b, 5*truth(show))
	}
}

func (s *editorStyle) horizontal(x int32) int32 {
	w := int32(s.layout.width)
	return (x*s.width + w/2) / w
}

func (s *editorStyle) vertical(y int32) int32 {
	h := int32(s.layout.height)
	return (y*s.height + h/2) / h
}

func (s *editorStyle) place(c dialogControl) {
	x, y := s.horizontal(int32(c.x)), s.vertical(int32(c.y))
	w, h := s.horizontal(int32(c.x+c.w))-x, s.vertical(int32(c.y+c.h))-y
	setWindowPos.Call(s.control(int(c.id)), 0, uintptr(x), uintptr(y), uintptr(w), uintptr(h), 0x1c) // no Z-order, activation or repaint
}

// Dynamic positions (the expanded map, inline help and footer) are stored
// in dialog units too, so changing monitor never resets an in-progress edit.
func (s *editorStyle) moveControl(id int, x, y, w, h uint16) {
	for i, c := range s.layout.controls {
		if int(c.id) != id {
			continue
		}
		if c.x != x || c.y != y || c.w != w || c.h != h {
			c.x, c.y, c.w, c.h = x, y, w, h
			s.layout.controls[i] = c
			s.place(c)
			editorInvalidateRect.Call(s.hwnd, 0, 1)
		}
		return
	}
}

func (s *editorStyle) resize(x, y, w, h int32) {
	if s.resizing || w <= 0 || h <= 0 {
		return
	}
	s.resizing = true
	defer func() { s.resizing = false }()
	s.width, s.height = w, h
	s.scale = s.vertical(100)
	s.sidebarLeft = s.horizontal(int32(s.layout.sidebar))
	s.headerBottom = s.vertical(int32(s.layout.header))
	s.footerTop = s.vertical(int32(s.layout.footer))
	s.comboTextInset, s.comboArrow = s.horizontal(7), s.horizontal(17)
	oldFonts := s.fonts
	s.fonts = nil
	s.createFaces()
	for _, c := range s.layout.controls {
		id := int(c.id)
		s.place(c)
		sendDialogMessage.Call(s.hwnd, uintptr(id), editorSetFont, s.faceFor(id), 0)
		if c.class == 0x85 {
			s.sizeCombo(id)
		}
	}
	if !s.modal {
		s.alignToolbar()
	}
	if h := s.control(layoutList); h != 0 {
		editorSendMessage.Call(h, lbSetItemHeight, 0, uintptr(min(255, s.px(62))))
	}
	if h := s.control(gameRows); h != 0 {
		editorSendMessage.Call(h, lbSetItemHeight, 0, uintptr(min(255, s.px(39))))
	}
	setWindowPos.Call(s.hwnd, 0, uintptr(x), uintptr(y), uintptr(w), uintptr(h), 0x14)
	if s.afterResize != nil {
		s.afterResize()
	}
	for _, font := range oldFonts {
		editorDeleteObject.Call(font)
	}
	user32.NewProc("RedrawWindow").Call(s.hwnd, 0, 0, 0x85) // invalidate, erase and repaint all children
}

func (s *editorStyle) faceFor(id int) uintptr {
	switch id {
	case brandLabel:
		return s.brand
	case titleLabel:
		return s.large
	case guideConnect, guideCustomize, guideTest, guidePlay, feedbackHeading, layoutTitle, updateAppTitle, updateDeviceTitle:
		return s.heading
	case statusLabel, profileHeading, setHeading, viewHeading, testSetLabel, helpLabel, shortcutHint, setHint, layoutPath, layoutCount, feedbackHelp:
		return s.small
	case playerPicker, profileList, setList, saveButton, saveProfiles, saveAndPlay, doneButton, editorHome, layoutsButton, testButton, guideButton, bothButton, frontButton, rearButton, positionLabel, pickButton, rateEdit, delayEdit, softEdit, thresholdEdit, holdEdit, nameEdit, deadzoneEdit, sensitivityEdit, layoutNameLabel, gameSearchLabel:
		return s.medium
	}
	return s.normal
}
