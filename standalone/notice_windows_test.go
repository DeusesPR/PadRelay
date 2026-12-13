package standalone

import (
	"context"
	"fmt"
	"image"
	"os"
	"runtime"
	"strings"
	"testing"
)

func TestNoticePreview(t *testing.T) {
	dir := os.Getenv("PADRELAY_EDITOR_PREVIEW_DIR")
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	defer editorDPI()()
	var painter noticePainter
	defer painter.close()
	for _, dpi := range []int32{96, 120, 144, 168, 192, 240, 288} {
		for _, cue := range []setNotice{
			{"Driving", 0, noticeActive}, {"Base controls", 3, noticeRestored}, {strings.Repeat("Night drive 🏎 ", 8), 1, noticeActive}, batteryNotice(15),
		} {
			b := painter.draw(cue, dpi)
			if b == nil || b.dc == 0 || painter.logo.dc == 0 {
				t.Fatalf("missing surface at %d", dpi)
			}
			if b.width > 330*dpi/96+1 || b.height != (66*dpi+48)/96 {
				t.Fatalf("size %dx%d at %d", b.width, b.height, dpi)
			}
			h := b.bmp
			cue.corner ^= 3
			if painter.draw(cue, dpi).bmp != h {
				t.Fatal("redrew for position change")
			}
			img := image.NewRGBA(image.Rect(0, 0, int(b.width), int(b.height)))
			smooth, brand := 0, 0
			for i := 0; i < len(b.pixels); i += 4 {
				r, g, b, a := b.pixels[i+2], b.pixels[i+1], b.pixels[i], b.pixels[i+3]
				if a > 0 && a < 255 {
					smooth++
				}
				if r > 190 && g < 130 && b < 155 && a >= 250 {
					brand++
				}
				img.Pix[i], img.Pix[i+1], img.Pix[i+2], img.Pix[i+3] = r, g, b, a
			}
			if dir != "" {
				state := "base"
				if cue.state == noticeBattery {
					state = "battery"
				} else if cue.state == noticeActive {
					state = "active"
				}
				if len(cue.text) > 32 {
					state = "long"
				}
				writePreview(t, dir, fmt.Sprintf("notice-%s-%d", state, dpi), img)
			}
			if img.Pix[3] != 0 || img.RGBAAt(int(b.width)/2, int(b.height)/2).A != 255 || brand < 100 || smooth < 15 {
				t.Errorf("DPI %d: corner=%d, opaque center=%d, brand=%d, edge=%d", dpi, img.Pix[3], img.RGBAAt(int(b.width)/2, int(b.height)/2).A, brand, smooth)
			}
		}
	}
}

func TestNoticePlacement(t *testing.T) {
	work := editorRect{-3840, -2160, 0, -84}
	want := []editorRect{{-476, -2120, -40, -1988}, {-3800, -2120, -3364, -1988}, {-476, -256, -40, -124}, {-3800, -256, -3364, -124}}
	for i, r := range want {
		if got := noticeBounds(work, 436, 132, 192, i); got != r {
			t.Fatalf("corner %d got %+v", i, got)
		}
	}
}

func TestNoticeQueue(t *testing.T) {
	var n notifier
	ctx := t.Context()
	n.show(ctx, setNotice{corner: 4})
	if n.started || n.queued {
		t.Fatal("disabled notice started work")
	}
	canceled, cancel := context.WithCancel(ctx)
	cancel()
	n.show(canceled, setNotice{text: "ignored"})
	if n.started || n.queued {
		t.Fatal("started after shutdown")
	}
	n.started = true // model the period before the notification window is ready
	for i := range 1000 {
		n.show(ctx, setNotice{corner: i % 4, state: noticeState((i + 1) % 2)})
	}
	if got, _ := n.take(); got.corner != 3 || got.state != noticeRestored || n.queued {
		t.Fatalf("did not coalesce: %+v", got)
	}
}

func BenchmarkNoticeQueue(b *testing.B) {
	var n notifier
	n.started = true
	cue := setNotice{text: "Driving", state: noticeActive}
	b.ReportAllocs()
	for b.Loop() {
		n.show(b.Context(), cue)
		n.take()
	}
}

func BenchmarkNoticePaint(b *testing.B) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	defer editorDPI()()
	var painter noticePainter
	defer painter.close()
	on, off := setNotice{"Driving", 0, noticeActive}, setNotice{"Base controls", 0, noticeRestored}
	for _, info := range []setNotice{on, off} {
		if painter.draw(info, 192) == nil {
			b.Fatal("render")
		}
	}
	b.ReportAllocs()
	for b.Loop() {
		if painter.draw(on, 192) == nil {
			b.Fatal("render")
		}
		on, off = off, on
	}
}
