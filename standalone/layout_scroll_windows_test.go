package standalone

import (
	"context"
	"fmt"
	"os"
	"path/filepath"
	"slices"
	"testing"
	"unsafe"
)

type testScrollInfo struct {
	size     uint32
	mask     uint32
	min      int32
	max      int32
	page     uint32
	pos      int32
	trackPos int32
}

var (
	testGetScrollInfo = user32.NewProc("GetScrollInfo")
	testSetFocus      = user32.NewProc("SetFocus")
)

func wheelWParam(delta int16, keys uint16) uintptr {
	return uintptr(uint32(uint16(delta))<<16 | uint32(keys))
}

func wheelLParam(x, y int32) uintptr {
	return uintptr(uint32(uint16(int16(x))) | uint32(uint16(int16(y)))<<16)
}

func controlCenterScreen(hwnd uintptr) (int32, int32) {
	var r editorRect
	editorGetWindowRect.Call(hwnd, uintptr(unsafe.Pointer(&r)))
	return (r.left + r.right) / 2, (r.top + r.bottom) / 2
}

func sendWheel(target uintptr, delta int16, x, y int32) {
	editorSendMessage.Call(target, wmMouseWheel, wheelWParam(delta, 0), wheelLParam(x, y))
}

func scrollBarPos(hwnd uintptr) int {
	var si testScrollInfo
	si.size = uint32(unsafe.Sizeof(si))
	si.mask = 0x17 // SIF_ALL
	testGetScrollInfo.Call(hwnd, 1, uintptr(unsafe.Pointer(&si)))
	return int(si.pos)
}

func editSelection(hwnd uintptr) (uint32, uint32) {
	var start, end uint32
	editorSendMessage.Call(hwnd, 0x00b0, uintptr(unsafe.Pointer(&start)), uintptr(unsafe.Pointer(&end))) // EM_GETSEL
	return start, end
}

func makeRichScrollProfile(name string, variant int) profile {
	p := newProfile("")
	p.Title = name
	p.Bindings["a"] = binding{Output: "a", Mode: modeHeld}
	p.Bindings["b"] = binding{Output: "x", Also: "y", Mode: modeRapidHeld, Rate: 8 + variant%5}
	p.Bindings["x"] = binding{Output: "b", Mode: modeStart}
	p.Bindings["y"] = binding{Output: "rb", Mode: modeRelease}
	p.Bindings["lb"] = binding{Output: "lb", Mode: modeEdges}
	p.Bindings["rb"] = binding{Output: "rt", Mode: modeHeld}
	p.Bindings["r5"] = binding{Output: "a", Also: "rb", Mode: modeRapidToggle, Rate: 6 + variant%4}
	p.Bindings["l5"] = binding{Output: "b", Mode: modeHeld}
	p.Sets = []actionSet{
		{
			Name: fmt.Sprintf("Combat %d", variant+1), Hold: "back",
			Bindings: map[string]binding{
				"a":  {Output: "x", Mode: modeHeld},
				"b":  {Output: "y", Mode: modeRapidHeld, Rate: 10},
				"x":  {Output: "a", Mode: modeStart},
				"y":  {Output: "b", Mode: modeRelease},
				"r5": {Output: "rb", Mode: modeEdges},
				"l5": {Output: "lb", Mode: modeHeld},
			},
			Axes: map[string]axisOptions{},
		},
		{
			Name: fmt.Sprintf("Driving %d", variant+1), Hold: "r4",
			Bindings: map[string]binding{
				"a": {Output: "rt", Mode: modeHeld},
				"b": {Output: "lt", Mode: modeHeld},
				"x": {Output: "x", Mode: modeHeld},
				"y": {Output: "y", Mode: modeHeld},
			},
			Axes: map[string]axisOptions{},
		},
	}
	return p
}

func writeSyntheticSteamVDF(t *testing.T, path, title string, variant int) {
	t.Helper()
	if err := os.MkdirAll(filepath.Dir(path), 0700); err != nil {
		t.Fatal(err)
	}
	vdf := fmt.Sprintf(`"controller_mappings"
{
	"version"		"3"
	"revision"		"%d"
	"title"		"%s"
	"description"		"Synthetic test layout %d"
	"controller_type"		"controller_triton"
	"group"
	{
		"id"		"0"
		"mode"		"four_buttons"
		"inputs"
		{
			"button_a"
			{
				"activators"
				{
					"Full_Press"
					{
						"bindings"
						{
							"binding"		"xinput_button A"
						}
					}
				}
			}
			"button_b"
			{
				"activators"
				{
					"Full_Press"
					{
						"bindings"
						{
							"binding"		"xinput_button B"
						}
					}
				}
			}
			"button_x"
			{
				"activators"
				{
					"Full_Press"
					{
						"bindings"
						{
							"binding"		"xinput_button X"
						}
					}
				}
			}
			"button_y"
			{
				"activators"
				{
					"Full_Press"
					{
						"bindings"
						{
							"binding"		"xinput_button Y"
						}
					}
				}
			}
		}
	}
	"group"
	{
		"id"		"1"
		"mode"		"switches"
		"inputs"
		{
			"left_bumper"
			{
				"activators"
				{
					"Full_Press"
					{
						"bindings"
						{
							"binding"		"xinput_button LEFT_BUMPER"
						}
					}
				}
			}
			"right_bumper"
			{
				"activators"
				{
					"Full_Press"
					{
						"bindings"
						{
							"binding"		"xinput_button RIGHT_BUMPER"
						}
					}
				}
			}
			"button_escape"
			{
				"activators"
				{
					"Full_Press"
					{
						"bindings"
						{
							"binding"		"xinput_button START"
						}
					}
				}
			}
			"button_menu"
			{
				"activators"
				{
					"Full_Press"
					{
						"bindings"
						{
							"binding"		"xinput_button SELECT"
						}
					}
				}
			}
			"button_back_left"
			{
				"activators"
				{
					"Full_Press"
					{
						"bindings"
						{
							"binding"		"key_press SPACE"
						}
					}
				}
			}
			"button_back_right"
			{
				"activators"
				{
					"Full_Press"
					{
						"bindings"
						{
							"binding"		"key_press E"
						}
					}
				}
			}
		}
	}
	"preset"
	{
		"id"		"0"
		"name"		"Default"
		"group_source_bindings"
		{
			"0"		"button_diamond active"
			"1"		"switch active"
		}
	}
}
`, variant+1, title, variant+1)
	if err := os.WriteFile(path, []byte(vdf), 0600); err != nil {
		t.Fatal(err)
	}
}

// hiddenLayoutsDialog creates a hidden native Layouts dialog backed exclusively
// by synthetic private temp directories for all four tabs (never scanning real
// user libraries or the Steam registry).
func hiddenLayoutsDialog(t *testing.T, lines uint32) *library {
	t.Helper()
	root := t.TempDir()
	savedDir := filepath.Join(root, "saved")
	steamDir := filepath.Join(root, "steam")
	gamesDir := filepath.Join(root, "games")

	base := makeRichScrollProfile("Current Draft", 0)
	e := &editor{ctx: context.Background(), profiles: profileSet{Default: base}}
	for i := range 14 {
		gp := makeRichScrollProfile(fmt.Sprintf("Synthetic Game %02d", i+1), i+1)
		gp.Executable = filepath.Join(gamesDir, fmt.Sprintf("game%02d.exe", i+1))
		e.profiles.Games = append(e.profiles.Games, gp)
	}

	// Synthetic My layouts (.json files in private temp dir).
	for i := range 14 {
		lf := layoutFile{
			Format:  layoutFormat,
			Title:   fmt.Sprintf("Saved Layout %02d", i+1),
			Profile: makeRichScrollProfile(fmt.Sprintf("Saved %02d", i+1), i).portable(),
			Notes: []string{
				fmt.Sprintf("Long wrapped note %d-A: verifies variable-height rows wrap across multiple lines in the preview box without jumping or skipping.", i+1),
				fmt.Sprintf("Long wrapped note %d-B: confirms smooth row-by-row native Win32 scrolling across mixed row heights.", i+1),
			},
		}
		if _, err := lf.saveCopy(savedDir); err != nil {
			t.Fatal(err)
		}
	}

	// Synthetic Steam library (.acf + .vdf files in private temp dir).
	if err := os.MkdirAll(filepath.Join(steamDir, "steamapps"), 0700); err != nil {
		t.Fatal(err)
	}
	acf := `"AppState" { "appid" "999001" "name" "Synthetic Rally" }`
	if err := os.WriteFile(filepath.Join(steamDir, "steamapps", "appmanifest_999001.acf"), []byte(acf), 0600); err != nil {
		t.Fatal(err)
	}
	for i := range 14 {
		vdfPath := filepath.Join(steamDir, "userdata", "10001", "config", "controller_configs", "999001", fmt.Sprintf("layout_%02d.vdf", i+1))
		writeSyntheticSteamVDF(t, vdfPath, fmt.Sprintf("Steam Synthetic %02d", i+1), i)
	}

	l := e.layoutLibrary(savedDir)
	l.draft.Notes = []string{
		"Long wrapped note one: variable-height row measuring across multiple lines in the right preview panel.",
		"Long wrapped note two: second wrapped note so variable heights are pronounced on the Save a copy tab.",
		"Long wrapped note three: third wrapped note for testing boundary clamping and resize preservation.",
	}
	// Pre-populate offline and Steam tabs from synthetic temp directories so
	// showTab never triggers a real Steam registry lookup or external scan.
	l.files[layoutOffline] = scanLayouts(context.Background(), savedDir, "")
	l.files[layoutSteam] = scanLayouts(context.Background(), "", steamDir)
	if len(l.files[layoutOffline]) != 14 {
		t.Fatalf("expected 14 synthetic saved layouts, got %d", len(l.files[layoutOffline]))
	}
	if len(l.files[layoutSteam]) != 14 {
		t.Fatalf("expected 14 synthetic steam layouts, got %d", len(l.files[layoutSteam]))
	}
	l.scroll.scrollLines = func() uint32 { return lines }

	hiddenDialog(t, l, libraryTemplate(), layoutProc)
	if l.pending != nil {
		t.Fatal("unexpected background scan started during hidden dialog init")
	}
	return l
}

func TestLayoutsWheelAllFourTabs(t *testing.T) {
	tabs := []struct {
		id      int
		name    string
		hasList bool
	}{
		{layoutCurrent, "Save a copy", false},
		{layoutOffline, "My layouts", true},
		{layoutGames, "Other profiles", true},
		{layoutSteam, "Steam layouts", true},
	}

	for _, tab := range tabs {
		t.Run(tab.name, func(t *testing.T) {
			l := hiddenLayoutsDialog(t, wheelDefaultLines)
			report := l.style.control(layoutReport)
			list := l.style.control(layoutList)
			name := l.style.control(layoutName)
			search := l.style.control(layoutSearch)
			title := l.style.control(layoutTitle)

			l.showTab(tab.id)
			if l.pending != nil {
				t.Fatalf("tab %s triggered a background scan", tab.name)
			}
			reportCount := listCount(report)
			reportMax := listMaxTop(report, reportCount, true)
			if reportMax < 4 {
				t.Fatalf("tab %s report does not overflow enough for test: count=%d maxTop=%d", tab.name, reportCount, reportMax)
			}
			if got := listTopIndex(report); got != 0 {
				t.Fatalf("tab %s did not start at top 0: got %d", tab.name, got)
			}

			rx, ry := controlCenterScreen(report)
			// Send wheel via focused/edit control while pointer is over report.
			sender := search
			if !tab.hasList {
				sender = name
			}
			// Scroll step-by-step down to maxTop (1 row per notch, never jumping 3).
			for expected := 1; expected <= reportMax; expected++ {
				sendWheel(sender, -wheelDelta, rx, ry)
				if got := listTopIndex(report); got != expected {
					t.Fatalf("tab %s report down step %d: got top %d, want %d", tab.name, expected, got, expected)
				}
			}
			// Extra down notches at bottom must clamp (no wrap).
			for range 3 {
				sendWheel(report, -wheelDelta, rx, ry)
				if got := listTopIndex(report); got != reportMax {
					t.Fatalf("tab %s report wrapped or moved past maxTop %d: got %d", tab.name, reportMax, got)
				}
			}
			// Very first up notch from bottom must move back by exactly 1.
			for expected := reportMax - 1; expected >= 0; expected-- {
				sendWheel(report, wheelDelta, rx, ry)
				if got := listTopIndex(report); got != expected {
					t.Fatalf("tab %s report up step: got top %d, want %d", tab.name, got, expected)
				}
			}
			// Extra up notches at top must stay at 0 (no wrap).
			for range 3 {
				sendWheel(report, wheelDelta, rx, ry)
				if got := listTopIndex(report); got != 0 {
					t.Fatalf("tab %s report moved past 0: got %d", tab.name, got)
				}
			}

			// Pointer over right pane heading (layoutTitle) also scrolls report.
			tx, ty := controlCenterScreen(title)
			sendWheel(title, -wheelDelta, tx, ty)
			if got := listTopIndex(report); got != 1 {
				t.Fatalf("tab %s wheel over right heading: got %d, want 1", tab.name, got)
			}
			sendWheel(title, wheelDelta, tx, ty)
			if got := listTopIndex(report); got != 0 {
				t.Fatalf("tab %s wheel up over right heading: got %d, want 0", tab.name, got)
			}

			if !tab.hasList {
				// On Save a copy tab, pointer over left name field must not scroll right report.
				nx, ny := controlCenterScreen(name)
				sendWheel(name, -wheelDelta, nx, ny)
				testSetFocus.Call(report)
				sendWheel(report, -wheelDelta, nx, ny)
				if got := listTopIndex(report); got != 0 {
					t.Fatalf("Save tab wheel over left name field scrolled right report to %d", got)
				}
				return
			}

			// Tabs 2, 3, 4: verify left list vs right report isolation.
			listRows := listCount(list)
			listMax := listMaxTop(list, listRows, false)
			if listMax < 3 {
				t.Fatalf("tab %s list does not overflow enough: count=%d maxTop=%d", tab.name, listRows, listMax)
			}
			lx, ly := controlCenterScreen(list)

			// Pointer over left list scrolls left list only (even if sent to right report).
			for expected := 1; expected <= listMax; expected++ {
				sendWheel(report, -wheelDelta, lx, ly)
				if got := listTopIndex(list); got != expected {
					t.Fatalf("tab %s list down step %d: got %d, want %d", tab.name, expected, got, expected)
				}
				if got := listTopIndex(report); got != 0 {
					t.Fatalf("tab %s report unexpectedly moved to %d while pointer was over left list", tab.name, got)
				}
			}
			// Clamp at bottom of left list, then step back up cleanly.
			sendWheel(list, -wheelDelta, lx, ly)
			if got := listTopIndex(list); got != listMax {
				t.Fatalf("tab %s list did not clamp at %d: got %d", tab.name, listMax, got)
			}
			sendWheel(list, wheelDelta, lx, ly)
			if got := listTopIndex(list); got != listMax-1 {
				t.Fatalf("tab %s list up after bottom clamp: got %d, want %d", tab.name, got, listMax-1)
			}

			// Pointer over right report scrolls right report only (even if sent to left list).
			listBefore := listTopIndex(list)
			sendWheel(list, -wheelDelta, rx, ry)
			if got := listTopIndex(report); got != 1 {
				t.Fatalf("tab %s report did not scroll when sent via list: got %d", tab.name, got)
			}
			if got := listTopIndex(list); got != listBefore {
				t.Fatalf("tab %s list moved from %d to %d while pointer was over report", tab.name, listBefore, got)
			}
		})
	}
}

func TestLayoutsWheelHighResPartialDirectionAndMultiDetent(t *testing.T) {
	l := hiddenLayoutsDialog(t, wheelDefaultLines)
	report := l.style.control(layoutReport)
	rx, ry := controlCenterScreen(report)

	// High-res quarter detents (-30 x 4 = 1 row).
	for i := 1; i <= 3; i++ {
		sendWheel(report, -30, rx, ry)
		if got := listTopIndex(report); got != 0 {
			t.Fatalf("after %d quarter detents: got top %d, want 0", i, got)
		}
	}
	sendWheel(report, -30, rx, ry)
	if got := listTopIndex(report); got != 1 {
		t.Fatalf("after 4 quarter detents: got top %d, want 1", got)
	}

	// Non-dividing partial detents (-50 x 5 = -250 -> 2 rows with -10 delta remainder).
	sendWheel(report, -50, rx, ry)
	sendWheel(report, -50, rx, ry)
	if got := listTopIndex(report); got != 1 {
		t.Fatalf("after -100 partial delta: got top %d, want 1", got)
	}
	sendWheel(report, -50, rx, ry) // -150 -> +1 row (top=2), rem=-30
	if got := listTopIndex(report); got != 2 {
		t.Fatalf("after -150 partial delta: got top %d, want 2", got)
	}
	sendWheel(report, -50, rx, ry) // -80 -> still top=2
	if got := listTopIndex(report); got != 2 {
		t.Fatalf("after -200 partial delta: got top %d, want 2", got)
	}
	sendWheel(report, -50, rx, ry) // -130 -> +1 row (top=3), rem=-10
	if got := listTopIndex(report); got != 3 {
		t.Fatalf("after -250 partial delta: got top %d, want 3", got)
	}

	// Direction change mid-detent must discard stale downward remainder immediately.
	sendWheel(report, -30, rx, ry)
	sendWheel(report, -30, rx, ry)
	sendWheel(report, wheelDelta, rx, ry) // reverse +120 -> immediately moves up 1 (3 -> 2)
	if got := listTopIndex(report); got != 2 {
		t.Fatalf("after direction change +120: got top %d, want 2", got)
	}

	// Partial detents after direction reversal (+30 x 4 -> moves 2 -> 1).
	sendWheel(report, -60, rx, ry) // partial down
	for i := 1; i <= 3; i++ {
		sendWheel(report, 30, rx, ry)
		if got := listTopIndex(report); got != 2 {
			t.Fatalf("after %d upward quarter detents: got top %d, want 2", i, got)
		}
	}
	sendWheel(report, 30, rx, ry)
	if got := listTopIndex(report); got != 1 {
		t.Fatalf("after 4 upward quarter detents: got top %d, want 1", got)
	}

	// Multiple detents in a single WM_MOUSEWHEEL message.
	sendWheel(report, -3*wheelDelta, rx, ry) // 1 -> 4
	if got := listTopIndex(report); got != 4 {
		t.Fatalf("after -360 (3 detents): got top %d, want 4", got)
	}
	sendWheel(report, 2*wheelDelta, rx, ry) // 4 -> 2
	if got := listTopIndex(report); got != 2 {
		t.Fatalf("after +240 (2 detents): got top %d, want 2", got)
	}

	// Zero delta is a no-op.
	sendWheel(report, 0, rx, ry)
	if got := listTopIndex(report); got != 2 {
		t.Fatalf("after zero delta: got top %d, want 2", got)
	}

	// Switching pointer target between left and right resets stale partial delta.
	l.showTab(layoutGames)
	list := l.style.control(layoutList)
	lx, ly := controlCenterScreen(list)
	rx, ry = controlCenterScreen(report)
	sendWheel(report, -90, rx, ry) // partial on report
	sendWheel(list, -90, lx, ly)   // switches target -> resets report accumulator
	sendWheel(report, -60, rx, ry) // only -60 now, NOT -150 -> must stay 0
	if got := listTopIndex(report); got != 0 {
		t.Fatalf("stale partial delta survived target switch: got top %d, want 0", got)
	}
}

func TestLayoutsWheelPreservesFocusSelectionAndText(t *testing.T) {
	l := hiddenLayoutsDialog(t, wheelDefaultLines)
	report := l.style.control(layoutReport)
	name := l.style.control(layoutName)
	rx, ry := controlCenterScreen(report)

	// Tab 1: Save a copy — custom name text and partial selection must survive scrolling.
	l.text(layoutName, "Custom Racing Draft")
	editorSendMessage.Call(name, 0x00b1, 2, 9) // EM_SETSEL(2, 9)
	testSetFocus.Call(name)
	focusBefore, _, _ := editorGetFocus.Call()

	for _, sender := range []uintptr{name, report, l.style.control(layoutTitle), l.style.control(layoutCurrent), l.hwnd.Load()} {
		before := listTopIndex(report)
		sendWheel(sender, -wheelDelta, rx, ry)
		if got := listTopIndex(report); got != before+1 {

			t.Fatalf("sender %x scrolled report from %d to %d, want %d", sender, before, got, before+1)

		}
	}
	focusAfter, _, _ := editorGetFocus.Call()
	if focusAfter != focusBefore {
		t.Fatalf("wheel stole focus: before=%x after=%x", focusBefore, focusAfter)
	}
	if got := windowText(name); got != "Custom Racing Draft" {
		t.Fatalf("wheel altered layoutName text: got %q", got)
	}
	if start, end := editSelection(name); start != 2 || end != 9 {
		t.Fatalf("wheel altered layoutName selection: got (%d, %d), want (2, 9)", start, end)
	}

	// Tab 3: Other profiles — layoutList selection and layoutSearch text/selection must survive scrolling.
	l.showTab(layoutGames)
	list := l.style.control(layoutList)
	search := l.style.control(layoutSearch)
	l.text(layoutSearch, "Synthetic")
	editorSendMessage.Call(search, 0x00b1, 1, 5) // EM_SETSEL(1, 5)
	l.send(layoutList, lbSetCurSel, 2, 0)
	l.preview()
	lx, ly := controlCenterScreen(list)
	rx, ry = controlCenterScreen(report)
	focusBefore, _, _ = editorGetFocus.Call()

	sendWheel(search, -wheelDelta, lx, ly)
	sendWheel(list, -wheelDelta, lx, ly)
	sendWheel(search, -wheelDelta, rx, ry)
	sendWheel(report, -wheelDelta, rx, ry)

	if got := listTopIndex(list); got != 2 {
		t.Fatalf("list top = %d, want 2", got)
	}
	if got := listTopIndex(report); got != 2 {
		t.Fatalf("report top = %d, want 2", got)
	}
	if got := int(l.send(layoutList, lbGetCurSel, 0, 0)); got != 2 {
		t.Fatalf("wheel changed layoutList selection to %d, want 2", got)
	}
	if got := windowText(search); got != "Synthetic" {
		t.Fatalf("wheel altered layoutSearch text: %q", got)
	}
	if start, end := editSelection(search); start != 1 || end != 5 {
		t.Fatalf("wheel altered layoutSearch selection: (%d, %d), want (1, 5)", start, end)
	}
	focusAfter, _, _ = editorGetFocus.Call()
	if focusAfter != focusBefore {
		t.Fatalf("wheel stole focus on Games tab: before=%x after=%x", focusBefore, focusAfter)
	}

	// Empty search disables layoutList; wheeling over either pane must be a safe no-op
	// without altering search text or selection.
	l.text(layoutSearch, "no-such-layout-match")
	editorSendMessage.Call(search, 0x00b1, 3, 7)
	sendWheel(search, -wheelDelta, lx, ly)
	sendWheel(list, -wheelDelta, lx, ly)
	sendWheel(report, -wheelDelta, rx, ry)
	if listCount(list) != 0 || listTopIndex(list) != 0 || listTopIndex(report) != 0 {
		t.Fatalf("empty search wheel mutated positions: listCount=%d listTop=%d reportTop=%d", listCount(list), listTopIndex(list), listTopIndex(report))
	}
	if got := windowText(search); got != "no-such-layout-match" {
		t.Fatalf("empty search text changed: %q", got)
	}
	if start, end := editSelection(search); start != 3 || end != 7 {
		t.Fatalf("empty search selection changed: (%d, %d)", start, end)
	}
}

func TestLayoutsWheelNoDoubleRouting(t *testing.T) {
	l := hiddenLayoutsDialog(t, wheelDefaultLines)
	l.showTab(layoutGames)
	list := l.style.control(layoutList)
	report := l.style.control(layoutReport)
	lx, ly := controlCenterScreen(list)
	rx, ry := controlCenterScreen(report)

	senders := []struct {
		name string
		hwnd uintptr
	}{
		{"layoutReport", report},
		{"layoutList", list},
		{"layoutSearch", l.style.control(layoutSearch)},
		{"layoutTitle", l.style.control(layoutTitle)},
		{"layoutCount", l.style.control(layoutCount)},
		{"layoutGames", l.style.control(layoutGames)},
		{"saveButton", l.style.control(saveButton)},
		{"dialog", l.hwnd.Load()},
	}

	for _, s := range senders {
		before := listTopIndex(report)
		sendWheel(s.hwnd, -wheelDelta, rx, ry)
		if got := listTopIndex(report); got != before+1 {
			t.Fatalf("sender %s over report: top=%d, want %d (double or missed routing)", s.name, got, before+1)
		}
	}

	// Reset and verify no double routing over left list either.
	editorSendMessage.Call(list, lbSetTopIndex, 0, 0)
	maxList := listMaxTop(list, listCount(list), false)
	for _, s := range senders {
		before := listTopIndex(list)
		if before >= maxList {
			editorSendMessage.Call(list, lbSetTopIndex, 0, 0)
			before = 0
		}
		sendWheel(s.hwnd, -wheelDelta, lx, ly)
		if got := listTopIndex(list); got != before+1 {
			t.Fatalf("sender %s over list: top=%d, want %d (double or missed routing)", s.name, got, before+1)
		}
	}
}

func TestLayoutsWheelUserScrollSettings(t *testing.T) {
	l := hiddenLayoutsDialog(t, wheelDefaultLines)
	report := l.style.control(layoutReport)
	rx, ry := controlCenterScreen(report)

	resetReport := func() {
		l.scroll.reset()
		editorSendMessage.Call(report, lbSetTopIndex, 0, 0)
	}

	// 0 lines: disabled by user.
	l.scroll.scrollLines = func() uint32 { return 0 }
	resetReport()
	sendWheel(report, -wheelDelta, rx, ry)
	if got := listTopIndex(report); got != 0 {
		t.Fatalf("userLines=0 scrolled to %d, want 0", got)
	}

	// 1 line: still moves 1 row per detent.
	l.scroll.scrollLines = func() uint32 { return 1 }
	resetReport()
	sendWheel(report, -wheelDelta, rx, ry)
	if got := listTopIndex(report); got != 1 {
		t.Fatalf("userLines=1 scrolled to %d, want 1", got)
	}

	// 3 lines (Windows default): moves 1 row per detent (avoids 3 large-row jump).
	l.scroll.scrollLines = func() uint32 { return 3 }
	resetReport()
	sendWheel(report, -wheelDelta, rx, ry)
	if got := listTopIndex(report); got != 1 {
		t.Fatalf("userLines=3 scrolled to %d, want 1", got)
	}

	// 4 lines: 3 detents accumulate to 4 rows smoothly (1, 1, 2).
	l.scroll.scrollLines = func() uint32 { return 4 }
	resetReport()
	want4 := []int{1, 2, 4}
	for i, want := range want4 {
		sendWheel(report, -wheelDelta, rx, ry)
		if got := listTopIndex(report); got != want {
			t.Fatalf("userLines=4 notch %d: got %d, want %d", i+1, got, want)
		}
	}

	// 6 lines: 2 rows per detent, 1 row per half-detent.
	l.scroll.scrollLines = func() uint32 { return 6 }
	resetReport()
	sendWheel(report, -wheelDelta, rx, ry)
	if got := listTopIndex(report); got != 2 {
		t.Fatalf("userLines=6 full detent: got %d, want 2", got)
	}
	sendWheel(report, -60, rx, ry)
	if got := listTopIndex(report); got != 3 {
		t.Fatalf("userLines=6 half detent: got %d, want 3", got)
	}

	// 9 lines: 3 rows per detent.
	l.scroll.scrollLines = func() uint32 { return 9 }
	resetReport()
	sendWheel(report, -wheelDelta, rx, ry)
	if got := listTopIndex(report); got != 3 {
		t.Fatalf("userLines=9 full detent: got %d, want 3", got)
	}

	// Huge setting (100 lines): capped to 1 visible page per detent.
	l.scroll.scrollLines = func() uint32 { return 100 }
	resetReport()
	page := listVisibleRows(report, 0, listCount(report), true)
	sendWheel(report, -wheelDelta, rx, ry)
	if got := listTopIndex(report); got != page {
		t.Fatalf("userLines=100 scrolled to %d, want 1 page (%d)", got, page)
	}

	// WHEEL_PAGESCROLL: 1 page per detent (including partial detents and page up).
	l.scroll.scrollLines = func() uint32 { return wheelPageScroll }
	resetReport()
	for range 3 {
		sendWheel(report, -30, rx, ry)
	}
	if got := listTopIndex(report); got != 0 {
		t.Fatalf("page scroll moved early on 3 quarter detents: got %d", got)
	}
	sendWheel(report, -30, rx, ry)
	pageTop := listTopIndex(report)
	if pageTop != page {
		t.Fatalf("page scroll down: got %d, want %d", pageTop, page)
	}
	sendWheel(report, wheelDelta, rx, ry)
	if got := listTopIndex(report); got != 0 {
		t.Fatalf("page scroll back up: got %d, want 0", got)
	}

	// Also verify WHEEL_PAGESCROLL on fixed-height layoutList.
	l.showTab(layoutGames)
	list := l.style.control(layoutList)
	lx, ly := controlCenterScreen(list)
	listPage := listVisibleRows(list, 0, listCount(list), false)
	listMax := listMaxTop(list, listCount(list), false)
	sendWheel(list, -wheelDelta, lx, ly)
	if got, want := listTopIndex(list), min(listMax, listPage); got != want {
		t.Fatalf("list page scroll down: got %d, want %d", got, want)
	}
	sendWheel(list, wheelDelta, lx, ly)
	if got := listTopIndex(list); got != 0 {
		t.Fatalf("list page scroll back up: got %d, want 0", got)
	}
}

func TestLayoutsScrollPreserveOnResizeRepaintRebuildAndDPI(t *testing.T) {
	l := hiddenLayoutsDialog(t, wheelDefaultLines)
	l.showTab(layoutGames)
	list := l.style.control(layoutList)
	report := l.style.control(layoutReport)

	// Scroll both panes to non-zero positions.
	lx, ly := controlCenterScreen(list)
	rx, ry := controlCenterScreen(report)
	for range 4 {
		sendWheel(list, -wheelDelta, lx, ly)
	}
	for range 7 {
		sendWheel(report, -wheelDelta, rx, ry)
	}
	if listTopIndex(list) != 4 || listTopIndex(report) != 7 {
		t.Fatalf("initial scroll failed: list=%d report=%d", listTopIndex(list), listTopIndex(report))
	}

	// Rebuilding identical rows preserves report position and scrollbar pos.
	l.setReport(slices.Clone(l.lines))
	if got := listTopIndex(report); got != 7 {
		t.Fatalf("setReport with identical rows lost top: got %d, want 7", got)
	}
	if pos := scrollBarPos(report); pos != 7 {
		t.Fatalf("setReport with identical rows desynced scrollbar pos: got %d, want 7", pos)
	}

	// Repainting via WM_PRINT preserves both positions.
	_ = dialogPixels(t, l.style)
	if listTopIndex(list) != 4 || listTopIndex(report) != 7 {
		t.Fatalf("repaint changed scroll positions: list=%d report=%d", listTopIndex(list), listTopIndex(report))
	}

	// Resize across DPIs: positions preserved (clamped to valid maxTop), wheel still 1 row/detent.
	area := editorRect{right: 3840, bottom: 2160}
	for _, dpi := range []int32{96, 120, 144, 192, 240, 96} {
		w, h := l.style.layout.fit(area, dpi, false)
		l.style.resize(0, 0, w, h)
		wantReport := min(7, listMaxTop(report, listCount(report), true))
		wantList := min(4, listMaxTop(list, listCount(list), false))
		if got := listTopIndex(report); got != wantReport {
			t.Fatalf("DPI %d lost report position: got %d, want %d", dpi, got, wantReport)
		}
		if pos := scrollBarPos(report); pos != wantReport {
			t.Fatalf("DPI %d desynced report scrollbar pos: got %d, want %d", dpi, pos, wantReport)
		}
		if got := listTopIndex(list); got != wantList {
			t.Fatalf("DPI %d lost list position: got %d, want %d", dpi, got, wantList)
		}
	}

	// Verify live wheel routing and 1-row scrolling at 192 DPI (200% scale).
	w, h := l.style.layout.fit(area, 192, false)
	l.style.resize(0, 0, w, h)
	rx, ry = controlCenterScreen(report)
	before := listTopIndex(report)
	sendWheel(report, -wheelDelta, rx, ry)
	if got := listTopIndex(report); got != before+1 {
		t.Fatalf("at 192 DPI wheel scrolled from %d to %d, want %d", before, got, before+1)
	}

	// Switching to a different layout resets report scroll to 0.
	l.send(layoutList, lbSetCurSel, 1, 0)
	l.preview()
	if got := listTopIndex(report); got != 0 {
		t.Fatalf("selecting different layout did not reset report top to 0: got %d", got)
	}

	// Short report (fits in viewport) never wraps or scrolls past 0.
	l.setReport([]layoutLine{{label: "Only one short note", note: true}})
	sendWheel(report, -wheelDelta, rx, ry)
	sendWheel(report, wheelDelta, rx, ry)
	if got := listTopIndex(report); got != 0 {
		t.Fatalf("short report scrolled to %d, want 0", got)
	}
}

func TestLayoutsNativeScrollbarAndKeyboard(t *testing.T) {
	const (
		sbLineUp        = 0
		sbLineDown      = 1
		sbPageUp        = 2
		sbPageDown      = 3
		sbThumbPosition = 4
		vkPrior         = 0x21
		vkNext          = 0x22
		vkEnd           = 0x23
		vkHome          = 0x24
		vkUp            = 0x26
		vkDown          = 0x28
	)

	l := hiddenLayoutsDialog(t, wheelDefaultLines)
	l.showTab(layoutGames)
	list := l.style.control(layoutList)
	report := l.style.control(layoutReport)
	rx, ry := controlCenterScreen(report)

	// Native scrollbar commands on layoutReport also clear stale partial wheel delta.
	sendWheel(report, -90, rx, ry) // partial delta
	editorSendMessage.Call(report, wmVScroll, sbLineDown, 0)
	if got := listTopIndex(report); got != 1 {
		t.Fatalf("SB_LINEDOWN on report: got %d, want 1", got)
	}
	sendWheel(report, -60, rx, ry) // would cross 120 if partial -90 was not cleared
	if got := listTopIndex(report); got != 1 {
		t.Fatalf("stale partial delta survived SB_LINEDOWN: got %d, want 1", got)
	}
	editorSendMessage.Call(report, wmVScroll, sbPageDown, 0)
	afterPage := listTopIndex(report)
	if afterPage <= 1 {
		t.Fatalf("SB_PAGEDOWN on report did not advance: got %d", afterPage)
	}
	editorSendMessage.Call(report, wmVScroll, sbThumbPosition|(5<<16), 0)
	if got := listTopIndex(report); got != 5 {
		t.Fatalf("SB_THUMBPOSITION(5) on report: got %d, want 5", got)
	}
	editorSendMessage.Call(report, wmVScroll, sbLineUp, 0)
	if got := listTopIndex(report); got != 4 {
		t.Fatalf("SB_LINEUP on report: got %d, want 4", got)
	}
	editorSendMessage.Call(report, wmVScroll, sbPageUp, 0)
	if got := listTopIndex(report); got >= 4 {
		t.Fatalf("SB_PAGEUP on report did not scroll up: got %d", got)
	}

	// Native keyboard navigation on layoutList works normally and clears partial wheel delta.
	lx, ly := controlCenterScreen(list)
	sendWheel(list, -90, lx, ly)
	editorSendMessage.Call(list, wmKeyDown, vkEnd, 0)
	lastIdx := listCount(list) - 1
	if got := int(l.send(layoutList, lbGetCurSel, 0, 0)); got != lastIdx {
		t.Fatalf("VK_END on list: sel=%d, want %d", got, lastIdx)
	}
	if got := listTopIndex(list); got != listMaxTop(list, listCount(list), false) {
		t.Fatalf("VK_END on list did not scroll to bottom: top=%d", got)
	}
	editorSendMessage.Call(list, wmKeyDown, vkHome, 0)
	if got := listTopIndex(list); got != 0 {
		t.Fatalf("VK_HOME on list did not return to top: top=%d", got)
	}
	editorSendMessage.Call(list, wmKeyDown, vkNext, 0)
	if sel := int(l.send(layoutList, lbGetCurSel, 0, 0)); sel <= 0 {
		t.Fatalf("VK_NEXT on list did not advance selection: %d", sel)
	}
	editorSendMessage.Call(list, wmKeyDown, vkDown, 0)
	editorSendMessage.Call(list, wmKeyDown, vkUp, 0)
	editorSendMessage.Call(list, wmKeyDown, vkPrior, 0)
	if got := listTopIndex(list); got != 0 {
		t.Fatalf("VK_PRIOR on list did not return to top: %d", got)
	}
}

func TestLayoutsWheelVariableTallRows(t *testing.T) {
	l := hiddenLayoutsDialog(t, wheelDefaultLines)
	report := l.style.control(layoutReport)
	longText := "This is an intentionally very long wrapped layout note designed to span many lines and approach the Win32 255-pixel owner-draw item height cap so that adjacent rows in the variable-height preview have dramatically different heights. " +
		"Repeating extra detail about bindings, action sets, triggers, gyro smoothing, and trackpad sensitivity to ensure maximum height wrapping even on wide monitors."
	rows := []layoutLine{
		{label: "Tall Section A", value: ""},
		{label: longText, note: true},
		{label: "Short A", value: "Xbox A   ·   Normal"},
		{label: longText, note: true},
		{label: "Short B", value: "Xbox B   ·   Normal"},
		{label: "Short C", value: "Xbox X   ·   Once on press"},
		{label: longText, note: true},
		{label: "Short D", value: "Xbox Y   ·   Once on release"},
		{label: longText, note: true},
		{label: "Final Tall Note: " + longText, note: true},
	}
	l.setReport(rows)
	count := listCount(report)
	if count != len(rows) {
		t.Fatalf("expected %d rows, got %d", len(rows), count)
	}
	maxTop := listMaxTop(report, count, true)
	if maxTop < 3 {
		t.Fatalf("expected tall variable rows to overflow, got maxTop=%d", maxTop)
	}
	// Verify Win32 LB_SETTOPINDEX agrees with listMaxTop at the bottom boundary.
	editorSendMessage.Call(report, lbSetTopIndex, uintptr(count-1), 0)
	winMaxTop := listTopIndex(report)
	if winMaxTop != maxTop {
		t.Fatalf("listMaxTop=%d disagrees with Win32 LB_SETTOPINDEX(count-1)=%d", maxTop, winMaxTop)
	}
	editorSendMessage.Call(report, lbSetTopIndex, 0, 0)

	rx, ry := controlCenterScreen(report)
	for expected := 1; expected <= maxTop; expected++ {
		sendWheel(l.style.control(layoutName), -wheelDelta, rx, ry)
		if got := listTopIndex(report); got != expected {
			t.Fatalf("tall variable rows down step %d: got %d, want %d", expected, got, expected)
		}
	}
	// Clamp at bottom and step cleanly back up.
	sendWheel(report, -wheelDelta, rx, ry)
	if got := listTopIndex(report); got != maxTop {
		t.Fatalf("tall variable rows did not clamp at %d: got %d", maxTop, got)
	}
	for expected := maxTop - 1; expected >= 0; expected-- {
		sendWheel(report, wheelDelta, rx, ry)
		if got := listTopIndex(report); got != expected {
			t.Fatalf("tall variable rows up step: got %d, want %d", got, expected)
		}
	}
}

func TestLayoutsWheelNegativeMultiMonitorCoords(t *testing.T) {
	l := hiddenLayoutsDialog(t, wheelDefaultLines)
	// Move the hidden dialog far enough into negative coordinates so that even
	// at high DPI the right-hand preview center has negative X and Y.
	setWindowPos.Call(l.hwnd.Load(), 0, ^uintptr(3199), ^uintptr(1799), 0, 0, 0x15) // x=-3200, y=-1800, SWP_NOSIZE|SWP_NOZORDER|SWP_NOACTIVATE
	report := l.style.control(layoutReport)
	rx, ry := controlCenterScreen(report)
	if rx >= 0 || ry >= 0 {
		t.Fatalf("expected negative screen coords for secondary monitor test, got (%d, %d)", rx, ry)
	}
	sendWheel(l.style.control(layoutName), -wheelDelta, rx, ry)
	if got := listTopIndex(report); got != 1 {
		t.Fatalf("negative screen coords failed to route wheel to report: got top %d, want 1", got)
	}
}

func TestLayoutsWheelSystemSettingHelper(t *testing.T) {
	// Smoke-test the live SPI_GETWHEELSCROLLLINES query (read-only).
	lines := systemWheelScrollLines()
	if lines != 0 && lines != wheelPageScroll && lines > 1000 {
		t.Fatalf("unexpected SPI_GETWHEELSCROLLLINES value: %d", lines)
	}
}
