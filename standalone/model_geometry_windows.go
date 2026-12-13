//go:build padrelay3d

package standalone

import "math"

// Model space is centered at the controller, +z toward the front, +y down.
// Each longitudinal strip pairs the measured outlines in the two photos.
// Thickness and hinge locations are estimates, not factory CAD dimensions.
type vector3 struct{ x, y, z float64 }

func (v vector3) plus(w vector3) vector3 { return vector3{v.x + w.x, v.y + w.y, v.z + w.z} }
func (v vector3) rotateX(a float64) vector3 {
	s, c := math.Sincos(a)
	return vector3{v.x, c*v.y - s*v.z, s*v.y + c*v.z}
}
func (v vector3) rotateY(a float64) vector3 {
	s, c := math.Sincos(a)
	return vector3{c*v.x + s*v.z, v.y, c*v.z - s*v.x}
}

type modelVertex struct {
	vector3
	u, v, light, cover float64
}
type shellColumn struct{ frontTop, frontBottom, rearTop, rearBottom float64 }

const shellCols = 216
const shellRows = 108
const halfWidth = 266.0
const rearScale = 282.0 / halfWidth

type modelShell struct {
	columns [shellCols + 1]shellColumn
	skin    [2][]modelVertex
	well    [2][]byte
	keys    []mapTarget
	grips   [2]gripMask
}

func sectionAt(points []outlinePoint, x float64) (float64, float64) {
	lo, hi := float64(artHeight), 0.
	a := points[len(points)-1]
	for _, b := range points {
		if (a.x <= x && b.x > x) || (b.x <= x && a.x > x) {
			y := a.y + (x-a.x)*(b.y-a.y)/(b.x-a.x)
			lo, hi = min(lo, y), max(hi, y)
		}
		a = b
	}
	if lo > hi {
		return 318, 326
	}
	return lo, hi
}

func interpolate(a, b, f float64) float64 { return a + (b-a)*f }
func (s *modelShell) section(x float64) shellColumn {
	k := max(0., min(float64(shellCols), (x+halfWidth)*shellCols/(2*halfWidth)))
	i := min(int(k), shellCols-1)
	f := k - float64(i)
	a, b := s.columns[i], s.columns[i+1]
	return shellColumn{interpolate(a.frontTop, b.frontTop, f), interpolate(a.frontBottom, b.frontBottom, f), interpolate(a.rearTop, b.rearTop, f), interpolate(a.rearBottom, b.rearBottom, f)}
}

// Distance to the actual outline gives continuous bevels at the handles
// and the hollow under the center, including nearly vertical edges.
type shellSegment struct{ x, y, dx, dy, inv float64 }

func shellSegments(path []outlinePoint) []shellSegment {
	segments := make([]shellSegment, 0, len(path))
	a := path[len(path)-1]
	for _, b := range path {
		dx, dy := b.x-a.x, b.y-a.y
		if l := dx*dx + dy*dy; l > 0 {
			segments = append(segments, shellSegment{a.x, a.y, dx, dy, 1 / l})
		}
		a = b
	}
	return segments
}

var shellPerimeter = shellSegments(outlinePath(frontOutline))

func edgeDepth(x, y float64) float64 {
	return outlineDepth(shellPerimeter, x, y)
}
func outlineDepth(segments []shellSegment, x, y float64) float64 {
	d2 := 40. * 40.
	for _, s := range segments {
		u, v := x-s.x, y-s.y
		t := max(0., min(1., (u*s.dx+v*s.dy)*s.inv))
		u -= t * s.dx
		v -= t * s.dy
		d2 = min(d2, u*u+v*v)
	}
	return math.Sqrt(d2)
}
func shellPoint(x, y, sign, depth float64) vector3 {
	flank := max(0., min(1., (math.Abs(x)-113)/85))
	flank = flank * flank * (3 - 2*flank)
	lower := max(0., min(1., (y-155)/250))
	grip := flank * lower
	radius := 26 + 10*grip
	if sign < 0 {
		// The back wraps more tightly around the inside of each handle.
		// Carry the flat mounting land under the bottom of R5/L5 before
		// rolling off to the seam, including the view along the grip.
		inside := shoulderBlend((math.Abs(x)-112)/36) * shoulderBlend((211-math.Abs(x))/39)
		lowerKey := shoulderBlend((y-270)/55) * shoulderBlend((403-y)/48)
		radius = interpolate(radius, 17, inside*lowerKey)
	}
	bevel := 1 - min(1., depth/radius)
	thickness := (38 + 8*flank + 10*grip - 4*lower) * math.Sqrt(max(0., 1-bevel*bevel))
	return vector3{x, y - 225, sign*thickness - 27*grip}
}
func newModelShell() *modelShell {
	s := new(modelShell)
	front, back := outlinePath(frontOutline), outlinePath(rearOutline)
	for i := range s.columns {
		x := (float64(i)*2/shellCols - 1) * halfWidth
		lo, hi := sectionAt(front, 400+x)
		rlo, rhi := sectionAt(back, 400-x*rearScale)
		s.columns[i] = shellColumn{lo, hi, rlo, rhi}
	}
	// Use the same curved outline as sectionAt. A chord between control
	// points would cut through the grip at every change of direction.
	var depths [shellRows + 1]float64
	near := make([]shellSegment, 0, len(shellPerimeter))
	for side := range 2 {
		s.skin[side] = make([]modelVertex, (shellRows+1)*(shellCols+1))
	}
	for i, c := range s.columns {
		x := (float64(i)*2/shellCols - 1) * halfWidth
		near = near[:0]
		for _, line := range shellPerimeter {
			if math.Abs(line.x-400-x) < 40+math.Abs(line.dx) {
				near = append(near, line)
			}
		}
		for j := 1; j < shellRows && i != 0 && i != shellCols; j++ {
			t := (1 - math.Cos(math.Pi*float64(j)/shellRows)) / 2
			depths[j] = outlineDepth(near, 400+x, interpolate(c.frontTop, c.frontBottom, t))
		}
		for side := range 2 {
			sign := 1. - 2*float64(side)
			mesh := s.skin[side]
			for j := 0; j <= shellRows; j++ {
				t := (1 - math.Cos(math.Pi*float64(j)/shellRows)) / 2
				y := interpolate(c.frontTop, c.frontBottom, t)
				d := depths[j]
				if j == 0 || i == 0 || j == shellRows || i == shellCols {
					d = 0
				}
				q := shellPoint(x, y, sign, d)
				u, v := 400+x, y
				if side != 0 {
					u, v = 400-x*rearScale, interpolate(c.rearTop, c.rearBottom, t)
				}
				light := 0.22 + 0.78*min(1., d/10)
				q, light, cover := shoulderSeat(q, y-c.frontTop, light, side != 0)
				// The photograph sees only a sliver of the side wall.
				// Fade to the moulded plastic there instead of stretching
				// the last column of the photo across the whole bevel.
				edge := (1 - shoulderBlend(d/8)) * (1 - cover)
				light = interpolate(light, .58, edge)
				cover += edge
				// Inset the texture coordinates just inside the silhouette.
				// The side seam is shared by the two halves of the mesh.
				u = 400 + (u-400)*.993
				v += 1.65 * (1 - 2*t)
				mesh[i*(shellRows+1)+j] = modelVertex{q, u, v, light, cover}
			}
		}
	}
	s.finishShell()
	return s
}
func (s *modelShell) surface(x, y float64, rear bool) vector3 {
	x -= 400
	sign := 1.
	if rear {
		sign = -1
		x = -x / rearScale
		c := s.section(x)
		y = interpolate(c.frontTop, c.frontBottom, (y-c.rearTop)/(c.rearBottom-c.rearTop))
	}
	return shellPoint(x, y, sign, edgeDepth(x+400, y))
}

type orbitCamera struct {
	yaw, pitch           float64
	right, down, forward vector3
	cx, cy, scale        float64
}

func (c *orbitCamera) set(photo mapRect, rear bool) {
	sy, cy := math.Sincos(c.yaw)
	sp, cp := math.Sincos(c.pitch)
	sign := 1.
	if rear {
		sign = -1
	}
	c.right = vector3{sign * cy, 0, sign * sy}
	c.down = vector3{-sign * sy * sp, cp, sign * cy * sp}
	c.forward = vector3{-sign * sy * cp, -sp, sign * cy * cp}
	c.cx = float64(photo.left+photo.right) * .5
	c.cy = float64(photo.top+photo.bottom) * .5
	c.scale = float64(photo.height()) / artHeight
}
func dot3(a, b vector3) float64 { return a.x*b.x + a.y*b.y + a.z*b.z }
func (c *orbitCamera) project(q vector3) vector3 {
	return vector3{c.cx + c.scale*dot3(q, c.right), c.cy + c.scale*dot3(q, c.down), dot3(q, c.forward)}
}

// Each cap has a local frame. The two triggers pivot about an axle above
// the finger. The stick cap, shaft and rim tip about one ball joint.
type joint struct {
	center, right, down, normal vector3
}

func (j joint) at(x, y, z float64) vector3 {
	return vector3{j.center.x + x*j.right.x + y*j.down.x + z*j.normal.x,
		j.center.y + x*j.right.y + y*j.down.y + z*j.normal.y,
		j.center.z + x*j.right.z + y*j.down.z + z*j.normal.z}
}

// Mount each rear key tangent to the curved handle. Its outer edge stays
// fixed as the finger pushes the inner edge into the grip.
func paddleJoint(at vector3, pressed bool) joint {
	// Center the moving part in its opening. The photographed legend
	// is offset towards the inside edge of the raised face.
	at.x += math.Copysign(3., at.x)
	at.y -= 1.65
	z := func(x, y float64) float64 {
		return shellPoint(at.x+x, at.y+225+y, -1, 40).z
	}
	dx, dy := (z(1, 0)-z(-1, 0))*.5, (z(0, 1)-z(0, -1))*.5
	// The lower button sits on the foreshortened inside of the handle.
	height := 1.
	if at.y > 50 {
		height = .99
	}
	at.z = z(0, 0) - 7.5
	j := joint{at, vector3{-1.04, 0, -1.04 * dx}, vector3{0, height, dy * height}, vector3{dx, dy, -1}}
	if pressed {
		arm := math.Copysign(23, at.x)
		angle := math.Copysign(.105, arm)
		offset := vector3{-arm, 0, -arm * dx}.rotateY(angle)
		j.center = at.plus(vector3{arm, 0, arm * dx}).plus(offset)
		j.right, j.down, j.normal = j.right.rotateY(angle), j.down.rotateY(angle), j.normal.rotateY(angle)
	}
	return j
}

func jointFor(t mapTarget, at vector3, rear bool, active, pos uint64, sticks uint32) joint {
	sign := 1.
	if rear {
		sign = -1
	}
	side := 0
	if t.id == "rt" || t.id == "rs" {
		side = 1
	}
	pressed := active&t.pressed != 0
	sink := 0.
	if pressed {
		sink = 5
	}
	lever := vector3{0, 0, 5.75 - sink*.85}
	switch t.id {
	case "rt", "lt", "rb", "lb":
		kind, pose := controlShoulder(t, pos, active)
		center := pose.anchor(kind)
		if !rear && kind == bumper {
			center = pose.at(vector3{47.6, shoulderTop(bumper, 47.6, 10), -10})
		}
		return joint{center, vector3{x: sign}, pose.vector(vector3{y: 1}), pose.vector(vector3{z: sign})}
	case "ls", "rs":
		x, y := stickDeflection(sticks, side)
		return stickJoint(at, x, y, pressed)
	case "lpad-click", "rpad-click":
		lever.z = 3.8 - sink*.54
	case "r4", "r5", "l4", "l5":
		return paddleJoint(at, pressed)
	case "lg-touch", "rg-touch":
		lever.z = 1
	}
	rotate := func(v vector3) vector3 {
		v.x *= sign
		v.z *= sign
		return v
	}
	return joint{at.plus(rotate(lever)), rotate(vector3{t.cos, t.sin, 0}), rotate(vector3{-t.sin, t.cos, 0}), rotate(vector3{0, 0, 1})}
}

// Keep the complete case, stick caps and raised trigger tips inside the
// usable viewport, including when inspecting from a steep angle.
func (c *orbitCamera) fit(shell *modelShell) {
	lo, hi := 1e9, -1e9
	for _, skin := range shell.skin {
		for i := 0; i < len(skin); i += 3 {
			y := dot3(skin[i].vector3, c.down)
			lo, hi = min(lo, y), max(hi, y)
		}
	}
	c.scale *= min(1., 384/(hi-lo+16))
	c.cy -= c.scale * ((lo+hi)*.5 + 5)
}
