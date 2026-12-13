package standalone

import (
	"golang.org/x/sys/windows"
	"runtime"
	"testing"
)

func TestDirectWriteComposition(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	inkStart()
	defer inkStop()
	b := newMapBitmap(0, 300, 88)
	defer b.close()
	s := &editorStyle{surface: surface{scale: 376}, brushes: make(map[editorColor]uintptr)}
	face := s.typeface("Segoe UI", 15, 600)
	defer editorDeleteObject.Call(face)
	r := editorRect{0, 0, 300, 88}
	outer, inner := editorRGB(25, 26, 32), editorRGB(37, 39, 47)
	s.fill(b.dc, outer, r)
	defer editorDeleteObject.Call(s.brush(outer))
	if !s.inkBox(b.dc, r, inner, editorRGB(64, 65, 69), 20) {
		t.Fatal("Direct2D unavailable")
	}
	txt := windows.StringToUTF16("Button")
	txt = txt[:len(txt)-1]
	width := inkText(b.dc, face, editorRect{}, txt, 0, 0x400)
	if width < 50 || width > 150 {
		t.Fatalf("DirectWrite measured %d", width)
	}
	if got := inkText(b.dc, face, r, txt, editorRGB(255, 255, 255), textFlags|1); got != width {
		t.Fatalf("DirectWrite painted %d, measured %d", got, width)
	}
	mapGdiFlush.Call()
	px := func(x, y int) editorColor {
		k := 4 * (y*300 + x)
		return editorRGB(uint32(b.pixels[k+2]), uint32(b.pixels[k+1]), uint32(b.pixels[k]))
	}
	if px(0, 0) != outer || px(150, 8) != inner {
		t.Fatalf("compositing lost background: outer %#x inner %#x", px(0, 0), px(150, 8))
	}
	edge := map[editorColor]bool{}
	for y := 15; y < 73; y++ {
		for x := 70; x < 230; x++ {
			edge[px(x, y)] = true
		}
	}
	// Grayscale DirectWrite on Windows can quantize to 16 coverage steps.
	if len(edge) < 12 {
		t.Fatalf("missing antialiasing, %d shades", len(edge))
	}
}
