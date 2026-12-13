package standalone

import (
	"runtime/cgo"
	"strings"
	"unsafe"

	"golang.org/x/sys/windows"
)

type editorColor uint32

func editorRGB(r, g, b uint32) editorColor {
	return editorColor(r | g<<8 | b<<16)
}

type editorPalette struct {
	base, frame, sidebar, line                 editorColor
	field, hover, pressed                      editorColor
	text, secondary, disabled                  editorColor
	accent, accentHover, accentPress, onAccent editorColor
	tab, tabHover, tabPress, live              editorColor
}

func editorColors() (editorPalette, bool) {
	palette := editorPalette{
		base: editorRGB(16, 17, 21), frame: editorRGB(22, 23, 28), sidebar: editorRGB(25, 26, 32), line: editorRGB(55, 58, 69),
		field: editorRGB(35, 37, 45), hover: editorRGB(51, 55, 68), pressed: editorRGB(44, 47, 58),
		text: editorRGB(246, 247, 251), secondary: editorRGB(179, 184, 200), disabled: editorRGB(137, 142, 160),
		accent: editorRGB(255, 113, 97), accentHover: editorRGB(255, 143, 127), accentPress: editorRGB(241, 90, 78), onAccent: editorRGB(36, 11, 8),
		tab: editorRGB(68, 40, 42), tabHover: editorRGB(84, 44, 44), tabPress: editorRGB(94, 51, 52), live: editorRGB(104, 231, 188),
	}
	// Preserve desktop high-contrast colors when the user has enabled them.
	highContrast := struct {
		size, flags uint32
		scheme      uintptr
	}{}
	highContrast.size = uint32(unsafe.Sizeof(highContrast))
	ok, _, _ := editorSystemParameters.Call(0x0042, uintptr(highContrast.size), uintptr(unsafe.Pointer(&highContrast)), 0)
	if ok != 0 && highContrast.flags&1 != 0 {
		get := func(index uintptr) editorColor {
			color, _, _ := editorGetSysColor.Call(index)
			return editorColor(color)
		}
		window, windowText := get(5), get(8)
		button, border, gray := get(15), get(6), get(17)
		highlight, highlightText := get(13), get(14)
		return editorPalette{
			base: window, frame: window, sidebar: window, line: border,
			field: button, hover: button, pressed: button,
			text: windowText, secondary: windowText, disabled: gray,
			accent: highlight, accentHover: highlight, accentPress: highlight, onAccent: highlightText,
			tab: highlight, tabHover: highlight, tabPress: highlight, live: windowText,
		}, false
	}
	return palette, true
}

const (
	editorEraseBackground = 0x0014
	editorPaintMessage    = 0x000f
	editorPrintClient     = 0x0318
	editorDrawItem        = 0x002b
	editorColorEdit       = 0x0133
	editorColorList       = 0x0134
	editorColorButton     = 0x0135
	editorColorDialog     = 0x0136
	editorColorStatic     = 0x0138
	editorMouseMove       = 0x0200
	editorMouseLeave      = 0x02a3
	editorNCDestroy       = 0x0082

	editorGetFont = 0x0031
	editorSetFont = 0x0030
)

var (
	editorGDI      = windows.NewLazySystemDLL("gdi32.dll")
	editorDWM      = windows.NewLazySystemDLL("dwmapi.dll")
	editorTheme    = windows.NewLazySystemDLL("uxtheme.dll")
	editorControls = windows.NewLazySystemDLL("comctl32.dll")
	editorNT       = windows.NewLazySystemDLL("ntdll.dll")

	editorGetClientRect    = user32.NewProc("GetClientRect")
	editorGetWindowRect    = user32.NewProc("GetWindowRect")
	editorMapWindowPoints  = user32.NewProc("MapWindowPoints")
	editorGetControlID     = user32.NewProc("GetDlgCtrlID")
	editorGetWindowText    = user32.NewProc("GetWindowTextW")
	editorBeginPaint       = user32.NewProc("BeginPaint")
	editorEndPaint         = user32.NewProc("EndPaint")
	editorGetFocus         = user32.NewProc("GetFocus")
	editorIsWindowEnabled  = user32.NewProc("IsWindowEnabled")
	editorSendMessage      = user32.NewProc("SendMessageW")
	editorGetComboInfo     = user32.NewProc("GetComboBoxInfo")
	editorDrawText         = user32.NewProc("DrawTextW")
	editorFillRect         = user32.NewProc("FillRect")
	editorInvalidateRect   = user32.NewProc("InvalidateRect")
	editorTrackMouseEvent  = user32.NewProc("TrackMouseEvent")
	editorSystemParameters = user32.NewProc("SystemParametersInfoW")
	editorGetSysColor      = user32.NewProc("GetSysColor")
	editorCreateBrush      = editorGDI.NewProc("CreateSolidBrush")
	editorCreatePen        = editorGDI.NewProc("CreatePen")
	editorSelectObject     = editorGDI.NewProc("SelectObject")
	editorDeleteObject     = editorGDI.NewProc("DeleteObject")
	editorSetBkMode        = editorGDI.NewProc("SetBkMode")
	editorSetBkColor       = editorGDI.NewProc("SetBkColor")
	editorSetTextColor     = editorGDI.NewProc("SetTextColor")
	editorRoundRect        = editorGDI.NewProc("RoundRect")
	editorPolyline         = editorGDI.NewProc("Polyline")
	editorCreateFont       = editorGDI.NewProc("CreateFontIndirectW")
	editorDWMSetAttribute  = editorDWM.NewProc("DwmSetWindowAttribute")
	editorSetWindowTheme   = editorTheme.NewProc("SetWindowTheme")
	editorSetSubclass      = editorControls.NewProc("SetWindowSubclass")
	editorRemoveSubclass   = editorControls.NewProc("RemoveWindowSubclass")
	editorDefaultSubclass  = editorControls.NewProc("DefSubclassProc")
	editorDefWindowProc    = user32.NewProc("DefWindowProcW")
	editorCopyMemory       = editorNT.NewProc("RtlMoveMemory")
	editorButtonCallback   uintptr
	editorComboCallback    uintptr
	editorLabelCallback    uintptr
)

func init() {
	editorButtonCallback = windows.NewCallback(editorButtonSubclass)
	editorComboCallback = windows.NewCallback(editorComboSubclass)
	editorLabelCallback = windows.NewCallback(editorLabelSubclass)
}

type editorRect struct {
	left, top, right, bottom int32
}

type editorPaint struct {
	dc           uintptr
	erase        int32
	rect         editorRect
	restore, inc int32
	reserved     [32]byte
}

type editorComboInfo struct {
	size               uint32
	item, button       editorRect
	buttonState        uint32
	window, edit, list uintptr
}

type editorSubclass struct {
	hwnd, callback uintptr
}

type editorItem struct {
	controlType, controlID, itemID, action, state uint32
	hwnd, dc                                      uintptr
	rect                                          editorRect
	itemData                                      uintptr
}

type editorFont struct {
	height, width, escapement, orientation, weight int32
	italic, underline, strikeOut, charset          uint8
	outPrecision, clipPrecision, quality, pitch    uint8
	face                                           [32]uint16
}

type editorStyle struct {
	surface
	display
	test                           *testView
	selectedTab, selectedGroup     int
	selectedAction, selectedMode   int
	editingShortcut, playAvailable bool
	hwnd                           uintptr
	palette                        editorPalette
	dark                           bool
	view                           int
	handle                         cgo.Handle
	subclasses                     []editorSubclass
	hover                          uintptr
	brushes                        map[editorColor]uintptr
	pens                           map[editorColor]uintptr
	fonts                          []uintptr
	headerBottom                   int32
	footerTop                      int32
	sidebarLeft                    int32
	comboTextInset                 int32
	comboArrow                     int32
}

func newEditorStyle(hwnd uintptr, layout dialogLayout) *editorStyle {
	palette, dark := editorColors()
	s := &editorStyle{
		hwnd: hwnd, palette: palette, dark: dark,
		brushes: make(map[editorColor]uintptr), pens: make(map[editorColor]uintptr),
	}
	s.handle = cgo.NewHandle(s)
	s.layout = layout
	if dark && editorDWMSetAttribute.Find() == nil {
		var enabled uint32 = 1
		result, _, _ := editorDWMSetAttribute.Call(hwnd, 20, uintptr(unsafe.Pointer(&enabled)), unsafe.Sizeof(enabled))
		if int32(result) < 0 {
			editorDWMSetAttribute.Call(hwnd, 19, uintptr(unsafe.Pointer(&enabled)), unsafe.Sizeof(enabled))
		}
	}
	s.startSurface()
	for _, c := range s.layout.controls {
		switch c.class {
		case 0x80:
			s.subclass(s.control(int(c.id)), editorButtonCallback)
		case 0x82:
			if c.style&0x100 == 0 { // Leave the interactive map and sliders to their own painters.
				s.subclass(s.control(int(c.id)), editorLabelCallback)
			}
		case 0x85:
			s.styleCombo(int(c.id))
		}
	}
	s.fitToMonitor(0, 0)
	return s
}

// styleCombo is called after initialization because the dialog manager measures
// owner-drawn controls before the dialog has its state.
func (s *editorStyle) styleCombo(id int) {
	combo := s.control(id)
	if combo == 0 {
		return
	}
	if s.dark {
		var info editorComboInfo
		info.size = uint32(unsafe.Sizeof(info))
		if ok, _, _ := editorGetComboInfo.Call(combo, uintptr(unsafe.Pointer(&info))); ok != 0 {
			s.theme(info.list, "DarkMode_Explorer")
		}
	}
	s.subclass(combo, editorComboCallback)
}

func (s *editorStyle) sizeCombo(id int) {
	size := s.vertical(17)
	if id == profileList || id == setList || id == testSetList {
		size = s.vertical(19)
	}
	const setItemHeight = 0x0153
	sendDialogMessage.Call(s.hwnd, uintptr(id), setItemHeight, 0, uintptr(s.vertical(21)))
	sendDialogMessage.Call(s.hwnd, uintptr(id), setItemHeight, ^uintptr(0), uintptr(size))
	if id == profileList || id == setList || id == testSetList || id == outputList || id == alsoList {
		sendDialogMessage.Call(s.hwnd, uintptr(id), 0x160, uintptr(s.px(290)), 0)
	}
}

// Native combos include borders that vary with Windows' DPI and theme.
// Center their actual collapsed rectangles on the adjacent buttons.
func (s *editorStyle) alignToolbar() {
	row := s.fieldRect(s.control(addGameButton))
	for _, pair := range [][2]int{{profileList, addGameButton}, {setList, newSet}} {
		h := s.control(pair[0])
		r := s.fieldRect(h).inset(s.px(6))
		height := r.bottom - r.top
		y := (row.top + row.bottom - height) / 2
		setWindowPos.Call(h, 0, uintptr(r.left), uintptr(y), 0, 0, 0x15)
		action := s.control(pair[1])
		b := s.fieldRect(action).inset(s.px(6))
		setWindowPos.Call(action, 0, uintptr(r.right), uintptr(y), uintptr(b.right-r.right), uintptr(height), 0x14)
	}
	for _, id := range []int{bothButton, frontButton, rearButton, gyroButton, testSetList} {
		h := s.control(id)
		r := s.fieldRect(h).inset(s.px(6))
		y := (row.top + row.bottom - (r.bottom - r.top)) / 2
		setWindowPos.Call(h, 0, uintptr(r.left), uintptr(y), 0, 0, 0x15)
	}
}

func (s *editorStyle) subclass(hwnd, callback uintptr) {
	if hwnd != 0 {
		if ok, _, _ := editorSetSubclass.Call(hwnd, callback, 1, uintptr(s.handle)); ok != 0 {
			s.subclasses = append(s.subclasses, editorSubclass{hwnd, callback})
		}
	}
}

func (s *editorStyle) styleCheckboxes() {
	if s.dark {
		for _, id := range []int{invertXCheck, invertYCheck} {
			s.theme(s.control(id), "DarkMode_Explorer")
		}
	}
}

func (s *editorStyle) theme(hwnd uintptr, name string) {
	if hwnd == 0 || editorSetWindowTheme.Find() != nil {
		return
	}
	value, _ := windows.UTF16PtrFromString(name)
	editorSetWindowTheme.Call(hwnd, uintptr(unsafe.Pointer(value)), 0)
}

func (s *editorStyle) control(id int) uintptr {
	control, _, _ := getDialogItem.Call(s.hwnd, uintptr(id))
	return control
}

func (s *editorStyle) close() {
	s.stopSurface()
	for _, c := range s.subclasses {
		editorRemoveSubclass.Call(c.hwnd, c.callback, 1)
	}
	s.handle.Delete()
	s.releaseDrawingObjects()
}

func (s *editorStyle) releaseDrawingObjects() {
	for _, font := range s.fonts {
		editorDeleteObject.Call(font)
	}
	for _, brush := range s.brushes {
		editorDeleteObject.Call(brush)
	}
	for _, pen := range s.pens {
		editorDeleteObject.Call(pen)
	}
}

func (s *editorStyle) brush(color editorColor) uintptr {
	if brush, ok := s.brushes[color]; ok {
		return brush
	}
	brush, _, _ := editorCreateBrush.Call(uintptr(color))
	s.brushes[color] = brush
	return brush
}

func (s *editorStyle) pen(color editorColor) uintptr {
	if pen, ok := s.pens[color]; ok {
		return pen
	}
	pen, _, _ := editorCreatePen.Call(0, 1, uintptr(color))
	s.pens[color] = pen
	return pen
}

func (s *editorStyle) message(msg, wParam, lParam uintptr) (uintptr, bool) {
	p := s.palette
	switch msg {
	case editorEraseBackground:
		s.paintBackground(wParam)
		return 1, true
	case editorColorDialog:
		return s.brush(p.base), true
	case editorColorEdit, editorColorList:
		if msg == editorColorList && s.modal {
			return s.brush(s.controlBackground(lParam)), true
		}
		editorSetBkMode.Call(wParam, 2)
		editorSetBkColor.Call(wParam, uintptr(p.field))
		editorSetTextColor.Call(wParam, uintptr(p.text))
		return s.brush(p.field), true
	case editorColorStatic, editorColorButton:
		id, _, _ := editorGetControlID.Call(lParam)
		text := s.labelColor(int(id))
		background := s.controlBackground(lParam)
		editorSetBkMode.Call(wParam, 1)
		editorSetBkColor.Call(wParam, uintptr(background))
		editorSetTextColor.Call(wParam, uintptr(text))
		return s.brush(background), true
	case editorDrawItem:
		// Windows passes a pointer valid only for this message. Copy the native
		// structure without keeping the address in Go.
		var item editorItem
		editorCopyMemory.Call(uintptr(unsafe.Pointer(&item)), lParam, unsafe.Sizeof(item))
		switch item.controlType {
		case 3: // ODT_COMBOBOX
			s.paintCombo(&item)
			return 1, true
		case 4: // ODT_BUTTON
			s.paintButton(&item)
			return 1, true
		}
	}
	return 0, false
}

func (s *editorStyle) labelColor(id int) editorColor {
	p := s.palette
	text := p.text
	switch id {
	case statusLabel:
		if s.connected && !s.modal {
			text = p.live
		} else {
			text = p.secondary
		}
		if s.listening || s.connected && !s.modal && liveOutput.Load() == outputUnavailable {
			text = p.accent
		}
	case positionLabel:
		text = p.live
	case setHint, layoutPath, layoutCount, layoutSaveHelp, helpLabel, feedbackHelp, profileHeading, setHeading, viewHeading, testSetLabel, updateAppHint, updateDeviceHint:
		text = p.secondary
	}
	return text
}

// Keep real STATIC controls and their accessible names. Use the same font
// layout as the menus, buttons and readouts for the visible caption.
func editorLabelSubclass(hwnd, msg, w, l, id, data uintptr) uintptr {
	s := cgo.Handle(data).Value().(*editorStyle)
	switch msg {
	case wmSetText:
		// STATIC draws its unstyled text synchronously on WM_SETTEXT. Store
		// the real caption for accessibility, then let our painter draw it.
		result, _, _ := editorDefWindowProc.Call(hwnd, msg, w, l)
		editorInvalidateRect.Call(hwnd, 0, 0)
		return result
	case editorPaintMessage, editorPrintClient:
		dc := w
		var paint editorPaint
		if msg == editorPaintMessage && dc == 0 {
			dc, _, _ = editorBeginPaint.Call(hwnd, uintptr(unsafe.Pointer(&paint)))
			defer editorEndPaint.Call(hwnd, uintptr(unsafe.Pointer(&paint)))
		}
		if dc != 0 {
			s.paintLabel(hwnd, dc)
		}
		return 0
	case editorNCDestroy:
		editorRemoveSubclass.Call(hwnd, editorLabelCallback, id)
	}
	result, _, _ := editorDefaultSubclass.Call(hwnd, msg, w, l)
	return result
}

func (s *editorStyle) paintLabel(hwnd, dc uintptr) {
	var r editorRect
	editorGetClientRect.Call(hwnd, uintptr(unsafe.Pointer(&r)))
	control, _, _ := editorGetControlID.Call(hwnd)
	if control == testPanel && s.test != nil {
		s.paintTestPanel(hwnd, dc, r)
		return
	}
	s.fill(dc, s.controlBackground(hwnd), r)
	label := windowText(hwnd)
	if label == "" {
		return
	}
	style, _, _ := getWindowLong.Call(hwnd, ^uintptr(15))
	if style&0x80 == 0 {
		label = strings.Replace(label, "&", "", 1)
	}
	flags := uintptr(0x810) | (style & 3)
	if style&0x200 != 0 {
		flags = textFlags | (style & 3)
	} else if style&0xc000 != 0 {
		flags = textFlags&^4 | (style & 3)
	}
	text := windows.StringToUTF16(label)
	s.drawControlText(&editorItem{controlID: uint32(control), hwnd: hwnd, dc: dc, rect: r}, text[:len(text)-1], s.labelColor(int(control)), flags)
}

func (s *editorStyle) fill(dc uintptr, color editorColor, rect editorRect) {
	editorFillRect.Call(dc, uintptr(unsafe.Pointer(&rect)), s.brush(color))
}

func (s *editorStyle) paintCombo(item *editorItem) {
	const selected, disabled, comboField = 1, 4, 0x1000
	p := s.palette
	bg, fg := p.field, p.text
	if item.state&disabled != 0 {
		fg = p.disabled
	} else if item.state&(selected|comboField) == selected {
		bg, fg = p.accent, p.onAccent
	}
	s.fill(item.dc, bg, item.rect)
	s.drawComboText(item, fg)
}

func (s *editorStyle) drawComboText(item *editorItem, fg editorColor) {
	if item.itemID == ^uint32(0) {
		return
	}
	const getLength, getText = 0x0149, 0x0148
	n, _, _ := sendDialogMessage.Call(s.hwnd, uintptr(item.controlID), getLength, uintptr(item.itemID), 0)
	if n == ^uintptr(0) {
		return
	}
	var small [128]uint16
	label := small[:]
	if n >= uintptr(len(label)) {
		label = make([]uint16, n+1)
	}
	n, _, _ = sendDialogMessage.Call(s.hwnd, uintptr(item.controlID), getText, uintptr(item.itemID), uintptr(unsafe.Pointer(&label[0])))
	if n >= uintptr(len(label)) {
		return
	}
	row := *item
	row.rect.left += s.comboTextInset
	row.rect.right -= s.comboTextInset
	s.drawControlText(&row, label[:n], fg, 4|0x20|0x800|0x8000)
}

func (s *editorStyle) paintComboField(hwnd, dc uintptr) {
	var rect editorRect
	editorGetClientRect.Call(hwnd, uintptr(unsafe.Pointer(&rect)))
	p := s.palette
	bg, fg, border, glyph := p.field, p.text, p.line, p.secondary
	id, _, _ := editorGetControlID.Call(hwnd)
	enabled, _, _ := editorIsWindowEnabled.Call(hwnd)
	focus, _, _ := editorGetFocus.Call()
	dropped, _, _ := editorSendMessage.Call(hwnd, 0x157, 0, 0)
	switch {
	case enabled == 0:
		fg, glyph = p.disabled, p.disabled
	case dropped != 0 || focus == hwnd && s.keyboardFocus():
		border, glyph = p.accent, p.accent
	case s.hover == hwnd:
		bg, border, glyph = p.hover, p.hover, p.text
	}
	s.fill(dc, s.controlBackground(hwnd), rect)
	rail := rect
	if id == setList || id == profileList && (s.test == nil || !s.test.testing) {
		rail.right += s.px(14)
	}
	s.round(dc, rail, bg, border)
	arrow := rect
	arrow.left = rect.right - s.comboArrow
	code := "\ue70d"
	if dropped != 0 {
		code = "\ue70e"
	}
	textAt(dc, s.smallIcons, arrow, glyph, code, 1)
	selected, _, _ := editorSendMessage.Call(hwnd, cbGetCurSel, 0, 0)
	rect.right = arrow.left
	if id == holdList && uint32(selected) == ^uint32(0) {
		rect.left += s.comboTextInset
		textAt(dc, s.normal, rect, p.secondary, "Choose a button", 0)
		return
	}
	item := editorItem{hwnd: hwnd, dc: dc, controlID: uint32(id), itemID: uint32(selected), rect: rect}
	s.drawComboText(&item, fg)
}

func (s *editorStyle) drawControlText(item *editorItem, label []uint16, color editorColor, flags uintptr) {
	if len(label) == 0 {
		return
	}
	font, _, _ := sendDialogMessage.Call(s.hwnd, uintptr(item.controlID), editorGetFont, 0, 0)
	if inkText(item.dc, font, item.rect, label, color, flags) >= 0 {
		return
	}
	if font != 0 {
		old, _, _ := editorSelectObject.Call(item.dc, font)
		defer editorSelectObject.Call(item.dc, old)
	}
	editorSetBkMode.Call(item.dc, 1)
	editorSetTextColor.Call(item.dc, uintptr(color))
	rect := item.rect
	editorDrawText.Call(item.dc, uintptr(unsafe.Pointer(&label[0])), uintptr(len(label)), uintptr(unsafe.Pointer(&rect)), flags)
}

func editorButtonSubclass(hwnd, msg, wParam, lParam, id, data uintptr) uintptr {
	s := cgo.Handle(data).Value().(*editorStyle)
	s.trackHover(hwnd, msg)
	if msg == mapWMSetCursor {
		hand, _, _ := mapLoadCursor.Call(0, mapIDCHand)
		mapSetCursor.Call(hand)
		return 1
	}
	if msg == editorNCDestroy {
		editorRemoveSubclass.Call(hwnd, editorButtonCallback, id)
	}
	result, _, _ := editorDefaultSubclass.Call(hwnd, msg, wParam, lParam)
	return result
}

func editorComboSubclass(hwnd, msg, wParam, lParam, id, data uintptr) uintptr {
	s := cgo.Handle(data).Value().(*editorStyle)
	s.trackHover(hwnd, msg)
	switch msg {
	case editorPaintMessage:
		var paint editorPaint
		dc, _, _ := editorBeginPaint.Call(hwnd, uintptr(unsafe.Pointer(&paint)))
		if dc != 0 {
			s.paintComboField(hwnd, dc)
			editorEndPaint.Call(hwnd, uintptr(unsafe.Pointer(&paint)))
		}
		return 0
	case editorPrintClient:
		s.paintComboField(hwnd, wParam)
		return 0
	case editorEraseBackground:
		return 1
	case editorNCDestroy:
		editorRemoveSubclass.Call(hwnd, editorComboCallback, id)
	}
	result, _, _ := editorDefaultSubclass.Call(hwnd, msg, wParam, lParam)
	switch msg {
	case 0x0007, 0x0008, 0x000a, // Focus and enabled state
		0x0100, 0x0102, 0x0201, 0x0202, 0x020a, // Keyboard, click and scroll selection
		0x001f, 0x0215, // Cancel mode and capture change
		cbSetCurSel, cbResetContent, 0x014f: // CB_SHOWDROPDOWN
		editorInvalidateRect.Call(hwnd, 0, 0)
	}
	return result
}

func (s *editorStyle) trackHover(hwnd, msg uintptr) {
	switch msg {
	case editorMouseMove:
		if s.hover != hwnd {
			prior := s.hover
			s.hover = hwnd
			if prior != 0 {
				editorInvalidateRect.Call(prior, 0, 0)
			}
			event := struct {
				size, flags uint32
				hwnd        uintptr
				hoverTime   uint32
			}{flags: 2, hwnd: hwnd}
			event.size = uint32(unsafe.Sizeof(event))
			editorTrackMouseEvent.Call(uintptr(unsafe.Pointer(&event)))
			editorInvalidateRect.Call(hwnd, 0, 0)
		}
	case editorMouseLeave:
		if s.hover == hwnd {
			s.hover = 0
			editorInvalidateRect.Call(hwnd, 0, 0)
		}
	case editorNCDestroy:
		if s.hover == hwnd {
			s.hover = 0
		}
	}
}
