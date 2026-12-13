package standalone

import (
	"math"
	"slices"
	"testing"
	"unsafe"
)

// Send native mouse messages to the hidden child itself, using the current
// image transform. No cursor movement, desktop input or live device is needed.
func viewPoint(t *testing.T, m *controllerMap, id string) uintptr {
	t.Helper()
	client, photo := m.clientPhoto()
	for _, target := range m.targets() {
		if target.id != id {
			continue
		}
		x := photo.left + int32(math.Round(target.x*float64(photo.width())/artWidth))
		y := photo.top + int32(math.Round(target.y*float64(photo.height())/artHeight))
		if x < 0 || y < 0 || x >= client.width() || y >= client.height() || m.partAt(x, y) != id {
			t.Fatalf("%s center (%d,%d) in %v hit %q", id, x, y, client, m.partAt(x, y))
		}
		return uintptr(x) | uintptr(y)<<16
	}
	t.Fatalf("missing %s in rear=%v", id, m.rear)
	return 0
}

func clickView(t *testing.T, m *controllerMap, id string) {
	t.Helper()
	editorSendMessage.Call(m.hwnd, mapWMLButtonUp, 0, viewPoint(t, m, id))
}

func checkBothViews(t *testing.T, e *editor) {
	t.Helper()
	if e.style.view != bothButton || e.backCanvas == nil || e.canvas.rear || !e.backCanvas.rear {
		t.Fatal("expected front and rear maps")
	}
	bounds := func(m *controllerMap) (r editorRect) {
		editorGetWindowRect.Call(m.hwnd, uintptr(unsafe.Pointer(&r)))
		editorMapWindowPoints.Call(0, e.hwnd.Load(), uintptr(unsafe.Pointer(&r)), 2)
		return r
	}
	front, back := bounds(e.canvas), bounds(e.backCanvas)
	limit := e.style.width
	if e.detail {
		limit = e.style.sidebarLeft
	}
	if front.left < 0 || front.right > back.left || back.right > limit {
		t.Fatalf("maps overlap or extend past %d: %v %v", limit, front, back)
	}
	for _, m := range e.views() {
		// IsWindowVisible also tests the intentionally hidden owner.
		style, _, _ := getWindowLong.Call(m.hwnd, ^uintptr(15)) // GWL_STYLE
		if style&0x10000000 == 0 {                              // WS_VISIBLE
			t.Fatalf("rear=%v map is hidden in Both", m.rear)
		}
		for _, target := range m.targets() {
			viewPoint(t, m, target.id)
		}
		client, _ := m.clientPhoto()
		for side, rows := range m.rows() {
			for i, row := range rows {
				r := m.keyRect(client, side, i, len(rows))
				x, y := (r.left+r.right)/2, (r.top+r.bottom)/2
				if r.left < 0 || r.top < 0 || r.right > client.width() || r.bottom > client.height() || m.partAt(x, y) != row.id {
					t.Fatalf("unreachable %s label at %v in %v", row.id, r, client)
				}
			}
		}
	}
}

func TestBothViewsHotspots(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	for _, dpi := range []int32{96, 120, 144, 192} {
		w, h := e.style.layout.fit(editorRect{right: 3840, bottom: 2160}, dpi, false)
		e.style.resize(0, 0, w, h)
		checkBothViews(t, e)
		for _, pair := range [][2]string{{"b", "r5"}, {"r5", "b"}} {
			for _, id := range pair {
				m := e.canvas
				if id == "r5" {
					m = e.backCanvas
				}
				clickView(t, m, id)
				if !e.detail || parts[e.part].id != id {
					t.Fatalf("at %d DPI, click did not open %s", dpi, id)
				}
				checkBothViews(t, e)
			}
			e.command(doneButton, 0)
		}
	}
	if e.hasChanges() {
		t.Fatal("browsing both sides changed the profile")
	}
}

func checkSetButtons(t *testing.T, e *editor, first, second string) {
	t.Helper()
	a, b := e.selection(holdList), e.selection(secondList)
	if !e.activating || a != slices.Index(e.modifiers, first) || b != 1+slices.Index(e.modifiers, second) {
		t.Fatalf("wanted shortcut %q + %q, got indices %d + %d (editing=%v)", first, second, a, b, e.activating)
	}
	for _, m := range e.views() {
		for _, target := range m.targets() {
			if m.isSelected(target) != (target.id == first || target.id == second) {
				t.Fatalf("incorrect %s highlight for %q + %q", target.id, first, second)
			}
		}
	}
}

func TestBothViewsPickShortcutByClick(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	publishLive(liveConnected)
	e.refresh(false)
	e.command(pickButton, 0)
	clickView(t, e.backCanvas, "l4")
	if e.picking || !e.detail || parts[e.part].id != "l4" {
		t.Fatal("map click did not end Press to edit")
	}
	e.command(newSet, 0)
	for _, id := range []int{frontButton, rearButton, bothButton} {
		e.command(id, 0)
		checkSetButtons(t, e, "", "")
		if e.style.view != id {
			t.Fatal("a blank shortcut prevented changing the view")
		}
	}
	checkBothViews(t, e)
	clickView(t, e.backCanvas, "r4")
	e.command(secondLabel, 0)
	clickView(t, e.canvas, "ls")
	clickView(t, e.backCanvas, "r4") // A duplicate second button is ignored.
	checkSetButtons(t, e, "r4", "ls")
	e.command(holdLabel, 0)
	clickView(t, e.backCanvas, "rt")
	checkSetButtons(t, e, "rt", "ls")
	e.command(secondList, 3) // CBN_SETFOCUS
	clickView(t, e.canvas, "rpad-click")
	checkSetButtons(t, e, "rt", "rpad-click")
	e.send(secondList, cbSetCurSel, 0, 0)
	e.command(secondList, selectChanged)
	clickView(t, e.canvas, "b")
	checkSetButtons(t, e, "b", "")
	e.command(doneButton, 0)
	if e.activating || armedShortcut.Load() != nil || e.profiles.Default.Sets[0].Hold != "b" {
		t.Fatal("leaving the panel failed to commit or disarm")
	}
}

func TestBothViewsLiveShortcut(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	a, b := uint64(1)<<sourceIndex["a"], uint64(1)<<sourceIndex["b"]
	r5 := uint64(1) << sourceIndex["r5"]
	publishLive(liveConnected | a)
	e.refresh(false)
	e.command(newSet, 0)
	// Deliver several states before one repaint, as when decoding artwork.
	report := func(states ...uint64) {
		for _, down := range states {
			publishLive(liveConnected | down)
		}
		e.refresh(false)
	}
	report(a|1<<sourceIndex["ls-touch"]|1<<sourceIndex["rg-touch"], a)
	checkSetButtons(t, e, "", "")
	report(a | b) // A was held before opening. B is visible before release.
	checkSetButtons(t, e, "b", "")
	report(0, a, 0)
	checkSetButtons(t, e, "a", "")
	e.command(secondLabel, 0)
	report(b, 0)
	checkSetButtons(t, e, "a", "b")
	report(r5, r5|a, a, 0) // Higher source index first, contrary to bit order.
	checkSetButtons(t, e, "r5", "a")
	report(b, b|a, b|a|r5, 0)
	checkSetButtons(t, e, "r5", "a")
	report(b)
	publishLive(0)
	report(a, 0) // Reconnect during a press. Drop the interrupted recording.
	checkSetButtons(t, e, "r5", "a")
}

func TestBothViewsShortcutConflictAndTest(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Driving", Hold: "r5", Second: "x"}}
	e := offlineEditor(t, p)
	publishLive(liveConnected)
	e.refresh(false)
	e.command(newSet, 0)
	clickView(t, e.canvas, "x")
	e.command(secondLabel, 0)
	clickView(t, e.backCanvas, "r5")
	if err := e.commitSet(); err == nil || e.profiles.Default.Sets[1].Second != "" {
		t.Fatal("reversed duplicate shortcut was committed")
	}
	clickView(t, e.backCanvas, "l4")
	if err := e.commitSet(); err != nil {
		t.Fatal(err)
	}
	e.command(testButton, 0)
	if !e.testing || armedShortcut.Load() != nil {
		t.Fatal("Test left shortcut input armed")
	}
	publishLive(liveConnected | 1<<sourceIndex["a"])
	e.refresh(false)
	e.command(cancelButton, 0)
	publishLive(liveConnected)
	e.refresh(false)
	checkSetButtons(t, e, "x", "l4")
	e.revertChanges()
	if e.hasChanges() || len(e.profiles.Default.Sets) != 1 {
		t.Fatal("Undo failed to restore the original set")
	}
}

func TestBothViewsShortcutSuspension(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	publishLive(liveConnected)
	e.refresh(false)
	e.command(newSet, 0)
	clickView(t, e.canvas, "x")
	b := uint64(1) << sourceIndex["b"]
	suspend := []func(bool){
		func(off bool) { profileDialog(e.hwnd.Load(), 0x0006, truth(!off), 0) }, // WM_ACTIVATE
		func(off bool) { profileDialog(e.hwnd.Load(), 0x000a, truth(!off), 0) }, // WM_ENABLE
		func(off bool) {
			if off {
				e.command(holdList, 7) // CBN_DROPDOWN
			} else {
				e.command(holdList, 8) // CBN_CLOSEUP
			}
		},
		e.setMinimized,
	}
	for _, pause := range suspend {
		publishLive(liveConnected | b) // stale pending press
		pause(true)
		publishLive(liveConnected)
		publishLive(liveConnected | b)
		e.refresh(false)
		pause(false)
		publishLive(liveConnected)
		e.refresh(false)
		checkSetButtons(t, e, "x", "")
		publishLive(liveConnected | b)
		publishLive(liveConnected)
		e.refresh(false)
		checkSetButtons(t, e, "b", "")
		clickView(t, e.canvas, "x")
	}
	publishLive(liveConnected | b)
	e.revertChanges()
	e.refresh(false)
	if e.detail || e.dirty || len(e.profiles.Default.Sets) != 0 || armedShortcut.Load() != nil {
		t.Fatal("Undo retained a shortcut or a pending listener")
	}
}

func TestBothViewsOfflineTestRestore(t *testing.T) {
	p := newProfile("")
	p.Bindings["r5"] = binding{Output: "y", Mode: modeHeld}
	e := offlineEditor(t, p)
	clickView(t, e.canvas, "b")
	e.command(quickX, 0)
	e.command(testButton, 0)
	if !e.testing || e.tester == nil {
		t.Fatal("Test did not open")
	}
	checkBothViews(t, e)
	press := func(m *controllerMap, id, want string) {
		t.Helper()
		editorSendMessage.Call(m.hwnd, 0x201, 1, viewPoint(t, m, id)) // WM_LBUTTONDOWN
		if !m.holding || !e.sample.simulated || e.sample.output != want {
			t.Fatalf("testing %s produced %q, wanted %q", id, e.sample.output, want)
		}
	}
	press(e.canvas, "b", "Xbox X")
	clickView(t, e.canvas, "b")
	press(e.backCanvas, "r5", "Xbox Y")
	// Exercise a real frame for each child before minimizing mid-press.
	dialogPixels(t, e.style)
	for _, m := range e.views() {
		if m.frame.dc == 0 {
			t.Fatal("missing test artwork")
		}
	}
	e.setMinimized(true)
	for _, m := range e.views() {
		if !m.suspended || m.holding || m.frame.dc != 0 || m.motion.animating != 0 {
			t.Fatalf("rear=%v kept a press, animation or frame while minimized", m.rear)
		}
	}
	e.setMinimized(false)
	if e.tester == nil || e.tester.pressed != "" || e.canvas.suspended || e.backCanvas.suspended {
		t.Fatal("restore failed to resume both maps with neutral input")
	}
	press(e.backCanvas, "r5", "Xbox Y")
	clickView(t, e.backCanvas, "r5")
	e.command(cancelButton, 0)
	if e.testing || !e.detail || parts[e.part].id != "b" || !e.hasChanges() {
		t.Fatal("Escape did not restore the unsaved edit")
	}
}
