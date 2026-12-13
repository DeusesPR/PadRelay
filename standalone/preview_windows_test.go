package standalone

import (
	"fmt"
	"image"
	"image/png"
	"math"
	"os"
	"path/filepath"
	"runtime"
	"testing"
)

// TestControllerPreviews runs the editor's actual renderer with synthetic
// inputs. It never opens SDL devices, creates a virtual controller, starts
// Steam or reads a player's profiles. The developer build opts in.
func TestControllerPreviews(t *testing.T) {
	dir := os.Getenv("PADRELAY_PREVIEW_DIR")
	if dir == "" {
		t.Skip("set PADRELAY_PREVIEW_DIR to export controller views")
	}
	if err := os.MkdirAll(dir, 0755); err != nil {
		t.Fatal(err)
	}
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	const w, h = 1920, 1340
	client := mapRect{0, 0, w, h}
	photo := mapRect{(w - 2240) / 2, (h - 1260) / 2, (w + 2240) / 2, (h + 1260) / 2}
	m := controllerMap{style: hiddenEditor(t, profileSet{Default: newProfile("")}).style}
	m.stage = newMapBitmap(0, w, h)
	dst := newMapBitmap(0, w, h)
	defer dst.close()
	defer m.stage.close()
	defer func() {
		m.frame.close()
		for i := range m.art {
			m.art[i].close()
		}
	}()
	if dst.dc == 0 || m.stage.dc == 0 {
		t.Fatal("could not create offscreen surfaces")
	}
	img := image.NewRGBA(image.Rect(0, 0, w, h))
	capture := func(name string) {
		t.Helper()
		m.frameValid = false
		m.paintPhoto(dst.dc, client, photo)
		if m.frame.dc == 0 || m.art[m.stagedSide].dc == 0 {
			t.Fatal("could not render", name)
		}
		mapGdiFlush.Call()
		for k := 0; k < len(img.Pix); k += 4 {
			img.Pix[k], img.Pix[k+1], img.Pix[k+2], img.Pix[k+3] = dst.pixels[k+2], dst.pixels[k+1], dst.pixels[k], 255
		}
		f, err := os.Create(filepath.Join(dir, name+".png"))
		if err != nil {
			t.Fatal(err)
		}
		enc := png.Encoder{CompressionLevel: png.BestSpeed}
		err = enc.Encode(f, img)
		if closeErr := f.Close(); closeErr != nil {
			t.Fatal(closeErr)
		}
		if err != nil {
			t.Fatal(err)
		}
	}

	capture("front")
	m.active = liveLeftStick.bit | liveRightStick.bit | livePadTouch[0] | 1<<sourceIndex["a"] | 1<<sourceIndex["right"]
	m.position = 66 | 75<<8
	m.sticks = stickPose([6]int16{-21300, 22000, 30000, -9000})
	capture("front-active")
	m.rear = true
	m.active, m.position, m.sticks = 0, 0, 0
	capture("rear")
	m.active = 1<<sourceIndex["r5"] | 1<<sourceIndex["l5"] | liveLeftTrigger.bit | liveRightTrigger.bit
	m.position = 100<<40 | 65<<32
	capture("rear-active")
	m.active = 1<<sourceIndex["r4"] | 1<<sourceIndex["l5"] | 1<<sourceIndex["rb"] | liveLeftTrigger.bit
	m.position = 45 << 32
	capture("rear-detail")
	if os.Getenv("PADRELAY_MOTION_PREVIEW") == "1" {
		// Short, repeatable sequences for checking the travel of both
		// sticks and a rear lever at 24 frames per second.
		m.rear, m.position = false, 0
		for frame := range 72 {
			f := float64(frame) / 71
			a := 2 * math.Pi * f
			travel := math.Min(1, 3*math.Sin(math.Pi*f))
			m.active = 0
			if travel > 0.04 {
				m.active = liveLeftStick.bit | liveRightStick.bit
			}
			if frame >= 38 && frame < 54 {
				m.active |= livePadTouch[0] | 1<<sourceIndex["a"]
				m.position = uint64(20+(frame-38)*4) | uint64(75-(frame-38)*3)<<8
			} else {
				m.position = 0
			}
			m.sticks = stickPose([6]int16{int16(28800 * travel * math.Cos(a)), int16(28800 * travel * math.Sin(a)), int16(-23000 * travel * math.Cos(a)), int16(23000 * travel * math.Sin(a))})
			capture(fmt.Sprintf("sticks-%02d", frame))
		}
		m.rear, m.sticks = true, 0
		bit := uint64(1) << sourceIndex["r5"]
		for frame := range 48 {
			f := float64(frame) / 47
			pull := math.Pow(math.Sin(math.Pi*f), 2)
			m.active = liveRightTrigger.bit
			if frame >= 13 && frame <= 35 {
				m.active |= bit
			}
			m.position = uint64(math.Round(pull*100)) << 40
			m.motion.animating = bit
			m.motion.strokes[sourceIndex["r5"]].depth = math.Max(0, math.Min(1, float64(min(frame-12, 37-frame))/3))
			capture(fmt.Sprintf("lever-%02d", frame))
		}
	}
}
