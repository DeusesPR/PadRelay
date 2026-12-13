package standalone

import (
	"testing"
)

// Check real child windows after pop-up panels are replaced and moved
// between displays. The hidden parent keeps these tests off the desktop.
func TestEditorPanelLayout(t *testing.T) {
	e := offlineEditor(t, testFlightControls())
	s := e.style
	b := newMapBitmap(0, 32, 32)
	defer b.close()
	type child struct {
		id   int
		name string
		box  editorRect
	}
	var dpi int32
	check := func(page string) {
		t.Helper()
		var shown []child
		for _, c := range s.layout.controls {
			id := int(c.id)
			h := s.control(id)
			flags, _, _ := getWindowLong.Call(h, ^uintptr(15))
			if flags&wsVisible == 0 {
				continue
			}
			box := s.fieldRect(h).inset(s.px(6))
			name := windowText(h)
			if box.left < 0 || box.top < 0 || box.right > s.width || box.bottom > s.height {
				t.Fatalf("%s, %d DPI: %q (%d) outside client area: %+v", page, dpi, name, id, box)
			}
			for _, prev := range shown {
				r := prev.box
				if width, height := min(box.right, r.right)-max(box.left, r.left), min(box.bottom, r.bottom)-max(box.top, r.top); width > s.px(1) && height > s.px(1) {
					t.Fatalf("%s, %d DPI: %q (%d) %+v overlaps %q (%d) %+v", page, dpi, name, id, box, prev.name, prev.id, r)
				}
			}
			shown = append(shown, child{id, name, box})
			if (id == helpLabel || id == shortcutHint) && name != "" {
				if need := wrapped(b.dc, s.faceFor(id), box, 0, name, true); need > box.bottom-box.top+s.px(1) {
					t.Fatalf("%s, %d DPI: %q needs %d px, has %d", page, dpi, name, need, box.bottom-box.top)
				}
			}
		}
	}
	for _, dpi = range []int32{96, 120, 144, 168, 192, 288} {
		w, h := s.layout.fit(editorRect{right: 3840, bottom: 2160}, dpi, false)
		s.resize(0, 0, w, h)
		e.overview()
		check("map")
		for part, p := range parts {
			for page, key := range p.pages {
				e.choose(part, page)
				check(key)
			}
		}
		e.choose(indexOfPart("b"), 0)
		e.command(groupKey, 0)
		check("keyboard")
		e.command(groupMouse, 0)
		check("mouse")
		e.command(groupXbox, 0)
		e.command(quickA, 0)
		e.command(rapidPress, 0)
		check("repeat")
		e.command(buttonMore, 0)
		check("advanced")
		e.choose(indexOfPart("lt"), 2)
		e.command(rapidPress, 0)
		check("trigger")
		e.command(buttonMore, 0)
		check("trigger timing")
		e.overview()
		e.command(newSet, 0)
		e.syncDraft()
		check("pick shortcut")
		e.cancelNewSet()
		e.editControlSet(1)
		e.openActivation()
		check("existing shortcut")
		e.overview()
		e.command(testButton, 0)
		check("test")
		e.command(returnToEdit, 0)
		e.editControlSet(0)
	}
}
