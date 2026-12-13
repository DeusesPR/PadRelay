package standalone

import (
	"fmt"
	"math"
	"unsafe"
)

func touchPercent(position uint64, side int) (int, int) {
	xy := uint16(position >> (16 * side))
	return int(xy & 255), int(xy >> 8)
}

func triggerPercent(position uint64, side int) int {
	return int(byte(position >> (32 + 8*side)))
}

func padPoint(t mapTarget, x, y int) (float64, float64) {
	dx, dy := (float64(x)/50-1)*(t.rx-7), (float64(y)/50-1)*(t.ry-7)
	return t.x + dx*t.cos - dy*t.sin, t.y + dx*t.sin + dy*t.cos
}

var editorEllipse = editorGDI.NewProc("Ellipse")

// Each marker includes its outline so a partial repaint erases the old
// marker completely, including on a reversed or rotated trackpad.
type positionMarker struct {
	bounds  editorRect
	amount  int32
	pressed bool
}

func (m *controllerMap) markers(photo mapRect, position uint64) [2]positionMarker {
	var marks [2]positionMarker
	pixel := func(x, y float64) (int32, int32) {
		return photo.left + int32(math.Round(x*float64(photo.width())/artWidth)), photo.top + int32(math.Round(y*float64(photo.height())/artHeight))
	}
	targets := m.targets()
	for i := range targets {
		t := &targets[i]
		var side int
		switch t.id {
		case "rt", "rpad-click":
			side = 1
		case "lt", "lpad-click":
		default:
			continue
		}
		if m.rear {
			if amount := triggerPercent(position, side); amount > 0 {
				x, y := pixel(t.x, t.y+48)
				w := photo.width() / 25
				marks[side] = positionMarker{bounds: editorRect{x - w - 1, y - 1, x + w + 1, y + 6}, amount: int32(amount)}
			}
		} else if m.active&livePadTouch[side] != 0 {
			x, y := touchPercent(position, side)
			px, py := pixel(padPoint(*t, x, y))
			r := max(5, photo.width()/110)
			pressed := m.active&t.pressed != 0
			if pressed {
				r += 2
			}
			marks[side] = positionMarker{bounds: editorRect{px - r, py - r, px + r + 1, py + r + 1}, pressed: pressed}
		}
	}
	return marks
}

func (m *controllerMap) invalidatePositions(from, to uint64) {
	_, photo := m.clientPhoto()
	before, after := m.markers(photo, from), m.markers(photo, to)
	for i := range before {
		if before[i] == after[i] {
			continue
		}
		for _, mark := range [2]positionMarker{before[i], after[i]} {
			r := mark.bounds
			if r.right > r.left {
				mapInvalidate.Call(m.hwnd, uintptr(unsafe.Pointer(&r)), 0)
			}
		}
	}
}

func (m *controllerMap) drawPositions(dc uintptr, photo mapRect) {
	s := m.style
	if s == nil {
		return
	}
	for _, mark := range m.markers(photo, m.position) {
		r := mark.bounds
		if r.right <= r.left {
			continue
		}
		if m.rear {
			s.fill(dc, s.palette.base, r)
			inside := editorRect{r.left + 1, r.top + 1, r.right - 1, r.bottom - 1}
			s.fill(dc, s.palette.line, inside)
			inside.right = inside.left + (inside.right-inside.left)*mark.amount/100
			s.fill(dc, s.palette.live, inside)
			continue
		}
		color := s.palette.live
		if mark.pressed {
			color = s.palette.accent
		}
		pen, _, _ := editorSelectObject.Call(dc, s.pen(s.palette.text))
		brush, _, _ := editorSelectObject.Call(dc, s.brush(color))
		editorEllipse.Call(dc, uintptr(r.left), uintptr(r.top), uintptr(r.right), uintptr(r.bottom))
		editorSelectObject.Call(dc, pen)
		editorSelectObject.Call(dc, brush)
	}
}

func (e *editor) showPosition(id string, mask uint64) {
	var label string
	pos := livePosition.Load()
	switch id {
	case "lt", "rt":
		label = fmt.Sprintf("%d%%", triggerPercent(pos, int(truth(id == "rt"))))
	case "lpad-click", "rpad-click":
		side := int(truth(id == "rpad-click"))
		if mask&livePadTouch[side] != 0 {
			x, y := touchPercent(pos, side)
			label = fmt.Sprintf("%d, %d", x, y)
		}
		if mask&(1<<sourceIndex[id]) != 0 {
			label = "Click"
		}
	}
	if label != e.positionText {
		e.text(positionLabel, label)
		if id == "lt" || id == "rt" {
			e.redrawSlider(softEdit)
		}
		e.positionText = label
	}
}
