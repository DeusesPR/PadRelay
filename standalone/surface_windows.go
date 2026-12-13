package standalone

import (
	"bytes"
	"image"
	"image/color"
	"image/draw"
	"image/png"
	"math"
	"runtime/cgo"
	"unsafe"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/assets"
)

// Apply per-monitor scaling only to the editor's locked UI thread. Do not
// change the process-wide DPI mode used by SDL or the in-game overlay.
func editorDPI() func() {
	set := user32.NewProc("SetThreadDpiAwarenessContext")
	if set.Find() == nil {
		old, _, _ := set.Call(^uintptr(3)) // PER_MONITOR_AWARE_V2
		if old != 0 {
			return func() { set.Call(old) }
		}
	}
	return func() {}
}

var (
	plus                = windows.NewLazySystemDLL("gdiplus.dll")
	plusStartup         = plus.NewProc("GdiplusStartup")
	plusShutdown        = plus.NewProc("GdiplusShutdown")
	plusGraphics        = plus.NewProc("GdipCreateFromHDC")
	plusSmoothing       = plus.NewProc("GdipSetSmoothingMode")
	plusDeleteGraphics  = plus.NewProc("GdipDeleteGraphics")
	plusPath            = plus.NewProc("GdipCreatePath")
	plusDeletePath      = plus.NewProc("GdipDeletePath")
	plusClosePath       = plus.NewProc("GdipClosePathFigure")
	plusArc             = plus.NewProc("GdipAddPathArcI")
	plusBrush           = plus.NewProc("GdipCreateSolidFill")
	plusDeleteBrush     = plus.NewProc("GdipDeleteBrush")
	plusFill            = plus.NewProc("GdipFillPath")
	plusPen             = plus.NewProc("GdipCreatePen1")
	plusDeletePen       = plus.NewProc("GdipDeletePen")
	plusStroke          = plus.NewProc("GdipDrawPath")
	plusLines           = plus.NewProc("GdipDrawLinesI")
	plusOval            = plus.NewProc("GdipFillEllipseI")
	editorWindowVisible = user32.NewProc("IsWindowVisible")
	editorGetExtent     = editorGDI.NewProc("GetTextExtentPoint32W")
	frameCallback       uintptr
	editCallback        uintptr
)

func init() {
	frameCallback = windows.NewCallback(frameSubclass)
	editCallback = windows.NewCallback(fieldSubclass)
}

type surface struct {
	brand                                                             uintptr
	token                                                             uintptr
	logo                                                              mapBitmap
	normal, small, medium, caption, heading, large, icons, smallIcons uintptr
	scale                                                             int32
	connected, listening                                              bool
	modal                                                             bool
}

func (s *editorStyle) startSurface() {
	inkStart()
	opts := struct {
		version           uint32
		callback          uintptr
		noThread, noCodec int32
	}{version: 1}
	var token uintptr
	if plusStartup.Find() == nil {
		plusStartup.Call(uintptr(unsafe.Pointer(&token)), uintptr(unsafe.Pointer(&opts)), 0)
	}
	s.token = token
	s.modal = s.control(mapView) == 0
	s.subclass(s.hwnd, frameCallback)
	if s.dark && editorDWMSetAttribute.Find() == nil {
		opt := uint32(2)
		editorDWMSetAttribute.Call(s.hwnd, 33, uintptr(unsafe.Pointer(&opt)), 4)
	}
	for _, id := range fieldIDs {
		if h := s.control(id); h != 0 {
			s.subclass(h, editCallback)
		}
	}
}
func (s *editorStyle) createFaces() {
	inkClearFormats()
	s.brand = s.typeface("Segoe UI", 22, 700)
	s.small = s.typeface("Segoe UI", 14, 400)
	s.normal = s.typeface("Segoe UI", 15, 400)
	s.medium = s.typeface("Segoe UI", 15, 600)
	s.heading = s.typeface("Segoe UI", 19, 600)
	s.large = s.typeface("Segoe UI", 24, 700)
	s.caption = s.typeface("Segoe UI", 13, 600)
	icons := "Segoe Fluent Icons"
	if windows.RtlGetVersion().BuildNumber < 22000 {
		icons = "Segoe MDL2 Assets"
	}
	s.icons = s.typeface(icons, 17, 400)
	s.smallIcons = s.typeface(icons, 13, 400)
	s.logo.close()
	s.logo = renderLogo(s.palette.frame, s.px(32))
}

// Composite before resampling so the editor and its notifications use the
// same smooth icon edges at every display scale.
func renderLogo(background editorColor, size int32) mapBitmap {
	logo, err := png.Decode(bytes.NewReader(assets.IconPNG))
	if err != nil {
		return mapBitmap{}
	}
	b := image.NewRGBA(logo.Bounds())
	bg := color.RGBA{uint8(background), uint8(background >> 8), uint8(background >> 16), 255}
	draw.Draw(b, b.Bounds(), image.NewUniform(bg), image.Point{}, draw.Src)
	draw.Draw(b, b.Bounds(), logo, image.Point{}, draw.Over)
	return rasterizeImage(0, size, size, b)
}

func (s *editorStyle) px(n int32) int32 { return (n*s.scale + 94) / 188 }
func (s *editorStyle) typeface(family string, px, weight int32) uintptr {
	f := editorFont{height: -s.px(px), weight: weight, quality: 4, charset: 1}
	if -f.height < 20 {
		f.quality = 6
	} // Natural ClearType at small sizes.
	copy(f.face[:], windows.StringToUTF16(family))
	handle, _, _ := editorCreateFont.Call(uintptr(unsafe.Pointer(&f)))
	if handle != 0 {
		s.fonts = append(s.fonts, handle)
	}
	return handle
}

func (s *editorStyle) stopSurface() {
	inkClearFormats()
	inkStop()
	s.logo.close()
	if s.token != 0 {
		plusShutdown.Call(s.token)
	}
}

func (s *editorStyle) windowAction(id int) uintptr {
	switch id {
	case windowClose:
		postMessage.Call(s.hwnd, wmClose, 0, 0)
	case windowMinimize:
		showWindow.Call(s.hwnd, 6)
	case windowExpand:
		s.expanded = !s.expanded
		s.fitToMonitor(0, 0)
	}
	return 1
}
func frameSubclass(hwnd, msg, w, l, id, ref uintptr) uintptr {
	s := cgo.Handle(ref).Value().(*editorStyle)
	switch msg {
	case 0x2e0: // WM_DPICHANGED
		s.fitToMonitor(int32(uint16(w)), l)
		return 0
	case 0xa3: // WM_NCLBUTTONDBLCLK on the draggable title
		if !s.modal && w == 2 {
			return s.windowAction(windowExpand)
		}
	case 0x84: // HTCAPTION on empty title-bar space.
		pt := linePoint{int32(int16(l)), int32(int16(l >> 16))}
		mapScreenToClient.Call(hwnd, uintptr(unsafe.Pointer(&pt)))
		if pt.y >= 0 && pt.y < s.px(66) && pt.x >= 0 {
			child, _, _ := user32.NewProc("ChildWindowFromPointEx").Call(hwnd, uintptr(uint32(pt.x))|uintptr(uint32(pt.y))<<32, 1)
			if child == hwnd || child == s.control(brandLabel) || child == s.control(statusLabel) {
				return 2
			}
		}
	case editorNCDestroy:
		editorRemoveSubclass.Call(hwnd, frameCallback, id)
	}
	r, _, _ := editorDefaultSubclass.Call(hwnd, msg, w, l)
	return r
}
func (s *editorStyle) setStatus(connected, picking bool) {
	if s.connected == connected && s.listening == picking {
		return
	}
	s.connected, s.listening = connected, picking
	for _, id := range []int{statusLabel, pickButton} {
		if child := s.control(id); child != 0 {
			editorInvalidateRect.Call(child, 0, 0)
		}
	}
}

func (c editorColor) argb() uintptr {
	return uintptr(0xff000000 | ((c & 255) << 16) | (c & 0xff00) | ((c >> 16) & 255))
}
func fl(n float32) uintptr { return uintptr(math.Float32bits(n)) }
func (s *editorStyle) graphics(dc uintptr) uintptr {
	if s.token == 0 {
		return 0
	}
	var g uintptr
	plusGraphics.Call(dc, uintptr(unsafe.Pointer(&g)))
	if g != 0 {
		plusSmoothing.Call(g, 4)
	}
	return g
}
func (r editorRect) inset(n int32) editorRect {
	return editorRect{r.left + n, r.top + n, r.right - n, r.bottom - n}
}
func (s *editorStyle) rounded(dc uintptr, r editorRect, bg, border editorColor, radius int32) {
	if s.inkBox(dc, r, bg, border, radius) {
		return
	}
	g := s.graphics(dc)
	if g == 0 {
		oldPen, _, _ := editorSelectObject.Call(dc, s.pen(border))
		oldBrush, _, _ := editorSelectObject.Call(dc, s.brush(bg))
		editorRoundRect.Call(dc, uintptr(r.left), uintptr(r.top), uintptr(r.right), uintptr(r.bottom), uintptr(radius*2), uintptr(radius*2))
		editorSelectObject.Call(dc, oldBrush)
		editorSelectObject.Call(dc, oldPen)
		return
	}
	defer plusDeleteGraphics.Call(g)
	d := min(2*radius, r.right-r.left-1, r.bottom-r.top-1)
	if d <= 0 {
		return
	}
	var path, brush, pen uintptr
	plusPath.Call(0, uintptr(unsafe.Pointer(&path)))
	defer plusDeletePath.Call(path)
	for n, pt := range [4]linePoint{{r.left, r.top}, {r.right - d - 1, r.top}, {r.right - d - 1, r.bottom - d - 1}, {r.left, r.bottom - d - 1}} {
		plusArc.Call(path, uintptr(pt.x), uintptr(pt.y), uintptr(d), uintptr(d), fl(float32(n*90+180)), fl(90))
	}
	plusClosePath.Call(path)
	plusBrush.Call(bg.argb(), uintptr(unsafe.Pointer(&brush)))
	plusFill.Call(g, brush, path)
	plusDeleteBrush.Call(brush)
	if border != bg {
		plusPen.Call(border.argb(), fl(1), 2, uintptr(unsafe.Pointer(&pen)))
		plusStroke.Call(g, pen, path)
		plusDeletePen.Call(pen)
	}
}
func drawDisc(g uintptr, x, y, r int32, c editorColor) {
	if g == 0 {
		return
	}
	var brush uintptr
	plusBrush.Call(c.argb(), uintptr(unsafe.Pointer(&brush)))
	plusOval.Call(g, brush, uintptr(x-r), uintptr(y-r), uintptr(r*2), uintptr(r*2))
	plusDeleteBrush.Call(brush)
}
func drawWire(g uintptr, points []linePoint, c editorColor, weight float32) {
	if g == 0 || len(points) < 2 {
		return
	}
	var pen uintptr
	plusPen.Call(c.argb(), fl(weight), 2, uintptr(unsafe.Pointer(&pen)))
	plusLines.Call(g, pen, uintptr(unsafe.Pointer(&points[0])), uintptr(len(points)))
	plusDeletePen.Call(pen)
}
func (s *editorStyle) round(dc uintptr, r editorRect, bg, border editorColor) {
	s.rounded(dc, r, bg, border, s.px(9))
}

const textFlags = 4 | 0x20 | 0x800 | 0x8000

func textAt(dc, face uintptr, r editorRect, c editorColor, str string, align uintptr) {
	if str == "" {
		return
	}
	text, err := windows.UTF16FromString(str)
	if err != nil {
		return
	}
	if inkText(dc, face, r, text[:len(text)-1], c, textFlags|align) >= 0 {
		return
	}
	old, _, _ := editorSelectObject.Call(dc, face)
	editorSetBkMode.Call(dc, 1)
	editorSetTextColor.Call(dc, uintptr(c))
	editorDrawText.Call(dc, uintptr(unsafe.Pointer(&text[0])), uintptr(len(text)-1), uintptr(unsafe.Pointer(&r)), textFlags|align)
	editorSelectObject.Call(dc, old)
}
func textWidth(dc, face uintptr, str string) int32 {
	text, err := windows.UTF16FromString(str)
	if err != nil {
		return 0
	}
	if width := inkText(dc, face, editorRect{}, text[:len(text)-1], 0, 0x400); width >= 0 {
		return width
	}
	old, _, _ := editorSelectObject.Call(dc, face)
	var size linePoint
	editorGetExtent.Call(dc, uintptr(unsafe.Pointer(&text[0])), uintptr(len(text)-1), uintptr(unsafe.Pointer(&size)))
	editorSelectObject.Call(dc, old)
	return size.x
}
func windowText(h uintptr) string {
	var buf [512]uint16
	n, _, _ := editorGetWindowText.Call(h, uintptr(unsafe.Pointer(&buf[0])), uintptr(len(buf)))
	return windows.UTF16ToString(buf[:min(n, uintptr(len(buf)))])
}

var fieldIDs = []int{layoutSearch, layoutName, rateEdit, delayEdit, softEdit, thresholdEdit, holdEdit, nameEdit, sensitivityEdit, deadzoneEdit}

func (s *editorStyle) fieldRect(hwnd uintptr) editorRect {
	var r editorRect
	editorGetWindowRect.Call(hwnd, uintptr(unsafe.Pointer(&r)))
	editorMapWindowPoints.Call(0, s.hwnd, uintptr(unsafe.Pointer(&r)), 2)
	return r.inset(-s.px(6))
}
func (s *editorStyle) paintFields(dc uintptr) {
	focus, _, _ := editorGetFocus.Call()
	for _, id := range fieldIDs {
		h := s.control(id)
		if h == 0 {
			continue
		}
		if ok, _, _ := editorWindowVisible.Call(h); ok == 0 {
			continue
		}
		border := s.palette.line
		if focus == h {
			border = s.palette.accent
		}
		s.round(dc, s.fieldRect(h), s.palette.field, border)
	}
}
func fieldSubclass(hwnd, msg, w, l, id, ref uintptr) uintptr {
	s := cgo.Handle(ref).Value().(*editorStyle)
	switch msg {
	case 7, 8, 0x18: // Focus and visibility
		r := s.fieldRect(hwnd).inset(-1)
		editorInvalidateRect.Call(s.hwnd, uintptr(unsafe.Pointer(&r)), 1)
	case editorNCDestroy:
		editorRemoveSubclass.Call(hwnd, editCallback, id)
	}
	result, _, _ := editorDefaultSubclass.Call(hwnd, msg, w, l)
	return result
}
