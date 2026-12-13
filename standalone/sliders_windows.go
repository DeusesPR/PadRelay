package standalone

import (
	"math"
	"runtime/cgo"
	"strconv"
	"unsafe"

	"golang.org/x/sys/windows"
)

var sliderCallback uintptr
var sliderCapture = user32.NewProc("SetCapture")
var sliderRelease = user32.NewProc("ReleaseCapture")

func init() { sliderCallback = windows.NewCallback(sliderProc) }

type sliderSpec struct {
	id, field, maximum, minimum, step int
}

var sliders = []sliderSpec{
	{speedSlider, rateEdit, maxRate, minRate, 1},
	{delaySlider, delayEdit, maxDelay, minDelay, 25},
	{holdSlider, holdEdit, maxDelay, 0, 25},
	{triggerTravel, softEdit, 100, 1, 1},
}

func (e *editor) installSliders() {
	handle, _, _ := getWindowLong.Call(e.hwnd.Load(), dialogUserData)
	for i, sl := range sliders {
		h := e.style.control(sl.id)
		editorSetSubclass.Call(h, sliderCallback, uintptr(i+1), handle)
	}
}
func (e *editor) redrawSlider(field int) {
	if e.style == nil {
		return
	}
	for _, sl := range sliders {
		if field == sl.field || field == thresholdEdit && sl.id == triggerTravel {
			if h := e.style.control(sl.id); h != 0 {
				editorInvalidateRect.Call(h, 0, 0)
			}
		}
	}
}
func (e *editor) fieldValue(id int) int {
	n, _ := strconv.Atoi(windowText(e.style.control(id)))
	return n
}
func (sl sliderSpec) position(v int, lo, hi int32) int32 {
	return lo + int32((max(0, min(v, sl.maximum)-sl.minimum)*int(hi-lo)+(sl.maximum-sl.minimum)/2)/(sl.maximum-sl.minimum))
}
func (sl sliderSpec) value(x, lo, hi int32) int {
	portion := float64(x-lo) / float64(max(1, hi-lo))
	return min(sl.maximum, max(sl.minimum, sl.minimum+sl.step*int(math.Round(portion*float64(sl.maximum-sl.minimum)/float64(sl.step)))))
}
func (e *editor) slide(sl sliderSpec, value int) {
	id := sl.field
	if sl.id == triggerTravel {
		if e.fullThumb {
			id = thresholdEdit
			value = max(value, e.fieldValue(softEdit)+1)
		} else {
			value = min(value, e.fieldValue(thresholdEdit)-1)
		}
	}
	value = min(sl.maximum, max(value, sl.minimum))
	if value != e.fieldValue(id) {
		e.text(id, strconv.Itoa(value))
	}
}
func sliderProc(h, msg, w, l, id, ref uintptr) uintptr {
	e := cgo.Handle(ref).Value().(*editor)
	s := e.style
	sl := sliders[id-1]
	var rect editorRect
	editorGetClientRect.Call(h, uintptr(unsafe.Pointer(&rect)))
	lo, hi := s.px(9), rect.right-s.px(9)
	switch msg {
	case editorEraseBackground:
		return 1
	case editorPaintMessage, editorPrintClient:
		dc := w
		if msg == editorPaintMessage {
			var paint editorPaint
			dc, _, _ = editorBeginPaint.Call(h, uintptr(unsafe.Pointer(&paint)))
			defer editorEndPaint.Call(h, uintptr(unsafe.Pointer(&paint)))
		}
		if dc == 0 {
			return 0
		}
		// Buffer the thumb and the moving hardware readout together.
		frame := newMapBitmap(dc, rect.right, rect.bottom)
		if frame.dc == 0 {
			return 0
		}
		defer frame.close()
		sl.paint(e, frame.dc, rect, lo, hi)
		mapBitBlt.Call(dc, 0, 0, uintptr(rect.right), uintptr(rect.bottom), frame.dc, 0, 0, mapSRCCopy)
		return 0
	case 0x87:
		return 1 // DLGC_WANTARROWS
	case 7, 8:
		editorInvalidateRect.Call(h, 0, 0)
	case 0x100:
		if sl.id == triggerTravel && (w == 38 || w == 40) {
			e.fullThumb = w == 38
			editorInvalidateRect.Call(h, 0, 0)
			return 0
		}
		if w == 37 || w == 39 || w == 38 || w == 40 {
			target := sl.field
			if sl.id == triggerTravel && e.fullThumb {
				target = thresholdEdit
			}
			delta := sl.step
			if w == 37 || w == 40 {
				delta = -delta
			}
			e.slide(sl, e.fieldValue(target)+delta)
			return 0
		}
	case mapWMSetCursor:
		cursor, _, _ := mapLoadCursor.Call(0, mapIDCHand)
		mapSetCursor.Call(cursor)
		return 1
	case 0x201:
		user32.NewProc("SetFocus").Call(h)
		sliderCapture.Call(h)
		if sl.id == triggerTravel {
			mid := (sl.position(e.fieldValue(softEdit), lo, hi) + sl.position(e.fieldValue(thresholdEdit), lo, hi)) / 2
			e.fullThumb = int32(int16(l)) >= mid
		}
		fallthrough
	case editorMouseMove:
		if cap, _, _ := user32.NewProc("GetCapture").Call(); cap == h {
			e.slide(sl, sl.value(int32(int16(l)), lo, hi))
		}
		return 0
	case 0x202:
		sliderRelease.Call()
		return 0
	case editorNCDestroy:
		editorRemoveSubclass.Call(h, sliderCallback, id)
	}
	result, _, _ := editorDefaultSubclass.Call(h, msg, w, l)
	return result
}
func (sl sliderSpec) paint(e *editor, dc uintptr, r editorRect, lo, hi int32) {
	s := e.style
	p := s.palette
	s.fill(dc, p.sidebar, r)
	mid := r.bottom / 2
	h := max(2, s.px(2))
	first := sl.position(e.fieldValue(sl.field), lo, hi)
	second := hi
	rail := func(x1, x2 int32, c editorColor) {
		if x2 > x1 {
			s.fill(dc, c, editorRect{x1, mid - h, x2, mid + h})
		}
	}
	rail(lo, hi, p.hover)
	if sl.id == triggerTravel {
		second = sl.position(e.fieldValue(thresholdEdit), lo, hi)
		rail(first, second, p.secondary)
		rail(second, hi, p.accent)
		pos := triggerPercent(livePosition.Load(), int(truth(parts[e.part].id == "rt")))
		if pos > 0 {
			rail(lo, sl.position(pos, lo, hi), p.live)
		}
	} else {
		rail(lo, first, p.accent)
	}
	focus, _, _ := editorGetFocus.Call()
	g := s.graphics(dc)
	if g == 0 {
		return
	}
	defer plusDeleteGraphics.Call(g)
	thumb := func(x int32, active bool, c editorColor) {
		if active && focus == s.control(sl.id) {
			drawDisc(g, x, mid, s.px(9), p.accent)
		}
		drawDisc(g, x, mid, s.px(7), p.sidebar)
		drawDisc(g, x, mid, s.px(6), c)
	}
	thumb(first, !e.fullThumb || sl.id != triggerTravel, p.text)
	if sl.id == triggerTravel {
		thumb(second, e.fullThumb, p.accent)
	}
}
