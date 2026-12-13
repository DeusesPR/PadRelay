package standalone

import (
	"encoding/binary"
	"math"
	"time"
	"unsafe"
)

// Only the two analog controls visible on the current side need a backing
// store. Copy their small rectangles, including any crossing callouts, so
// moving a stick never means redrawing every label or decoding the photo.
type photoPatch struct {
	rect mapRect
	base []byte
	pose uint16
}

type photoMotion struct {
	patch          [2]photoPatch
	dirty, enabled bool
	animating      uint64
	strokes        [64]controlStroke
}

type controlStroke struct {
	start       time.Time
	from, depth float64
}

func (m *controllerMap) invalidateMotion() {
	m.motion.dirty = true
	for i := range m.motion.patch {
		p := &m.motion.patch[i]
		if p.rect.width() > 0 && p.pose != m.analogPose(i) {
			mapInvalidate.Call(m.hwnd, uintptr(unsafe.Pointer(&p.rect)), 0)
		}
	}
}

func (m *controllerMap) analogPose(side int) uint16 {
	if m.rear {
		return uint16(triggerPercent(m.position, side))
	}
	return uint16(m.sticks >> (side * 16))
}

func analogSide(id string) int {
	switch id {
	case "ls", "lt":
		return 0
	case "rs", "rt":
		return 1
	}
	return -1
}

func (m *controllerMap) paintAnalog(photo mapRect, fresh bool) {
	for _, t := range m.targets() {
		side := analogSide(t.id)
		if side < 0 {
			continue
		}
		p := &m.motion.patch[side]
		pose := m.analogPose(side)
		if !fresh && pose == p.pose {
			continue
		}
		p.pose = pose
		if fresh {
			p.rect = t.paintBounds(photo, m.frame.width, m.frame.height)
			n := int(p.rect.width() * p.rect.height() * 4)
			if cap(p.base) < n {
				p.base = make([]byte, n)
			}
			p.base = p.base[:n]
		}
		r := p.rect
		line := int(r.width() * 4)
		for y := r.top; y < r.bottom; y++ {
			row := m.frame.pixels[(y*m.frame.width+r.left)*4:][:line]
			saved := p.base[int(y-r.top)*line:][:line]
			if fresh {
				copy(saved, row)
			} else {
				copy(row, saved)
			}
		}
		m.paintControl(photo, t)
	}
	m.motion.dirty = false
}

func (m *controllerMap) paintButtons(photo mapRect) {
	for _, t := range m.targets() {
		if analogSide(t.id) < 0 {
			m.paintControl(photo, t)
		}
	}
}

const motionTimer = 7
const paddleTime = 70 * time.Millisecond
const returnTime = 95 * time.Millisecond

var (
	startMotion = mapUser32.NewProc("SetTimer")
	endMotion   = mapUser32.NewProc("KillTimer")
)

func clientAnimations() bool {
	var enabled int32
	editorSystemParameters.Call(0x1042, 0, uintptr(unsafe.Pointer(&enabled)), 0) // SPI_GETCLIENTAREAANIMATION
	return enabled != 0
}

func (s *controlStroke) sample(now time.Time, down bool) bool {
	duration, end := returnTime, 0.
	if down {
		duration, end = paddleTime, 1
	}
	left := 1 - min(1., max(0., float64(now.Sub(s.start))/float64(duration)))
	s.depth = end + (s.from-end)*left*left
	return left > 0
}

// The live bit changes immediately. Only digital paddles have a visible
// downstroke. Analog levers follow the measured travel directly.
func (m *controllerMap) updateMotion(rear bool, mask uint64) {
	a := &m.motion
	if !a.enabled || rear != m.rear || !m.testing && liveSnapshot.Load()&liveConnected == 0 {
		m.stopMotion()
		return
	}
	if mask == m.active {
		return
	}
	was, now := a.animating, time.Now()
	for _, t := range m.targets() {
		if (mask^m.active)&t.pressed == 0 || t.id == "lt" || t.id == "rt" || t.id == "lg-touch" || t.id == "rg-touch" {
			continue
		}
		if mask&t.pressed != 0 && !isPaddle(t.id) {
			a.animating &^= t.pressed
			continue
		}
		// Reverse a quick tap from the current angle, even between ticks.
		s := &a.strokes[sourceIndex[t.id]]
		down := m.active&t.pressed != 0
		if a.animating&t.pressed != 0 {
			s.sample(now, down)
		} else {
			s.depth = float64(truth(down))
		}
		s.start, s.from = now, s.depth
		a.animating |= t.pressed
	}
	if was == 0 && a.animating != 0 {
		if ok, _, _ := startMotion.Call(m.hwnd, motionTimer, 16, 0); ok == 0 {
			a.animating = 0
		}
	} else if was != 0 && a.animating == 0 {
		endMotion.Call(m.hwnd, motionTimer)
	}
}

func (m *controllerMap) stopMotion() {
	if m.motion.animating != 0 {
		endMotion.Call(m.hwnd, motionTimer)
		m.motion.animating = 0
		m.invalidate()
	}
}

func (m *controllerMap) advanceMotion() {
	a := &m.motion
	if a.animating == 0 {
		return
	}
	now := time.Now()
	for _, t := range m.targets() {
		if a.animating&t.pressed != 0 && !a.strokes[sourceIndex[t.id]].sample(now, m.active&t.pressed != 0) {
			a.animating &^= t.pressed
		}
	}
	if a.animating == 0 {
		endMotion.Call(m.hwnd, motionTimer)
	}
	m.invalidate()
}

type photoPose struct {
	dx, dy, scale, depth float64
	lever                leverPose
}

func (m *controllerMap) pose(t mapTarget) photoPose {
	d := 0.
	if m.motion.animating&t.pressed != 0 {
		d = m.motion.strokes[sourceIndex[t.id]].depth
	} else if m.active&t.pressed != 0 {
		d = 1
	}
	if isPaddle(t.id) {
		return hingedPose(t, d)
	}
	switch t.id {
	case "ls", "rs":
		return photoPose{scale: 1, depth: d}
	case "lt", "rt":
		d = float64(triggerPercent(m.position, analogSide(t.id))) * .01
		return hingedPose(t, d)
	case "lb", "rb":
		return photoPose{dy: 1.8 * d, scale: 1 - .024*d, depth: d}
	case "lpad-click", "rpad-click":
		return photoPose{dy: 1.3 * d, scale: 1 - .026*d, depth: d}
	case "lg-touch", "rg-touch":
		return photoPose{scale: 1}
	}
	return photoPose{dy: 1.4 * d, scale: 1 - .075*d, depth: d}
}

func (m *controllerMap) photoPartAt(x, y float64) string {
	// Keep the fixed sockets clickable as well as the moving caps.
	for _, t := range m.targets() {
		if t.id == "ls" || t.id == "rs" {
			if m.thumb(t, m.pose(t).depth).contains(x, y) {
				return t.id
			}
			continue
		}
		if math.Abs(x-t.x) > t.rx+22 || math.Abs(y-t.y) > t.ry+22 {
			continue
		}
		p := m.pose(t)
		shape := photoShape(t, m.rear)
		if shape.distance(p.source(t, x, y)) < 0 {
			return t.id
		}
	}
	return targetAt(m.targets(), x, y)
}

func (t mapTarget) paintBounds(photo mapRect, width, height int32) mapRect {
	sx, sy := float64(photo.width())/artWidth, float64(photo.height())/artHeight
	w := t.rx*math.Abs(t.cos) + t.ry*math.Abs(t.sin) + 9
	h := t.rx*math.Abs(t.sin) + t.ry*math.Abs(t.cos) + 9
	switch t.id {
	case "ls", "rs":
		w, h = 56, 56
	case "lt", "rt":
		w, h = 59, 43
	case "lb", "rb":
		w, h = 59, 36
	}
	return mapRect{
		min(width, max(0, photo.left+int32(math.Floor((t.x-w)*sx)))),
		max(0, photo.top+int32(math.Floor((t.y-h)*sy))),
		max(0, min(width, photo.left+int32(math.Ceil((t.x+w)*sx)))),
		min(height, photo.top+int32(math.Ceil((t.y+h)*sy))),
	}
}

func (m *controllerMap) paintControl(photo mapRect, t mapTarget) {
	live := m.active&t.live != 0
	p := m.pose(t)
	if t.id == "ls" || t.id == "rs" {
		m.paintThumb(photo, t, p.depth)
		return
	}
	moving := p.scale != 1 || p.dx != 0 || p.dy != 0
	if !moving && !live && t.id != m.hovered && !m.isSelected(t) {
		return
	}
	color := markWhite
	if live || moving {
		color = markMint
	}
	if !live && m.isSelected(t) {
		color = markOrange
	}
	opacity := 1.
	if !live && t.id != m.hovered && !m.isSelected(t) && analogSide(t.id) < 0 {
		opacity = p.depth
	}
	sx, sy := float64(photo.width())/artWidth, float64(photo.height())/artHeight
	r := t.paintBounds(photo, m.frame.width, m.frame.height)
	w, h := int(m.stage.width), int(m.stage.height)
	if w < 2 || h < 2 {
		return
	}
	shape := photoShape(t, m.rear)
	leverLit := p.lever.reach != 0 && (live || moving)
	weight := max(.85, sx*(.63+.28*p.depth))
	if leverLit {
		weight = max(.8, sx*.68)
	}
	halo := max(3., sx*4.6)
	for y := r.top; y < r.bottom; y++ {
		ay := (float64(y-photo.top) + .5) / sy
		for x := r.left; x < r.right; x++ {
			ax := (float64(x-photo.left) + .5) / sx
			u, v := p.source(t, ax, ay)
			d := shape.distance(u, v)
			if shape.arm && max(math.Abs(u-233.5), math.Abs(v-112.7)) < 15 {
				continue
			}
			k := (int(y)*w + int(x)) * 4
			dst := m.frame.pixels[k : k+4]
			if moving {
				if p.lever.trigger && d > -.5 {
					if sourceY, amount := p.lever.skirt(ax, ay); amount > 0 {
						src := textureSample(m.stage.pixels, w, h, float64(x)+.5, float64(photo.top)+sourceY*sy)
						blendMark(dst, markColor{float64(byte(src)), float64(byte(src >> 8)), float64(byte(src >> 16))}, amount)
					}
				}
				// A moving cap exposes its dark recess. Sample only the
				// original stage, never last frame's moved or lit pixels.
				if d > -.7 && !shape.arm && shape.distance(ax, ay) < 0 {
					blendMark(dst, markShadow, 1)
				}
				if d < .5 {
					src := textureSample(m.stage.pixels, w, h, float64(photo.left)+u*sx, float64(photo.top)+v*sy)
					if p.depth > 0 {
						shade := 36.
						if leverLit {
							// Leave the root lit and deepen the contact shadow
							// toward the descending end of the lever.
							shade = 76 * p.lever.fraction(u, v)
						}
						src = mixRGB(src, 0, uint32(p.depth*shade))
					}
					if d <= -.5 {
						binary.LittleEndian.PutUint32(dst, src)
					} else {
						blendMark(dst, markColor{float64(byte(src)), float64(byte(src >> 8)), float64(byte(src >> 16))}, .5-d)
					}
				}
			}
			edge := math.Abs(d * sx)
			if edge >= halo {
				continue
			}
			strength := opacity
			if leverLit {
				// Concentrate the live rim at the free end of the lever.
				strength *= .27 + .73*p.lever.fraction(u, v)
			}
			if shape.arm {
				// The D-pad is one rocker. Let the light die out toward
				// the central hub instead of boxing in each direction.
				strength *= min(1., max(0., (max(math.Abs(u-233.5), math.Abs(v-112.7))-14)/9))
			}
			if (live || moving) && d >= 0 {
				glow := 1 - edge/halo
				blendMark(dst, color, .32*glow*glow*strength)
			}
			if d >= 0 && edge < weight+1.1 {
				blendMark(dst, markShadow, .52*strength*min(1., weight+1.1-edge))
			}
			if edge < weight+.5 {
				blendMark(dst, color, strength*min(1., weight+.5-edge))
			}
		}
	}
}

func mixRGB(a, b, t uint32) uint32 {
	const rb = 0xff00ff
	return (((a&rb)*(256-t)+(b&rb)*t)>>8)&rb | (((a&0xff00)*(256-t)+(b&0xff00)*t)>>8)&0xff00
}
func textureSample(p []byte, w, h int, u, v float64) uint32 {
	x, y := max(0., min(float64(w)-1.001, u-.5)), max(0., min(float64(h)-1.001, v-.5))
	i := (int(y)*w + int(x)) * 4
	fx, fy := uint32((x-float64(int(x)))*256), uint32((y-float64(int(y)))*256)
	a := binary.LittleEndian.Uint64(p[i:])
	b := binary.LittleEndian.Uint64(p[i+w*4:])
	return mixRGB(mixRGB(uint32(a), uint32(a>>32), fx), mixRGB(uint32(b), uint32(b>>32), fx), fy)
}
