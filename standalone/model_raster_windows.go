//go:build padrelay3d

package standalone

import (
	"encoding/binary"
	"math"
)

// A small orthographic triangle renderer writes directly into the editor's
// existing BGRA DIB. The body and depth buffer survive until the camera moves.
// No graphics context, render thread or per-frame timer lives in the tray.
type modelMaterial struct {
	texture    *mapBitmap
	well       *mapTarget
	grip       *gripMask
	color      uint32
	inlay      uint32
	pick       byte
	frontShell bool
	socket     bool
}
type modelRaster struct {
	target *mapBitmap
	depth  []uint16
	pick   []byte
	camera orbitCamera
}

func (r *modelRaster) project(v modelVertex) modelVertex {
	v.vector3 = r.camera.project(v.vector3)
	return v
}
func (r *modelRaster) tri(a, b, c modelVertex, mat modelMaterial) {
	if a.y > b.y {
		a, b = b, a
	}
	if b.y > c.y {
		b, c = c, b
	}
	if a.y > b.y {
		a, b = b, a
	}
	by, cy := b.y-a.y, c.y-a.y
	bx, cx := b.x-a.x, c.x-a.x
	area := bx*cy - cx*by
	if math.Abs(area) < .00001 {
		return
	}
	w, h := int(r.target.width), int(r.target.height)
	top, stop := max(0, int(math.Ceil(a.y))), min(h, int(math.Ceil(c.y)))
	if top >= stop {
		return
	}
	inv := 1. / area
	gx := func(v1, v2 float64) float64 { return (v1*cy - v2*by) * inv }
	gy := func(v1, v2 float64) float64 { return (v2*bx - v1*cx) * inv }
	zx, zy := gx(b.z-a.z, c.z-a.z), gy(b.z-a.z, c.z-a.z)
	lx, ly := gx(b.light-a.light, c.light-a.light), gy(b.light-a.light, c.light-a.light)
	ax, ay := gx(b.cover-a.cover, c.cover-a.cover), gy(b.cover-a.cover, c.cover-a.cover)
	var tex []byte
	tw, th := 1, 1
	if mat.texture != nil && mat.texture.width > 1 && mat.texture.height > 1 {
		tex = mat.texture.pixels
		tw, th = int(mat.texture.width), int(mat.texture.height)
	}
	sx, sy := float64(tw)/artWidth, float64(th)/artHeight
	ux, uy := gx(b.u-a.u, c.u-a.u)*sx, gy(b.u-a.u, c.u-a.u)*sx
	vx, vy := gx(b.v-a.v, c.v-a.v)*sy, gy(b.v-a.v, c.v-a.v)*sy
	ir, ig, ib := int(byte(mat.color>>16)), int(byte(mat.color>>8)), int(byte(mat.color))
	for y := top; y < stop; y++ {
		dy := float64(y) - a.y
		lo := a.x + dy*cx/cy
		var hi float64
		if float64(y) < b.y {
			hi = a.x + dy*bx/by
		} else {
			hi = b.x + (float64(y)-b.y)*(c.x-b.x)/(c.y-b.y)
		}
		if hi < lo {
			lo, hi = hi, lo
		}
		x0, x1 := max(0, int(math.Ceil(lo))), min(w, int(math.Ceil(hi)))
		dx := float64(x0) - a.x
		z := a.z + zx*dx + zy*dy
		u, v := a.u*sx+ux*dx+uy*dy, a.v*sy+vx*dx+vy*dy
		l := a.light + lx*dx + ly*dy
		blend := a.cover + ax*dx + ay*dy
		for k, end := y*w+x0, y*w+x1; k < end; k++ {
			d := uint16((z + 512) * 48)
			if d >= r.depth[k] {
				r.depth[k] = d
				r.pick[k] = mat.pick
				rr, gg, bb := ir, ig, ib
				if len(tex) > 0 {
					var color uint32
					if blend < .999 || mat.inlay != 0 {
						color = textureSample(tex, tw, th, u, v)
						if mat.frontShell {
							color = shellUnderStick(tex, tw, th, u, v, color)
						} else if mat.socket {
							color = rearSocket(u/sx, v/sy, color)
						}
					}
					if blend > 0 && mat.inlay == 0 {
						// The sliver of the case seen end-on in a photo has
						// almost no UV span. An isotropic, low-amplitude dither
						// preserves the matte finish here without smear or moire.
						h := uint32(k) * 2654435761
						h = (h ^ (h >> 15)) * 3266489917
						gray := uint32(74 + (h >> 29))
						color = mixRGB(color, gray*0x010101+0x010102, uint32(min(1., blend+.001)*256))
					}
					if mat.grip != nil {
						r.pick[k] = mat.grip.sample(mat.well, u/sx, v/sy, k, d)
					} else if mat.well != nil {
						color = wellColor(*mat.well, u/sx, v/sy, color)
					}
					bb, gg, rr = int(byte(color)), int(byte(color>>8)), int(byte(color>>16))
				}
				shade := int(256 * l)
				rr, gg, bb = rr*shade>>8, gg*shade>>8, bb*shade>>8
				if mat.inlay != 0 && blend > 0 {
					a := uint32(min(1., blend) * 256)
					col := mixRGB(uint32(rr<<16|gg<<8|bb), mat.inlay, a)
					bb, gg, rr = int(byte(col)), int(byte(col>>8)), int(byte(col>>16))
				}
				o := r.target.pixels[k*4 : k*4+3]
				o[0], o[1], o[2] = byte(min(255, bb)), byte(min(255, gg)), byte(min(255, rr))
			}
			z += zx
			u += ux
			v += vx
			l += lx
			blend += ax
		}
	}
}

func (r *modelRaster) drawShell(shell *modelShell, art *[2]mapArtwork) {
	for i := range shell.grips {
		shell.grips[i].spots = shell.grips[i].spots[:0]
	}
	// Project each shared vertex just once, using a pair of sliding columns.
	var prev, cur [shellRows + 1]modelVertex
	for side, skin := range shell.skin {
		mat := modelMaterial{texture: &art[side].mapBitmap, frontShell: side == 0}
		for i := 0; i <= shellCols; i++ {
			for j := 0; j <= shellRows; j++ {
				n := i*(shellRows+1) + j
				v := skin[n]
				if i > 0 && j > 0 && i < shellCols && j < shellRows {
					dx := skin[n+shellRows+1].z - skin[n-shellRows-1].z
					dy := skin[n+1].z - skin[n-1].z
					v.light *= 1 + .13*math.Tanh((dx*r.camera.right.z+dy*r.camera.down.z)*.7)
				}
				if v.cover > 0 && i > 0 && i < shellCols {
					x0, x1 := skin[n-shellRows-1], skin[n+shellRows+1]
					y0, y1 := skin[n-min(1, j)], skin[n+min(1, shellRows-j)]
					// Across the parting line, use a common surface tangent
					// instead of two unrelated one-sided normals.
					if j == 0 {
						y0 = shell.skin[1-side][n+1]
					} else if j == shellRows {
						y1 = shell.skin[1-side][n-1]
					}
					a, b := vector3{x1.x - x0.x, x1.y - x0.y, x1.z - x0.z}, vector3{y1.x - y0.x, y1.y - y0.y, y1.z - y0.z}
					normal := shoulderUnit(vector3{a.y*b.z - a.z*b.y, a.z*b.x - a.x*b.z, a.x*b.y - a.y*b.x})
					if side == 1 {
						normal = vector3{-normal.x, -normal.y, -normal.z}
					}
					x, y, z := dot3(normal, r.camera.right), dot3(normal, r.camera.down), dot3(normal, r.camera.forward)
					gloss := max(0., .25*x-.76*y+.58*z)
					gloss *= gloss
					gloss *= gloss
					shade := .32 + .75*max(0., -.3*x-.79*y+.48*z) + .31*gloss*gloss
					v.light = interpolate(v.light, skin[n].light*shade, v.cover)
				}
				cur[j] = r.project(v)
				if i == 0 || j == 0 {
					continue
				}
				mat.well = nil
				mat.grip = nil
				mat.socket = side == 1 && v.v < 125 && math.Abs(v.u-400) > 112
				if key := shell.well[side][n]; key != 0 {
					mat.well = &shell.keys[key-1]
					if mat.well.id == "rg-touch" || mat.well.id == "lg-touch" {
						mat.grip = &shell.grips[truth(mat.well.id == "rg-touch")]
					}
				}
				r.tri(prev[j-1], cur[j-1], cur[j], mat)
				r.tri(prev[j-1], cur[j], prev[j], mat)
			}
			prev = cur
		}
	}
}

// Smooth the outline and occlusion edges once per camera change. Trace
// the nearby depth step in its tangent direction to estimate how much
// of each boundary pixel belongs to the case. Leave all interior grain,
// markings, the click buffer and later screen-space text untouched.
func (r *modelRaster) smoothCase() {
	w, h := int(r.target.width), int(r.target.height)
	if w < 3 || h < 3 {
		return
	}
	const jump = 12 * 48
	for y := 1; y < h; y++ {
		for x := 1; x < w; x++ {
			i := y*w + x
			z := int(r.depth[i])
			if d := z - int(r.depth[i-1]); d > jump || d < -jump {
				r.feather(i, i-1, w, min(6, y, h-1-y))
			}
			if d := z - int(r.depth[i-w]); d > jump || d < -jump {
				r.feather(i, i-w, 1, min(6, x, w-1-x))
			}
		}
	}
}

func (r *modelRaster) feather(a, b, stride, n int) {
	if n == 0 {
		return
	}
	mid := (int(r.depth[a]) + int(r.depth[b])) / 2
	if int(r.depth[a]) < mid {
		a, b = b, a
	}
	shift := 0
	for j := 1; j <= n; j++ {
		d := stride * j
		if int(r.depth[a-d]) < mid {
			shift--
		}
		if int(r.depth[a+d]) < mid {
			shift--
		}
		if int(r.depth[b-d]) > mid {
			shift++
		}
		if int(r.depth[b+d]) > mid {
			shift++
		}
	}
	p, q := r.target.pixels[a*4:], r.target.pixels[b*4:]
	u, v := binary.LittleEndian.Uint32(p), binary.LittleEndian.Uint32(q)
	alpha := min(108, max(-108, shift*96/n))
	binary.LittleEndian.PutUint32(p, mixRGB(u, v, uint32(13+max(0, -alpha))))
	binary.LittleEndian.PutUint32(q, mixRGB(v, u, uint32(13+max(0, alpha))))
}

// Rings make real walls and bevels. Face UVs sample the corresponding
// control from the source photo, keeping its printed markings intact.
const ringSteps = 80

type modelRing [ringSteps]modelVertex
type capProfile struct {
	t         mapTarget
	perimeter [ringSteps]outlinePoint
}

// The rear keys taper toward the middle of the shell. Follow their actual
// edges in the rear photograph, separate from the larger 2D click targets.
func paddleProfile(t mapTarget) capProfile {
	side := 1.
	if t.id == "l4" || t.id == "l5" {
		side = -1
	}
	upper := t.id == "r4" || t.id == "l4"
	t.cos, t.sin = 1, 0
	// The tip of the lower key points inwards. Its long outer edge
	// sweeps around the fingertip and the inside edge is much flatter.
	points := []outlinePoint{{5, -30}, {10, -28}, {14, -20}, {15, -8}, {14, 5}, {11, 15}, {6, 24}, {0, 29}, {-6, 29}, {-12, 21}, {-15.5, 8}, {-15.5, -6}, {-11, -17}, {-4, -25}}
	if upper {
		t.x += 3 * side
		points = []outlinePoint{{-1, -29}, {10, -25}, {18, -13}, {20, 0}, {14, 12}, {3, 23}, {-9, 30}, {-16, 26}, {-19, 13}, {-18, -6}, {-12, -22}}
	} else {
		t.x += side
	}
	p := capProfile{t: t}
	count := len(points)
	for i := range p.perimeter {
		f := float64(i*count) / ringSteps
		k := int(f)
		a, b := points[k], points[(k+1)%count]
		s := math.Hypot(b.x-a.x, b.y-a.y) / 3
		c, d := outlineControl(points[(k+count-1)%count], a, b, s), outlineControl(points[(k+2)%count], b, a, s)
		f -= float64(k)
		u := 1 - f
		p.perimeter[i] = outlinePoint{side * (u*u*u*a.x + 3*f*u*u*c.x + 3*f*f*u*d.x + f*f*f*b.x), u*u*u*a.y + 3*f*u*u*c.y + 3*f*f*u*d.y + f*f*f*b.y}
	}
	return p
}

func profileFor(t mapTarget) capProfile {
	switch t.id {
	case "r4", "l4", "r5", "l5":
		return paddleProfile(t)
	}
	p := capProfile{t: t}
	for i := range ringSteps {
		if t.oval {
			s, c := math.Sincos(float64(i) * 2 * math.Pi / ringSteps)
			p.perimeter[i] = outlinePoint{t.rx * c, t.ry * s}
			continue
		}
		// A capsule has two semicircles. Splitting them into four corners
		// duplicates the tips and makes the inset bevel fold across itself.
		if t.radius == t.ry && t.rx > t.ry {
			const half = ringSteps / 2
			s, c := math.Sincos((float64(i%half)/(half-1) - .5) * math.Pi)
			sign := 1.
			if i >= half {
				sign = -1
			}
			p.perimeter[i] = outlinePoint{sign * (t.rx - t.ry + c*t.ry), sign * s * t.ry}
			continue
		}
		const quadrant = ringSteps / 4
		j := i / quadrant
		s, c := math.Sincos((float64(j) + float64(i%quadrant)/(quadrant-1)) * math.Pi / 2)
		x0, y0 := t.rx-t.radius, t.ry-t.radius
		if j == 1 || j == 2 {
			x0 = -x0
		}
		if j >= 2 {
			y0 = -y0
		}
		p.perimeter[i] = outlinePoint{x0 + t.radius*c, y0 + t.radius*s}
	}
	return p
}
func (r *modelRaster) ring(cap *capProfile, j joint, size, height, shade float64, curved bool) modelRing {
	var ring modelRing
	t := cap.t
	for i, p := range cap.perimeter {
		x, y := p.x*size, p.y*size
		light := shade
		if curved {
			light *= 1 - .24*y/t.ry - .13*x/t.rx
		}
		u, v := t.x+x*t.cos-y*t.sin, t.y+x*t.sin+y*t.cos
		ring[i] = r.project(modelVertex{j.at(x, y, height), u, v, light, 0})
	}
	return ring
}
func (r *modelRaster) band(from, to *modelRing, mat modelMaterial) {
	for i := range ringSteps {
		next := (i + 1) % ringSteps
		r.tri(from[i], to[i], to[next], mat)
		r.tri(from[i], to[next], from[next], mat)
	}
}
func (r *modelRaster) disk(rim *modelRing, c modelVertex, mat modelMaterial) {
	for i := range ringSteps {
		r.tri(c, rim[i], rim[(i+1)%ringSteps], mat)
	}
}

// Offset each point along its local normal. A uniformly scaled capsule
// has thin edges on its long sides and wide bands around the ends.
type keyRim struct {
	x, y         float64
	light, shine float64
}

func (r *modelRaster) rimNormals(p *capProfile, j joint) [ringSteps]keyRim {
	var rim [ringSteps]keyRim
	// The short sides of the button roll from the face into the barrel.
	// Compute once per point, then reuse for every ring of that button.
	for i, pt := range p.perimeter {
		a, b := p.perimeter[(i+ringSteps-1)%ringSteps], p.perimeter[(i+1)%ringSteps]
		x, y := b.y-a.y, a.x-b.x
		length := math.Max(1e-9, math.Hypot(x, y))
		if x*pt.x+y*pt.y < 0 {
			length = -length
		}
		x, y = x/length, y/length
		n := vector3{j.right.x*x + j.down.x*y, j.right.y*x + j.down.y*y, j.right.z*x + j.down.z*y}
		sx, sy, sz := dot3(n, r.camera.right), dot3(n, r.camera.down), dot3(n, r.camera.forward)
		light := .85 - .32*sy - .12*sx
		shine := max(0., -.28*sx-.68*sy+.68*sz)
		shine *= shine
		shine *= shine
		shine *= shine
		rim[i] = keyRim{x, y, light, shine}
	}
	return rim
}

type keySection struct {
	inset, height, shade, shine, ink float64
}

func (r *modelRaster) keyRing(p *capProfile, j joint, normals *[ringSteps]keyRim, s keySection, uvScale float64) modelRing {
	var ring modelRing
	t := p.t
	for i, pt := range p.perimeter {
		q := normals[i]
		x, y := pt.x-s.inset*q.x, pt.y-s.inset*q.y
		u, v := t.x+uvScale*(x*t.cos-y*t.sin), t.y+uvScale*(x*t.sin+y*t.cos)
		l := s.shade*(1+(q.light-1)*s.shine) + s.shine*q.shine*.42
		ring[i] = r.project(modelVertex{j.at(x, y, s.height), u, v, l, s.ink})
	}
	return ring
}

func (r *modelRaster) cap(p *capProfile, j joint, material modelMaterial, edge uint32) {
	t := p.t
	normals := r.rimNormals(p, j)
	skirt := modelMaterial{color: 0x1c1d20, pick: material.pick}
	// Keep the original cap markings. Trim the captured black channel
	// outside each key because the physical wall now casts that shadow.
	scale, roll, rise, width := .95, 1., .33, 1.35
	switch t.id {
	case "a", "b", "x", "y":
		skirt.color = 0x0e0f12
		scale, rise, width = .99, 1.68, 1.55
	case "lpad-click", "rpad-click":
		skirt.color = 0x161618
		scale, roll, rise, width = .95, .72, .12, 1.65
	case "l4", "l5", "r4", "r5":
		skirt.color = 0x414246
		scale, roll, rise, width = .975, 1.66, .95, 1.72
	case "guide":
		scale, rise = .96, .77
	case "start", "back", "quick":
		// Shallow keys have a much shorter return than the face buttons.
		roll = .46
	}
	material.inlay = edge
	section := func(s keySection) modelRing {
		if edge == 0 {
			s.ink = 0
		}
		return r.keyRing(p, j, &normals, s, scale)
	}
	// Dark barrel, rolled outer lip, light strip inside the face. The
	// strip stays clear of the case at the bottom of the click stroke.
	prev := section(keySection{.25, -keySkirt, .19, .22, 0})
	for _, s := range [...]keySection{
		{0, -2.2 * roll, .69, .65, 0},
		{.07, -1.22 * roll, .91, .89, 0},
		{.31, -.62 * roll, 1.15, .95, 0},
	} {
		next := section(s)
		r.band(&prev, &next, skirt)
		prev = next
	}
	for _, s := range [...]keySection{
		{.55, -.34 * roll, .88, .46, .13},
		{.91, -.13 * roll, 1.06, .37, .9},
		{.75 + width, -.015 * roll, 1.08, .24, .97},
		{1.24 + width, .11 * rise, 1.06, .12, 0},
		{1.78 + width, .26 * rise, 1.06, .08, 0},
	} {
		next := section(s)
		r.band(&prev, &next, material)
		prev = next
	}
	// The inlay ends at the bevel. Never tint the face or the legend.
	c := r.project(modelVertex{j.at(0, 0, rise), t.x, t.y, 1.05, 0})
	if rise > .6 {
		crown := r.ring(p, j, .56, rise*.81, 1.075, false)
		for i, point := range crown {
			crown[i].u = t.x + (point.u-t.x)*scale
			crown[i].v = t.y + (point.v-t.y)*scale
		}
		r.band(&prev, &crown, material)
		prev = crown
	}
	r.disk(&prev, c, material)
}
