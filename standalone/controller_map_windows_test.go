package standalone

import (
	"bytes"
	"image"
	"image/color"
	"image/draw"
	"image/png"
	"runtime"
	"testing"
)

func TestControllerMapHitAreas(t *testing.T) {
	for _, tc := range []struct {
		side    string
		targets []mapTarget
	}{
		{"front", frontTargets},
		{"rear", rearTargets},
	} {
		t.Run(tc.side, func(t *testing.T) {
			for _, target := range tc.targets {
				if got := targetAt(tc.targets, target.x, target.y); got != target.id {
					t.Errorf("center of %q selects %q", target.id, got)
				}
				source, ok := sourceIndex[target.id]
				if !ok || target.live&(uint64(1)<<source) == 0 {
					t.Errorf("target %q is missing its physical input", target.id)
				}
			}
			if got := targetAt(tc.targets, 25, 25); got != "" {
				t.Errorf("empty margin selects %q", got)
			}
		})
	}
	if rightFromBehind := targetAt(rearTargets, 248, 246); rightFromBehind != "r4" {
		t.Errorf("button on the left of the rear photo = %q, want r4", rightFromBehind)
	}
	if leftFromBehind := targetAt(rearTargets, 552, 246); leftFromBehind != "l4" {
		t.Errorf("button on the right of the rear photo = %q, want l4", leftFromBehind)
	}
}

func TestControllerMapOutlineKeepsAllControls(t *testing.T) {
	for _, tc := range []struct {
		side    string
		rear    bool
		targets []mapTarget
	}{
		{"front", false, frontTargets},
		{"rear", true, rearTargets},
	} {
		t.Run(tc.side, func(t *testing.T) {
			mask := outlineCoverage(artWidth, artHeight, tc.rear)
			for _, target := range tc.targets {
				alpha := mask[int(target.y)*artWidth+int(target.x)]
				if alpha != outlineOpaque {
					t.Errorf("clip excludes the middle of %q (coverage %d of %d)", target.id, alpha, outlineOpaque)
				}
			}
			if alpha := mask[400*artWidth+400]; alpha != 0 {
				t.Errorf("clip keeps the background between the grips (coverage %d)", alpha)
			}
		})
	}
}

func TestControllerMapDIBDrawsImageUpright(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	src := image.NewRGBA(image.Rect(0, 0, 8, 8))
	draw.Draw(src, image.Rect(0, 0, 8, 4), image.NewUniform(color.RGBA{255, 0, 0, 255}), image.Point{}, draw.Src)
	draw.Draw(src, image.Rect(0, 4, 8, 8), image.NewUniform(color.RGBA{0, 0, 255, 255}), image.Point{}, draw.Src)
	var encoded bytes.Buffer
	if err := png.Encode(&encoded, src); err != nil {
		t.Fatal(err)
	}
	bitmap := rasterizeMap(0, 32, 32, encoded.String())
	defer bitmap.close()
	if bitmap.dc == 0 {
		t.Fatal("GDI did not produce a bitmap")
	}
	for _, tc := range []struct {
		y    int
		want [3]byte
	}{
		{8, [3]byte{0, 0, 255}},
		{24, [3]byte{255, 0, 0}},
	} {
		offset := (tc.y*32 + 16) * 4
		if got := [3]byte(bitmap.pixels[offset:]); got != tc.want {
			t.Errorf("pixel at y=%d has BGR %v, want %v", tc.y, got, tc.want)
		}
	}
}
