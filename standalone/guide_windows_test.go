package standalone

import (
	"context"
	"os"
	"path/filepath"
	"testing"
)

func TestGuideDismissalIsPerUser(t *testing.T) {
	root := t.TempDir()
	t.Setenv("APPDATA", root)
	if !guidePending() {
		t.Fatal("a new user should see the guide")
	}
	helped := 0
	help := func() { helped++ }
	ctx, cancel := context.WithCancel(t.Context())
	e := editor{ctx: ctx}
	e.finishGuide(false, cancelButton, help)
	e.finishGuide(true, 0, help)
	e.ending.Store(true)
	e.finishGuide(true, saveButton, help)
	e.finishGuide(true, playButton, help)
	e.ending.Store(false)
	cancel()
	e.finishGuide(true, guideTryTest, help)
	e.finishGuide(true, saveButton, help)
	e.finishGuide(true, playButton, help)
	if helped != 0 {
		t.Fatalf("connection help opened without an explicit live click: %d", helped)
	}
	if _, err := os.Stat(filepath.Join(root, "PadRelay")); !os.IsNotExist(err) {
		t.Fatal("checking startup, manual help or shutdown created app data")
	}
	e.ctx = t.Context()
	e.finishGuide(true, saveButton, help)
	if helped != 0 {
		t.Fatalf("Customize controls should not open connection help: %d", helped)
	}
	path := guideMarker(false)
	info, err := os.Stat(path)
	if err != nil || !info.Mode().IsRegular() || info.Size() != 0 || guidePending() {
		t.Fatalf("expected an empty dismissal marker, got %v, %v", info, err)
	}
	if entries, err := os.ReadDir(filepath.Dir(path)); err != nil || len(entries) != 1 {
		t.Fatalf("dismissing the guide wrote unrelated settings: %v %v", entries, err)
	}
	t.Setenv("APPDATA", t.TempDir())
	if !guidePending() {
		t.Fatal("dismissal was shared with a different user")
	}
}

func TestGuideMarkerNeverClobbersFiles(t *testing.T) {
	root := t.TempDir()
	t.Setenv("APPDATA", root)
	path := guideMarker(true)
	if err := os.WriteFile(path, []byte("unrelated"), 0600); err != nil {
		t.Fatal(err)
	}
	dismissGuide()
	if b, err := os.ReadFile(path); err != nil || string(b) != "unrelated" {
		t.Fatalf("existing entry changed: %q %v", b, err)
	}
	t.Setenv("APPDATA", "relative")
	if guidePending() || guideMarker(true) != "" {
		t.Fatal("a relative path must not redirect guide storage")
	}
}

func TestGuideFirstRunCustomizeAndConnectionHelp(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	e := offlineEditor(t, newProfile(""))
	e.save = func(profileSet) error {
		t.Fatal("dismissing the guide saved the draft")
		return nil
	}
	helped := 0
	help := func() { helped++ }

	e.finishGuide(true, saveButton, help)
	if guidePending() || e.testing || e.tester != nil || helped != 0 {
		t.Fatalf("Customize controls should dismiss welcome and stay in editor: pending=%v testing=%v helped=%d", guidePending(), e.testing, helped)
	}

	t.Setenv("APPDATA", t.TempDir())
	e.finishGuide(true, cancelButton, help)
	if guidePending() || e.testing || e.tester != nil || helped != 0 {
		t.Fatalf("Esc/close should dismiss welcome and stay in editor: pending=%v testing=%v helped=%d", guidePending(), e.testing, helped)
	}

	t.Setenv("APPDATA", t.TempDir())
	e.finishGuide(true, playButton, help)
	if guidePending() || e.testing || e.tester != nil || helped != 1 {
		t.Fatalf("How to connect should dismiss welcome and invoke help once: pending=%v testing=%v helped=%d", guidePending(), e.testing, helped)
	}

	t.Setenv("APPDATA", t.TempDir())
	e.finishGuide(false, playButton, help)
	if !guidePending() || e.testing || helped != 2 {
		t.Fatalf("manual How to connect should not mark first run seen: pending=%v testing=%v helped=%d", guidePending(), e.testing, helped)
	}

	e.finishGuide(true, guideOpenTest, help)
	if guidePending() || !e.testing || e.tester == nil || e.connected || helped != 2 {
		t.Fatalf("secondary Open Test should dismiss welcome and start offline Test: pending=%v testing=%v helped=%d", guidePending(), e.testing, helped)
	}
	before := e.tester
	e.finishGuide(false, playButton, help)
	if !e.testing || e.tester != before || helped != 3 {
		t.Fatalf("How to connect from Test should preserve active test session: testing=%v same=%v helped=%d", e.testing, e.tester == before, helped)
	}
	e.exitTest(true)
}

func TestGuideOpensOfflineTestWithDraft(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	e := offlineEditor(t, newProfile(""))
	e.save = func(profileSet) error {
		t.Fatal("opening Test saved the draft")
		return nil
	}
	helped := 0
	help := func() { helped++ }
	e.canvas.onSelect("b")
	e.command(quickX, 0)
	e.syncDraft()
	e.finishGuide(false, cancelButton, help)
	if !e.dirty || !e.detail || e.testing || !guidePending() || helped != 0 {
		t.Fatal("closing manual help changed the editing session")
	}
	e.finishGuide(false, guideTryTest, help)
	if !guidePending() || !e.testing || e.tester == nil || e.connected || helped != 0 {
		t.Fatal("manual Open Test did not preserve first-run state and start the offline tester")
	}
	e.simulatePress("b")
	if e.sample.output != "Xbox X" {
		t.Fatalf("expected the unsaved mapping in Test, got %q", e.sample.output)
	}
	before := e.tester
	e.finishGuide(false, guideTryTest, help)
	if e.tester != before || e.sample.output != "Xbox X" {
		t.Fatal("Back to Test restarted the current test")
	}
	e.finishGuide(false, cancelButton, help)
	if e.tester != before || e.sample.output != "Xbox X" {
		t.Fatal("closing help from Test restarted the current test")
	}
	e.simulateRelease()
	e.exitTest(true)
	if !e.detail || !e.dirty || e.current().binding(sourceIndex["b"]).Output != "x" {
		t.Fatal("the guide lost an unsaved edit")
	}
}

func hiddenGuide(t *testing.T, automatic, testing bool) *guideForm {
	t.Helper()
	d := &guideForm{layout: guideLayout(automatic, testing)}
	d.ctx = t.Context()
	hiddenDialog(t, d, d.layout.template(), guideProc)
	return d
}

func guideDefaultID(hwnd uintptr) uint16 {
	res, _, _ := editorSendMessage.Call(hwnd, 0x400, 0, 0) // DM_GETDEFID
	return uint16(res)
}

func TestGuideAtDisplayScales(t *testing.T) {
	modes := []struct {
		name      string
		automatic bool
		testing   bool
		defID     uint16
		check     func(t *testing.T, s *editorStyle)
	}{
		{
			name:      "welcome",
			automatic: true,
			defID:     saveButton,
			check: func(t *testing.T, s *editorStyle) {
				if windowText(s.control(saveButton)) != "Customize controls" {
					t.Fatalf("expected Customize controls primary action, got %q", windowText(s.control(saveButton)))
				}
				if windowText(s.control(guideOpenTest)) != "Open Test" {
					t.Fatalf("expected Open Test secondary action, got %q", windowText(s.control(guideOpenTest)))
				}
				if s.control(guideTryTest) != 0 || s.control(cancelButton) != 0 {
					t.Fatal("welcome should use Customize controls as primary without duplicate Skip or primary Open Test")
				}
				if windowText(s.control(playButton)) != "How to connect" {
					t.Fatalf("expected How to connect button, got %q", windowText(s.control(playButton)))
				}
			},
		},
		{
			name:  "manual",
			defID: cancelButton,
			check: func(t *testing.T, s *editorStyle) {
				if windowText(s.control(cancelButton)) != "Close" || windowText(s.control(guideTryTest)) != "Open Test" {
					t.Fatalf("manual guide buttons mismatch: close=%q test=%q", windowText(s.control(cancelButton)), windowText(s.control(guideTryTest)))
				}
				if windowText(s.control(playButton)) != "How to connect" {
					t.Fatalf("expected How to connect button, got %q", windowText(s.control(playButton)))
				}
			},
		},
		{
			name:    "in-test",
			testing: true,
			defID:   guideTryTest,
			check: func(t *testing.T, s *editorStyle) {
				if s.control(cancelButton) != 0 || windowText(s.control(guideTryTest)) != "Back to Test" {
					t.Fatal("help requested from Test should return to that test")
				}
				if windowText(s.control(playButton)) != "How to connect" {
					t.Fatalf("expected How to connect button, got %q", windowText(s.control(playButton)))
				}
			},
		},
	}

	b := newMapBitmap(0, 32, 32)
	defer b.close()
	for _, mode := range modes {
		t.Run(mode.name, func(t *testing.T) {
			d := hiddenGuide(t, mode.automatic, mode.testing)
			s := d.style
			mode.check(t, s)
			if got := guideDefaultID(d.hwnd.Load()); got != mode.defID {
				t.Fatalf("expected default button %d, got %d", mode.defID, got)
			}
			for _, dpi := range []int32{96, 120, 144, 168, 192, 288} {
				w, h := d.layout.fit(editorRect{right: 3840, bottom: 2160}, dpi, false)
				s.resize(0, 0, w, h)
				rects := make([]editorRect, len(d.layout.controls))
				for i, c := range d.layout.controls {
					h := s.control(int(c.id))
					r := s.fieldRect(h).inset(s.px(6))
					rects[i] = r
					switch c.class {
					case 0x82:
						font := s.faceFor(int(c.id))
						if c.style&0x200 != 0 {
							if textWidth(b.dc, font, c.title) > r.right-r.left {
								t.Errorf("clipped caption at %d DPI: %q", dpi, c.title)
							}
						} else if wrapped(b.dc, font, r, 0, c.title, true) > r.bottom-r.top {
							t.Errorf("clipped instructions at %d DPI: %q", dpi, c.title)
						}
					case 0x80:
						if c.id == windowClose {
							continue
						}
						style, _, _ := getWindowLong.Call(h, ^uintptr(15)) // GWL_STYLE
						enabled, _, _ := editorIsWindowEnabled.Call(h)
						if style&0x10000 == 0 || enabled == 0 {
							t.Errorf("button %d (%q) is not keyboard-reachable at %d DPI", c.id, c.title, dpi)
						}
						need := textWidth(b.dc, s.medium, c.title) + s.px(10)
						if buttonIcons[int(c.id)] != "" {
							need += s.px(20) + s.px(7)
						}
						if need > r.right-r.left {
							t.Errorf("clipped button at %d DPI: %q (need %d > %d)", dpi, c.title, need, r.right-r.left)
						}
					}
				}
				for i := range rects {
					for j := i + 1; j < len(rects); j++ {
						a, c := rects[i], rects[j]
						if a.left < c.right && c.left < a.right && a.top < c.bottom && c.top < a.bottom {
							t.Errorf("overlapping controls at %d DPI: %d (%q) and %d (%q)",
								dpi, d.layout.controls[i].id, d.layout.controls[i].title,
								d.layout.controls[j].id, d.layout.controls[j].title)
						}
					}
				}
			}
		})
	}
}

func TestGuidePreview(t *testing.T) {
	dir := previewDirectory(t)
	d := hiddenGuide(t, true, false)
	captureDialog(t, dir, "guide", d.style)
	manual := hiddenGuide(t, false, false)
	captureDialog(t, dir, "guide-manual", manual.style)
	m := hiddenGuide(t, false, true)
	if m.style.control(cancelButton) != 0 || windowText(m.style.control(guideTryTest)) != "Back to Test" {
		t.Fatal("help requested from Test should return to that test")
	}
	captureDialog(t, dir, "guide-in-test", m.style)
}
