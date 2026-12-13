package standalone

import (
	"strings"
	"testing"
)

func TestPressStylesInLayoutAndTriggerPreview(t *testing.T) {
	for _, tc := range []struct {
		mode          buttonMode
		delay, rate   int
		detail, short string
	}{
		{modeHeld, 0, 0, "Normal", "A + B"},
		{modeTap, 0, 0, "Tap within 250 ms", "A + B · Tap"},
		{modeLong, 420, 0, "Long press, 420 ms", "A + B · Long press"},
		{modeDouble, 100, 0, "Double press, 100 ms apart", "A + B ×2"},
		{modeToggle, 0, 0, "Toggle", "A + B · Toggle"},
		{modeRapidToggle, 0, 1, "Rapid (toggle), 1 press per second", "A + B · 1/s · Toggle"},
	} {
		b := binding{Output: "a", Also: "b", Mode: tc.mode, Delay: tc.delay, Rate: tc.rate}
		if got := describeBinding(b); got != "Xbox A + Xbox B   ·   "+tc.detail {
			t.Errorf("%s layout shows %q", tc.mode, got)
		}
		if got := shortPull(b); got != tc.short {
			t.Errorf("%s trigger shows %q", tc.mode, got)
		}
	}
}

func TestOverviewLabels(t *testing.T) {
	p := newProfile("")
	p.Bindings["r4"] = binding{Output: "b", Mode: modeRapidToggle, Rate: 16}
	labels := p.mappingLabels()
	if !strings.Contains(labels["r4"], "Xbox B · 16/s · Toggle") {
		t.Error(labels["r4"])
	}
	for _, rear := range []bool{false, true} {
		m := controllerMap{rear: rear}
		rows := m.rows()
		seen := make(map[string]int)
		for _, items := range rows {
			for _, item := range items {
				seen[item.id]++
				if labels[item.id] == "" {
					t.Errorf("missing label for %q", item.id)
				}
			}
		}
		for _, target := range m.targets() {
			if seen[target.id] != 1 {
				t.Errorf("expected one label for %q", target.id)
			}
		}
	}
}

func TestConnectorsFollowOnlyRelevantControls(t *testing.T) {
	for _, rear := range []bool{false, true} {
		m := controllerMap{rear: rear}
		check := func(want ...string) {
			t.Helper()
			for _, target := range m.targets() {
				visible, live := m.connectorState(target.id)
				needed := false
				for _, id := range want {
					needed = needed || target.id == id
				}
				if visible != needed || live != (m.active&target.live != 0) {
					t.Errorf("connector %s visible=%t live=%t, wanted %v", target.id, visible, live, want)
				}
			}
		}
		targets := m.targets()
		first, last := targets[0], targets[len(targets)-1]
		check()
		m.hovered = first.id
		check(first.id)
		m.hovered = ""
		m.selected = first.id
		check(first.id)
		m.active = last.pressed
		check(first.id, last.id)
		m.selected = ""
		check(last.id)
		m.active = 0
		check()
	}
}

func TestPhotoOutlineKeepsButtonCenters(t *testing.T) {
	const w, h = 800, 450
	b := mapBitmap{width: w, height: h, pixels: make([]byte, w*h*4)}
	for side, targets := range [][]mapTarget{frontTargets, rearTargets} {
		for _, target := range targets {
			clear(b.pixels)
			m := controllerMap{frame: b, stage: mapBitmap{width: w, height: h, pixels: make([]byte, w*h*4)}, rear: side == 1, active: target.pressed}
			m.paintControl(mapRect{0, 0, w, h}, target)
			p := m.pose(target)
			center := 4 * (int(target.y+p.dy)*w + int(target.x+p.dx))
			if b.pixels[center] != 0 || b.pixels[center+1] != 0 || b.pixels[center+2] != 0 {
				t.Errorf("%d %s face was tinted at center: %v", side, target.id, b.pixels[center:center+3])
			}
			lit := false
			for i := 1; i < len(b.pixels); i += 4 {
				if b.pixels[i] > 100 {
					lit = true
					break
				}
			}
			if !lit {
				t.Errorf("%s lost outline", target.id)
			}
		}
	}
}
