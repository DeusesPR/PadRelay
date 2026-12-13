package standalone

import "testing"

func TestLiveMarkerBounds(t *testing.T) {
	photo := mapRect{0, 0, 800, 450}
	m := controllerMap{active: livePadTouch[0]}
	left := m.markers(photo, 50|50<<8)
	if left[0].bounds.left == 0 || left[1] != (positionMarker{}) {
		t.Fatal(left)
	}
	moved := m.markers(photo, 70|50<<8)
	if moved[0].bounds.left <= left[0].bounds.left {
		t.Fatal(moved)
	}
	m.active = 0
	if m.markers(photo, 0) != ([2]positionMarker{}) {
		t.Fatal("stale touch")
	}
	m.rear = true
	back := m.markers(photo, 73<<40)
	if back[0] != (positionMarker{}) || back[1].amount != 73 || back[1].bounds.left >= 400 {
		t.Fatal(back)
	}
	if m.markers(photo, 0) != ([2]positionMarker{}) {
		t.Fatal("stale trigger")
	}
}

func TestDialogFit(t *testing.T) {
	for _, d := range []dialogLayout{profileLayout(), feedbackLayout(true), feedbackLayout(false), gamePickerLayout(), libraryLayout(), modePromptLayout()} {
		ids := map[uint16]bool{}
		for _, c := range d.controls {
			if c.id == 0 || ids[c.id] {
				t.Fatalf("%s duplicated control number %d", d.title, c.id)
			}
			ids[c.id] = true
		}
		for _, size := range [][3]int32{{3840, 2080, 144}, {1920, 1020, 120}, {1366, 720, 96}, {1280, 670, 120}, {768, 1024, 192}, {5120, 2880, 240}} {
			area := editorRect{right: size[0], bottom: size[1]}
			w, h := d.fit(area, size[2], false)
			x, y := d.fit(area, size[2], true)
			if w > x || h > y || x > size[0] || y > size[1] || w < 1 || h < 1 {
				t.Errorf("%s %v fit %d,%d / %d,%d", d.title, size, w, h, x, y)
			}
		}
	}
}
