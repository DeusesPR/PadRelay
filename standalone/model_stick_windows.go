//go:build padrelay3d

package standalone

import "math"

// The two thumb rests are 46 mm apart. Exterior dimensions (mm) measured
// against Valve's Steam Controller reference, SC_solid_stp_20260429:
// https://gitlab.steamos.cloud/SteamHardware/SteamController
// The surface of the socket lip is z=0. The internal stop and click
// stroke are estimates. All geometry below is generated here.
const (
	stickMM     = 158.6 / 46
	stickY      = 152.4
	bezelHeight = 3.15
	pivotDepth  = 10.55
	cupHeight   = 7.19
	stickThrow  = 0.345 // radians
	clickStroke = .55
)

func stickX(right bool) float64 {
	if right {
		return 400 + 23*stickMM
	}
	return 400 - 23*stickMM
}

// A single rotation about the axis perpendicular to the throw keeps the
// shaft on its ball center. Sequential Euler angles twist at the corners.
func stickJoint(origin vector3, x, y float64, pressed bool) joint {
	pivot := origin.plus(vector3{z: (bezelHeight - pivotDepth) * stickMM})
	j := joint{center: pivot, right: vector3{x: 1}, down: vector3{y: 1}, normal: vector3{z: 1}}
	if radius := math.Hypot(x, y); radius > 0 {
		x, y = x/radius, y/radius
		s, c := math.Sincos(stickThrow * min(1., radius))
		k := (c - 1) * x * y
		j.right = vector3{1 + (c-1)*x*x, k, -s * x}
		j.down = vector3{k, 1 + (c-1)*y*y, -s * y}
		j.normal = vector3{s * x, s * y, c}
	}
	h := cupHeight + pivotDepth
	if pressed {
		h -= clickStroke
	}
	j.center = j.at(0, 0, h*stickMM)
	return j
}

// Only the 3D front shell needs the material hidden behind the photographed
// thumbsticks. Continue the case grain and horizontal panel seam from either
// side of the sockets. Leave the original photo and control UVs untouched.
func shellUnderStick(tex []byte, w, h int, u, v float64, original uint32) uint32 {
	y := v * (artHeight / float64(h))
	if y < 105 || y > 193 {
		return original
	}
	x := u * (artWidth / float64(w))
	center := stickX(x > 400)
	dx := x - center
	if math.Abs(dx) > 39 {
		return original
	}
	well := dx*dx + (y-stickY)*(y-stickY)
	cap := dx*dx + (y-141)*(y-141)
	blend := min(1., max((39*39-well)/140, (35*35-cap)/196))
	if blend <= 0 {
		return original
	}
	// Sample the clear strip between the guide button and the socket.
	// The outer strips also contain the D-pad, X button and trackpads.
	sign := 1.
	if center > 400 {
		sign = -1
	}
	span := 40 + math.Abs(math.Mod(dx+42, 28)-14)
	donor := textureSample(tex, w, h, (center+sign*span)*float64(w)/artWidth, v)
	fade := min(1., max(0., (168-y)*.15))
	shade := interpolate(.97, .89+dx*sign*.002, fade)
	patch := mixRGB(0, donor, uint32(256*shade))
	return mixRGB(original, patch, uint32(blend*256))
}

// A tile of fine staggered grip dimples, wrapped around the rubber lip.
// It is made once when 3D is enabled and shared by both sticks.
func gripTexture() mapBitmap {
	const w, h = 80*6 + 1, 5*6 + 1
	tex := mapBitmap{width: w, height: h, pixels: make([]byte, 4*w*h)}
	for row := range h {
		for col := range w {
			x := float64(col%6) * math.Pi / 3
			y := float64(row%12) * math.Pi / 6
			light := .5 + .5*math.Cos(x)*math.Cos(y)
			value := byte(11 + 37*light*light)
			i := 4 * (row*w + col)
			tex.pixels[i], tex.pixels[i+1], tex.pixels[i+2] = value+2, value+1, value
		}
	}
	return tex
}

const stickSides = 80

type stickRing [stickSides + 1]modelVertex

var stickCircle = func() (points [stickSides + 1]outlinePoint) {
	for i := range stickSides {
		s, c := math.Sincos(2 * math.Pi * float64(i) / stickSides)
		points[i] = outlinePoint{c, s}
	}
	points[stickSides] = points[0]
	return
}()

type stickFinish uint8

const (
	stickPlastic stickFinish = iota
	stickCase
	stickBall
	stickStem
	stickGrip
	stickCup
)

// A lathe described by successive cross sections in millimeters. The first
// and last vertices share a position but have different grip UVs at the seam.
type stickSurface struct {
	r                   *modelRaster
	frame               joint
	photo, grip         *mapBitmap
	photoX              float64
	pick                byte
	rings               [2]stickRing
	n                   int
	right, down, normal float64
	axis                vector3
	sin, cos            float64
}

func (p *stickSurface) begin(r *modelRaster, frame joint) {
	p.r, p.frame, p.n = r, frame, 0
	key := func(v vector3) float64 {
		return -.34*dot3(v, r.camera.right) - .64*dot3(v, r.camera.down) + .69*dot3(v, r.camera.forward)
	}
	p.right, p.down, p.normal = key(frame.right), key(frame.down), key(frame.normal)
}
func (p *stickSurface) ring(radius, height, light, contrast float64, color uint32, finish stickFinish, detail float64) {
	r := p.r
	cur := &p.rings[p.n&1]
	mat := modelMaterial{color: color, pick: p.pick}
	switch finish {
	case stickCase:
		mat.frontShell = true
		mat.texture = p.photo
	case stickCup:
		mat.texture = p.photo
	case stickGrip:
		mat.texture = p.grip
	}
	for i, dir := range stickCircle {
		x, y := radius*stickMM*dir.x, radius*stickMM*dir.y
		a := p.frame.at(x, y, height*stickMM)
		l := max(.08, light+contrast*(dir.x*p.right+dir.y*p.down))
		var u, v float64
		switch finish {
		case stickCase:
			u, v = p.photoX+x, stickY+y
			// The chamfer catches a narrow reflection on its lower arc.
			highlight := max(0., dir.y*.98-dir.x*.19)
			highlight *= highlight
			l += detail * highlight * highlight
		case stickBall:
			// Dim the part of the dome occluded by the tilting thumb rest.
			nx, ny, nz := dir.x*radius/12.35, dir.y*radius/12.35, (height+pivotDepth)/12.35
			cover := nx*p.axis.x + ny*p.axis.y + nz*p.axis.z
			exposed := min(1., max(0., (1-cover)*5))
			view := r.camera.forward
			reflection := max(0., nx*(view.x+p.right)+ny*(view.y+p.down)+nz*(view.z+p.normal))
			reflection *= reflection
			l *= .23 + exposed*(.38+.145*reflection*reflection)
		case stickStem:
			// A thin reflected band across the exposed side of the stem.
			cross := dir.x*dot3(p.frame.right, r.camera.right) + dir.y*dot3(p.frame.down, r.camera.right)
			glint := max(0., 1-3*(cross+.47)*(cross+.47))
			glint *= glint
			l += detail * glint * glint
		case stickGrip:
			tex := p.grip
			u = (.5 + float64(i)*float64(tex.width-1)/stickSides) * artWidth / float64(tex.width)
			v = (.5 + detail*float64(tex.height-1)) * artHeight / float64(tex.height)
		case stickCup:
			// Only the recessed contact surface uses pixels from the thumb rest.
			u, v = p.photoX+(x*p.cos-y*p.sin)*.963, 138.3+(y*p.cos+x*p.sin)*.88
		}
		cover := 0.
		if finish == stickCase {
			// Continue the shell finish around the rolled lip where a
			// narrow strip of the photograph would stretch vertically.
			cover = .78 * shoulderBlend((11.05-radius)/1.12)
			l *= 1 - .13*cover
		}
		cur[i] = r.project(modelVertex{a, u, v, l, cover})
	}
	if p.n > 0 {
		prev := &p.rings[(p.n-1)&1]
		for i := range stickSides {
			r.tri(prev[i], prev[i+1], cur[i], mat)
			r.tri(cur[i], prev[i+1], cur[i+1], mat)
		}
	}
	p.n++
}

func socketFrame(origin vector3) joint {
	return joint{center: origin.plus(vector3{z: bezelHeight * stickMM}), right: vector3{x: 1}, down: vector3{y: 1}, normal: vector3{z: 1}}
}
func (r *modelRaster) drawSocket(origin vector3, photo *mapBitmap, pick byte) {
	p := stickSurface{photo: photo, photoX: stickX(origin.x > 0), pick: pick}
	p.begin(r, socketFrame(origin))
	// The socket meets the case flush and continues the panel texture.
	// Its stationary spherical dust cover shares the stem's pivot point.
	p.ring(11.04, -3.55, 1, 0, 0, stickCase, 0)
	p.ring(10.97, -2.8, .97, .08, 0, stickCase, 0)
	p.ring(10.76, -1.55, .68, .19, 0, stickCase, 0.65)
	p.ring(10.26, -.56, .49, .15, 0, stickCase, 1.07)
	p.ring(9.8, -.12, .35, .12, 0, stickCase, 0.44)
	p.ring(9.46, 0, .32, .09, 0, stickCase, 0.12)
	p.ring(9.1, -.13, .19, .05, 0, stickCase, 0)
	p.ring(8.96, -.5, .23, .12, 0x28282a, stickPlastic, 0)
	p.ring(8.96, -2.45, .13, -.1, 0x252627, stickPlastic, 0)
}
func (r *modelRaster) drawStick(origin vector3, pose joint, photo, grip *mapBitmap, patch *modelPatch, pick byte, edge uint32, pressed bool) {
	p := stickSurface{photo: photo, grip: grip, photoX: stickX(origin.x > 0), pick: pick, axis: pose.normal}
	p.begin(r, socketFrame(origin))
	for _, radius := range [...]float64{8.96, 8.5, 7.9, 7.4, 6.8, 6, 4.75, 3, 1.5, 0} {
		z := math.Sqrt(12.35*12.35-radius*radius) - pivotDepth
		light := .32 + .08*math.Exp(-1.2*(radius-7.6)*(radius-7.6))
		if radius > 8.5 {
			light = .12
		}
		p.ring(radius, z, light, light*.46, 0x262728, stickBall, 0)
	}
	// The stem, rolled grip and concave thumb rest all use the same frame.
	if !patch.begin(r, pose.center) {
		return
	}
	pose.center = pose.at(0, 0, -cupHeight*stickMM)
	p.begin(&patch.r, pose)
	// The brushed metal highlight responds to the angle of the face.
	p.sin, p.cos = math.Sincos(.62 * dot3(pose.normal, r.camera.right))
	const stem = 0x292a2b
	p.ring(4.75, -2, .36, .21, stem, stickPlastic, 0)
	p.ring(4.75, .85, .33, .22, stem, stickStem, .18)
	p.ring(4.75, 1.2, .55, .26, stem, stickStem, .61)
	p.ring(4.75, 2.7, .46, .29, stem, stickStem, .48)
	p.ring(4.75, 3.73, .27, .15, stem, stickPlastic, 0)
	p.ring(6.64, 3.9, .17, .1, stem, stickPlastic, 0)
	p.ring(7.36, 4.09, .33, .17, stem, stickPlastic, 0)
	p.ring(8.05, 4.58, .41, .27, stem, stickPlastic, 0)
	for i := range 11 {
		t := float64(i) / 10
		s, c := math.Sincos(-.76 + t*1.88)
		light := .5 + .72*t + .36*p.normal*s
		p.ring(6.45+2.2*c, 6.09+2.2*s, light, 1.08*c, 0, stickGrip, t)
	}
	trim := uint32(0x343538)
	glow, contrast := 1.12, .47
	if edge != 0 {
		trim, glow, contrast = edge, .74, .10
		if pressed {
			glow = 1.01
		}
	}
	p.ring(7.40, 8.071, .62, .1, 0x27282a, stickPlastic, 0)
	p.ring(7.31, 8.10, glow*.71, contrast*.65, trim, stickPlastic, 0)
	p.ring(7.09, 8.17, glow, contrast, trim, stickPlastic, 0)
	p.ring(6.83, 8.14, glow*.93, contrast, trim, stickPlastic, 0)
	p.ring(6.74, 8.13, .75, .1, 0x303133, stickPlastic, 0)
	p.ring(6.51, 8.09, 1.05, -.27, 0x48494a, stickPlastic, 0)
	p.ring(6.26, 7.82, .86, -.39, 0x3a3b3d, stickPlastic, 0)
	p.ring(6.245, 7.69, .58, -.25, 0x28282a, stickPlastic, 0)
	p.ring(6.23, 7.68, .73, -.17, 0x242426, stickPlastic, 0)
	p.ring(6.22, 7.68, .73, -.17, 0, stickCup, 0)
	for _, radius := range [...]float64{6.15, 5.9, 5.1, 4, 2.7, 1.4, 0} {
		height := 46.49 - math.Sqrt(39.3*39.3-radius*radius)
		p.ring(radius, height, .855+.28*p.normal, -.014*radius, 0, stickCup, 0)
	}
	patch.resolve(r, pick)
}

// Use four coverage samples only for the moving controls. Reuse one
// patch for both sticks and leave the full editor at native DPI.
type modelPatch struct {
	r       modelRaster
	surface mapBitmap
	x0, y0  int
}

func (p *modelPatch) begin(dst *modelRaster, center vector3) bool {
	at := dst.camera.project(center)
	half := int(math.Ceil(11*stickMM*dst.camera.scale)) + 2
	x, y := int(math.Round(at.x)), int(math.Round(at.y))
	return p.region(dst, x-half, y-half, x+half, y+half)
}
func (p *modelPatch) region(dst *modelRaster, x0, y0, x1, y1 int) bool {
	c := dst.camera
	p.x0, p.y0 = max(0, x0), max(0, y0)
	width, height := 2*(min(x1, int(dst.target.width))-p.x0), 2*(min(y1, int(dst.target.height))-p.y0)
	if width < 1 || height < 1 {
		return false
	}
	sz := width * height
	if cap(p.r.depth) < sz {
		// Leave some room for the changing silhouette during a pull.
		capacity := max(sz, cap(p.r.depth)*3/2)
		p.surface.pixels = make([]byte, 4*capacity)
		p.r.depth = make([]uint16, capacity)
		p.r.pick = make([]byte, capacity)
	}
	clear(p.r.depth[:sz])
	p.surface.width, p.surface.height = int32(width), int32(height)
	p.r.target = &p.surface
	c.cx, c.cy, c.scale = (c.cx-float64(p.x0))*2+.5, (c.cy-float64(p.y0))*2+.5, 2*c.scale
	p.r.camera = c
	return true
}

func (p *modelPatch) resolve(dst *modelRaster, pick byte) {
	stride := int(p.surface.width)
	w, h := int(dst.target.width), int(dst.target.height)
	for y := max(0, p.y0); y < min(h, p.y0+int(p.surface.height)/2); y++ {
		for x := max(0, p.x0); x < min(w, p.x0+stride/2); x++ {
			k := y*w + x
			i := 2 * ((y-p.y0)*stride + x - p.x0)
			z := dst.depth[k]
			deepest := max(p.r.depth[i], p.r.depth[i+1], p.r.depth[i+stride], p.r.depth[i+stride+1])
			if deepest <= z {
				continue
			}
			var b, g, r, count int
			out := dst.target.pixels[k*4 : k*4+3]
			for _, j := range [...]int{i, i + 1, i + stride, i + stride + 1} {
				src := out
				if p.r.depth[j] > z {
					src = p.surface.pixels[j*4 : j*4+3]
					count++
				}
				b += int(src[0])
				g += int(src[1])
				r += int(src[2])
			}
			out[0], out[1], out[2] = byte((b+2)/4), byte((g+2)/4), byte((r+2)/4)
			if count >= 2 {
				dst.depth[k] = deepest
				dst.pick[k] = pick
			}
		}
	}
}
