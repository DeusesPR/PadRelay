package standalone

import (
	"math"
	"slices"
)

type outlinePoint struct{ x, y float64 }

// These are points on the case silhouette in the same coordinate space as the
// hit targets. The points follow the raised shoulders and the inner grip edges.
var frontOutline = []outlinePoint{
	{201.4, 63.5}, {214, 50.7}, {236, 42}, {259, 39.5}, {271, 40}, {279, 43.5},
	{315, 42.3}, {400, 41.5}, {484, 42.3}, {521, 43.5}, {530, 40}, {542, 39.5},
	{563, 42}, {585, 50.7}, {598.7, 64}, {614, 85}, {623, 110}, {631, 135},
	{641, 170}, {649, 200}, {657, 235}, {663, 270}, {666, 310}, {666, 337},
	{662, 365}, {654, 387}, {641, 405}, {623, 416.5}, {603, 419.2}, {590, 419.2},
	{579, 416.1}, {574, 412}, {567, 398}, {561, 381}, {552, 360}, {543, 348},
	{531, 339.3}, {517, 337.5}, {400, 337.3}, {289, 337.5}, {269, 339.3},
	{257, 348}, {248, 360}, {239, 381}, {233, 398}, {227, 410.5}, {220, 416.4},
	{208, 419.2}, {195, 419}, {176, 415}, {159, 405}, {145.6, 387}, {137.5, 365},
	{133.1, 337}, {133.1, 310}, {136.9, 270}, {142.8, 235}, {150.8, 200},
	{159, 170}, {169, 135}, {177, 110}, {186, 85},
}

var rearOutline = []outlinePoint{
	{184, 60.8}, {189.8, 48.1}, {201, 37.8}, {220, 28.7}, {240, 25.2}, {256, 24.2},
	{270, 25.3}, {276, 28.2}, {279, 32}, {301, 31.3}, {350, 30.5}, {400, 30.3},
	{450, 30.5}, {499, 31.3}, {521, 32}, {524, 28.2}, {530, 25.3}, {544, 24.2},
	{560, 25.2}, {580, 28.7}, {599, 38}, {610, 48.3}, {616, 60.8}, {630, 85},
	{638, 110}, {645.5, 135}, {655, 170}, {662.5, 200}, {671, 235}, {677, 270},
	{682.5, 310}, {682, 338}, {678.5, 365}, {671, 387}, {658, 405}, {643, 419},
	{627, 424.5}, {610, 425.7}, {597, 424.3}, {587, 419.5}, {580, 411},
	{573, 396}, {562, 375}, {552, 357}, {544, 348}, {530, 342}, {512, 341.5},
	{400, 341.5}, {288, 341.5}, {270, 342}, {256, 348}, {248, 357}, {238, 375},
	{227, 396}, {220, 411}, {213, 419.5}, {203, 424.3}, {190, 425.7}, {173, 424.5},
	{157, 419}, {141, 405}, {129, 387}, {121.5, 365}, {117.7, 338}, {117.5, 310},
	{122, 270}, {129, 235}, {137.4, 200}, {145.3, 170}, {154.5, 135}, {162, 110}, {170, 85},
}

// Use short Bezier segments with tangents derived from adjacent points. Each
// tangent is scaled by its segment length so irregularly spaced points stay
// smooth around the grips and the centers of the long, nearly flat edges.
func outlinePath(points []outlinePoint) []outlinePoint {
	path := make([]outlinePoint, 0, 256)
	n := len(points)
	for i, start := range points {
		previous, end, following := points[(i+n-1)%n], points[(i+1)%n], points[(i+2)%n]
		length := math.Hypot(end.x-start.x, end.y-start.y)
		a := outlineControl(previous, start, end, length/3)
		b := outlineControl(following, end, start, length/3)
		segments := max(3, int(math.Ceil(length/5)))
		for j := 0; j < segments; j++ {
			t := float64(j) / float64(segments)
			u := 1 - t
			path = append(path, outlinePoint{
				u*u*u*start.x + 3*u*u*t*a.x + 3*u*t*t*b.x + t*t*t*end.x,
				u*u*u*start.y + 3*u*u*t*a.y + 3*u*t*t*b.y + t*t*t*end.y,
			})
		}
	}
	return path
}

func outlineControl(previous, point, next outlinePoint, distance float64) outlinePoint {
	x, y := next.x-previous.x, next.y-previous.y
	length := math.Hypot(x, y)
	return outlinePoint{point.x + x/length*distance, point.y + y/length*distance}
}

const outlineOpaque = 252 // Four subpixel samples of 63 each.

func outlineCoverage(width, height int32, rear bool) []uint8 {
	points := frontOutline
	if rear {
		points = rearOutline
	}
	path := outlinePath(points)
	scaleX, scaleY := float64(width)/artWidth, float64(height)/artHeight
	for i := range path {
		path[i].x *= scaleX
		path[i].y *= scaleY
	}
	coverage := make([]uint8, int(width)*int(height))
	crossings := make([]float64, 0, 8)
	inset := min(1.3, scaleX*1.1)
	for y := int32(0); y < height; y++ {
		row := coverage[int(y*width):][:width]
		for sample := 0; sample < 4; sample++ {
			yf := float64(y) + (float64(sample)+.5)*.25
			crossings = crossings[:0]
			a := path[len(path)-1]
			for _, b := range path {
				if (a.y <= yf && b.y > yf) || (b.y <= yf && a.y > yf) {
					crossings = append(crossings, a.x+(yf-a.y)*(b.x-a.x)/(b.y-a.y))
				}
				a = b
			}
			slices.Sort(crossings)
			for i := 0; i+1 < len(crossings); i += 2 {
				addCoverage(row, crossings[i]+inset, crossings[i+1]-inset)
			}
		}
	}
	return coverage
}

// Only the two boundary pixels of each scanline span are fractional.
// All interior pixels get the full quarter-sample without any rounding.
func addCoverage(row []uint8, left, right float64) {
	left, right = max(0, left), min(float64(len(row)), right)
	if left >= right {
		return
	}
	start, end := int(left), int(math.Ceil(right))-1
	if start == end {
		row[start] += uint8(math.Round(63 * (right - left)))
		return
	}
	row[start] += uint8(math.Round(63 * (float64(start+1) - left)))
	row[end] += uint8(math.Round(63 * (right - float64(end))))
	full := row[start+1 : end]
	for x := range full {
		full[x] += 63
	}
}

func (stage *mapBitmap) drawStage(art *mapArtwork, photo mapRect) {
	width, height := int(stage.width), int(stage.height)
	scaleX, scaleY := float64(photo.width())/artWidth, float64(photo.height())/artHeight
	// The background light and shadow separate into independent column
	// and row terms. Keep the divisions out of the full-resolution loop.
	columns := make([]struct{ light, shadow float64 }, width)
	for x := range columns {
		u := float64(x)/float64(width)*2 - 1
		sx := (float64(x-int(photo.left))/scaleX - 400) / 300
		columns[x].light = 1 - u*u*1.38
		columns[x].shadow = 1 - sx*sx
	}
	spacing := max(14, height/25)
	for y := 0; y < height; y++ {
		v := float64(y)/float64(height)*2 - 1
		sy := (float64(y-int(photo.top))/scaleY - 418) / 36
		dots := (y-height/2)%spacing == 0
		row := stage.pixels[y*width*4:][:width*4]
		for x, col := range columns {
			light := max(0, col.light-v*v*.78)
			light *= light
			shadow := max(0, col.shadow-sy*sy)
			shadow = shadow * shadow * 6
			pixel := row[x*4 : x*4+4]
			tone := light*34 - shadow
			if dots && (x-width/2)%spacing == 0 {
				tone += 20 * min(1, light*5)
			}
			pixel[0], pixel[1], pixel[2] = byte(21+tone*1.32), byte(17+tone*1.05), byte(16+tone)
		}
	}
	if art == nil {
		return
	}
	x1, y1 := max(0, int(photo.left)), max(0, int(photo.top))
	x2, y2 := min(width, int(photo.right)), min(height, int(photo.bottom))
	sourceWidth := int(art.width)
	for y := y1; y < y2; y++ {
		srcY := y - int(photo.top)
		stageRow := stage.pixels[y*width*4:][:width*4]
		srcRow := art.pixels[srcY*sourceWidth*4:][:sourceWidth*4]
		alpha := art.coverage[srcY*sourceWidth:][:sourceWidth]
		for x := x1; x < x2; x++ {
			srcX := x - int(photo.left)
			if alpha[srcX] == 0 {
				continue
			}
			pixel, source := stageRow[x*4:x*4+4], srcRow[srcX*4:srcX*4+4]
			if alpha[srcX] == outlineOpaque {
				copy(pixel, source)
				continue
			}
			a := float64(alpha[srcX]) / outlineOpaque
			blendMark(pixel, markColor{float64(source[0]), float64(source[1]), float64(source[2])}, a)
		}
	}
}
