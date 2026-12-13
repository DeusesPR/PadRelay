package standalone

import (
	"context"
	"encoding/binary"
	"image"
	"image/color"
	"image/draw"
	"image/png"
	"os"
	"path/filepath"
	"runtime"
	"runtime/cgo"
	"slices"
	"strconv"
	"testing"
	"time"
	"unsafe"

	"padrelay.local/padrelay/sdl"

	"golang.org/x/sys/windows"
)

// Build the real dialog without WS_VISIBLE. No SDL session, user profiles,
// drivers or desktop screenshots are involved.
func hiddenDialog(t *testing.T, target any, tmpl []byte, callback uintptr) {
	t.Helper()
	runtime.LockOSThread()
	t.Cleanup(runtime.UnlockOSThread)
	t.Cleanup(editorDPI())
	var module windows.Handle
	if err := windows.GetModuleHandleEx(windows.GET_MODULE_HANDLE_EX_FLAG_UNCHANGED_REFCOUNT, nil, &module); err != nil {
		t.Fatal(err)
	}
	h := cgo.NewHandle(target)
	t.Cleanup(h.Delete)
	binary.LittleEndian.PutUint32(tmpl, binary.LittleEndian.Uint32(tmpl)&^0x10000000)
	hwnd, _, err := user32.NewProc("CreateDialogIndirectParamW").Call(uintptr(module), uintptr(unsafe.Pointer(&tmpl[0])), 0, callback, uintptr(h))
	runtime.KeepAlive(tmpl)
	if hwnd == 0 {
		t.Fatal(err)
	}
	t.Cleanup(func() { user32.NewProc("DestroyWindow").Call(hwnd) })
	if value := os.Getenv("PADRELAY_PREVIEW_DPI"); value != "" {
		dpi, err := strconv.Atoi(value)
		if err != nil || dpi < 72 || dpi > 384 {
			t.Fatal("invalid preview DPI")
		}
		style := target.(interface{ previewStyle() *editorStyle }).previewStyle()
		w, h := style.layout.fit(editorRect{right: 8192, bottom: 8192}, int32(dpi), false)
		style.resize(0, 0, w, h)
	}
}

func (e *editor) previewStyle() *editorStyle { return e.style }

func hiddenEditor(t *testing.T, profiles profileSet) *editor {
	t.Helper()
	e := &editor{ctx: context.Background(), profiles: profiles}
	hiddenDialog(t, e, profileTemplate(), editorCallback)
	return e
}

func previewDirectory(t *testing.T) string {
	t.Helper()
	dir := os.Getenv("PADRELAY_EDITOR_PREVIEW_DIR")
	if dir == "" {
		t.Skip("set PADRELAY_EDITOR_PREVIEW_DIR to capture editor panels")
	}
	if err := os.MkdirAll(dir, 0755); err != nil {
		t.Fatal(err)
	}
	return dir
}

func captureDialog(t *testing.T, dir, name string, s *editorStyle) {
	t.Helper()
	writePreview(t, dir, name, dialogPixels(t, s))
}

func dialogPixels(t *testing.T, s *editorStyle) *image.RGBA {
	t.Helper()
	hwnd := s.hwnd
	var r editorRect
	editorGetClientRect.Call(hwnd, uintptr(unsafe.Pointer(&r)))
	b := newMapBitmap(0, r.right, r.bottom)
	defer b.close()

	editorSendMessage.Call(hwnd, 0x317, b.dc, 0x1c) // WM_PRINT, client, background and children
	// Win32 omits native EDIT children of a hidden window from
	// WM_PRINT. Draw their actual values at the measured positions.
	for _, id := range fieldIDs {
		h := s.control(id)
		if h == 0 {
			continue
		}
		style, _, _ := getWindowLong.Call(h, ^uintptr(15)) // GWL_STYLE
		if style&0x10000000 == 0 {
			continue
		}
		r := s.fieldRect(h)
		s.round(b.dc, r, s.palette.field, s.palette.line)
		textAt(b.dc, s.medium, r.inset(s.px(6)), s.palette.text, windowText(h), 0)
	}
	mapGdiFlush.Call()
	img := image.NewRGBA(image.Rect(0, 0, int(b.width), int(b.height)))
	for k := 0; k < len(img.Pix); k += 4 {
		img.Pix[k], img.Pix[k+1], img.Pix[k+2], img.Pix[k+3] = b.pixels[k+2], b.pixels[k+1], b.pixels[k], 255
	}
	return img
}

func writePreview(t *testing.T, dir, name string, img image.Image) {
	t.Helper()
	f, err := os.Create(filepath.Join(dir, name+".png"))
	if err != nil {
		t.Fatal(err)
	}
	defer f.Close()
	if err = png.Encode(f, img); err != nil {
		t.Fatal(err)
	}
}

func TestOpenEditorPreview(t *testing.T) {
	dir := previewDirectory(t)
	e := offlineEditor(t, newProfile(""))
	clickView(t, e.canvas, "guide")
	e.command(groupApp, 0)
	e.command(openEditorTile, 0)
	e.syncDraft()
	captureDialog(t, dir, "open-editor", e.style)
}

// Capture an expanded native editor on a 4K work area. No scaling, desktop
// capture or real device inputs are involved.
func TestEditor4KPreview(t *testing.T) {
	dir := previewDirectory(t)
	e := hiddenEditor(t, profileSet{Default: newProfile("")})
	s := e.style
	area := editorRect{right: 3840, bottom: 2160}
	w, h := s.layout.fit(area, 192, true)
	s.expanded = true
	s.resize(0, 0, w, h)
	showWindow.Call(s.control(windowExpand), 5)
	e.canvas.onSelect("b")
	e.command(quickX, 0)
	e.syncDraft()
	e.canvas.stopMotion()
	e.backCanvas.stopMotion()
	ui := dialogPixels(t, s)
	if ui.Bounds().Dx() != int(w) || ui.Bounds().Dy() != int(h) {
		t.Fatal("4K viewport is clipped", ui.Bounds(), w, h)
	}
	frame := image.NewRGBA(image.Rect(0, 0, 3840, 2160))
	draw.Draw(frame, frame.Bounds(), image.NewUniform(color.RGBA{10, 11, 14, 255}), image.Point{}, draw.Src)
	origin := image.Pt((3840-int(w))/2, (2160-int(h))/2)
	draw.Draw(frame, ui.Bounds().Add(origin), ui, image.Point{}, draw.Src)
	writePreview(t, dir, "PadRelay-4K", frame)
	// A second capture at standard 200% scaling for pixel-for-pixel review.
	w, h = s.layout.fit(area, 192, false)
	s.expanded = false
	s.resize(0, 0, w, h)
	ui = dialogPixels(t, s)
	writePreview(t, dir, "4K-fields", ui.SubImage(image.Rect(1630, 339, 2336, 1056)))
	writePreview(t, dir, "4K-toolbar", ui.SubImage(image.Rect(47, 149, 826, 290)))
}

func TestEditorPreview(t *testing.T) {
	dir := previewDirectory(t)
	e := hiddenEditor(t, profileSet{Default: newProfile("")})
	capture := func(name string) {
		e.syncDraft()
		// Hidden dialogs have no message pump to advance release frames.
		e.canvas.stopMotion()
		captureDialog(t, dir, name, e.style)
	}
	capture("overview")
	e.canvas.onSelect("b")
	capture("before")
	e.overview()
	// Simulate a connected controller without opening a device.
	oldOutput := liveOutput.Swap(outputReady)
	oldMeter := editorMeter.Swap(batteryPreviewMeter(0x1304, -42, sdl.PowerStateOnBattery, 82))
	oldState, oldPos, oldSticks := liveSnapshot.Load(), livePosition.Load(), liveSticks.Load()
	t.Cleanup(func() {
		editorMeter.Store(oldMeter)
		liveOutput.Store(oldOutput)
		liveSnapshot.Store(oldState)
		livePosition.Store(oldPos)
		liveSticks.Store(oldSticks)
		livePending.Store(false)
	})
	publishSample(liveConnected|liveLeftStick.bit|livePadTouch[1]|1<<sourceIndex["a"], 62<<16|32<<24, stickPose([6]int16{-22000, 14000}))
	e.refresh(false)
	capture("playing-input")
	oldList := livePlayers.Swap(&playerList{ids: [4]sdl.GamepadID{5, 8, 9, 12}, selected: 2, count: 4})
	t.Cleanup(func() { livePlayers.Store(oldList) })
	e.refresh(false)
	capture("four-players")
	livePlayers.Store(oldList)
	publishSample(liveConnected, 0, 0)
	publishOutputStatus(outputUnavailable)
	e.refresh(false)
	capture("output-help")
	publishOutputStatus(outputReady)
	e.refresh(false)
	e.canvas.onSelect("b")
	e.command(quickX, 0)
	capture("binding")
	publishLive(0)
	editorMeter.Store(nil)
	e.refresh(false)
	capture("binding-offline")
	publishSample(liveConnected, 0, 0)
	editorMeter.Store(batteryPreviewMeter(0x1304, -42, sdl.PowerStateOnBattery, 82))
	e.refresh(false)
	e.command(testButton, 0)
	e.sample = testSample{input: "B", output: "Xbox X", set: "Base", latency: 460 * time.Microsecond, peak: 1800 * time.Microsecond, samples: 32}
	publishSample(liveConnected|1<<sourceIndex["b"], 0, 0)
	e.refresh(false)
	capture("test-sample")
	publishLive(0)
	editorMeter.Store(nil)
	e.refresh(false)
	capture("test-wait")
	e.simulatePress("b")
	capture("test-offline")
	e.simulateRelease()
	e.save = func(p profileSet) error { return p.validate() }
	e.command(saveProfiles, 0)
	capture("saved")
	e.command(returnToEdit, 0)
	e.command(resetButton, 0)
	e.command(doneButton, 0)
	e.profile = e.profiles.addGame(0, `C:\Games\MidnightRally\Binaries\Win64\MidnightRally.exe`, "Midnight Rally")
	e.loadProfiles()
	capture("game-profile")
	e.canvas.onSelect("r5")
	e.command(quickX, 0)
	e.command(doneButton, 0)
	capture("game-paddle")
	e.rear = false
	e.revertChanges()
	e.command(frontButton, 0)
	capture("front")
	e.command(rearButton, 0)
	capture("back")
	e.canvas.onSelect("rt")
	capture("trigger")
	chooseTriggerActions(e, modeRapidHeld, 12)
	capture("rapid")
	e.send(behaviorList, cbSetCurSel, uintptr(slices.Index(buttonModes, modeRapidToggle)), 0)
	e.command(behaviorList, selectChanged)
	capture("rapid-toggle")
	e.canvas.onSelect("r5")
	capture("paddle")
	e.command(newSet, 0)
	capture("shortcut")
	e.text(nameEdit, "Driving")
	e.backCanvas.onSelect("l4")
	e.command(secondLabel, 0)
	e.canvas.onSelect("x")
	capture("shortcut-pair")
	e.text(holdEdit, "350")
	e.command(doneButton, 0)
	e.canvas.onSelect("r5")
	e.command(quickX, 0)
	e.command(testButton, 0)
	e.simulatePress("r5")
	capture("test-set")
	e.simulateRelease()
}

func TestSettingsPreview(t *testing.T) {
	dir := previewDirectory(t)
	p := newProfile("")
	f := &feedbackForm{draft: p.clone()}
	f.ctx = t.Context()
	hiddenDialog(t, f, feedbackTemplate(false), feedbackProc)
	captureDialog(t, dir, "feedback-basic", f.style)
	p.Title = "Midnight Rally"
	p.Executable = `C:\Games\MidnightRally\Binaries\Win64\MidnightRally.exe`
	p.Sets = []actionSet{{Name: "Driving", Hold: "l4", HoldMS: 350, Latch: true, OnSound: builtInSound, OffSound: builtInSound, Vibration: 2}}
	p.GameRumbleReduction = 25
	p.Bindings["r5"] = binding{Output: "x", Mode: modeHeld}
	withSets := &feedbackForm{draft: p.clone(), batteryAlert: 15}
	withSets.ctx = t.Context()
	hiddenDialog(t, withSets, feedbackTemplate(true), feedbackProc)
	captureDialog(t, dir, "feedback", withSets.style)
	e := &editor{ctx: t.Context(), profiles: profileSet{Default: newProfile(""), Games: []profile{p}}, profile: 1}
	l := e.layoutLibrary(t.TempDir())
	hiddenDialog(t, l, libraryTemplate(), layoutProc)
	l.text(layoutName, "Rally controls")
	captureDialog(t, dir, "layout", l.style)
	l.showTab(layoutGames)
	captureDialog(t, dir, "library", l.style)
	if err := os.WriteFile(filepath.Join(dir, "on.wav"), feedbackChime(true), 0600); err != nil {
		t.Fatal(err)
	}
	if err := os.WriteFile(filepath.Join(dir, "off.wav"), feedbackChime(false), 0600); err != nil {
		t.Fatal(err)
	}
}

func TestEditorDraftNavigation(t *testing.T) {
	p := newProfile("")
	p.Bindings["r4"] = binding{Output: "b", Mode: modeHeld}
	p.Bindings["l5"] = binding{Output: "a", Mode: modeLong}
	p.Sets = []actionSet{{Name: "Alternate", Hold: "back", HoldMS: 500}}
	e := hiddenEditor(t, profileSet{Default: p})
	for set := range 2 {
		e.set = set
		e.loadSets()
		for i, part := range parts {
			for page, key := range part.pages {
				e.choose(i, page)
				if err := e.commitPage(); err != nil {
					t.Fatalf("set %d %s: %v", set, key, err)
				}
				if e.hasChanges() {
					t.Fatalf("browsing set %d %s changed the profile: %+v", set, key, e.profiles)
				}
			}
		}
	}
	e.openActivation()
	if err := e.commitPage(); err != nil || e.hasChanges() {
		t.Fatalf("opening shortcut changed it: %v", err)
	}
	e.command(doneButton, 0)
	e.backCanvas.onSelect("r5")
	if !e.detail || e.activating {
		t.Fatal("shortcut panel still active")
	}
	e.command(quickB, 0)
	e.command(doneButton, 0)
	if !e.hasChanges() || e.detail || e.canvas.labels["r5"] != "Xbox B" {
		t.Fatalf("draft not reflected in overview: %q", e.canvas.labels["r5"])
	}
	if e.profiles.Default.binding(sourceIndex["r5"]).Output != "" {
		t.Fatal("set leaked into Base")
	}
	e.canvas.onSelect("r5")
	e.command(resetButton, 0)
	if err := e.commitPage(); err != nil || e.hasChanges() {
		t.Fatalf("reset left a draft change: %v", err)
	}
}

// Use the same controls available for any trigger mapping. The soft pull
// sends a held trigger and the full pull has its own behavior and speed.
func chooseTriggerActions(e *editor, mode buttonMode, rate int) {
	e.command(tabFirst, 0)
	e.send(axisTargetList, cbSetCurSel, uintptr(slices.Index(axisSources[e.axis].targets, targetOff)), 0)
	e.command(axisTargetList, selectChanged)
	tile := slices.IndexFunc(actionTiles[:], func(t actionTile) bool { return t.action == parts[e.part].id })
	e.command(tabSecond, 0)
	e.command(quickA+tile, 0)
	e.command(tabThird, 0)
	e.command(quickA+tile, 0)
	e.command(buttonMore, 0)
	e.send(behaviorList, cbSetCurSel, uintptr(slices.Index(buttonModes, mode)), 0)
	e.command(behaviorList, selectChanged)
	e.text(rateEdit, strconv.Itoa(rate))
}

func TestEditorRapidDraft(t *testing.T) {
	e := hiddenEditor(t, profileSet{Default: newProfile("")})
	e.canvas.onSelect("rt")
	if !e.rear || e.page != 2 {
		t.Fatal("R2 should open on Full pull on the back")
	}
	chooseTriggerActions(e, modeRapidHeld, 12)
	if err := e.commitPage(); err != nil {
		t.Fatal(err)
	}
	p := e.current()
	full := p.binding(sourceIndex["rt"])
	if !e.hasChanges() || p.axis(rightTrigger).Target != targetOff || p.binding(sourceIndex["rt-soft"]).Output != "rt" || full.Output != "rt" || full.Mode != "rapid-held" || full.Rate != 12 {
		t.Fatal("the trigger did not keep its soft and full pull actions")
	}
	if describeBinding(full) != "Xbox RT   ·   Rapid, 12 presses per second" {
		t.Fatal("layout preview is missing the repeat speed")
	}
	before := p.axis(rightTrigger)
	e.text(softEdit, "95")
	if e.commitPage() == nil {
		t.Fatal("invalid overlapping thresholds accepted")
	}
	if e.current().axis(rightTrigger) != before {
		t.Fatal("invalid threshold committed")
	}
	e.text(softEdit, "15")
	e.text(thresholdEdit, "85")
	e.command(doneButton, 0)
	if got := e.current().axis(rightTrigger); got.Threshold != 85 || got.softThreshold() != 15 {
		t.Fatalf("lost threshold settings: %+v", got)
	}
}

func TestEditorRapidToggleKeepsOtherTriggerSettings(t *testing.T) {
	p := newProfile("")
	soft := binding{Output: "y", Mode: modeHeld, Rate: defaultRate}
	p.Bindings["lt-soft"] = soft
	analog := p.axis(leftTrigger)
	e := hiddenEditor(t, profileSet{Default: p})
	e.canvas.onSelect("lt")
	e.command(quickB, 0)
	e.send(behaviorList, cbSetCurSel, uintptr(slices.Index(buttonModes, modeRapidToggle)), 0)
	e.command(behaviorList, selectChanged)
	e.text(rateEdit, strconv.Itoa(maxRate+1))
	if err := e.commitPage(); err == nil {
		t.Fatal("accepted a speed outside the supported range")
	}
	e.text(rateEdit, "7")
	e.command(doneButton, 0)
	got := e.current()
	if got.axis(leftTrigger) != analog || got.binding(sourceIndex["lt-soft"]) != soft {
		t.Fatal("changing the full pull also changed the analog or soft pull settings")
	}
	b := got.binding(sourceIndex["lt"])
	if b.Output != "b" || b.Mode != "rapid-toggle" || b.Rate != 7 || describeBinding(b) != "Xbox B   ·   Rapid (toggle), 7 presses per second" {
		t.Fatalf("unexpected repeating action: %+v", b)
	}
	e.canvas.onSelect("lt")
	if windowText(e.style.control(behaviorList)) != "Rapid (toggle)" || windowText(e.style.control(rateEdit)) != "7" {
		t.Fatal("reopening the trigger lost its behavior or speed")
	}
}

// stubPrompt replaces the message box so tests never block. It returns the
// number of times the prompt was shown.
func stubPrompt(t *testing.T, answer int) *int {
	t.Helper()
	calls := new(int)
	old := askSaveChoice
	askSaveChoice = func(uintptr, string) int { *calls++; return answer }
	t.Cleanup(func() { askSaveChoice = old })
	return calls
}

func draftEditor(t *testing.T) (*editor, *int) {
	t.Helper()
	e := hiddenEditor(t, profileSet{Default: newProfile("")})
	saves := new(int)
	e.save = func(profileSet) error { *saves++; return nil }
	e.canvas.onSelect("r5")
	e.command(quickB, 0)
	e.command(doneButton, 0)
	if !e.hasChanges() {
		t.Fatal("test draft is not dirty")
	}
	return e, saves
}

func askLeave(e *editor, switching bool) uintptr {
	r, _, _ := sendMessage.Call(e.hwnd.Load(), wmAskLeave, truth(switching), 0)
	return r
}

func TestLeaveWithDraftPrompts(t *testing.T) {
	for _, tc := range []struct {
		name          string
		answer        int
		want          uintptr
		saves         int
		stillHasDraft bool
	}{
		{"save", 6, leaveGo, 1, false},
		{"discard", 7, leaveGo, 0, true},
		{"cancel", 2, leaveCancel, 0, true},
	} {
		for _, switching := range []bool{false, true} {
			t.Run(tc.name, func(t *testing.T) {
				calls := stubPrompt(t, tc.answer)
				e, saves := draftEditor(t)
				if got := askLeave(e, switching); got != tc.want || *calls != 1 || *saves != tc.saves || e.hasChanges() != tc.stillHasDraft {
					t.Fatalf("got %d, prompts=%d, saves=%d, draft=%v", got, *calls, *saves, e.hasChanges())
				}
			})
		}
	}
}

func TestLeaveWithoutDraftDoesNotPrompt(t *testing.T) {
	calls := stubPrompt(t, 2)
	e := hiddenEditor(t, profileSet{Default: newProfile("")})
	if got := askLeave(e, false); got != leaveGo || *calls != 0 {
		t.Fatalf("got %d with %d prompts", got, *calls)
	}
}

func TestLogoffDoesNotPrompt(t *testing.T) {
	calls := stubPrompt(t, 2)
	e, saves := draftEditor(t)
	hwnd := e.hwnd.Load()
	if r, _, _ := sendMessage.Call(hwnd, wmQueryEnd, 0, 0); r != 1 {
		t.Fatalf("WM_QUERYENDSESSION answered %d", r)
	}
	sendMessage.Call(hwnd, wmEndSession, 1, 0)
	// Windows follows an accepted logoff with the editor leaving. It must not ask.
	if got := askLeave(e, false); got != leaveGo {
		t.Fatalf("leave answered %d during logoff", got)
	}
	if *calls != 0 || *saves != 0 {
		t.Fatalf("logoff prompted %d times and saved %d times", *calls, *saves)
	}
}

func TestContextCancelDoesNotPrompt(t *testing.T) {
	calls := stubPrompt(t, 2)
	e, saves := draftEditor(t)
	ctx, cancel := context.WithCancel(context.Background())
	e.ctx = ctx
	cancel()
	if got := askLeave(e, false); got != leaveGo || *calls != 0 || *saves != 0 {
		t.Fatalf("got %d, prompts=%d, saves=%d", got, *calls, *saves)
	}
}

func TestEnterInTextFieldKeepsEditorOpen(t *testing.T) {
	e := hiddenEditor(t, profileSet{Default: newProfile("")})
	saved := false
	e.save = func(profileSet) error { saved = true; return nil }
	hwnd := e.hwnd.Load()
	if control, _, _ := getDialogItem.Call(hwnd, 1); control != 0 {
		t.Fatal("the editor still has an IDOK control")
	}
	// Enter in a dialog edit field reaches the dialog as WM_COMMAND IDOK.
	if r := e.command(saveButton, 0); r != 1 || saved {
		t.Fatalf("Enter saved or fell through: result=%d saved=%v", r, saved)
	}
	if alive, _, _ := user32.NewProc("IsWindow").Call(hwnd); alive == 0 {
		t.Fatal("Enter closed the dialog")
	}
	// The same through the dialog manager, starting from a real edit control.
	e.canvas.onSelect("rt")
	edit, _, _ := getDialogItem.Call(hwnd, thresholdEdit)
	msg := struct {
		hwnd, message, wParam, lParam uintptr
		time                          uint32
		x, y                          int32
	}{hwnd: edit, message: 0x100, wParam: 0x0d}
	user32.NewProc("IsDialogMessageW").Call(hwnd, uintptr(unsafe.Pointer(&msg)))
	if saved {
		t.Fatal("Enter in an edit field saved the profiles")
	}
	if alive, _, _ := user32.NewProc("IsWindow").Call(hwnd); alive == 0 {
		t.Fatal("Enter in an edit field closed the dialog")
	}
	e.command(saveProfiles, 0)
	if !saved {
		t.Fatal("Save profiles did not save")
	}
}
