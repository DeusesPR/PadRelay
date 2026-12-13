package standalone

import (
	"bytes"
	"image"
	"image/png"
	"runtime"
	"strings"
	"testing"

	"golang.org/x/sys/windows"
)

func TestControllerWICMatchesGo(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	// Switching apartments on this thread also catches a leaked COM reference.
	for _, tc := range []struct {
		side, data string
		mode       uint32
	}{
		{"front", controllerFrontPNG, windows.COINIT_APARTMENTTHREADED},
		{"rear", controllerRearPNG, windows.COINIT_MULTITHREADED},
	} {
		src, err := png.Decode(strings.NewReader(tc.data))
		if err != nil {
			t.Fatal(err)
		}
		// S_FALSE also acquires a reference, even though x/sys returns it as an error.
		if err := windows.CoInitializeEx(0, tc.mode); err != nil && err != windows.Errno(1) {
			t.Fatalf("%s COM initialization: %v", tc.side, err)
		}
		got := rasterizeWIC(0, 883, 496, tc.data, nil)
		windows.CoUninitialize()
		want := rasterizeImage(0, 883, 496, src)
		same := got.dc != 0 && want.dc != 0 && bytes.Equal(got.pixels, want.pixels)
		got.close()
		want.close()
		if !same {
			t.Fatalf("%s controller pixels differ", tc.side)
		}
	}
}

func TestControllerPNGFallback(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()

	gray := image.NewGray(image.Rect(0, 0, 2, 2))
	gray.Pix[0] = 123
	var buf bytes.Buffer
	if err := png.Encode(&buf, gray); err != nil {
		t.Fatal(err)
	}
	if b := rasterizeWIC(0, 2, 2, buf.String(), nil); b.dc != 0 {
		b.close()
		t.Fatal("native decoder accepted a non-BGRA format")
	}
	b := rasterizeMap(0, 2, 2, buf.String())
	defer b.close()
	if b.dc == 0 || [3]byte(b.pixels) != [3]byte{123, 123, 123} {
		t.Fatal("portable decoder failed to render grayscale")
	}
	for _, invalid := range []string{"", controllerFrontPNG[:97]} {
		if b := rasterizeMap(0, 2, 2, invalid); b.dc != 0 {
			b.close()
			t.Fatal("accepted missing or truncated PNG")
		}
	}
}
