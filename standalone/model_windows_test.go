//go:build padrelay3d

package standalone

import (
	"math"
	"runtime"
	"testing"
)

func TestTriggerAndStickMotion(t *testing.T) {
	var origin vector3
	right := rearTargets[1]
	if right.id != "rt" {
		t.Fatal("missing right trigger")
	}
	var last float64
	for n := range 101 {
		pose := jointFor(right, origin, true, 0, uint64(n)<<40, 0)
		// +Y runs down the grip. The hinge is below the finger pad, so
		// the gap behind the bumper initially widens along -Z.
		if n > 0 && pose.center.y <= last {
			t.Fatalf("right trigger reversed at %d", n)
		}
		if n == 1 && pose.center.z >= jointFor(right, origin, true, 0, 0, 0).center.z {
			t.Fatal("lever moved towards the bumper on the initial pull")
		}
		if n > 0 && pose.normal.y <= 0 {
			t.Fatal("trigger did not pivot")
		}
		last = pose.center.y
	}
	if jointFor(right, origin, true, 0, 100<<32, 0) != jointFor(right, origin, true, 0, 0, 0) {
		t.Fatal("left trigger moved right")
	}
	raw := [6]int16{-32768, 32767, 900, -900}
	packed := stickPose(raw)
	if x, y := stickDeflection(packed, 0); x != -1 || y != 1 {
		t.Fatal(x, y)
	}
	if x, y := stickDeflection(packed, 1); x != 0 || y != 0 {
		t.Fatal("neutral jitter", x, y)
	}
	for _, part := range frontTargets {
		switch part.id {
		case "ls":
			tilted := jointFor(part, origin, false, 0, 0, packed)
			if tilted.center.x >= 0 || tilted.center.y <= 0 || math.Abs(dot3(tilted.normal, tilted.right)) > 1e-8 {
				t.Fatal("bad stick pivot")
			}
		case "a":
			rest := jointFor(part, origin, false, 0, 0, 0)
			down := jointFor(part, origin, false, part.pressed, 0, 0)
			if rest.center.z-down.center.z < 4 {
				t.Fatal("button did not move")
			}
		}
	}
}

func TestModelHitBuffer(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	const width, height = 800, 450
	rect := mapRect{0, 0, width, height}
	m := modelMap{model: newControllerModel()}
	m.stage = newMapBitmap(0, width, height)
	dst := newMapBitmap(0, width, height)
	defer dst.close()
	defer m.stage.close()
	defer func() { m.frame.close() }()
	for i := range m.art {
		m.art[i].mapBitmap = newMapBitmap(0, width, height)
		defer m.art[i].close()
		if m.art[i].dc == 0 {
			t.Fatal("no test texture")
		}
	}
	if dst.dc == 0 || m.stage.dc == 0 {
		t.Fatal("no offscreen surface")
	}
	for _, rear := range []bool{false, true} {
		m.rear = rear
		for _, pressed := range []bool{false, true} {
			m.position = 0
			m.active = 0
			if pressed {
				m.position = 100<<40 | 80<<32
				m.active = liveRightTrigger.bit | liveLeftTrigger.bit | 1<<sourceIndex["a"]
				for _, id := range []string{"r4", "l4", "r5", "l5"} {
					m.active |= 1 << sourceIndex[id]
				}
				m.model.sticks = stickPose([6]int16{27000, 20000, -30000, 17000})
			}
			m.frameValid = false
			if !m.drawModel(dst.dc, rect, rect, false) {
				t.Fatal("render failed")
			}
			for i, part := range m.model.controls {
				if part.rear != rear {
					continue
				}
				target := part.cap.t
				if i < 4 && target.id != []string{"up", "down", "left", "right"}[i] {
					t.Fatal("D-pad sector order changed")
				}
				j := jointFor(target, part.origin, rear, m.active, m.position, m.model.sticks)
				at := m.model.raster.camera.project(j.center)
				x, y := int32(math.Round(at.x)), int32(math.Round(at.y))
				got := m.model.partAt(x, y)
				if got != target.id {
					t.Errorf("rear=%v pressed=%v at %d,%d got %q, want %q", rear, pressed, x, y, got, target.id)
				}
				switch target.id {
				case "r4", "l4", "r5", "l5":
					// Checking only the center misses caps sliced by the curved handle.
					for _, p := range part.cap.perimeter {
						q := m.model.raster.camera.project(j.at(.9*p.x, .9*p.y, -.4))
						if got := m.model.partAt(int32(math.Round(q.x)), int32(math.Round(q.y))); got != target.id {
							t.Errorf("%s pressed=%v: rim obscured near %.1f,%.1f (picked %q)", target.id, pressed, q.x, q.y, got)
							break
						}
					}
					for _, rows := range backRows {
						for _, label := range rows {
							if label.id == target.id {
								x, y := m.modelEndpoint(label)
								if m.model.partAt(x, y) != target.id {
									t.Errorf("%s pressed=%v: label points outside button", target.id, pressed)
								}
							}
						}
					}
				}
			}
		}
	}
}

func TestStickCircularGateAndClick(t *testing.T) {
	origin := vector3{-79.3, stickY - 225, 38}
	pivot := socketFrame(origin).at(0, 0, -pivotDepth*stickMM)
	for k := range 360 {
		y, x := math.Sincos(float64(k) * math.Pi / 180)
		// Simulate both circular and square axis ranges.
		for _, amount := range []float64{.25, .5, 1, 1 / max(math.Abs(x), math.Abs(y))} {
			pose := stickJoint(origin, x*amount, y*amount, false)
			angle := min(amount, 1.) * stickThrow
			off := pose.at(0, 0, -(pivotDepth+cupHeight)*stickMM)
			if math.Abs(off.x-pivot.x)+math.Abs(off.y-pivot.y)+math.Abs(off.z-pivot.z) > 1e-8 {
				t.Fatalf("%d°: stem left the pivot", k)
			}
			if math.Abs(pose.normal.z-math.Cos(angle)) > 1e-9 ||
				math.Abs(pose.normal.x-x*math.Sin(angle)) > 1e-9 ||
				math.Abs(pose.normal.y-y*math.Sin(angle)) > 1e-9 {
				t.Fatalf("%d°: inconsistent throw at %v", k, amount)
			}
			if math.Abs(dot3(pose.right, pose.down))+math.Abs(dot3(pose.right, pose.normal))+math.Abs(dot3(pose.down, pose.normal)) > 1e-9 ||
				math.Abs(dot3(pose.right, pose.right)-1)+math.Abs(dot3(pose.down, pose.down)-1) > 1e-9 {
				t.Fatalf("%d°: skewed thumb rest", k)
			}
			click := stickJoint(origin, x*amount, y*amount, true)
			at := pose.at(0, 0, -clickStroke*stickMM)
			if click.normal != pose.normal || math.Abs(at.x-click.center.x)+math.Abs(at.y-click.center.y)+math.Abs(at.z-click.center.z) > 1e-8 {
				t.Fatalf("%d°: click did not travel down the stem", k)
			}
		}
	}
}

func TestStickLivePreview(t *testing.T) {
	// A small cross-axis component is real motion through a cardinal
	// direction, even though that same component alone would be jitter.
	axes := [6]int16{1000, 32767, -32768, -1000}
	packed := stickPose(axes)
	for side, id := range []string{"ls", "rs"} {
		x, y := stickDeflection(packed, side)
		if side == 0 && (x <= 0 || y != 1) || side == 1 && (x != -1 || y >= 0) {
			t.Fatalf("%s: (%v,%v)", id, x, y)
		}
		target := controllerTarget(id, 0, 0, 32, 32, 0, 0, id+"-touch")
		at := vector3{}
		rest := jointFor(target, at, false, 0, 0, packed)
		touch := jointFor(target, at, false, target.live&^target.pressed, 0, packed)
		click := jointFor(target, at, false, target.pressed, 0, packed)
		if rest != touch || click.center.z >= rest.center.z || rest != stickJoint(at, x, y, false) {
			t.Fatalf("%s: touch/click or axis routing mismatch", id)
		}
	}
}

func TestStickPickingAcrossMotion(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	const w, h = 640, 360
	rect := mapRect{0, 0, w, h}
	m := modelMap{model: newControllerModel()}
	dest := newMapBitmap(0, w, h)
	defer dest.close()
	m.stage = newMapBitmap(0, w, h)
	defer m.stage.close()
	defer func() { m.frame.close() }()
	for i := range m.art {
		m.art[i].mapBitmap = newMapBitmap(0, w, h)
		defer m.art[i].close()
	}
	if dest.dc == 0 || m.stage.dc == 0 {
		t.Fatal("offscreen surface unavailable")
	}
	for k := range 24 {
		dy, dx := math.Sincos(float64(k) * math.Pi / 12)
		x, y := int16(dx*32767), int16(dy*32767)
		m.model.sticks = stickPose([6]int16{x, y, -x, -y})
		m.active = 0
		if k%2 == 0 {
			m.active = 1<<sourceIndex["ls"] | 1<<sourceIndex["rs"]
		}
		m.frameValid = false
		if !m.drawModel(dest.dc, rect, rect, false) {
			t.Fatal("offscreen render failed")
		}
		for _, p := range m.model.controls {
			target := p.cap.t
			if target.id != "ls" && target.id != "rs" {
				continue
			}
			j := jointFor(target, p.origin, false, m.active, 0, m.model.sticks)
			for _, pt := range []vector3{j.center, socketFrame(p.origin).center} {
				q := m.model.raster.camera.project(pt)
				got := m.model.partAt(int32(math.Round(q.x)), int32(math.Round(q.y)))
				if got != target.id {
					t.Fatalf("frame %d, got %q, want %q", k, got, target.id)
				}
			}
		}
	}
}
