//go:build padrelay3d

package standalone

import (
	"encoding/binary"
	"math"
)

// Form the wells in the case itself. Each key needs a level seat at
// the bottom of its travel, especially the pads spanning both grips.
// The photograph is the finish on the cap. Suppress its duplicate
// in the opening where the cap moves away from the original pixels.
func (s *modelShell) seatKeys(controls []modelControl) {
	for i := range s.skin {
		s.well[i] = make([]byte, len(s.skin[i]))
	}
	for i := range controls {
		part := &controls[i]
		t, origin := part.cap.t, part.origin
		switch t.id {
		case "up":
			t.x, t.y, t.rx, t.ry = 233.6, 112.7, 44, 40
			origin = s.surface(t.x, t.y, false)
		case "left", "right", "down", "ls", "rs", "lb", "rb", "lt", "rt":
			continue
		case "lg-touch", "rg-touch":
			s.grips[truth(t.id == "rg-touch")].pick = byte(i + 1)
			// Keep the contact strip inside the rounded outer edge.
			t.x += math.Copysign(6, 400-t.x)
			t.ry = 56
			t.sin, t.cos = math.Sincos(math.Copysign(.125, t.sin))
		case "r4", "l4":
			t.rx, t.ry = 19.4, 30
			t.sin, t.cos = math.Sincos(math.Copysign(.29, 400-t.x))
		case "r5", "l5":
			t.rx, t.ry = 16.45, 31
			t.sin, t.cos = math.Sincos(math.Copysign(.145, 400-t.x))
		}
		s.keys = append(s.keys, t)
		side := truth(part.rear)
		mesh := s.skin[side]
		for k := range mesh {
			p := &mesh[k]
			if math.Abs(p.u-t.x) > t.rx+17 || math.Abs(p.v-t.y) > t.ry+17 {
				continue
			}
			// Match the photographed recess to the 3D mounting plane.
			// The inside of the lower handle slopes away from the camera
			// more steeply. Correct the foreshortening at both ends of the
			// opening, fading out before the surrounding grip.
			switch t.id {
			case "l4", "r4", "l5", "r5":
				y := p.v - t.y
				amount := shoulderBlend((t.rx+16-math.Abs(p.u-t.x))/14) * shoulderBlend((46-math.Abs(y))/16)
				if t.id == "l5" || t.id == "r5" {
					p.u -= math.Copysign(.052, 400-t.x) * y * amount
					p.v += .078 * y * amount
				} else {
					p.v -= 1.7 * amount * (1 - shoulderBlend(y/21))
				}
			}
			if k > shellRows+1 {
				a := mesh[k-shellRows-2]
				u, v := (p.u+a.u)*.5, (p.v+a.v)*.5
				if d := keyDistance(t, u, v); d < 9 {
					current := s.well[side][k]
					if current == 0 || d < keyDistance(s.keys[current-1], u, v) {
						s.well[side][k] = byte(len(s.keys))
					}
				}
			}
			if part.rear {
				continue
			}
			x, y := 400+p.x, 225+p.y
			d := keyDistance(t, x, y)
			nearest := min(d, keyDistance(t, p.u, p.v))
			if nearest > 13 {
				continue
			}
			// Flatten the mounting land without pulling the side wall
			// all the way up to the surface of the button.
			// A face key can overlap the shoulder seam in projection.
			// Shape its front seat without deforming the far side of the roll.
			seat := (1 - shoulderBlend((d-1.3)/7.3)) * shoulderBlend((p.z-origin.z+23)/19)
			p.z = interpolate(p.z, min(p.z+6, origin.z-.7), seat)
			// Register the seat with the moving key, including where the
			// case starts to curve up towards the shoulder.
			align := 1 - shoulderBlend((nearest-3)/10)
			p.u, p.v = interpolate(p.u, x, align), interpolate(p.v, y, align)
		}
	}
}

func keyDistance(t mapTarget, x, y float64) float64 {
	if t.id == "up" {
		return rockerDistance(x, y)
	}
	return t.distance(x, y)
}

// The grip sensors follow the shell. Store only the covered pixels from
// the depth-tested case, so highlighting a grip cannot float above it
// or intersect the curved handle like a flat button would.
type gripSpot struct {
	index int32
	depth uint16
	alpha byte
}
type gripMask struct {
	pick  byte
	spots []gripSpot
}

func (g *gripMask) sample(t *mapTarget, x, y float64, k int, z uint16) byte {
	d := t.distance(x, y)
	if d > 0 {
		return 0
	}
	// The whole sensor is clickable, only its perimeter is illuminated.
	if d > -2.64 {
		opacity := shoulderBlend(-d/.7) * .94 * (1 - shoulderBlend((-d-1.7)/.94))
		g.spots = append(g.spots, gripSpot{int32(k), z, byte(255 * opacity)})
	}
	return g.pick
}
func (g *gripMask) draw(r *modelRaster, ink uint32) {
	for _, pt := range g.spots {
		if r.pick[pt.index] != g.pick || r.depth[pt.index] != pt.depth {
			continue
		}
		dst := r.target.pixels[4*pt.index:]
		binary.LittleEndian.PutUint32(dst, mixRGB(binary.LittleEndian.Uint32(dst), ink, uint32(pt.alpha)))
	}
}

// Evaluate the contact shadow in texture space, only on triangles that
// border a key. Interpolating black vertex colours along a small radius
// would show the outline of every triangle in the highlight.
func wellColor(t mapTarget, x, y float64, original uint32) uint32 {
	d := keyDistance(t, x, y)
	start, rangePx, shade := .1, 2.35, uint32(0x09090a)
	switch t.id {
	case "l4", "r4", "l5", "r5":
		start, rangePx, shade = -1.25, 2.45, 0x050506
	case "lpad-click", "rpad-click":
		start, rangePx = .55, 3.1
	}
	if d >= start+rangePx {
		return original
	}
	return mixRGB(shade, original, uint32(256*shoulderBlend((d-start)/rangePx)))
}

func rockerDistance(x, y float64) float64 {
	dx, dy := math.Abs(x-233.6), math.Abs(y-112.7)
	return min(math.Hypot(max(dx-35, 0.), max(dy-8, 0.)), math.Hypot(max(dx-8, 0.), max(dy-31, 0.))) - 8
}

// A key only changes pose on a press, release or camera change. Draw its
// bevel at four samples per pixel into the shared scratch patch. Store
// only the resolved pixels, never a second full-size editor image.
type keyState struct {
	active            uint64
	hovered, selected string
}
type keyPixel struct {
	rgb          uint32
	depth        uint16
	id, coverage byte
}
type keyLayer struct {
	state      keyState
	ready      bool
	x, y, w, h int
	pixels     []keyPixel
}

func (v *controllerModel) keyRegion(p *capProfile, j joint) bool {
	c := v.raster.camera
	loX, loY, hiX, hiY := 1e9, 1e9, -1e9, -1e9
	for _, point := range p.perimeter {
		q := c.project(j.at(point.x, point.y, 0))
		loX, hiX = min(loX, q.x), max(hiX, q.x)
		loY, hiY = min(loY, q.y), max(hiY, q.y)
	}
	// Include the full barrel when the camera is almost edge on.
	dx, dy := c.scale*dot3(j.normal, c.right), c.scale*dot3(j.normal, c.down)
	return v.patch.region(&v.raster, int(math.Floor(loX+min(-keySkirt*dx, 2*dx)))-1, int(math.Floor(loY+min(-keySkirt*dy, 2*dy)))-1,
		int(math.Ceil(hiX+max(-keySkirt*dx, 2*dx)))+2, int(math.Ceil(hiY+max(-keySkirt*dy, 2*dy)))+2)
}

func (layer *keyLayer) capture(v *controllerModel, state keyState) {
	p := &v.patch
	stride := int(p.surface.width)
	layer.x, layer.y = p.x0, p.y0
	layer.w, layer.h = stride/2, int(p.surface.height)/2
	n := layer.w * layer.h
	if cap(layer.pixels) < n {
		layer.pixels = make([]keyPixel, n, max(n, cap(layer.pixels)*3/2))
	}
	layer.pixels = layer.pixels[:n]
	// Test coverage against the fixed case only. Moving levers and
	// sticks are depth tested separately each time the cache is used.
	for y := range layer.h {
		base := (layer.y+y)*int(v.raster.target.width) + layer.x
		for x := range layer.w {
			i := 2 * (y*stride + x)
			z := v.baseDepth[base+x]
			var px keyPixel
			var rb, g uint32
			for _, s := range [...]int{i, i + 1, i + stride, i + stride + 1} {
				d := p.r.depth[s]
				if d <= z {
					continue
				}
				if d > px.depth {
					px.depth, px.id = d, p.r.pick[s]
				}
				c := binary.LittleEndian.Uint32(p.surface.pixels[s*4:])
				rb += c & 0xff00ff
				g += c & 0xff00
				px.coverage++
			}
			if px.coverage != 0 {
				div := uint32(px.coverage)
				px.rgb = ((rb>>16)/div)<<16 | ((rb & 0xffff) / div) | ((g / div) & 0xff00)
			}
			layer.pixels[y*layer.w+x] = px
		}
	}
	layer.state, layer.ready = state, true
}

func (layer *keyLayer) draw(r *modelRaster) {
	for y := range layer.h {
		base := (layer.y+y)*int(r.target.width) + layer.x
		row := layer.pixels[y*layer.w:][:layer.w]
		for x, px := range row {
			k := base + x
			if px.depth <= r.depth[k] {
				continue
			}
			dst := r.target.pixels[k*4:]
			rgb := px.rgb
			if px.coverage < 4 {
				rgb = mixRGB(binary.LittleEndian.Uint32(dst), rgb, uint32(px.coverage)*64)
			}
			binary.LittleEndian.PutUint32(dst, rgb)
			if px.coverage >= 2 {
				r.depth[k], r.pick[k] = px.depth, px.id
			}
		}
	}
}

const keySkirt = 18

func (m *modelMap) drawKey(part *modelControl, j joint, mat modelMaterial, edge uint32) {
	v := m.model
	layer := &part.layer
	t := part.cap.t
	state := keyState{active: m.active & t.live}
	if m.hovered == t.id {
		state.hovered = t.id
	}
	if m.selected == t.id {
		state.selected = t.id
	}
	if !layer.ready || layer.state != state {
		if !v.keyRegion(&part.cap, j) {
			return
		}
		v.patch.r.cap(&part.cap, j, mat, edge)
		layer.capture(v, state)
	}
	layer.draw(&v.raster)
}
