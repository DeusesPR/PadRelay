package standalone

import (
	"crypto/sha256"
	"testing"
	"time"
	"unsafe"
)

func offlineEditor(t *testing.T, p profile) *editor {
	t.Helper()
	mask, pos, sticks := liveSnapshot.Load(), livePosition.Load(), liveSticks.Load()
	t.Cleanup(func() {
		liveSnapshot.Store(mask)
		livePosition.Store(pos)
		liveSticks.Store(sticks)
		livePending.Store(false)
	})
	publishLive(0)
	return hiddenEditor(t, profileSet{Default: p})
}

func TestMinimizedEditorDropsBuffersAndRestoresDraft(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	m := e.canvas
	m.motion.enabled = true
	m.onSelect("b")
	e.command(quickX, 0)
	e.syncDraft()
	e.command(testButton, 0)
	e.command(frontButton, 0)
	r, _ := m.clientPhoto()
	dst := newMapBitmap(0, r.width(), r.height())
	defer dst.close()
	if dst.dc == 0 {
		t.Fatal("could not create print surface")
	}
	paint := func() [32]byte {
		editorSendMessage.Call(m.hwnd, mapWMPrintClient, dst.dc, 0)
		mapGdiFlush.Call()
		return sha256.Sum256(dst.pixels)
	}
	e.command(rearButton, 0)
	rear := paint()
	e.command(frontButton, 0)
	front := paint()
	stage := m.stage.dc
	if stage == 0 || m.art[0].dc == 0 || m.art[1].dc == 0 || front == rear {
		t.Fatal("missing controller artwork")
	}
	e.simulatePress("b")
	m.holding = true
	if e.sample.output != "Xbox X" || paint() == front {
		t.Fatal("simulated press was not rendered")
	}
	var changes []bool
	e.onMinimize = func(down bool) { changes = append(changes, down) }
	editorSendMessage.Call(e.hwnd.Load(), mapWMSize, 1, 0)
	editorSendMessage.Call(e.hwnd.Load(), mapWMSize, 1, 0)
	// A queued input message or taskbar print must not revive the canvas.
	editorSendMessage.Call(e.hwnd.Load(), wmLiveInput, 0, 0)
	paint()
	if !m.suspended || m.holding || m.motion.animating != 0 || e.tester != nil || e.timerActive {
		t.Fatal("input or animation was left active while minimized")
	}
	if m.frame.dc != 0 || m.stage.dc != stage || m.frameValid {
		t.Fatal("only the neutral background should stay allocated")
	}
	for i := range m.art {
		if m.art[i].dc != 0 || m.art[i].coverage != nil || m.motion.patch[i].base != nil {
			t.Fatalf("retained a drawing buffer for side %d", i)
		}
	}
	editorSendMessage.Call(e.hwnd.Load(), mapWMSize, 0, 0)
	if len(changes) != 2 || !changes[0] || changes[1] {
		t.Fatalf("unexpected transitions %v", changes)
	}
	if m.suspended || !e.testing || e.tester == nil || !e.dirty || e.profiles.Default.Bindings["b"].Output != "x" {
		t.Fatal("test or draft did not survive minimize")
	}
	if paint() != front || m.stage.dc != stage || m.art[0].dc != 0 {
		t.Fatal("restoring the same view should reuse the background without a decode")
	}
	e.command(rearButton, 0)
	if paint() != rear {
		t.Fatal("switching sides did not restore identical artwork")
	}
}

func TestPanelPresentsCompleteResults(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	e.command(testButton, 0)
	hwnd := e.style.control(testPanel)
	for _, dpi := range []int32{96, 144, 192, 240, 96} {
		w, h := e.style.layout.fit(editorRect{right: 3840, bottom: 2160}, dpi, false)
		e.style.resize(0, 0, w, h)
		var r editorRect
		editorGetClientRect.Call(hwnd, uintptr(unsafe.Pointer(&r)))
		dst := newMapBitmap(0, r.right, r.bottom)
		if dst.dc == 0 {
			t.Fatal("could not create test panel print surface")
		}
		var buffer uintptr
		var header, previous [32]byte
		for i, id := range []string{"x", "", "rt", ""} {
			if id == "" {
				e.simulateRelease()
			} else {
				e.simulatePress(id)
			}
			if got := windowText(hwnd); got != e.sample.accessibleText() {
				t.Fatalf("%d DPI: stale accessible caption %q", dpi, got)
			}
			editorSendMessage.Call(hwnd, editorPrintClient, dst.dc, 0)
			mapGdiFlush.Call()
			frame := &e.testFrame
			if frame.dc == 0 || frame.width != r.right || frame.height != r.bottom {
				t.Fatalf("%d DPI: incomplete test frame", dpi)
			}
			image := sha256.Sum256(dst.pixels)
			top := sha256.Sum256(dst.pixels[:int(r.right)*4*int(e.style.px(100))])
			if image != sha256.Sum256(frame.pixels) || image == previous {
				t.Fatalf("%d DPI: wrong result for step %d", dpi, i)
			}
			if i > 0 && (buffer != frame.dc || header != top) {
				t.Fatalf("%d DPI: replaced buffer or changed header during input", dpi)
			}
			buffer, header, previous = frame.dc, top, image
		}
		dst.close()
	}
	e.setMinimized(true)
	if e.testFrame.dc != 0 {
		t.Fatal("minimize retained the test buffer")
	}
	e.setMinimized(false)
	e.command(returnToEdit, 0)
	if e.testFrame.dc != 0 {
		t.Fatal("leaving Test retained the test buffer")
	}
}

func TestOfflineTesterSleepsBetweenTimedGestures(t *testing.T) {
	p := newProfile("")
	p.Bindings["b"] = binding{Mode: modeLong, Delay: 400, Output: "x"}
	p.Bindings["a"] = binding{Mode: modeToggle, Output: "y"}
	e := offlineEditor(t, p)
	e.command(testButton, 0)
	if e.tester == nil || e.timerActive {
		t.Fatal("disconnected tester should wait without polling")
	}
	e.simulatePress("b")
	if !e.timerActive {
		t.Fatal("a long press needs a timer")
	}
	e.simulateRelease()
	if !e.timerActive || !e.sample.recent {
		t.Fatal("the last input needs a timer until it fades")
	}
	e.tester.sim.trace.released = time.Now().Add(-recentTest)
	e.updateTest()
	if e.timerActive || e.sample.recent {
		t.Fatal("tester continued polling after the result expired")
	}
	e.simulatePress("a")
	e.simulateRelease()
	if e.timerActive || e.sample.output != "Xbox Y" {
		t.Fatal("a latched output should stay visible without polling")
	}
	publishLive(liveConnected)
	e.refresh(false)
	if !e.timerActive {
		t.Fatal("connection did not restart live timing")
	}
	publishLive(0)
	e.refresh(false)
	if e.timerActive {
		t.Fatal("disconnect left an idle timer")
	}
}

func TestPairedEditorReusesOnlyTheTwoCurrentSizes(t *testing.T) {
	e := offlineEditor(t, newProfile(""))
	paint := func() (result [2]uintptr) {
		for i, m := range e.views() {
			r, _ := m.clientPhoto()
			dst := newMapBitmap(0, r.width(), r.height())
			if dst.dc == 0 {
				t.Fatal("missing print surface")
			}
			editorSendMessage.Call(m.hwnd, mapWMPrintClient, dst.dc, 0)
			dst.close()
			result[i] = m.stage.dc
			if m.stage.dc == 0 || m.art[0].dc != 0 || m.art[1].dc != 0 {
				t.Fatal("retained extra artwork")
			}
		}
		return result
	}
	main := paint()
	prepared := [2]uintptr{e.canvas.alternate.dc, e.backCanvas.alternate.dc}
	e.canvas.onSelect("b")
	detail := paint()
	if prepared != detail {
		t.Fatalf("first click did not use the two prepared sizes: %v, %v", prepared, detail)
	}
	if main == detail {
		t.Fatal("incompatible canvas sizes shared one bitmap")
	}
	e.overview()
	if paint() != main {
		t.Fatal("decoded the same pair of photos on return")
	}
	e.backCanvas.onSelect("r4")
	if paint() != detail {
		t.Fatal("rebuilt the inspector for another button")
	}
	e.setMinimized(true)
	for _, m := range e.views() {
		if m.alternate.dc != 0 || m.frame.dc != 0 {
			t.Fatal("held unneeded paired image buffers while minimized")
		}
	}
	e.setMinimized(false)
	if paint() != detail {
		t.Fatal("lost visible pair during minimize")
	}
	// A fresh render at the narrower width must give identical detail.
	var warmed [2][32]byte
	for i, m := range e.views() {
		warmed[i] = sha256.Sum256(m.stage.pixels)
		m.stage.close()
	}
	paint()
	for i, m := range e.views() {
		if sha256.Sum256(m.stage.pixels) != warmed[i] {
			t.Errorf("view %d lost detail when prepared from the shared decode", i)
		}
	}
}
