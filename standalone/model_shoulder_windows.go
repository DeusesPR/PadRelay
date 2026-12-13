//go:build padrelay3d

package standalone

import "math"

// Distances are in millimetres. Depth runs from the face towards the
// back. Check the assembled profiles against the top and side views at
// https://gigazine.net/gsc_news/en/20260518-steam-controller/ and the
// exterior dimensions at https://gitlab.steamos.cloud/SteamHardware/SteamController.
// The hinge is inside the case. Its position and angle are estimates.
const (
	shoulderMM    = 3.36
	shoulderY     = 59.
	shoulderDepth = 15.6
	triggerAngle  = .315
	axleDepth     = 20.4
	axleHeight    = 6.6
)

func shoulderBlend(t float64) float64 {
	t = min(1., max(0., t))
	return t * t * (3 - 2*t)
}

// Form the socket in the shell itself. Both halves meet at the mould seam,
// then wrap away from the opening and merge with the photo-textured grips.
// The exposed black skirt below each lip is part of the moving lever.
func shoulderSeat(p vector3, rise, light float64, rear bool) (vector3, float64, float64) {
	x := math.Abs(p.x) / shoulderMM
	if rise > 164 || x >= 69 {
		return p, light, 0
	}
	square := func(t float64) float64 { return t * t }
	band := 1 - shoulderBlend((x-59)/10)
	hump := shoulderBlend((x - 28) / 17)
	bend := .00057*x*x + .0029*square(max(0., x-33)) + .023*square(max(0., x-48))
	heightAt := func(depth float64) float64 {
		return -3.8 + bend + .0105*square(depth-8) + .016*square(max(0., depth-17)) + .008*square(max(0., depth-25))
	}
	span := 15 + 1.5*bend
	end := 4.1
	if rear {
		end = 29.45 + 9.75*hump - 3.75*shoulderBlend((x-52)/12)
		// The grip climbs toward the shoulders at different rates under
		// the inner and outer edges. Rejoin each strip at its own height.
		span = max(14., shoulderY-225+heightAt(end)*shoulderMM-(p.y-rise))
	}
	s := min(1., rise/span)
	depth := interpolate(16.2, end, math.Sin(s*math.Pi*.5))
	roof := heightAt(depth)
	if !rear {
		roof += 2.1 * shoulderBlend((7.6-depth)/3.5)
	}
	// Darken the lip of the opening. The base of the moving skirt
	// continues through this surface so there is no gap at full travel.
	xc := (x - 47.65) / 14.05
	dc := max(0., (11.7-depth)/5.9, (depth-25)/12.5)
	cut := 1.1 - square(xc*xc) - square(dc)
	socket := shoulderBlend(cut / .36)
	roof += socket * max(0., 6.55+.365*(depth-22)-roof)
	// Ease into the vertical wall over the last few millimetres. A
	// hard max here makes a line of nearly coincident triangles at the
	// end of the arc and a visible step in the reflected light.
	run := rise - span
	roof += (run + math.Sqrt(run*run+11)) / (2 * shoulderMM)
	weight := band * (1 - shoulderBlend((rise-span)/15))
	paint := 1 - shoulderBlend((rise-8)/13)
	if rear {
		weight = band * (1 - shoulderBlend((rise-span)/(42+12*hump)))
		paint = 1 - shoulderBlend((rise-19-49*hump+24*shoulderBlend((x-55)/8))/29)
	}
	p.y = interpolate(p.y, shoulderY-225+roof*shoulderMM, weight)
	p.z = interpolate(p.z, (shoulderDepth-depth)*shoulderMM, weight)
	cover := paint * (1 - shoulderBlend((x-60)/8))
	light = interpolate(light, 1-.88*shoulderBlend((cut+.02)/.25), cover)
	return p, light, cover
}

// Roll the socket fillet into the case before projecting the mesh. This
// runs once on entering 3D. Keep the seam common to the two halves and
// never move a button, its pivot or any of the printed details.
func (s *modelShell) finishShell() {
	const step = shellRows + 1
	const rows = 48
	for _, skin := range s.skin {
		for pass := range 5 {
			var prev [rows]modelVertex
			copy(prev[:], skin[:rows])
			for i := 1; i < shellCols; i++ {
				var col [rows]modelVertex
				copy(col[:], skin[i*step:])
				for j := 0; j < rows-1; j++ {
					p := col[j]
					if p.cover <= 0 || math.Abs(p.x) > 69*shoulderMM {
						continue
					}
					a, b := prev[j], skin[(i+1)*step+j]
					k := .21
					if j > 0 {
						k *= p.cover
					}
					y, z, l := a.y+b.y-2*p.y, a.z+b.z-2*p.z, a.light+b.light-2*p.light
					if j > 0 {
						c, d := col[j-1], col[j+1]
						y += c.y + d.y - 2*p.y
						z += c.z + d.z - 2*p.z
						l += c.light + d.light - 2*p.light
					}
					q := &skin[i*step+j]
					q.y += k * y
					q.z += k * z
					if pass < 3 {
						q.light += k * l
					}
				}
				prev = col
			}
		}
	}
	for i := 0; i <= shellCols; i++ {
		front, back := &s.skin[0][i*step], &s.skin[1][i*step]
		back.vector3 = front.vector3
		back.light = front.light
		for j := 1; j < rows; j++ {
			wrapRearGrip(&s.skin[1][i*step+j])
		}
	}
}

// The rear photograph includes a fixed trigger in each socket. Register
// its recess to the lever and keep the grain around it at the same scale
// as the rest of the grip. This is a fixed projection on the moulded case,
// so the texture stays put as the camera turns or the trigger moves.
func wrapRearGrip(p *modelVertex) {
	u := min(p.u, artWidth-p.u)
	if u <= 154 || u >= 306 {
		return
	}
	// Distance down the back, measured in the 800 x 450 artwork.
	v := 94 + .975897*(p.y+131) - .21823*(p.z+61)
	if v < 52 || v > 175 {
		return
	}
	width := shoulderBlend((u-154)/23) * shoulderBlend((306-u)/36)
	weight := width * shoulderBlend((v-52)/26) * shoulderBlend((175-v)/50)
	p.v = interpolate(p.v, v, weight)
	// Never sample the background just outside the sloping silhouette.
	outer := shoulderBlend((179 - u) / 4)
	start := 61 + outer*(19+max(0., 176-u)*1.65)
	exposed := weight * shoulderBlend((v-start)/12)
	p.cover *= 1 - exposed
	p.light = interpolate(p.light, 1, exposed)
}

// The dark reveal follows the rounded opening, including its tighter
// outside corner. Evaluate it per pixel when assembling the static case
// so the narrow, glossy seam never follows individual mesh triangles.
func rearSocket(u, v float64, original uint32) uint32 {
	x := min(u, artWidth-u) - 224
	if x < -49 || x > 57 || v > 109 {
		return original
	}
	y := max(0., (v-66)/41)
	var d float64
	if x < 0 {
		x /= -46.5
		d = 10 * (1 - x*x*x*x - y*y*y*y)
	} else {
		x /= 55
		d = 14 * (1 - x*x*x - y*y*y)
	}
	if d <= -1.6 {
		return original
	}
	// A short return just inside the seam catches the light along the
	// sides. The cavity falls back into shadow behind the moving skirt.
	bevel := shoulderBlend((d-.2)/1.8) * shoulderBlend((8-d)/5)
	level := uint32(5 + (7+15*x)*bevel)
	return mixRGB(original, level*0x010101+0x010102, uint32(256*shoulderBlend((d+1.6)/1.5)))
}

type shoulderKind byte

const (
	bumper shoulderKind = iota
	lever
)

type shoulderPoint struct{ x, depth float64 }
type shoulderVertex struct {
	pos, normal        vector3
	u, v, shade, inlay float64
}

const shoulderSteps = 112

type shoulderBand [shoulderSteps]shoulderVertex
type shoulderShape struct {
	kind  shoulderKind
	rings []shoulderBand
	skirt int
}

func shoulderCenter(k shoulderKind) shoulderPoint {
	if k == bumper {
		return shoulderPoint{47.6, 14}
	}
	return shoulderPoint{48, 32.5}
}
func shoulderTop(k shoulderKind, x, t float64) float64 {
	xx := (x - 42) * (x - 42)
	if k == bumper {
		return -5.8 + xx*(.0135+.000024*xx) + .014*(t-9.9)*(t-9.9)
	}
	// Shallow finger saddle and a turned-up tip, with the outside edge
	// dropping further down the grip than the inside edge.
	return .94 + xx*(.013+.000013*xx) - .0168*(t-34.45)*(t-34.45)
}
func shoulderUnit(v vector3) vector3 {
	l := 1 / math.Sqrt(max(1e-12, dot3(v, v)))
	return vector3{v.x * l, v.y * l, v.z * l}
}

// A rounded triangular trigger surrounds a recessed pivot. The underside
// tapers back into the grip as it descends, leaving a narrow flared tip.
func newShoulder(k shoulderKind) *shoulderShape {
	corners := [16]shoulderPoint{{34.55, 16}, {34.9, 11}, {37, 8.1}, {41, 6.5}, {46, 6.5}, {51, 7}, {56, 7.9}, {59.1, 9.8}, {60.6, 13.5}, {60.8, 17.2}, {59.1, 19.3}, {54, 19.9}, {47, 20.65}, {40, 21.4}, {35.4, 21.7}, {34.55, 20}}
	if k == lever {
		corners = [16]shoulderPoint{{35.2, 28.4}, {34.75, 24.5}, {35.9, 22.95}, {41, 22.4}, {47, 21.75}, {54, 21}, {59.15, 20.5}, {60.58, 21.8}, {60.13, 28.8}, {59.05, 34.1}, {57, 38.9}, {53.1, 42.5}, {48.5, 43.45}, {44, 42.42}, {39.5, 38.77}, {36.7, 33.9}}
	}
	c := shoulderCenter(k)
	type section struct{ size, drop, fold, shade float64 }
	// First the soft contact surface, then the radius around its edge.
	profiles := []section{
		{0, 0, 0, 1}, {.2, 0, 0, 1}, {.4, 0, 0, 1}, {.6, 0, 0, 1}, {.73, 0, 0, 1}, {.8, 0, 0, 1},
		{.86, .015, 0, 1}, {.91, .105, 0, 1}, {.925, .16, 0, 1}, {.95, .32, 0, 1},
		{.966, .493, 0, 1}, {.98, .71, 0, 1}, {.992, .976, 0, 1}, {.998, 1.21, 0, 1},
		{1, 1.67, 0, 1}, {.993, 2.06, 0, .98}, {.976, 2.42, 0, .96},
		{.966, 2.56, .017, .96}, {.959, 2.6, .055, .96}, {.951, 2.6, .095, .94},
		{.946, 2.6, .14, .92}, {.939, 2.6, .2, .91}, {.934, 2.6, .26, .9}, {.93, 2.6, .33, .85},
		{.927, 2.6, .4, .8}, {.924, 2.6, .49, .74}, {.922, 2.6, .58, .66}, {.92, 2.6, .79, .46},
		{.92, 2.6, 1, .28}, {.6, 2.6, 1, .18}, {0, 2.6, 1, .1},
	}
	shape := &shoulderShape{kind: k, rings: make([]shoulderBand, len(profiles))}
	for j := range shoulderSteps {
		const steps = shoulderSteps / 16
		f := float64(j%steps) / steps
		a, b, d, e := corners[(j/steps+15)%16], corners[j/steps], corners[(j/steps+1)%16], corners[(j/steps+2)%16]
		curve := func(a, b, c, d float64) float64 {
			return b + .5*f*((c-a)+f*((2*a-5*b+4*c-d)+f*(3*b-a-3*c+d)))
		}
		edgeX, edgeT := curve(a.x, b.x, d.x, e.x), curve(a.depth, b.depth, d.depth, e.depth)
		for i, h := range profiles {
			x, t := interpolate(c.x, edgeX, h.size), interpolate(c.depth, edgeT, h.size)
			down := shoulderTop(k, x, t) + h.drop
			if k == lever {
				// The leading wall passes behind the bumper. The rear one
				// rolls off the tip into a narrower, glossy bell.
				tail := shoulderBlend((edgeT - 25) / 17)
				root := shoulderBlend((25 - edgeT) / 3)
				// Round the tip in profile as well as in plan. The return
				// surface turns almost vertical just inside the socket.
				down += .67 * shoulderBlend((edgeT-30)/8) * shoulderBlend((h.size-.78)/.215)
				slope := 15.2 + 2.85*shoulderBlend((42.6-x)/3.55)
				fold := min(h.fold, .5*slope/(slope-6.3))
				t -= tail * fold * (slope - (slope-6.3)*fold)
				t += root * .8 * h.fold
				down = interpolate(down, 15.7+.16*(x-48), h.fold)
			} else {
				down = interpolate(down, 11+.12*(x-48), h.fold)
			}
			if h.drop > 1.67 && shape.skirt == 0 {
				shape.skirt = i
			}
			// A narrow strip in the rolled edge. Fade both sides in
			// surface space so the rim foreshortens with the lever.
			ink := shoulderBlend((h.size-.89)/.037) * (1 - shoulderBlend((h.drop-.466)/.285))
			shape.rings[i][j] = shoulderVertex{pos: vector3{x, down, -t}, u: (x - 31) * artWidth / 34, v: (t - 3) * artHeight / 42, shade: h.shade, inlay: ink}
		}
	}
	// Derive the normals from the final surface, including the concave
	// underside. This keeps the highlight attached as the hinge turns.
	sub := func(a, b vector3) vector3 { return vector3{a.x - b.x, a.y - b.y, a.z - b.z} }
	for i, band := range shape.rings {
		for j, a := range band {
			x, t := a.pos.x, -a.pos.z
			n := vector3{(shoulderTop(k, x+.01, t) - shoulderTop(k, x-.01, t)) * 50, -1, (shoulderTop(k, x, t-.01) - shoulderTop(k, x, t+.01)) * 50}
			if i == len(profiles)-1 {
				n = vector3{y: 1}
			} else if profiles[i].drop > 0 {
				along := sub(band[(j+1)%shoulderSteps].pos, band[(j+shoulderSteps-1)%shoulderSteps].pos)
				across := sub(shape.rings[i+1][j].pos, shape.rings[i-1][j].pos)
				n = vector3{along.y*across.z - along.z*across.y, along.z*across.x - along.x*across.z, along.x*across.y - along.y*across.x}
			}
			shape.rings[i][j].normal = shoulderUnit(n)
		}
	}
	return shape
}

type shoulderPose struct {
	sign, sin, cos, press float64
}

func shoulderMotion(right bool, k shoulderKind, pull float64, press bool) shoulderPose {
	p := shoulderPose{sign: -1, cos: 1}
	if right {
		p.sign = 1
	}
	if k == lever {
		p.sin, p.cos = math.Sincos(triggerAngle * pull)
	}
	if k == bumper && press {
		p.press = .88
	}
	return p
}
func (p shoulderPose) vector(q vector3) vector3 {
	return vector3{p.sign * q.x, p.cos*q.y - p.sin*q.z, p.sin*q.y + p.cos*q.z}
}
func (p shoulderPose) at(q vector3) vector3 {
	q.y -= axleHeight
	q.z += axleDepth
	r := p.vector(q)
	return vector3{r.x * shoulderMM, shoulderY - 225 + (r.y+axleHeight+p.press)*shoulderMM, (r.z + shoulderDepth - axleDepth) * shoulderMM}
}
func (p shoulderPose) anchor(k shoulderKind) vector3 {
	a := shoulderCenter(k)
	return p.at(vector3{a.x, shoulderTop(k, a.x, a.depth), -a.depth})
}
func controlShoulder(t mapTarget, pos, active uint64) (shoulderKind, shoulderPose) {
	k := bumper
	if t.id == "rt" || t.id == "lt" {
		k = lever
	}
	right := t.id == "rt" || t.id == "rb"
	return k, shoulderMotion(right, k, float64(triggerPercent(pos, int(truth(right))))/100, active&t.pressed != 0)
}

// Make one small matte material per shoulder. The pad markings sit on
// the contact surface, facing the player looking down at the top edge.
func shoulderFinish(right bool) mapBitmap {
	const w, h = 408, 504
	b := mapBitmap{width: w, height: h, pixels: make([]byte, 4*w*h)}
	ink := newMapBitmap(0, 128, 76)
	if ink.dc != 0 {
		defer ink.close()
	}
	style := editorStyle{scale: 188}
	font := style.typeface("Segoe UI", 47, 700)
	if font != 0 {
		defer mapDeleteObject.Call(font)
	}
	for k := 0; k < w*h; k++ {
		seed := uint32(k) * 2654435761
		seed ^= seed >> 13
		val := byte(56 + ((seed * 2246822519) >> 29))
		b.pixels[k*4], b.pixels[k*4+1], b.pixels[k*4+2] = val+2, val+1, val
	}
	if font == 0 || ink.dc == 0 {
		return b
	}
	for i, code := range []string{"1", "2"} {
		side := "L"
		if right {
			side = "R"
		}
		clear(ink.pixels)
		textAt(ink.dc, font, editorRect{0, 0, 128, 76}, 0xffffff, side+code, 1)
		mapGdiFlush.Call()
		for y := range 76 {
			for x := range 128 {
				alpha := int(ink.pixels[4*(128*y+x)+1])
				dx := x - 64
				if !right {
					dx = -dx
				}
				k := 4 * ((166+124*i-y+38)*w + 111 + dx)
				for c := range 3 {
					b.pixels[k+c] = byte((int(b.pixels[k+c])*(255-alpha) + alpha*20) / 255)
				}
			}
		}
	}
	return b
}
func (r *modelRaster) shoulder(shape *shoulderShape, p shoulderPose, texture *mapBitmap, pick byte, accent uint32) {
	var rings [2]shoulderBandScreen
	for i := range shape.rings {
		cur := &rings[i&1]
		mat := modelMaterial{texture: texture, pick: pick, inlay: accent}
		if i >= shape.skirt {
			mat = modelMaterial{color: 0x343437, pick: pick}
		}
		for idx, a := range shape.rings[i] {
			n := p.vector(a.normal)
			x, y, z := dot3(n, r.camera.right), dot3(n, r.camera.down), dot3(n, r.camera.forward)
			diffuse := max(0., -.23*x-.82*y+.51*z)
			soft := max(0., .64*x-.57*y+.51*z)
			key := max(0., -.32*x-.58*y+.75*z)
			key *= key
			key *= key
			key *= key
			bounce := max(0., .74*x-.24*y+.62*z)
			bounce *= bounce
			bounce *= bounce
			bounce *= bounce
			light := (.22 + .84*diffuse + .22*soft + .9*key*key + .43*bounce*bounce + .25*max(0., z)) * a.shade
			if i >= shape.skirt {
				window := max(0., .42*x+.46*y+.78*z)
				window *= window
				window *= window
				window *= window
				window *= window
				// Glossy return below the matte finger pad.
				strip := max(0., -.38*x+.67*y+.637*z)
				strip *= strip
				strip *= strip
				strip *= strip
				strip *= strip
				light = (.21 + .32*diffuse + 2.75*key*key*key + 1.85*bounce*bounce + 2.15*window + 3.1*strip*strip*strip) * a.shade
			}
			alpha := 0.
			if accent != 0 {
				alpha = a.inlay * (.88 + .12*diffuse)
			}
			cur[idx] = r.project(modelVertex{p.at(a.pos), a.u, a.v, light, alpha})
		}
		if i == 0 {
			continue
		}
		from := &rings[(i-1)&1]
		for k := range shoulderSteps {
			next := (k + 1) % shoulderSteps
			r.tri(from[k], cur[k], cur[next], mat)
			r.tri(from[k], cur[next], from[next], mat)
		}
	}
}

type shoulderBandScreen [shoulderSteps]modelVertex

// Cache each lever independently. A moving R2 does not retessellate
// L2 or either bumper. Retain supersampled depth so they occlude correctly.
type shoulderLayer struct {
	patch         modelPatch
	camera        orbitCamera
	pose          shoulderPose
	edge          uint32
	width, height int32
	ready         bool
}

func (m *modelMap) drawShoulder(t mapTarget, pick byte, edge uint32) {
	v := m.model
	k, p := controlShoulder(t, m.position, m.active)
	r := &v.raster
	layer := &v.shoulderLayers[2*int(k)+int(truth(p.sign > 0))]
	if !layer.ready || layer.camera != r.camera || layer.pose != p || layer.edge != edge || layer.width != r.target.width || layer.height != r.target.height {
		shape := v.shoulders[k]
		x0, y0, x1, y1 := 1e9, 1e9, -1e9, -1e9
		for i := range shape.rings {
			for _, a := range shape.rings[i] {
				q := r.camera.project(p.at(a.pos))
				x0, y0 = min(x0, q.x), min(y0, q.y)
				x1, y1 = max(x1, q.x), max(y1, q.y)
			}
		}
		layer.ready = false
		if !layer.patch.region(r, int(x0)-2, int(y0)-2, int(x1)+3, int(y1)+3) {
			return
		}
		layer.patch.r.shoulder(shape, p, &v.shoulderSkin[truth(p.sign > 0)], pick, edge)
		layer.camera, layer.pose, layer.edge = r.camera, p, edge
		layer.width, layer.height = r.target.width, r.target.height
		layer.ready = true
	}
	layer.patch.resolve(r, pick)
}

// The charging port lies along the seam between the two shoulders.
// Give it a separate lip so it stays registered through camera rotation.
func (dst *modelRaster) drawShoulderSeam(s *modelShell, patch *modelPatch) {
	// Keep the parting line continuous even when viewed nearly edge-on.
	c := dst.camera
	center := s.skin[0][(shellCols/2)*(shellRows+1)].vector3
	pos := c.project(center)
	dx := int(math.Ceil(c.scale*(34*shoulderMM*math.Abs(c.right.x)+7))) + 2
	dy := int(math.Ceil(c.scale*(34*shoulderMM*math.Abs(c.down.x)+9))) + 2
	if !patch.region(dst, int(pos.x)-dx, int(pos.y)-dy, int(pos.x)+dx, int(pos.y)+dy) {
		return
	}
	r := &patch.r
	var prev [2]modelVertex
	for i := range s.columns {
		q := s.skin[0][i*(shellRows+1)].vector3
		if math.Abs(q.x) > 34*shoulderMM {
			continue
		}
		q.y -= .27
		edge := [2]modelVertex{
			r.project(modelVertex{vector3: q.plus(vector3{0, -.14, .76}), light: .8}),
			r.project(modelVertex{vector3: q.plus(vector3{0, .14, -.76}), light: 1.2}),
		}
		if prev[0].light > 0 {
			mat := modelMaterial{color: 0x17181b}
			r.tri(prev[0], prev[1], edge[1], mat)
			r.tri(prev[0], edge[1], edge[0], mat)
		}
		prev = edge
	}
	center.y -= .84
	j := joint{center, vector3{x: 1}, vector3{0, .172, -1}, vector3{0, -1, -.172}}
	opening := profileFor(mapTarget{rx: 5.04 * shoulderMM, ry: 1.88 * shoulderMM, radius: 1.78 * shoulderMM, cos: 1})
	edge := r.ring(&opening, j, 1, -.43, .63, true)
	for _, part := range [...]struct {
		size, height, shade float64
		color               uint32
	}{
		{.97, .03, .92, 0x1c1e21}, {.93, .28, 1, 0x101012}, {.88, .33, 1.1, 0xa9a19a}, {.83, .12, .7, 0x968f86},
	} {
		next := r.ring(&opening, j, part.size, part.height, part.shade, true)
		r.band(&edge, &next, modelMaterial{color: part.color})
		edge = next
	}
	r.disk(&edge, r.project(modelVertex{vector3: center, light: 1}), modelMaterial{color: 0x070708})
	tab := profileFor(mapTarget{rx: 3.1 * shoulderMM, ry: .34 * shoulderMM, radius: .3 * shoulderMM, cos: 1})
	inner := r.ring(&tab, j, 1, .44, 1, true)
	r.disk(&inner, r.project(modelVertex{vector3: j.at(0, 0, .44), light: 1}), modelMaterial{color: 0x535052})
	patch.resolve(dst, 0)
}
