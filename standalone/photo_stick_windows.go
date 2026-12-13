package standalone

import (
	"encoding/binary"
	"math"
)

// Register the fixed socket and the thumb rest independently. The face of
// the photographed stick is an ellipse: its aspect gives the camera pitch.
// Distances are in photo coordinates. Pivot depth and throw are estimates.
const (
	thumbY      = 138.55
	thumbPitch  = .403
	thumbLength = 58.
	thumbThrow  = .35
	thumbClick  = 2.3
	cupRadius   = 24.6
	rollRadius  = 6.
)

type thumbView struct {
	socketX, cx, cy float64
	// Projected shaft, facing cosine, and unit axis in the image plane.
	nx, ny, nz, alongX, alongY float64
	// Inverse projection from screen coordinates into the tilted cup.
	xx, xy, yx, yy            float64
	light, shineSin, shineCos float64
}

func (m *controllerMap) thumb(t mapTarget, click float64) thumbView {
	x, y := stickDeflection(m.sticks, analogSide(t.id))
	radius := math.Sqrt(x*x + y*y)
	if radius > 0 {
		x, y = x/radius, y/radius
	}
	s, c := math.Sincos(thumbThrow * min(1., radius))
	pitch, face := math.Sincos(thumbPitch)
	// Rotate the stem and both tangent vectors around the same pivot.
	// One rotation in the direction of travel avoids twisting on diagonals.
	nx, ny, nz := s*x, face*s*y-pitch*c, pitch*s*y+face*c
	p := thumbView{socketX: t.x + math.Copysign(.3, t.x-400), nx: nx, ny: ny, nz: nz}
	length := thumbLength - click*thumbClick
	p.cx = p.socketX + length*nx
	p.cy = thumbY + thumbLength*pitch + length*ny
	span := math.Sqrt(nx*nx + ny*ny)
	if span > 0 {
		p.alongX, p.alongY = nx/span, ny/span
	} else {
		p.alongY = -1
	}
	a, b := 1+(c-1)*x*x, (c-1)*x*y
	d, e := face*b+pitch*s*x, face*(1+(c-1)*y*y)+pitch*s*y
	p.xx, p.xy, p.yx, p.yy = e/nz, -b/nz, -d/nz, a/nz
	p.light = 1 - .26*nx - .35*(ny+pitch) - click*.16
	p.shineSin, p.shineCos = math.Sincos(nx * .82)
	return p
}

// Project the rounded rubber roll separately from the metal face. When
// pushed away from the viewer the near wall becomes much more visible.
func (p thumbView) roll(x, y float64) float64 {
	x, y = x-p.cx+rollRadius*p.nx, y-p.cy+rollRadius*p.ny
	along := x*p.alongX + y*p.alongY
	side := y*p.alongX - x*p.alongY
	const radius = cupRadius + rollRadius
	along *= radius / (cupRadius*p.nz + rollRadius)
	return radius - math.Sqrt(along*along+side*side)
}

func (p thumbView) contains(x, y float64) bool {
	// The stationary socket remains clickable at every throw angle.
	dx, dy := x-p.socketX, (y-151)/.93
	return dx*dx+dy*dy < 35*35 || p.roll(x, y) >= 0
}

func (m *controllerMap) paintThumb(photo mapRect, t mapTarget, click float64) {
	live := m.active&t.live != 0
	moving := m.analogPose(analogSide(t.id)) != 0 || click > 0
	if !moving && !live && !m.isSelected(t) && m.hovered != t.id {
		return
	}
	p := m.thumb(t, click)
	// Keep the photographed reflections at center. Reveal the inside
	// of the socket gradually with travel, even near the first sample.
	offset := math.Hypot(p.cx-p.socketX, p.cy-thumbY)
	reveal := uint32(256 * min(1., offset/8))
	opacity := 1.
	if !live && m.hovered != t.id && !m.isSelected(t) {
		opacity = max(click, min(1., offset/1.5))
	}
	color := markWhite
	if live || moving {
		color = markMint
	} else if m.isSelected(t) {
		color = markOrange
	}
	sx, sy := float64(photo.width())/artWidth, float64(photo.height())/artHeight
	r := t.paintBounds(photo, m.frame.width, m.frame.height)
	w, h := int(m.stage.width), int(m.stage.height)
	if w < 2 || h < 2 {
		return
	}
	centerX := float64(photo.left) + p.socketX*sx
	centerY := float64(photo.top) + thumbY*sy
	weight := max(.83, (.71+.42*click)*sx)
	for row := r.top; row < r.bottom; row++ {
		y := (float64(row-photo.top) + .5) / sy
		for col := r.left; col < r.right; col++ {
			x := (float64(col-photo.left) + .5) / sx
			outer := p.roll(x, y)
			if outer < -6 && (math.Abs(x-p.socketX) > 33 || y < 110 || y > 179) {
				continue
			}
			k := int(row*m.frame.width+col) * 4
			dst := m.frame.pixels[k : k+4]
			dx, dy := x-p.cx, y-p.cy
			if moving && outer < 1 {
				original := binary.LittleEndian.Uint32(dst)
				p.socket(dst, m.stage, photo, x, y, outer)
				if reveal < 256 {
					// Only fade the parts of the recess visible at rest.
					// The original cap itself must never show through.
					ox, oy := x-p.socketX, (y-141)/.94
					if ox*ox+oy*oy > 31*31 {
						binary.LittleEndian.PutUint32(dst, mixRGB(original, binary.LittleEndian.Uint32(dst), reveal))
					}
				}
			}
			if outer*sx < -.5 {
				continue
			}
			u, v := p.xx*dx+p.xy*dy, p.yx*dx+p.yy*dy
			radius := math.Sqrt(u*u + v*v)
			if moving {
				// Preserve the HD brushed finish inside the rim. Its highlight
				// changes direction with the tilt, while the collar stays fixed.
				light := p.light
				if radius > cupRadius {
					// The grip wraps over the lip. Follow its arc around to the
					// underside, revealing the sidewall opposite the throw.
					f := (radius - cupRadius) / max(.01, radius-cupRadius+max(0., outer))
					s := (cupRadius + 5.5*f) / radius
					u, v = u*s, v*s+2.6*f
					light = 1 + .52*(p.nx*u+p.ny*v+.392*v)/30 - .13*click
				} else if radius < 21.5 {
					u, v = p.shineCos*u-p.shineSin*v, p.shineSin*u+p.shineCos*v
				}
				sample := textureSample(m.stage.pixels, w, h, centerX+sx*u, centerY+.92*sy*v)
				if light <= 1 {
					sample = mixRGB(0, sample, uint32(256*light))
				} else {
					sample = mixRGB(sample, 0xc3c6cb, uint32((light-1)*90))
				}
				if outer*sx >= .5 {
					binary.LittleEndian.PutUint32(dst, sample)
				} else {
					blendMark(dst, markColor{float64(byte(sample)), float64(byte(sample >> 8)), float64(byte(sample >> 16))}, .5+outer*sx)
				}
			}
			// Put the light on the actual tilted rim, inside the textured grip.
			edge := sx * math.Abs(radius-23.45)
			if edge < weight+2*sx {
				if live || moving {
					blendMark(dst, color, opacity*.18*(1-edge/(weight+2*sx)))
				}
				if edge < weight+.5 {
					blendMark(dst, color, opacity*min(1., weight+.5-edge))
				}
			}
		}
	}
}

// Only fill the area uncovered by the old thumb rest. Continue the shell
// grain above the lip from beside it. Keep the visible bezel in the photo.
func (p thumbView) socket(dst []byte, stage mapBitmap, photo mapRect, x, y, outer float64) {
	dx := x - p.socketX
	oldY := (y - 141) / .94
	socketY := (y - 149) / .918
	r := math.Sqrt(dx*dx + socketY*socketY)
	if r < 30.9 {
		// A convex dust cover catches a broad reflection toward the
		// window light. The groove at its edge stays in shadow.
		z := math.Sqrt(1 - r*r/(32*32))
		sheen := max(0., .88*z-.30*dx/32-.37*socketY/32)
		sheen *= sheen
		shade := 5 + 7*z + 21*sheen*sheen
		groove := min(1., max(0., (30.2-r)*.58))
		val := byte(3 + shade*groove)
		dst[0], dst[1], dst[2] = val+2, val+1, val
	} else if dx*dx+oldY*oldY < 31.6*31.6 {
		col := p.socketX + math.Copysign(43+math.Mod(dx+35, 9), 400-p.socketX)
		u := float64(photo.left) + col*float64(photo.width())/artWidth
		v := float64(photo.top) + y*float64(photo.height())/artHeight
		color := textureSample(stage.pixels, int(stage.width), int(stage.height), u, v)
		// A dark inner groove and a bevel catching the light at the top.
		fade := min(1., max(0., (r-31)/6))
		value := .21 + .71*fade + .34*max(0., 1-math.Abs(r-32.7)*.73)
		binary.LittleEndian.PutUint32(dst, mixRGB(0, color, uint32(256*value)))
	}
	// A short coaxial stem meets the dust cover. At larger throws only
	// its exposed side and a narrow curved reflection are visible.
	if r < 30.9 {
		cross := (y-p.cy)*p.alongX - (x-p.cx)*p.alongY
		along := (x-p.cx)*p.alongX + (y-p.cy)*p.alongY
		if math.Abs(cross) < 15.6 && along < 0 {
			wall := math.Sqrt(15.6*15.6 - cross*cross)
			base := along + 35*math.Sqrt(p.nx*p.nx+p.ny*p.ny) + p.nz*wall
			if base > 0 {
				band := max(0., 1-math.Abs(base-2.6)*.7)
				shine := min(1., wall/14)
				val := byte(5 + min(1., base)*shine*(22+band*27-9*cross/15.6))
				dst[0], dst[1], dst[2] = val+2, val+1, val
			}
		}
	}
	if outer > -5 {
		blendMark(dst, markColor{5, 5, 5}, .59*min(1., 1+outer/5))
	}
}
