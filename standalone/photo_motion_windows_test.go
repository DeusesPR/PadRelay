package standalone

import (
	"bytes"
	"math"
	"testing"
	"time"
)

func TestPhotoPickingAndTravel(t *testing.T) {
	for _, rear := range []bool{false, true} {
		m := controllerMap{rear: rear, position: 100<<40 | 45<<32, sticks: stickPose([6]int16{-32768, 0, 32767, 0})}
		for _, target := range m.targets() {
			m.active = target.pressed
			p := m.pose(target)
			for _, point := range []outlinePoint{{target.x, target.y}, {target.x + p.dx, target.y + p.dy}} {
				if got := m.photoPartAt(point.x, point.y); got != target.id {
					t.Errorf("%s selected %s at %v", target.id, got, point)
				}
			}
			switch target.id {
			case "ls", "rs":
				view := m.thumb(target, p.depth)
				x := view.cx + math.Copysign(22, view.nx)
				if got := m.photoPartAt(x, target.y); got != target.id {
					t.Errorf("moving edge of %s selected %s", target.id, got)
				}
				m.active = target.live &^ target.pressed
				if m.pose(target).depth != 0 || p.depth != 1 {
					t.Errorf("touch clicked %s", target.id)
				}
			case "rt":
				if p.depth != 1 {
					t.Error("right trigger did not reach full pull")
				}
			case "lt":
				if p.depth != .45 {
					t.Error("left trigger did not stay independent")
				}
			}
		}
	}
}

func TestThumbProjection(t *testing.T) {
	m := controllerMap{}
	target := controllerTarget("ls", 321, 143, 32, 32, 0, 0)
	rest := m.thumb(target, 0)
	pivotY := thumbY + thumbLength*math.Sin(thumbPitch)
	for i := range 32 {
		angle := float64(i) * math.Pi / 16
		s, c := math.Sincos(angle)
		m.sticks = stickPose([6]int16{int16(c * 32767), int16(s * 32767)})
		p, click := m.thumb(target, 0), m.thumb(target, 1)
		if !p.contains(p.cx, p.cy) || !p.contains(rest.socketX, 151) {
			t.Fatalf("cap or socket inaccessible at %d", i)
		}
		for j, q := range []thumbView{p, click} {
			h := thumbLength - float64(j)*thumbClick
			if math.Abs(q.cx-h*q.nx-rest.socketX) > 1e-8 || math.Abs(q.cy-h*q.ny-pivotY) > 1e-8 {
				t.Fatalf("pivot moved at %d", i)
			}
			if math.Abs(q.nx*q.nx+q.ny*q.ny+q.nz*q.nz-1) > 1e-8 || math.Abs(q.nz*(q.xx*q.yy-q.yx*q.xy)-1) > 1e-8 {
				t.Fatalf("incorrect projected area at %d", i)
			}
		}
		if click.nz != p.nz || click.nx != p.nx || click.ny != p.ny {
			t.Fatal("click changed the tilt")
		}
		if i == 8 && p.nz <= rest.nz || i == 24 && p.nz >= rest.nz {
			t.Fatalf("wrong foreshortening at %d", i)
		}
	}
	m.sticks = stickPose([6]int16{32767, 32767})
	diagonal := m.thumb(target, 0)
	if math.Abs(diagonal.nx*math.Sqrt2-math.Sin(thumbThrow)) > 1e-8 {
		t.Fatal("diagonal escaped circular gate")
	}
}

func TestLeverTravel(t *testing.T) {
	for _, target := range rearTargets {
		trigger := target.id == "lt" || target.id == "rt"
		if !trigger && !isPaddle(target.id) {
			continue
		}
		// Verify against points on the original artwork, both at the
		// seam and close to the tip. Check all reported trigger values.
		top, tip := 217., 270.
		if target.id == "l5" || target.id == "r5" {
			top, tip = 296, 350
		} else if trigger {
			top, tip = 47.2728, 65
		}
		last := tip
		for step := 1; step <= 100; step++ {
			m := controllerMap{rear: true, active: target.pressed}
			if trigger {
				m.position = uint64(step) << (32 + 8*analogSide(target.id))
			} else {
				m.motion.animating = target.pressed
				m.motion.strokes[sourceIndex[target.id]].depth = float64(step) / 100
			}
			p := m.pose(target)
			x, y := p.source(target, target.x, top)
			if math.Abs(x-target.x) > 1e-8 || math.Abs(y-top) > 1e-8 {
				t.Fatalf("%s at %d: hinge drifted to %.3f, %.3f", target.id, step, x, y)
			}
			// Both the printed center and the tip stay on one rigid arm.
			multiple := (tip - top) / (target.y - top)
			tx, ty := target.x+p.dx*multiple, tip+p.dy*multiple
			u, v := p.source(target, tx, ty)
			if math.Abs(u-target.x) > 1e-8 || math.Abs(v-tip) > 1e-8 || ty <= last || ty-tip <= p.dy {
				t.Fatalf("%s at %d: free end failed to pivot downward", target.id, step)
			}
			if got := m.photoPartAt(tx, ty); got != target.id {
				t.Fatalf("%s at %d: moving tip selected %s", target.id, step, got)
			}
			last = ty
		}
		if last-tip < 2.5 {
			t.Errorf("%s: missing tip travel", target.id)
		}
	}
}

func TestPaddleStrokeReversal(t *testing.T) {
	start := time.Now()
	s := controlStroke{start: start}
	if !s.sample(start.Add(paddleTime/2), true) || s.depth <= 0 || s.depth >= 1 {
		t.Fatal("paddle snapped into place")
	}
	first := s.depth
	s.start, s.from = start.Add(paddleTime/2), first
	if !s.sample(s.start, false) || s.depth != first {
		t.Fatal("releasing during a press jumped to a different angle")
	}
	if !s.sample(s.start.Add(returnTime/2), false) || s.depth >= first || s.depth <= 0 {
		t.Fatal("paddle did not rise")
	}
	s.start, s.from = s.start.Add(returnTime/2), s.depth
	if !s.sample(s.start, true) || s.depth != s.from || s.sample(s.start.Add(paddleTime), true) || s.depth != 1 {
		t.Fatal("new press did not reverse and settle at full travel")
	}
}

func TestPaddlesMoveIndependently(t *testing.T) {
	m := photoTestMap(true)
	rect := mapRect{0, 0, 800, 450}
	want := bytes.Clone(m.stage.pixels)
	for _, target := range m.targets() {
		if !isPaddle(target.id) {
			continue
		}
		copy(m.frame.pixels, m.stage.pixels)
		m.active = target.pressed
		m.paintButtons(rect)
		changed := false
		for i, b := range m.frame.pixels {
			if b == m.stage.pixels[i] {
				continue
			}
			x, y := float64(i/4%800), float64(i/4/800)
			if math.Abs(x-target.x) > 31 || math.Abs(y-target.y) > 39 {
				t.Fatalf("%s moved the case at %v,%v", target.id, x, y)
			}
			changed = true
			want[i] = b
		}
		if !changed {
			t.Errorf("%s did not move", target.id)
		}
	}
	copy(m.frame.pixels, m.stage.pixels)
	m.active = 0
	for _, target := range m.targets() {
		if isPaddle(target.id) {
			m.active |= target.pressed
		}
	}
	m.paintButtons(rect)
	if !bytes.Equal(m.frame.pixels, want) {
		t.Fatal("simultaneous paddles interfered")
	}
}

func photoTestMap(rear bool) *controllerMap {
	const w, h = 800, 450
	m := &controllerMap{rear: rear}
	m.stage = mapBitmap{width: w, height: h, pixels: make([]byte, w*h*4)}
	for i := range m.stage.pixels {
		m.stage.pixels[i] = byte(i*7 + i/31)
	}
	m.frame = mapBitmap{width: w, height: h, pixels: bytes.Clone(m.stage.pixels)}
	return m
}

func TestPhotoMotionRestoresBackground(t *testing.T) {
	for _, rear := range []bool{false, true} {
		m := photoTestMap(rear)
		rect := mapRect{0, 0, 800, 450}
		m.paintAnalog(rect, true)
		m.sticks = stickPose([6]int16{32767, -32768, -32768, 32767})
		m.position = 100<<40 | 30<<32
		m.paintAnalog(rect, false)
		a := bytes.Clone(m.frame.pixels)
		if bytes.Equal(a, m.stage.pixels) {
			t.Fatal("no motion")
		}
		m.sticks = stickPose([6]int16{0, 0, -32768, 32767})
		m.position = 100 << 40
		m.paintAnalog(rect, false)
		partial := bytes.Clone(m.frame.pixels)
		if bytes.Equal(partial, a) {
			t.Fatal("second side not independent")
		}
		copy(m.frame.pixels, m.stage.pixels)
		m.paintAnalog(rect, true)
		if !bytes.Equal(m.frame.pixels, partial) {
			t.Errorf("partial update left stale pixels on rear=%v", rear)
		}
		m.sticks, m.position = 0, 0
		m.paintAnalog(rect, false)
		if !bytes.Equal(m.frame.pixels, m.stage.pixels) {
			t.Error("release left pixels behind")
		}
	}
}

func TestEditorLiveSelectionAndRelease(t *testing.T) {
	old, pos, sticks := liveSnapshot.Load(), livePosition.Load(), liveSticks.Load()
	t.Cleanup(func() {
		liveSnapshot.Store(old)
		livePosition.Store(pos)
		liveSticks.Store(sticks)
		livePending.Store(false)
	})
	publishLive(liveConnected)
	e := hiddenEditor(t, profileSet{Default: newProfile("")})
	e.command(pickButton, 0)
	e.command(cancelButton, 0)
	if e.picking || e.detail {
		t.Fatal("Escape did not stop listening")
	}
	e.command(pickButton, 0)
	bit := uint64(1) << sourceIndex["r5"]
	publishLive(liveConnected | bit)
	e.refresh(false)
	if !e.detail || !e.rear || parts[e.part].id != "r5" || e.picking {
		t.Fatal("press did not select R5")
	}
	m := e.backCanvas
	m.motion.enabled = true
	publishLive(liveConnected)
	e.refresh(false)
	if m.motion.animating != bit {
		t.Fatal("missing return motion")
	}
	m.motion.strokes[sourceIndex["r5"]].start = time.Now().Add(-returnTime)
	m.advanceMotion()
	if m.motion.animating != 0 {
		t.Fatal("animation continued after release")
	}
	publishLive(liveConnected | bit)
	e.refresh(false)
	publishLive(liveConnected)
	e.refresh(false)
	publishLive(liveConnected | bit)
	e.refresh(false)
	if m.motion.animating != bit || m.active != bit {
		t.Fatal("new press must interrupt return")
	}
	m.motion.strokes[sourceIndex["r5"]].start = time.Now().Add(-paddleTime)
	m.advanceMotion()
	if m.motion.animating != 0 || m.active != bit {
		t.Fatal("holding the paddle should leave the timer idle")
	}
	e.command(pickButton, 0)
	minimized := false
	e.onMinimize = func(down bool) { minimized = down }
	profileDialog(e.hwnd.Load(), mapWMSize, 1, 0)
	if e.picking || !minimized {
		t.Fatal("minimize left an active listener")
	}
	profileDialog(e.hwnd.Load(), mapWMSize, 0, 0)
	if minimized || e.hasChanges() {
		t.Fatal("restore changed the draft")
	}
}

func BenchmarkPhotoStickPair(b *testing.B) {
	m := photoTestMap(false)
	m.active = liveLeftStick.bit | liveRightStick.bit
	rect := mapRect{0, 0, 800, 450}
	m.paintAnalog(rect, true)
	b.ReportAllocs()
	b.ResetTimer()
	for i := 0; i < b.N; i++ {
		m.sticks = uint32(1+i%99) * 0x01010101
		m.paintAnalog(rect, false)
	}
}
