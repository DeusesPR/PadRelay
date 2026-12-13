//go:build padrelay3d

package standalone

import (
	"bytes"
	"math"
	"runtime"
	"testing"
)

// Just below each socket, the rear photo should supply the finish at
// its original scale. A plain overlay here used to erase the grip grain.
func TestRearGripMaterial(t *testing.T) {
	s := newModelShell()
	var seen [2]int
	for _, p := range s.skin[1] {
		u := min(p.u, artWidth-p.u)
		if u < 185 || u > 265 {
			continue
		}
		v := 94 + math.Cos(.22)*(p.y+131) - math.Sin(.22)*(p.z+61)
		if v < 111 || v > 124 {
			continue
		}
		seen[truth(p.u > 400)]++
		if p.cover > .03 || math.Abs(p.v-v) > .1 {
			t.Fatalf("grip at %.1f, %.1f: cover=%.3f, source row=%.1f", p.u, v, p.cover, p.v)
		}
	}
	// The photographed outlines differ slightly from side to side,
	// so the two meshes don't have identical rows at this height.
	if min(seen[0], seen[1]) < 50 {
		t.Fatalf("missing grip coverage %v", seen)
	}
	const color = 0xc0c0c0
	for _, x := range []float64{224, artWidth - 224} {
		if rearSocket(x, 94, color) == color || rearSocket(x, 110, color) != color {
			t.Errorf("socket at %.0f leaked a stationary trigger or masked the grip", x)
		}
	}
}

func TestShoulderMotion(t *testing.T) {
	for _, right := range []bool{false, true} {
		kind, rest := lever, shoulderMotion(right, lever, 0, false)
		front := vector3{47.6, axleHeight, -axleDepth}
		tip := vector3{48, shoulderTop(kind, 48, 43), -43}
		radius := func(p shoulderPose) float64 {
			q, c := p.at(tip), p.at(front)
			return math.Hypot(q.y-c.y, q.z-c.z)
		}
		last := rest.at(tip).y
		for level := 1; level <= 100; level++ {
			pose := shoulderMotion(right, kind, float64(level)/100, false)
			q := pose.at(tip)
			if pose.at(front) != rest.at(front) || math.Abs(radius(rest)-radius(pose)) > 1e-8 || q.y <= last {
				t.Fatalf("right=%v at %d%%: lever changed length, moved its axle or reversed", right, level)
			}
			last = q.y
		}
	}
}
func TestLeverSections(t *testing.T) {
	// Sample the actual triangles at the finger saddle, both flanks and
	// the return underneath the tip. Millimetres in Valve's exterior frame.
	mesh := newShoulder(lever)
	for _, sample := range []struct{ x, d, top, under float64 }{
		{39, 34, 1.02, 6.44}, {39, 36, 1.30, 4.89}, {39, 38, 2.71, 3.38},
		{42, 36, .91, 7.75}, {42, 40, .95, 3.86},
		{48, 38, 1.29, 8.22}, {48, 40, .94, 5.87}, {48, 42, .70, 4.09}, {48, 43, 1.37, 3.08},
		{54, 38, 2.84, 8.04}, {54, 40, 2.64, 6.30}, {57, 36, 4.67, 9.01}, {57, 38, 5.24, 7.28},
	} {
		x, d := sample.x, sample.d

		low, high := 100., -100.
		hit := func(a, b, c vector3) {
			bx, bz, cx, cz := b.x-a.x, b.z-a.z, c.x-a.x, c.z-a.z
			area := bx*cz - bz*cx
			if math.Abs(area) < 1e-10 {
				return
			}
			px, pz := x-a.x, -d-a.z
			u, v := (px*cz-pz*cx)/area, (bx*pz-bz*px)/area
			if u >= -1e-9 && v >= -1e-9 && u+v <= 1+1e-9 {
				y := a.y + u*(b.y-a.y) + v*(c.y-a.y)
				low, high = min(low, y), max(high, y)
			}
		}
		for i := 1; i < len(mesh.rings); i++ {
			p, q := &mesh.rings[i-1], &mesh.rings[i]
			for j := range shoulderSteps {
				n := (j + 1) % shoulderSteps
				hit(p[j].pos, q[j].pos, q[n].pos)
				hit(p[j].pos, q[n].pos, p[n].pos)
			}
		}

		if math.Abs(low-sample.top) > .35 || math.Abs(high-sample.under) > .48 {
			t.Errorf("at x=%.1f depth=%.1f, top to underside %.2f..%.2f mm, reference %.2f..%.2f", x, d, low, high, sample.top, sample.under)
		}
	}
}

func TestShoulderHitAndRelease(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	const w, h = 768, 486
	rect := mapRect{0, 0, w, h}
	photo := mapRect{-48, 0, w + 48, h}
	dst := newMapBitmap(0, w, h)
	defer dst.close()
	m := modelMap{controllerMap: controllerMap{rear: true}, model: newControllerModel()}
	m.stage = newMapBitmap(0, w, h)
	defer m.stage.close()
	defer func() { m.frame.close() }()
	if m.stage.dc == 0 || dst.dc == 0 {
		t.Fatal("offscreen test surface")
	}
	for i := range m.art {
		m.art[i].mapBitmap = newMapBitmap(0, photo.width(), photo.height())
		defer m.art[i].close()
		if m.art[i].dc == 0 {
			t.Fatal("offscreen texture")
		}
	}
	for _, view := range [][2]float64{{0, .22}, {.07, .42}, {-.64, .57}, {.64, .57}, {0, 1.03}, {0, 1.53}} {
		m.model.raster.camera = orbitCamera{yaw: view[0], pitch: view[1]}
		m.model.poseValid = false
		var rest []byte
		for i, levels := range [][2]int{{0, 0}, {0, 50}, {0, 100}, {0, 0}, {50, 0}, {100, 0}, {50, 50}, {100, 100}, {0, 0}} {
			m.active = 0
			if levels[0] > 0 {
				m.active |= liveLeftTrigger.bit
			}
			if levels[1] > 0 {
				m.active |= liveRightTrigger.bit
			}
			m.position = uint64(levels[0])<<32 | uint64(levels[1])<<40
			m.frameValid = false
			if !m.drawModel(dst.dc, rect, photo, false) {
				t.Fatal("render failed")
			}
			mapGdiFlush.Call()
			if i == 0 {
				rest = bytes.Clone(m.frame.pixels)
			} else if (levels == [2]int{}) != bytes.Equal(rest, m.frame.pixels) {
				t.Fatalf("view=%v levels=%v: stale pixels or no motion", view, levels)
			}
			for _, id := range []string{"rt", "lt", "rb", "lb"} {
				x, y := m.modelEndpoint(callout{id: id})
				got := m.model.partAt(x, y)
				if got != id {
					t.Errorf("view=%v levels=%v %s face at %d,%d picked %q", view, levels, id, x, y, got)
				}
			}
		}
	}
}
