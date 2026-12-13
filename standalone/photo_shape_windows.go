package standalone

import (
	"math"
	"sync"
)

// Trace one side of each asymmetric key in the artwork's 800 by 450
// coordinates. The opposite side uses exactly the same mirrored contour.
var (
	rearBumper = photoContour(
		outlinePoint{187, 60}, outlinePoint{192, 47}, outlinePoint{201, 38}, outlinePoint{217, 30},
		outlinePoint{236, 26}, outlinePoint{255, 25}, outlinePoint{269, 26}, outlinePoint{275, 30}, outlinePoint{276, 42},
		outlinePoint{271, 47}, outlinePoint{257, 46}, outlinePoint{238, 46}, outlinePoint{218, 49}, outlinePoint{201, 54})
	rearTrigger = photoContour(
		outlinePoint{185.5, 84}, outlinePoint{184.4, 83.1}, outlinePoint{184.2, 80.5},
		outlinePoint{185, 72}, outlinePoint{189, 61}, outlinePoint{201, 54}, outlinePoint{217, 50},
		outlinePoint{238, 47}, outlinePoint{258, 47}, outlinePoint{271, 49}, outlinePoint{274, 54},
		outlinePoint{272, 64}, outlinePoint{265, 67}, outlinePoint{250, 67}, outlinePoint{228, 68},
		outlinePoint{209, 72}, outlinePoint{194, 80}, outlinePoint{188, 83.3})
	upperPaddle = photoContour(
		outlinePoint{232, 247}, outlinePoint{235, 233}, outlinePoint{242, 222}, outlinePoint{250, 217},
		outlinePoint{260, 220}, outlinePoint{268, 230}, outlinePoint{271, 242}, outlinePoint{268, 252},
		outlinePoint{260, 262}, outlinePoint{249, 272}, outlinePoint{241, 275}, outlinePoint{235, 271}, outlinePoint{232, 260})
	lowerPaddle = photoContour(
		outlinePoint{213, 323}, outlinePoint{217, 310}, outlinePoint{224, 300}, outlinePoint{232, 296},
		outlinePoint{239, 300}, outlinePoint{243, 311}, outlinePoint{243, 328}, outlinePoint{239, 343},
		outlinePoint{232, 352}, outlinePoint{224, 354}, outlinePoint{217, 349}, outlinePoint{213, 338})
	frontBumper = photoContour(
		outlinePoint{202, 62}, outlinePoint{210, 54}, outlinePoint{226, 46}, outlinePoint{246, 41}, outlinePoint{265, 40},
		outlinePoint{274, 41}, outlinePoint{277, 43}, outlinePoint{264, 45}, outlinePoint{245, 48}, outlinePoint{226, 52}, outlinePoint{212, 58})
)

type capShape struct {
	mapTarget
	mask *contourMask
	arm  bool
}

func photoShape(t mapTarget, rear bool) capShape {
	c := capShape{mapTarget: t}
	switch t.id {
	case "lb", "rb":
		if rear {
			c.mask = rearBumper()
		} else {
			c.mask = frontBumper()
		}
	case "lt", "rt":
		c.mask = rearTrigger()
	case "l4", "r4":
		c.mask = upperPaddle()
	case "l5", "r5":
		c.mask = lowerPaddle()
	case "left", "right", "up", "down":
		c.arm = true
		switch t.id {
		case "up":
			c.x, c.y, c.rx, c.ry = 233.9, 91.5, 15.7, 18
		case "down":
			c.x, c.y, c.rx, c.ry = 233, 134, 15.7, 18
		case "left":
			c.x, c.y, c.rx, c.ry = 210, 113.5, 19, 15.3
		case "right":
			c.x, c.y, c.rx, c.ry = 257, 112, 19, 15.3
		}
	}
	return c
}

type contourMask struct {
	left, top, width, height int
	distance                 []int8
}

// Bake a narrow signed-distance field on first interaction, shared across
// DPI changes and editor sessions. The tray does no raster work on startup.
func photoContour(points ...outlinePoint) func() *contourMask {
	return sync.OnceValue(func() *contourMask {
		path := outlinePath(points)
		left, top, right, bottom := artWidth, artHeight, 0, 0
		for _, p := range path {
			left, top = min(left, int(p.x)-6), min(top, int(p.y)-6)
			right, bottom = max(right, int(p.x)+7), max(bottom, int(p.y)+7)
		}
		w, h := 2*(right-left), 2*(bottom-top)
		mask := &contourMask{left, top, w, h, make([]int8, w*h)}
		for row := range h {
			y := float64(top) + float64(row)/2
			for col := range w {
				x := float64(left) + float64(col)/2
				inside := false
				d2 := 36.
				a := path[len(path)-1]
				for _, b := range path {
					dx, dy := b.x-a.x, b.y-a.y
					if (a.y > y) != (b.y > y) && x < a.x+(y-a.y)*dx/dy {
						inside = !inside
					}
					if x >= min(a.x, b.x)-6 && x <= max(a.x, b.x)+6 && y >= min(a.y, b.y)-6 && y <= max(a.y, b.y)+6 {
						f := min(1., max(0., ((x-a.x)*dx+(y-a.y)*dy)/(dx*dx+dy*dy)))
						u, v := x-a.x-f*dx, y-a.y-f*dy
						d2 = min(d2, u*u+v*v)
					}
					a = b
				}
				d := int8(math.Round(16 * math.Sqrt(d2)))
				if inside {
					d = -d
				}
				mask.distance[row*w+col] = d
			}
		}
		return mask
	})
}

func (c *capShape) distance(x, y float64) float64 {
	a := c.mask
	if a == nil {
		return c.mapTarget.distance(x, y)
	}
	if c.x > 400 {
		x = artWidth - x
	}
	x, y = (x-float64(a.left))*2, (y-float64(a.top))*2
	if x < 0 || y < 0 || x >= float64(a.width-1) || y >= float64(a.height-1) {
		return 7
	}
	i := int(y)*a.width + int(x)
	fx, fy := x-float64(int(x)), y-float64(int(y))
	top := float64(a.distance[i])*(1-fx) + float64(a.distance[i+1])*fx
	bot := float64(a.distance[i+a.width])*(1-fx) + float64(a.distance[i+a.width+1])*fx
	return (top*(1-fy) + bot*fy) / 16
}
