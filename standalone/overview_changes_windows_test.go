package standalone

import (
	"image/png"
	"os"
	"path/filepath"
	"strings"
	"testing"
)

func TestOverviewViewMenuBoundsAndSpacing(t *testing.T) {
	if _, ok := calloutSymbols["back"]; ok {
		t.Fatal("View should use a text label, not an anonymous icon glyph")
	}
	if _, ok := calloutSymbols["start"]; ok {
		t.Fatal("Menu should use a text label, not an anonymous icon glyph")
	}
	e := offlineEditor(t, newProfile(""))
	checkMode := func(mode string, dpi int32) {
		t.Helper()
		m := e.canvas
		client, _ := m.clientPhoto()
		var rects []struct {
			id string
			r  editorRect
		}
		var viewRect, menuRect, aRect editorRect
		for side, items := range m.rows() {
			for i, c := range items {
				r := m.keyRect(client, side, i, len(items))
				if r.left < 0 || r.top < 0 || r.right > client.width() || r.bottom > client.height() {
					t.Fatalf("%s @ %d DPI: %s rect %v out of client %v", mode, dpi, c.id, r, client)
				}
				rects = append(rects, struct {
					id string
					r  editorRect
				}{c.id, r})
				switch c.id {
				case "back":
					viewRect = r
				case "start":
					menuRect = r
				case "a":
					aRect = r
				}
			}
		}
		for _, pair := range []struct {
			id string
			r  editorRect
		}{{"back", viewRect}, {"start", menuRect}} {
			w, h := pair.r.right-pair.r.left, pair.r.bottom-pair.r.top
			if w <= h || w <= aRect.right-aRect.left {
				t.Fatalf("%s @ %d DPI: %s keycap %v should be wider than standard keycap %v", mode, dpi, pair.id, pair.r, aRect)
			}
			midY := (pair.r.top + pair.r.bottom) / 2
			for _, x := range []int32{pair.r.left + 2, (pair.r.left + pair.r.right) / 2, pair.r.right - 2} {
				if got := m.partAt(x, midY); got != pair.id {
					t.Fatalf("%s @ %d DPI: %s hit at (%d,%d) = %q", mode, dpi, pair.id, x, midY, got)
				}
			}
		}
		// Ensure expanded hit boxes (with -4px inset) never overlap any neighbor.
		pad := m.style.px(4)
		for i := range rects {
			a := rects[i].r.inset(-pad)
			for j := i + 1; j < len(rects); j++ {
				b := rects[j].r.inset(-pad)
				if a.left < b.right && a.right > b.left && a.top < b.bottom && a.bottom > b.top {
					t.Fatalf("%s @ %d DPI: hit areas for %s (%v) and %s (%v) overlap", mode, dpi, rects[i].id, rects[i].r, rects[j].id, rects[j].r)
				}
			}
		}
	}
	for _, dpi := range []int32{96, 120, 144, 192} {
		w, h := e.style.layout.fit(editorRect{right: 3840, bottom: 2160}, dpi, false)
		e.style.resize(0, 0, w, h)
		e.overview()
		checkMode("landscape", dpi)
		clickView(t, e.canvas, "b")
		if c, _ := e.canvas.clientPhoto(); c.width() >= c.height() {
			t.Fatalf("expected portrait mode in detail at %d DPI", dpi)
		}
		checkMode("portrait", dpi)
		e.command(doneButton, 0)
	}
}

func TestOverviewDiffAndLayerComparison(t *testing.T) {
	// Default profile: no markers and helpful first-time idle summaries.
	def := newProfile("")
	baseState := buildOverviewState(def, def, newProfile(""), 0)
	for id, mark := range baseState.marks {
		if mark != 0 {
			t.Fatalf("default profile marked %q with %v", id, mark)
		}
	}
	if !strings.Contains(baseState.idle[0], "Click") || !strings.Contains(baseState.idle[1], "New set") || !strings.Contains(baseState.idle[1], "hold") {
		t.Fatalf("expected default idle prompts, got %q / %q", baseState.idle[0], baseState.idle[1])
	}
	if !strings.Contains(baseState.hover["back"], "View") || !strings.Contains(baseState.hover["back"], "Xbox Back") {
		t.Fatalf("unexpected View hover: %q", baseState.hover["back"])
	}
	if !strings.Contains(baseState.hover["start"], "Menu") || !strings.Contains(baseState.hover["start"], "Xbox Start") {
		t.Fatalf("unexpected Menu hover: %q", baseState.hover["start"])
	}

	// Explicit no-op entries must not register as remapped.
	noop := newProfile("")
	noop.Bindings["a"] = binding{Output: "a", Mode: modeHeld}
	noop.Axes["left-trigger"] = axisOptions{Target: targetLeftTrig, Sensitivity: 100, Curve: curveLinear, Threshold: 70, Soft: 15}
	noopState := buildOverviewState(noop, noop, newProfile(""), 0)
	if noopState.marks["a"] != 0 || noopState.marks["lt"] != 0 {
		t.Fatalf("no-op entries marked controls: a=%v lt=%v", noopState.marks["a"], noopState.marks["lt"])
	}

	// Synthetic profile with button remaps, analog diffs, and layer switches.
	p := newProfile("")
	p.Bindings["a"] = binding{Output: "key-32", Mode: modeToggle}
	p.Bindings["back"] = binding{Output: "key-27", Mode: modeHeld}
	p.Bindings["r4"] = binding{Output: "b", Mode: modeRapidToggle, Rate: 16}
	p.Bindings["r5"] = binding{Output: "y", Mode: modeLong, Delay: 350}
	p.Bindings["ls"] = binding{Output: "", Mode: modeHeld}
	p.Axes["left-stick"] = axisOptions{Target: targetLeftStick, Deadzone: 18, Sensitivity: 100, Curve: curvePrecision, InvertY: true}
	p.Axes["left-pad"] = axisOptions{Target: targetMouse, Deadzone: 18, Sensitivity: 120, Curve: curveLinear}
	p.Axes["left-trigger"] = axisOptions{Target: targetLeftTrig, Sensitivity: 100, Curve: curveLinear, Soft: 20, Threshold: 85}
	p.Sets = []actionSet{
		{
			Name: "Aim",
			Hold: "l4",
			Bindings: map[string]binding{
				"a": {Output: "key-32", Mode: modeToggle}, // identical to base -> not a layer diff
				"b": {Output: "x", Mode: modeHeld},        // layer override
			},
			Axes: map[string]axisOptions{
				"right-stick": {Target: targetRightStick, Sensitivity: 65, Curve: curvePrecision, InvertY: true},
			},
		},
		{
			Name:   "Utility",
			Hold:   "r5",
			Latch:  true,
			HoldMS: 300,
		},
		{
			Name:   "Shortcut",
			Hold:   "l5",
			Second: "start",
		},
		{
			Name: "Focus",
			Hold: "rt-soft",
		},
	}

	st0 := buildOverviewState(p, p.effective(0), newProfile(""), 0)
	wantMarks0 := map[string]controlMark{
		"a":          markChanged,
		"back":       markChanged,
		"ls":         markChanged,
		"lpad-click": markChanged,
		"lt":         markChanged,
		"r4":         markChanged,
		"l4":         markSwitch,
		"r5":         markChanged | markSwitch,
		"l5":         markSwitch,
		"start":      markSwitch,
		"rt":         markSwitch,
		"b":          0,
		"rs":         0,
	}
	for id, want := range wantMarks0 {
		if got := st0.marks[id]; got != want {
			t.Errorf("base mark[%s] = %v, want %v", id, got, want)
		}
	}
	// Verify meaningful hover strings.
	for _, tc := range []struct {
		id   string
		want []string
	}{
		{"a", []string{"A", "Key Space", "Toggle"}},
		{"back", []string{"View", "Key Escape"}},
		{"ls", []string{"Left stick", "Click off", "Precision", "Invert Y", "Deadzone 18%"}},
		{"lt", []string{"L2 trigger", "Soft 20% / Full 85%"}},
		{"l4", []string{"L4", "Hold for Aim"}},
		{"r5", []string{"R5", "Xbox Y", "Long press", "Toggle Utility"}},
		{"l5", []string{"L5", "Menu", "Shortcut"}},
		{"start", []string{"Menu", "L5", "Shortcut"}},
		{"rt", []string{"R2 trigger", "Soft pull:", "Hold for Focus"}},
	} {
		got := st0.hover[tc.id]
		for _, sub := range tc.want {
			if !strings.Contains(got, sub) {
				t.Errorf("base hover[%s] = %q, missing %q", tc.id, got, sub)
			}
		}
	}
	if !strings.Contains(st0.idle[0], "remapped") || !strings.Contains(st0.idle[0], "Switch buttons  Menu") {
		t.Errorf("unexpected base front idle: %q", st0.idle[0])
	}
	if !strings.Contains(st0.idle[1], "remapped") || !strings.Contains(st0.idle[1], "Switch buttons") {
		t.Errorf("unexpected base back idle: %q", st0.idle[1])
	}

	// Layer 1 ("Aim"): compare effective vs current base.
	st1 := buildOverviewState(p, p.effective(1), p.effective(0), 1)
	wantMarks1 := map[string]controlMark{
		"a":          0,           // matches base
		"back":       0,           // matches base
		"ls":         0,           // matches base
		"lpad-click": 0,           // matches base
		"lt":         0,           // matches base
		"r4":         0,           // matches base
		"b":          markChanged, // overridden in set 1
		"rs":         markChanged, // analog overridden in set 1
		"l4":         markSwitch,
		"r5":         markSwitch, // base remap matches, switch still shown
		"l5":         markSwitch,
		"start":      markSwitch,
		"rt":         markSwitch,
	}
	for id, want := range wantMarks1 {
		if got := st1.marks[id]; got != want {
			t.Errorf("set 1 mark[%s] = %v, want %v", id, got, want)
		}
	}
	if !strings.Contains(st1.hover["rs"], "Precision") || !strings.Contains(st1.hover["rs"], "Invert Y") || !strings.Contains(st1.hover["rs"], "Sens 65%") {
		t.Errorf("set 1 hover[rs] = %q", st1.hover["rs"])
	}
	if !strings.Contains(st1.idle[0], "2 changes vs Base") || !strings.Contains(st1.idle[0], "B") || !strings.Contains(st1.idle[0], "RS") {
		t.Errorf("unexpected set 1 front idle: %q", st1.idle[0])
	}
	if !strings.Contains(st1.idle[1], "Same as Base") || !strings.Contains(st1.idle[1], "Switch buttons") {
		t.Errorf("unexpected set 1 back idle: %q", st1.idle[1])
	}
}

func TestRefreshMappingLabelsUpdatesBothViews(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	for _, m := range e.views() {
		if m.controlMarks["r4"] != 0 || m.idleSummary[0] == "" || m.idleSummary[1] == "" {
			t.Fatalf("rear=%v missing initial overview state", m.rear)
		}
	}
	p := e.profiles.at(e.profile)
	p.Bindings["r4"] = binding{Output: "x", Mode: modeHeld}
	p.Axes["right-stick"] = axisOptions{Target: targetRightStick, Sensitivity: 130, Curve: curveLinear}
	p.Sets = []actionSet{{
		Name:     "Layer",
		Hold:     "l4",
		Bindings: map[string]binding{"a": {Output: "y", Mode: modeHeld}},
	}}
	e.canvas.frameValid = true
	e.backCanvas.frameValid = true
	e.refreshMappingLabels()
	for _, m := range e.views() {
		if m.frameValid {
			t.Fatalf("rear=%v was not invalidated by refreshMappingLabels", m.rear)
		}
		if m.controlMarks["r4"] != markChanged || m.controlMarks["rs"] != markChanged || m.controlMarks["l4"] != markSwitch {
			t.Fatalf("rear=%v marks not refreshed: r4=%v rs=%v l4=%v", m.rear, m.controlMarks["r4"], m.controlMarks["rs"], m.controlMarks["l4"])
		}
		if !strings.Contains(m.hoverLabels["rs"], "Sens 130%") {
			t.Fatalf("rear=%v hoverLabels[rs] = %q", m.rear, m.hoverLabels["rs"])
		}
	}
	e.set = 1
	e.refreshMappingLabels()
	for _, m := range e.views() {
		if m.controlMarks["r4"] != 0 || m.controlMarks["rs"] != 0 || m.controlMarks["a"] != markChanged || m.controlMarks["l4"] != markSwitch {
			t.Fatalf("rear=%v layer marks wrong: r4=%v rs=%v a=%v l4=%v", m.rear, m.controlMarks["r4"], m.controlMarks["rs"], m.controlMarks["a"], m.controlMarks["l4"])
		}
		if !strings.Contains(m.idleSummary[0], "1 change vs Base (A)") {
			t.Fatalf("rear=%v layer front idle = %q", m.rear, m.idleSummary[0])
		}
	}
}

func TestOverviewMarkersIdleLineAndNoLoopAllocs(t *testing.T) {
	renderMap := func(t *testing.T, m *controllerMap) ([]byte, mapRect) {
		t.Helper()
		client, _ := m.clientPhoto()
		dst := newMapBitmap(0, client.width(), client.height())
		if dst.dc == 0 {
			t.Fatal("could not allocate offscreen bitmap")
		}
		defer dst.close()
		m.frameValid = false
		editorSendMessage.Call(m.hwnd, mapWMPrintClient, dst.dc, 0)
		mapGdiFlush.Call()
		out := make([]byte, len(dst.pixels))
		copy(out, dst.pixels)
		return out, client
	}

	e := offlineEditor(t, newProfile(""))
	defFront, client := renderMap(t, e.canvas)
	defBack, _ := renderMap(t, e.backCanvas)

	// Add a remapped control on front ("a") and a switch on back ("l4").
	p := e.profiles.at(e.profile)
	p.Bindings["a"] = binding{Output: "b", Mode: modeHeld}
	p.Sets = []actionSet{{Name: "Shift", Hold: "l4"}}
	e.refreshMappingLabels()
	modFront, _ := renderMap(t, e.canvas)
	modBack, _ := renderMap(t, e.backCanvas)

	// Verify visible pixel differences near the top-right corner of A (remapped dot)
	// and top-left corner of L4 (switch diamond).
	regionDiffers := func(a, b []byte, w int32, r editorRect) bool {
		for y := max(int32(0), r.top); y < r.bottom; y++ {
			for x := max(int32(0), r.left); x < r.right; x++ {
				off := int(y*w+x) * 4
				if a[off] != b[off] || a[off+1] != b[off+1] || a[off+2] != b[off+2] {
					return true
				}
			}
		}
		return false
	}
	var aRect, l4Rect editorRect
	for side, items := range e.canvas.rows() {
		for i, c := range items {
			if c.id == "a" {
				aRect = e.canvas.keyRect(client, side, i, len(items))
			}
		}
	}
	backClient, _ := e.backCanvas.clientPhoto()
	for side, items := range e.backCanvas.rows() {
		for i, c := range items {
			if c.id == "l4" {
				l4Rect = e.backCanvas.keyRect(backClient, side, i, len(items))
			}
		}
	}
	s := e.style
	if !regionDiffers(defFront, modFront, client.width(), editorRect{aRect.right - s.px(10), aRect.top - s.px(6), aRect.right + s.px(6), aRect.top + s.px(10)}) {
		t.Fatal("remapped dot marker did not render at top-right of A")
	}
	if !regionDiffers(defBack, modBack, backClient.width(), editorRect{l4Rect.left - s.px(6), l4Rect.top - s.px(6), l4Rect.left + s.px(10), l4Rect.top + s.px(10)}) {
		t.Fatal("switch diamond marker did not render at top-left of L4")
	}
	// Verify bottom idle line differs between default and customized overview.
	idleBand := editorRect{s.px(15), client.height() - s.px(47), client.width() - s.px(15), client.height() - s.px(10)}
	if !regionDiffers(defFront, modFront, client.width(), idleBand) {
		t.Fatal("front idle line did not update after remapping")
	}

	// Portrait detail view must NOT render the overview idle line.
	clickView(t, e.canvas, "b")
	detailFront, detailClient := renderMap(t, e.canvas)
	savedIdle := e.canvas.idleSummary
	e.canvas.idleSummary = [2]string{}
	detailNoIdle, _ := renderMap(t, e.canvas)
	e.canvas.idleSummary = savedIdle
	detailIdleBand := editorRect{s.px(15), detailClient.height() - s.px(47), detailClient.width() - s.px(15), detailClient.height() - s.px(10)}
	if regionDiffers(detailFront, detailNoIdle, detailClient.width(), detailIdleBand) {
		t.Fatal("portrait detail rendered an idle summary line")
	}
	e.command(doneButton, 0)

	// Test mode must NOT render the overview idle line or markers.
	e.command(testButton, 0)
	testFront, testClient := renderMap(t, e.canvas)
	savedMarks := e.canvas.controlMarks
	e.canvas.idleSummary = [2]string{}
	e.canvas.controlMarks = nil
	testPlain, _ := renderMap(t, e.canvas)
	e.canvas.idleSummary = savedIdle
	e.canvas.controlMarks = savedMarks
	if regionDiffers(testFront, testPlain, testClient.width(), editorRect{0, 0, testClient.width(), testClient.height()}) {
		t.Fatal("Test view was altered by overview idle line or control markers")
	}
	e.command(cancelButton, 0)

	// Hardware update loop must perform zero allocations.
	m := e.canvas
	maskA := uint64(1) << sourceIndex["a"]
	m.update(false, "", maskA, 0, 0)
	allocs := testing.AllocsPerRun(50, func() {
		m.update(false, "", maskA, 0, 0)
	})
	if allocs != 0 {
		t.Fatalf("controllerMap.update allocated %.1f times per call, want 0", allocs)
	}
}

func TestOverviewCheckPreview(t *testing.T) {
	dir := os.Getenv("PADRELAY_OVERVIEW_CHECK_DIR")
	if dir == "" {
		t.Skip("set PADRELAY_OVERVIEW_CHECK_DIR to export overview preview PNGs")
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		t.Fatal(err)
	}
	saveDialog := func(name string, s *editorStyle) {
		t.Helper()
		img := dialogPixels(t, s)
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

	// 1. Default profile overview (first-time player).
	eDefault := offlineEditor(t, newProfile(""))
	w96, h96 := eDefault.style.layout.fit(editorRect{right: 3840, bottom: 2160}, 96, false)
	eDefault.style.resize(0, 0, w96, h96)
	eDefault.overview()
	saveDialog("01-default-overview-96dpi", eDefault.style)

	// 2. Customized generic synthetic profile overview, hover states, layer view, and portrait detail.
	p := newProfile("")
	p.Bindings["a"] = binding{Output: "key-32", Mode: modeToggle}
	p.Bindings["back"] = binding{Output: "key-27", Mode: modeHeld}
	p.Bindings["r4"] = binding{Output: "b", Mode: modeRapidToggle, Rate: 16}
	p.Bindings["r5"] = binding{Output: "y", Mode: modeLong, Delay: 350}
	p.Axes["left-stick"] = axisOptions{Target: targetLeftStick, Deadzone: 18, Sensitivity: 100, Curve: curvePrecision, InvertY: true}
	p.Axes["left-pad"] = axisOptions{Target: targetMouse, Deadzone: 18, Sensitivity: 120, Curve: curveLinear}
	p.Axes["left-trigger"] = axisOptions{Target: targetLeftTrig, Sensitivity: 100, Curve: curveLinear, Soft: 20, Threshold: 85}
	p.Sets = []actionSet{
		{
			Name: "Aim",
			Hold: "l4",
			Bindings: map[string]binding{
				"b": {Output: "x", Mode: modeHeld},
			},
			Axes: map[string]axisOptions{
				"right-stick": {Target: targetRightStick, Sensitivity: 65, Curve: curvePrecision, InvertY: true},
			},
		},
		{
			Name:   "Utility",
			Hold:   "r5",
			Latch:  true,
			HoldMS: 300,
		},
		{
			Name:   "Shortcut",
			Hold:   "l5",
			Second: "start",
		},
	}

	e := offlineEditor(t, p)
	e.style.resize(0, 0, w96, h96)
	e.overview()
	saveDialog("02-custom-overview-96dpi", e.style)

	e.canvas.setHover("back")
	e.backCanvas.setHover("r5")
	saveDialog("03-hover-view-and-r5-96dpi", e.style)

	e.canvas.setHover("ls")
	e.backCanvas.setHover("l4")
	saveDialog("04-hover-analog-and-switch-96dpi", e.style)

	e.canvas.setHover("")
	e.backCanvas.setHover("")
	e.set = 1
	e.loadSets()
	saveDialog("05-layer-overview-96dpi", e.style)

	e.set = 0
	e.loadSets()
	clickView(t, e.canvas, "b")
	saveDialog("06-portrait-detail-96dpi", e.style)
	e.command(doneButton, 0)

	w144, h144 := e.style.layout.fit(editorRect{right: 3840, bottom: 2160}, 144, false)
	e.style.resize(0, 0, w144, h144)
	e.overview()
	saveDialog("07-custom-overview-144dpi", e.style)

	clickView(t, e.canvas, "b")
	saveDialog("08-portrait-detail-144dpi", e.style)
	e.command(doneButton, 0)

	e.style.resize(0, 0, w96, h96)
	e.command(frontButton, 0)
	saveDialog("09-zoomed-front-96dpi", e.style)
}
