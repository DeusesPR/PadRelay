package standalone

import (
	"context"
	"strings"
	"testing"
)

func TestUpdateActionsStaySeparate(t *testing.T) {
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	requests := make(chan struct{}, 1)
	e := editor{ctx: ctx, updateRequests: requests}
	e.hwnd.Store(31)
	opened, abouts := 0, 0
	open := func(owner uintptr) {
		if owner != 31 {
			t.Errorf("wrong owner %d", owner)
		}
		opened++
	}
	showAbout := func(owner uintptr) {
		if owner != 31 {
			t.Errorf("wrong about owner %d", owner)
		}
		abouts++
	}
	e.handleUpdateChoice(0, open, showAbout)
	e.handleUpdateChoice(cancelButton, open, showAbout)
	if len(requests) != 0 || opened != 0 || abouts != 0 {
		t.Fatal("cancel started an action")
	}
	e.handleUpdateChoice(checkAppButton, open, showAbout)
	e.handleUpdateChoice(checkAppButton, open, showAbout)
	if len(requests) != 1 || opened != 0 || abouts != 0 {
		t.Fatal("app check launched Steam, opened About or missed the tray")
	}
	<-requests
	e.handleUpdateChoice(openSteamButton, open, showAbout)
	if len(requests) != 0 || opened != 1 || abouts != 0 {
		t.Fatal("device update action didn't open Steam once")
	}
	e.handleUpdateChoice(updateAboutButton, open, showAbout)
	if len(requests) != 0 || opened != 1 || abouts != 1 {
		t.Fatal("About action didn't open About once")
	}
	cancel()
	e.handleUpdateChoice(checkAppButton, open, showAbout)
	e.handleUpdateChoice(openSteamButton, open, showAbout)
	e.handleUpdateChoice(updateAboutButton, open, showAbout)
	if len(requests) != 0 || opened != 1 || abouts != 1 {
		t.Fatal("shutting down should cancel all choices")
	}
}

func TestUpdateVisibleAfterMissedNotification(t *testing.T) {
	old := availableVersion.Swap(nil)
	t.Cleanup(func() { availableVersion.Store(old) })
	NotifyUpdate("2.0.1")
	e := offlineEditor(t, newProfile(""))
	if got := windowText(e.style.control(updatesButton)); got != "Update" {
		t.Fatalf("editor action: %q", got)
	}
	d := &editor{ctx: t.Context()}
	hiddenDialog(t, d, updatesLayout("v2.0.0").template(), updatesProc)
	if windowText(d.style.control(updateAppHint)) != "PadRelay v2.0.1 is available." ||
		windowText(d.style.control(checkAppButton)) != "Review update" {
		t.Fatal("missing pending release details")
	}
}

func TestUpdatesAtDisplayScales(t *testing.T) {
	layout := updatesLayout("v1.0.0")
	d := &editor{ctx: t.Context()}
	hiddenDialog(t, d, layout.template(), updatesProc)
	s := d.style
	if windowText(s.control(updateAboutButton)) != "About PadRelay" {
		t.Fatalf("unexpected About label: %q", windowText(s.control(updateAboutButton)))
	}
	b := newMapBitmap(0, 32, 32)
	defer b.close()
	for _, dpi := range []int32{96, 120, 144, 168, 192, 288} {
		w, h := layout.fit(editorRect{right: 3840, bottom: 2160}, dpi, false)
		s.resize(0, 0, w, h)
		for _, c := range layout.controls {
			if c.id == windowClose {
				continue
			}
			r := s.fieldRect(s.control(int(c.id))).inset(s.px(6))
			font := s.faceFor(int(c.id))
			if c.class == 0x80 {
				font = s.medium
				if textWidth(b.dc, font, c.title) > r.right-r.left-s.px(8) {
					t.Errorf("clipped button at %d DPI: %q (box width %d)", dpi, c.title, r.right-r.left)
				}
				continue
			}
			if c.class != 0x82 {
				continue
			}
			if c.style&0x200 != 0 {
				if textWidth(b.dc, font, c.title) > r.right-r.left {
					t.Errorf("clipped caption at %d DPI: %q", dpi, c.title)
				}
			} else if wrapped(b.dc, font, r, 0, c.title, true) > r.bottom-r.top {
				t.Errorf("clipped hint at %d DPI: %q", dpi, c.title)
			}
		}
		brandRect := s.fieldRect(s.control(brandLabel)).inset(s.px(6))
		aboutRect := s.fieldRect(s.control(updateAboutButton)).inset(s.px(6))
		closeRect := s.fieldRect(s.control(windowClose)).inset(s.px(6))
		if brandRect.right > aboutRect.left || aboutRect.right > closeRect.left {
			t.Errorf("overlapping header controls at %d DPI: brand=%+v about=%+v close=%+v", dpi, brandRect, aboutRect, closeRect)
		}
	}
}

func TestUpdatesPreview(t *testing.T) {
	dir := previewDirectory(t)
	d := &editor{ctx: t.Context()}
	hiddenDialog(t, d, updatesLayout("v1.0.0").template(), updatesProc)
	if windowText(d.style.control(checkAppButton)) != "Check for updates" || windowText(d.style.control(openSteamButton)) != "Open Steam Settings" || windowText(d.style.control(updateAboutButton)) != "About PadRelay" {
		t.Fatal("ambiguous update actions")
	}
	if strings.Contains(windowText(d.style.control(updateAppHint)), "Steam") || !strings.Contains(windowText(d.style.control(updateDeviceHint)), "Controller") {
		t.Fatal("update destinations not separated")
	}
	captureDialog(t, dir, "updates", d.style)
}
