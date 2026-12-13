package standalone

import "math"

func isPaddle(id string) bool {
	return id == "r4" || id == "l4" || id == "r5" || id == "l5"
}

// The exposed face rises out of the housing at rest. Rotating it down
// increases its projected length while the top seam stays fixed. The
// angles are estimates for the rear photograph, independent of mappings.
type leverPose struct {
	top, reach, sideways float64
	trigger              bool
}

func hingedPose(t mapTarget, depth float64) photoPose {
	var l leverPose
	if t.id == "lt" || t.id == "rt" {
		s, c := math.Sincos(.315 * depth)
		l.trigger = true
		l.reach = c + 1.44*s
	} else {
		l.top = 217
		if t.id == "r5" || t.id == "l5" {
			l.top = 296
		}
		// The grip slopes outward. The tip also settles into the dark
		// side of the recess, mirrored on the other handle.
		s, c := math.Sincos(.165 * depth)
		l.reach = c + .42*s
		l.sideways = math.Copysign(.46*s, t.x-artWidth/2)
	}
	arm := t.y - l.hinge(t.x)
	return photoPose{dx: arm * l.sideways, dy: arm * (l.reach - 1), scale: 1, depth: depth, lever: l}
}

func (l leverPose) hinge(x float64) float64 {
	if l.trigger {
		// The seam under L1/R1 curves around the shoulder.
		d := min(x, artWidth-x) - 247
		return 46.3 + .0038*d*d
	}
	return l.top
}

// Fraction of the way from the stationary root to the moving edge,
// measured in the original photo, before projection.
func (l leverPose) fraction(x, y float64) float64 {
	length := 58.
	if l.trigger {
		length = 21
	}
	return min(1., max(0., (y-l.hinge(x))/length))
}

// Use the same inverse projection for the HD texture, rim and picking.
func (p photoPose) source(t mapTarget, x, y float64) (float64, float64) {
	l := p.lever
	if l.reach == 0 {
		return t.x + (x-t.x-p.dx)/p.scale, t.y + (y-t.y-p.dy)/p.scale
	}
	h := l.hinge(x)
	arm := max(0., y-h) / l.reach
	return x - arm*l.sideways, y - arm*(l.reach-1)
}

// As the tip drops, less of the glossy skirt below it is visible.
// Pin the lower edge of the recess so the case and bumper never move.
func (l leverPose) skirt(x, y float64) (sourceY, weight float64) {
	x = min(x, artWidth-x)
	if x <= 186 || x >= 270 {
		return 0, 0
	}
	d := max(0., 240-x)
	lip := 67 + .0057*d*d
	tip := lip + (lip-l.hinge(x))*(l.reach-1)
	floor := 102 - .003*(x-221)*(x-221)
	if y < tip || y >= floor {
		return 0, 0
	}
	f := (y - tip) / (floor - tip)
	// The shoulder narrows toward the bottom of the opening.
	edge := min(x-186-6*f, 270-15*f-x)
	return lip + f*(floor-lip), min(1., max(0., edge/6))
}
