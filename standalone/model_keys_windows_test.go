//go:build padrelay3d

package standalone

import (
	"bytes"
	"math"
	"runtime"
	"testing"
)

func TestCapsuleBevelHasDistinctVertices(t *testing.T) {
	for _, key := range frontTargets {
		switch key.id {
		case "start", "back", "quick":
			p := profileFor(key)
			for i, a := range p.perimeter {
				b := p.perimeter[(i+1)%ringSteps]
				if math.Hypot(a.x-b.x, a.y-b.y) < .01 {
					t.Errorf("%s has a collapsed edge at %d", key.id, i)
				}
			}
		}
	}
}

// A visible response at the center is insufficient. A curved patch of
// shell used to cut the top corner off the pads during the click stroke.
func TestKeyCoverageAndRelease(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	const w, h = 960, 540
	rect := mapRect{0, 0, w, h}
	m := modelMap{model: newControllerModel()}
	out := newMapBitmap(0, w, h)
	m.stage = newMapBitmap(0, w, h)
	defer out.close()
	defer m.stage.close()
	defer func() { m.frame.close() }()
	for i := range m.art {
		m.art[i].mapBitmap = newMapBitmap(0, w, h)
		defer m.art[i].close()
		if m.art[i].dc == 0 {
			t.Fatal("test texture")
		}
	}
	draw := func() {
		t.Helper()
		m.frameValid = false
		if !m.drawModel(out.dc, rect, rect, false) {
			t.Fatal("offscreen render failed")
		}
		mapGdiFlush.Call()
	}
	at := func(q vector3) string {
		v := m.model.raster.camera.project(q)
		return m.model.partAt(int32(math.Round(v.x)), int32(math.Round(v.y)))
	}
	for _, rear := range []bool{false, true} {
		m.rear = rear
		m.model.resetCamera(rear)
		draw()
		rest := bytes.Clone(m.frame.pixels)
		for i := range m.model.controls {
			p := &m.model.controls[i]
			if p.rear != rear {
				continue
			}
			key := p.cap.t
			m.active = key.pressed
			switch key.id {
			case "lt":
				m.position = 100 << 32
			case "rt":
				m.position = 100 << 40
			}
			draw()
			if bytes.Equal(m.frame.pixels, rest) {
				t.Errorf("%s did not visibly respond", key.id)
			}
			j := jointFor(key, p.origin, rear, m.active, m.position, 0)
			if got := at(j.center); got != key.id {
				t.Errorf("pressed %s selected %q", key.id, got)
			}
			// The test art is neutral. A green center would mean the
			// live outline is spilling into the face or printed legend.
			center := m.model.raster.camera.project(j.center)
			k := 4 * (int(math.Round(center.y))*w + int(math.Round(center.x)))
			if int(m.frame.pixels[k+1])-int(m.frame.pixels[k+2]) > 5 {
				t.Errorf("%s face tinted on press", key.id)
			}
			switch key.id {
			case "lpad-click", "rpad-click", "a", "b", "x", "y", "quick", "guide", "back", "start", "l4", "l5", "r4", "r5":
				for _, pt := range p.cap.perimeter {
					if got := at(j.at(pt.x*.91, pt.y*.91, 0)); got != key.id {
						t.Errorf("%s clipped at %.1f %.1f, picked %q", key.id, pt.x, pt.y, got)
						break
					}
				}
			}
			m.active, m.position = 0, 0
			draw()
			if !bytes.Equal(rest, m.frame.pixels) {
				t.Errorf("%s left a mark after release", key.id)
			}
		}
	}
	// The cursor must not mask a live press. Returning to the same pose
	// must reproduce all pixels including the anti-aliased border.
	m.rear = false
	m.model.resetCamera(false)
	m.hovered = "a"
	draw()
	hover := bytes.Clone(m.frame.pixels)
	m.active = 1 << sourceIndex["a"]
	draw()
	if bytes.Equal(hover, m.frame.pixels) {
		t.Error("hover masked press")
	}
	m.active = 0
	draw()
	if !bytes.Equal(hover, m.frame.pixels) {
		t.Error("hover state not restored")
	}
	m.hovered = ""
	m.active = livePadTouch[1]
	m.position = 20<<16 | 74<<24
	draw()
	before := bytes.Clone(m.frame.pixels)
	m.position = 85<<16 | 30<<24
	draw()
	if bytes.Equal(before, m.frame.pixels) {
		t.Error("cached cap swallowed touch movement")
	}
	m.position = 20<<16 | 74<<24
	draw()
	if !bytes.Equal(before, m.frame.pixels) {
		t.Error("touch dot left a trail")
	}
}

func TestLowerPaddlesMirrorInTheirRecesses(t *testing.T) {
	var left, right capProfile
	for _, target := range rearTargets {
		switch target.id {
		case "l5":
			left = profileFor(target)
		case "r5":
			right = profileFor(target)
		}
	}
	top, bottom := right.perimeter[0], right.perimeter[0]
	for i, pt := range right.perimeter {
		other := left.perimeter[i]
		if pt.x != -other.x || pt.y != other.y {
			t.Fatalf("R5 and L5 edges differ at %d", i)
		}
		if pt.y < top.y {
			top = pt
		}
		if pt.y > bottom.y {
			bottom = pt
		}
	}
	// The upper tip leans toward the center of the controller. A
	// symmetric oval misses the inner edge at both ends of the key.
	if top.x <= 0 || bottom.x >= 0 || bottom.y-top.y < 58 {
		t.Errorf("R5 lost taper or height: top %v bottom %v", top, bottom)
	}
}

func TestGripFollowsSurface(t *testing.T) {
	m := newControllerModel()
	// At the lower tips the back used to curve away from the cap,
	// leaving a visibly unsupported edge when viewed along the handle.
	for _, part := range m.controls {
		if part.cap.t.id != "l5" && part.cap.t.id != "r5" {
			continue
		}
		for _, pressed := range []bool{false, true} {
			j := paddleJoint(part.origin, pressed)
			for _, pt := range part.cap.perimeter {
				q := j.at(pt.x, pt.y, 0)
				y := q.y + 225
				surface := shellPoint(q.x, y, -1, edgeDepth(q.x+400, y))
				if gap := surface.z - q.z; gap <= 0 || gap > 10 {
					t.Fatalf("%s pressed=%t rim clearance %.2f at %v", part.cap.t.id, pressed, gap, pt)
				}
			}
		}
	}
	for i := range m.shell.columns {
		n := i * (shellRows + 1)
		if m.shell.skin[0][n].vector3 != m.shell.skin[1][n].vector3 {
			t.Fatalf("split shoulder seam at column %d", i)
		}
	}
	for _, yaw := range []float64{-.52, .52} {
		const w, h = 640, 360
		r := &m.raster
		r.target = &mapBitmap{width: w, height: h, pixels: make([]byte, w*h*4)}
		r.pick = make([]byte, w*h)
		r.depth = make([]uint16, w*h)
		r.camera = orbitCamera{pitch: .25, yaw: yaw}
		r.camera.set(mapRect{0, 0, w, h}, true)
		var art [2]mapArtwork
		for i := range art {
			art[i].mapBitmap = mapBitmap{width: 2, height: 2, pixels: make([]byte, 16)}
		}
		r.drawShell(m.shell, &art)
		for _, grip := range m.shell.grips {
			visible := 0
			for _, spot := range grip.spots {
				if r.pick[spot.index] == grip.pick && r.depth[spot.index] == spot.depth {
					visible++
				}
			}
			if visible == 0 {
				t.Errorf("grip %d missing at yaw %v", grip.pick, yaw)
			}
		}
	}
}
