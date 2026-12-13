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
	ctx, cancel := context.WithCancel(t.Context())
	e := editor{ctx: ctx}
	e.finishGuide(false, cancelButton)
	e.finishGuide(true, 0)
	cancel()
	e.finishGuide(true, guideTryTest)
	if _, err := os.Stat(filepath.Join(root, "PadRelay")); !os.IsNotExist(err) {
		t.Fatal("checking startup, manual help or shutdown created app data")
	}
	e.ctx = t.Context()
	e.finishGuide(true, cancelButton)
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

func TestGuideOpensOfflineTestWithDraft(t *testing.T) {
	t.Setenv("APPDATA", t.TempDir())
	e := offlineEditor(t, newProfile(""))
	e.save = func(profileSet) error {
		t.Fatal("opening Test saved the draft")
		return nil
	}
	e.canvas.onSelect("b")
	e.command(quickX, 0)
	e.syncDraft()
	e.finishGuide(false, cancelButton)
	if !e.dirty || !e.detail || e.testing || !guidePending() {
		t.Fatal("closing manual help changed the editing session")
	}
	e.finishGuide(true, guideTryTest)
	if guidePending() || !e.testing || e.tester == nil || e.connected {
		t.Fatal("Open Test did not dismiss the welcome and start the offline tester")
	}
	e.simulatePress("b")
	if e.sample.output != "Xbox X" {
		t.Fatalf("expected the unsaved mapping in Test, got %q", e.sample.output)
	}
	before := e.tester
	e.finishGuide(false, guideTryTest)
	if e.tester != before || e.sample.output != "Xbox X" {
		t.Fatal("Back to Test restarted the current test")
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

func TestGuideAtDisplayScales(t *testing.T) {
	d := hiddenGuide(t, true, false)
	s := d.style
	if windowText(s.control(cancelButton)) != "Skip" || windowText(s.control(guideTryTest)) != "Open Test" {
		t.Fatal("new users need a choice to skip or try the tester")
	}
	b := newMapBitmap(0, 32, 32)
	defer b.close()
	for _, dpi := range []int32{96, 120, 144, 168, 192, 288} {
		w, h := d.layout.fit(editorRect{right: 3840, bottom: 2160}, dpi, false)
		s.resize(0, 0, w, h)
		for _, c := range d.layout.controls {
			if c.class != 0x82 {
				continue
			}
			r := s.fieldRect(s.control(int(c.id)))
			font := s.faceFor(int(c.id))
			if c.style&0x200 != 0 {
				if textWidth(b.dc, font, c.title) > r.right-r.left {
					t.Errorf("clipped caption at %d DPI: %q", dpi, c.title)
				}
			} else if wrapped(b.dc, font, r, 0, c.title, true) > r.bottom-r.top {
				t.Errorf("clipped instructions at %d DPI: %q", dpi, c.title)
			}
		}
	}
}

func TestGuidePreview(t *testing.T) {
	dir := previewDirectory(t)
	d := hiddenGuide(t, true, false)
	captureDialog(t, dir, "guide", d.style)
	m := hiddenGuide(t, false, true)
	if m.style.control(cancelButton) != 0 || windowText(m.style.control(guideTryTest)) != "Back to Test" {
		t.Fatal("help requested from Test should return to that test")
	}
	captureDialog(t, dir, "guide-in-test", m.style)
}
