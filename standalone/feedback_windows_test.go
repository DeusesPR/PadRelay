package standalone

import (
	"context"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"padrelay.local/padrelay/sdl"
)

func TestFeedbackFollowsDestination(t *testing.T) {
	sound := strings.Repeat("a", 64)
	p := newProfile("")
	p.Sets = []actionSet{
		{Name: "Driving", Hold: "back", Notice: 4, Vibration: 1, OnSound: builtInSound, OffSound: sound},
		{Name: "Camera", Hold: "start", Notice: 1, Vibration: 3, PulseMS: 220, OnSound: sound},
	}
	if _, ok := p.switchCue(1, 1); ok {
		t.Fatal("idle caused feedback")
	}
	on, ok := p.switchCue(0, 1)
	if !ok || on.notice.state != noticeActive || on.notice.corner != 4 || on.sound != builtInSound || on.audioID() != "" || on.strength != 25 || on.length != 120*time.Millisecond {
		t.Fatalf("on %+v", on)
	}
	off, ok := p.switchCue(1, 0)
	if !ok || off.notice.state != noticeRestored || off.audioID() != sound || off.notice.text != "Base controls" {
		t.Fatalf("off %+v", off)
	}
	other, ok := p.switchCue(1, 2)
	if !ok || other.notice.text != "Camera" || other.strength != 85 || other.length != 220*time.Millisecond || other.audioID() != sound {
		t.Fatalf("direct switch %+v", other)
	}
	if off.vibrate(nil) {
		t.Fatal("disconnected device claimed a vibration")
	}
	silent := actionSet{Notice: 4}
	var n notifier
	if silent.feedbackSummary() != "Off" || !strings.Contains(silent.cue(true).preview(t.Context(), &n, nil), "off") {
		t.Fatal("silent cue")
	}
}

func TestFeedbackProfileValidationAndRoundTrip(t *testing.T) {
	base := actionSet{Name: "Driving", Hold: "back", Notice: 4, OnSound: builtInSound, OffSound: strings.Repeat("1", 64), Vibration: 2, PulseMS: 60}
	s := profileSet{Default: newProfile("")}
	s.Default.Sets = []actionSet{base}
	s.Default.GameRumbleReduction = 100
	path := filepath.Join(t.TempDir(), "profiles.json")
	if err := s.save(path); err != nil {
		t.Fatal(err)
	}
	got, err := loadProfiles(path)
	if err != nil || got.Default.GameRumbleReduction != 100 || len(got.Default.Sets) != 1 {
		t.Fatalf("round trip %v, %v", got, err)
	}
	set := got.Default.Sets[0]
	if set.OnSound != base.OnSound || set.OffSound != base.OffSound || set.Notice != 4 || set.Vibration != 2 || set.PulseMS != 60 {
		t.Fatalf("%+v", set)
	}
	for _, bad := range []actionSet{{OnSound: "file.wav"}, {OffSound: "https://example.com/a.wav"}, {Vibration: -1}, {Vibration: 4}, {PulseMS: 42}} {
		if bad.validateFeedback() == nil {
			t.Fatalf("accepted invalid feedback %+v", bad)
		}
	}
	for _, n := range []int{-1, 2, 101} {
		s.Default.GameRumbleReduction = n
		if s.validate() == nil {
			t.Errorf("accepted invalid reduction %d", n)
		}
	}
}

func TestFeedbackDialogEditsAreIndependent(t *testing.T) {
	a := newProfile("")
	custom := strings.Repeat("0", 64)
	a.Sets = []actionSet{{Name: "First", Hold: "back", OnSound: custom}, {Name: "Second", Hold: "start", Notice: 4}}
	f := &feedbackForm{draft: a.clone()}
	f.ctx = t.Context()
	hiddenDialog(t, f, feedbackTemplate(true), feedbackProc)
	choose := func(id, n int) {
		t.Helper()
		f.send(id, cbSetCurSel, uintptr(n), 0)
		if f.selection(id) != n {
			t.Fatalf("missing option %d at %d", n, id)
		}
		editorSendMessage.Call(f.hwnd.Load(), wmCommand, uintptr(id|selectChanged<<16), 0)
	}
	choose(feedbackGame, 4)
	choose(feedbackPulse, 2)
	choose(feedbackLength, 1)
	choose(feedbackPopup, 4)
	choose(feedbackSoundOn, 0)
	choose(feedbackSoundOn, 2)
	choose(feedbackSoundOff, 1)
	choose(feedbackSets, 1)
	if f.selection(feedbackPulse) != 0 || f.selection(feedbackSoundOn) != 0 {
		t.Fatal("first set leaked into second")
	}
	choose(feedbackSoundOff, 2)
	choose(feedbackSets, 0)
	s := f.draft.Sets[0]
	if s.Vibration != 2 || s.PulseMS != 60 || s.Notice != 4 || s.OnSound != custom || s.OffSound != builtInSound || f.draft.Sets[1].OffSound != custom || f.draft.GameRumbleReduction != 100 || a.GameRumbleReduction != 0 || a.Sets[0].Vibration != 0 || a.Sets[1].OffSound != "" {
		t.Fatal("feedback was lost or escaped the dialog draft")
	}
	if !strings.Contains(f.tryGameVibration(), "off") {
		t.Fatal("vibration still on")
	}
}

func TestBatteryAlertSetting(t *testing.T) {
	p := newProfile("")
	f := &feedbackForm{draft: p, batteryAlert: 15}
	f.ctx = t.Context()
	hiddenDialog(t, f, feedbackTemplate(false), feedbackProc)
	if f.selection(feedbackBattery) != 3 {
		t.Fatal("did not load the global threshold without an action set")
	}
	f.send(feedbackBattery, cbSetCurSel, 4, 0)
	f.selectOption(feedbackBattery)
	if f.batteryAlert != 20 {
		t.Fatal("wrong battery threshold")
	}
	path := filepath.Join(t.TempDir(), "profiles.json")
	db := profileSet{Default: p, BatteryAlert: f.batteryAlert}
	if err := db.save(path); err != nil {
		t.Fatal(err)
	}
	got, err := loadProfiles(path)
	if err != nil || got.BatteryAlert != 20 {
		t.Fatalf("saved alert %d, %v", got.BatteryAlert, err)
	}
	for _, invalid := range []int{-5, 1, 55} {
		db.BatteryAlert = invalid
		if db.validate() == nil {
			t.Fatalf("accepted battery threshold %d", invalid)
		}
	}
	f.send(feedbackBattery, cbSetCurSel, 0, 0)
	f.selectOption(feedbackBattery)
	if f.batteryAlert != 0 {
		t.Fatal("alert not disabled")
	}
}

func TestFeedbackHapticPresetsAndBalance(t *testing.T) {
	// Legacy Vibration values 1..3 keep Auto (on / off) directional motor balance.
	for strengthIdx := 1; strengthIdx < len(pulseStrengths); strengthIdx++ {
		power := uint16(65535 * pulseStrengths[strengthIdx] / 100)
		set := actionSet{Name: "Aim", Hold: "lb", Vibration: strengthIdx}
		onLow, onHigh := set.cue(true).motors()
		offLow, offHigh := set.cue(false).motors()
		if onLow != power/2 || onHigh != power || offLow != power || offHigh != power/2 {
			t.Fatalf("legacy strength %d: on=(%d,%d) off=(%d,%d) want (%d,%d)/(%d,%d)",
				strengthIdx, onLow, onHigh, offLow, offHigh, power/2, power, power, power/2)
		}
	}

	// Independent motor balances encode cleanly into the existing Vibration field.
	medium := uint16(65535 * pulseStrengths[2] / 100)
	forty := uint16(int(medium) * 40 / 100)
	for balanceIdx, want := range [][2]uint16{
		{medium / 2, medium}, // 0: Auto (on / off) - active state
		{medium, medium},     // 1: Even (both)
		{medium, 0},          // 2: Left only (heavy)
		{medium, forty},      // 3: More left (40% high)
		{forty, medium},      // 4: More right (40% low)
		{0, medium},          // 5: Right only (crisp)
	} {
		code := encodeVibration(2, balanceIdx)
		sIdx, bIdx, ok := decodeVibration(code)
		if !ok || sIdx != 2 || bIdx != balanceIdx {
			t.Fatalf("decode(%d) = (%d,%d,%v)", code, sIdx, bIdx, ok)
		}
		set := actionSet{Name: "Drive", Hold: "lb", Vibration: code, PulseMS: 60}
		if err := set.validateFeedback(); err != nil {
			t.Fatalf("balance %d rejected: %v", balanceIdx, err)
		}
		low, high := set.cue(true).motors()
		if low != want[0] || high != want[1] {
			t.Fatalf("balance %d motors = (%d,%d), want (%d,%d)", balanceIdx, low, high, want[0], want[1])
		}
	}
	for _, invalid := range []int{-1, 4, 10, 14, 20, 60, 61, 99} {
		if (actionSet{Vibration: invalid}).validateFeedback() == nil {
			t.Errorf("accepted invalid vibration encoding %d", invalid)
		}
	}

	// Encoded motor balance round-trips through profiles.json without new fields.
	db := profileSet{Default: newProfile("")}
	db.Default.Sets = []actionSet{{Name: "Aim", Hold: "lb", Vibration: encodeVibration(3, 2), PulseMS: 220}}
	path := filepath.Join(t.TempDir(), "profiles.json")
	if err := db.save(path); err != nil {
		t.Fatal(err)
	}
	loaded, err := loadProfiles(path)
	if err != nil || loaded.Default.Sets[0].Vibration != 23 || loaded.Default.Sets[0].PulseMS != 220 {
		t.Fatalf("round trip got %+v, err=%v", loaded, err)
	}

	// Dialog preset, strength, length and motor balance stay synchronized per set.
	p := newProfile("")
	p.Sets = []actionSet{
		{Name: "First", Hold: "lb"},
		{Name: "Second", Hold: "rb", Vibration: 2},
	}
	f := &feedbackForm{draft: p.clone()}
	f.ctx = t.Context()
	hiddenDialog(t, f, feedbackTemplate(true), feedbackProc)
	choose := func(id, n int) {
		t.Helper()
		f.send(id, cbSetCurSel, uintptr(n), 0)
		if f.selection(id) != n {
			t.Fatalf("missing option %d at %d", n, id)
		}
		editorSendMessage.Call(f.hwnd.Load(), wmCommand, uintptr(id|selectChanged<<16), 0)
	}
	const cbGetCount = 0x0146
	isEnabled := func(id int) bool {
		ok, _, _ := editorIsWindowEnabled.Call(f.style.control(id))
		return ok != 0
	}

	// Initial set is Off: length and balance are disabled, preset is Off.
	if f.selection(feedbackPreset) != 0 || isEnabled(feedbackLength) || isEnabled(feedbackBalance) {
		t.Fatalf("initial off state: preset=%d len=%v bal=%v", f.selection(feedbackPreset), isEnabled(feedbackLength), isEnabled(feedbackBalance))
	}
	// Choose "Crisp click" (index 2: Medium, Right only crisp, 60 ms).
	choose(feedbackPreset, 2)
	if f.draft.Sets[0].Vibration != 52 || f.draft.Sets[0].PulseMS != 60 ||
		f.selection(feedbackPulse) != 2 || f.selection(feedbackLength) != 1 || f.selection(feedbackBalance) != 5 ||
		!isEnabled(feedbackLength) || !isEnabled(feedbackBalance) {
		t.Fatalf("preset Crisp click did not sync controls: set=%+v sel=(%d,%d,%d)",
			f.draft.Sets[0], f.selection(feedbackPulse), f.selection(feedbackLength), f.selection(feedbackBalance))
	}
	// Changing balance away from preset switches preset dropdown to Custom.
	choose(feedbackBalance, 3) // More left
	if f.draft.Sets[0].Vibration != 32 || f.selection(feedbackPreset) != len(hapticPresets) || int(f.send(feedbackPreset, cbGetCount, 0, 0)) != len(hapticPresets)+1 {
		t.Fatalf("custom balance did not select Custom: vib=%d preset=%d", f.draft.Sets[0].Vibration, f.selection(feedbackPreset))
	}
	// Changing strength preserves the chosen motor balance.
	choose(feedbackPulse, 3)
	if f.draft.Sets[0].Vibration != 33 || f.selection(feedbackBalance) != 3 {
		t.Fatalf("strength change lost motor balance: vib=%d bal=%d", f.draft.Sets[0].Vibration, f.selection(feedbackBalance))
	}
	// Matching "Heavy thump" (Strong=3, Left only=2, Standard=0) removes Custom and selects Heavy thump (index 4).
	choose(feedbackBalance, 2)
	choose(feedbackLength, 0)
	if f.draft.Sets[0].Vibration != 23 || f.draft.Sets[0].PulseMS != 0 ||
		f.selection(feedbackPreset) != 4 || int(f.send(feedbackPreset, cbGetCount, 0, 0)) != len(hapticPresets) {
		t.Fatalf("matching preset did not clear Custom: set=%+v preset=%d count=%d",
			f.draft.Sets[0], f.selection(feedbackPreset), f.send(feedbackPreset, cbGetCount, 0, 0))
	}
	// Switching to set 2 loads its legacy Balanced (on / off) preset (index 3) independently.
	choose(feedbackSets, 1)
	if f.selection(feedbackPreset) != 3 || f.selection(feedbackPulse) != 2 || f.selection(feedbackBalance) != 0 {
		t.Fatalf("second set legacy vibration mismatch: preset=%d pulse=%d bal=%d",
			f.selection(feedbackPreset), f.selection(feedbackPulse), f.selection(feedbackBalance))
	}
	// Turning vibration off via preset clears Vibration and PulseMS and disables length/balance.
	choose(feedbackSets, 0)
	choose(feedbackPreset, 0)
	if f.draft.Sets[0].Vibration != 0 || f.draft.Sets[0].PulseMS != 0 || isEnabled(feedbackLength) || isEnabled(feedbackBalance) {
		t.Fatalf("Off preset did not reset: set=%+v len=%v bal=%v", f.draft.Sets[0], isEnabled(feedbackLength), isEnabled(feedbackBalance))
	}
}

func TestFeedbackEditsRefreshActiveTest(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{
		{Name: "Driving", Hold: "lb", Notice: 0, OnSound: builtInSound, OffSound: "", Vibration: 1, PulseMS: 0},
		{Name: "Camera", Hold: "rb", Notice: 4, OnSound: "", OffSound: "", Vibration: 0, PulseMS: 0},
	}
	e := hiddenEditor(t, profileSet{Default: p})
	var cues []switchFeedback
	e.play = func(ctx context.Context, n *notifier, c switchFeedback) {
		if ctx.Err() == nil {
			cues = append(cues, c)
		}
	}
	e.set = 1
	e.loadSets()
	e.command(testButton, 0)
	t.Cleanup(func() { e.exitTest(false) })

	if !e.testing || e.tester == nil {
		t.Fatal("editor did not enter Test")
	}
	// Switch testSetList to Set 2 (different from e.set=1) to verify selection survives refresh.
	e.send(testSetList, cbSetCurSel, 2, 0)
	e.command(testSetList, selectChanged)
	if e.tester.exampleSet != 2 {
		t.Fatalf("exampleSet = %d, want 2", e.tester.exampleSet)
	}

	// No-op applyFeedback must not unnecessarily reset the active tester.
	initialTester := e.tester
	e.applyFeedback(e.profiles.at(e.profile).clone(), e.profiles.BatteryAlert)
	if e.tester != initialTester {
		t.Fatal("unchanged feedback replaced active tester")
	}

	// Verify initial physical controller transition uses original Driving cue (Light, Auto, 120ms, builtInSound).
	s := previewSession()
	t0 := time.Now()
	s.previewDraft(t0)
	lbDown := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonLeftShoulder), Down: true}
	lbUp := &sdl.GamepadButtonEvent{Which: 9, Button: uint8(sdl.GamepadButtonLeftShoulder), Down: false}
	s.handleEvent(lbDown)
	s.previewDraft(t0)
	s.handleEvent(lbUp)
	s.previewDraft(t0)
	if len(cues) != 2 || cues[0].strength != 25 || cues[0].balance != 0 || cues[0].length != 120*time.Millisecond || cues[0].sound != builtInSound {
		t.Fatalf("initial cues = %+v", cues)
	}

	// Edit Vibration & alerts while Test is still active.
	cues = nil
	edited := e.profiles.at(e.profile).clone()
	edited.GameRumbleReduction = 50
	edited.Sets[0].Notice = 2
	edited.Sets[0].OnSound = ""
	edited.Sets[0].OffSound = builtInSound
	edited.Sets[0].Vibration = encodeVibration(3, 5) // Strong + Right only (crisp)
	edited.Sets[0].PulseMS = 60
	edited.Sets[1].Notice = 1
	edited.Sets[1].OnSound = builtInSound
	edited.Sets[1].Vibration = encodeVibration(2, 2) // Medium + Left only (heavy)
	edited.Sets[1].PulseMS = 220

	e.applyFeedback(edited, 15)

	if !e.testing || e.tester == nil || e.tester == initialTester {
		t.Fatal("active Test was not refreshed after feedback edit")
	}
	if !e.dirty || e.profiles.BatteryAlert != 15 || e.tester.draft.GameRumbleReduction != 50 {
		t.Fatalf("draft not applied to active tester: dirty=%v battery=%d reduction=%d",
			e.dirty, e.profiles.BatteryAlert, e.tester.draft.GameRumbleReduction)
	}
	if e.tester.exampleSet != 2 || e.selection(testSetList) != 2 {
		t.Fatalf("active Test lost selected example set: tester=%d combo=%d", e.tester.exampleSet, e.selection(testSetList))
	}

	// Physical controller switch immediately uses the updated Driving cue!
	t1 := time.Now()
	s.previewDraft(t1)
	s.handleEvent(lbDown)
	s.previewDraft(t1)
	s.handleEvent(lbUp)
	s.previewDraft(t1)
	wantOn := edited.Sets[0].cue(true)
	wantOff := edited.Sets[0].cue(false)
	if len(cues) != 2 || cues[0] != wantOn || cues[1] != wantOff {
		t.Fatalf("refreshed controller cues = %+v, want [%+v %+v]", cues, wantOn, wantOff)
	}
	if low, high := cues[0].motors(); low != 0 || high != uint16(65535*85/100) {
		t.Fatalf("refreshed crisp motor balance = (%d,%d)", low, high)
	}

	// Simulated Hold shortcut in Test also uses the updated Camera cue!
	cues = nil
	e.command(testShortcutButton, 0)
	e.command(testShortcutButton, 0)
	wantCamOn := edited.Sets[1].cue(true)
	wantCamOff := edited.Sets[1].cue(false)
	if len(cues) != 2 || cues[0] != wantCamOn || cues[1] != wantCamOff {
		t.Fatalf("refreshed simulated cues = %+v, want [%+v %+v]", cues, wantCamOn, wantCamOff)
	}
	if low, high := cues[0].motors(); low != uint16(65535*50/100) || high != 0 {
		t.Fatalf("refreshed heavy motor balance = (%d,%d)", low, high)
	}
}

func TestFeedbackDialogDPILayout(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Driving", Hold: "lb", Vibration: encodeVibration(3, 5), PulseMS: 60}}
	for _, hasSets := range []bool{false, true} {
		draft := newProfile("")
		if hasSets {
			draft = p.clone()
		}
		f := &feedbackForm{draft: draft, batteryAlert: 20}
		f.ctx = t.Context()
		hiddenDialog(t, f, feedbackTemplate(hasSets), feedbackProc)
		s := f.style
		layout := feedbackLayout(hasSets)
		area := editorRect{right: 3840, bottom: 2080}

		controlRect := func(id uint16) editorRect {
			return s.fieldRect(s.control(int(id))).inset(s.px(6))
		}
		w96, h96 := layout.fit(area, 96, false)
		s.resize(0, 0, w96, h96)
		origin := make(map[uint16]editorRect, len(layout.controls))
		for _, c := range layout.controls {
			origin[c.id] = controlRect(c.id)
		}

		for _, tc := range []struct {
			area editorRect
			dpi  int32
		}{
			{editorRect{right: 1366, bottom: 720}, 96},
			{editorRect{right: 1280, bottom: 670}, 120},
			{editorRect{right: 1920, bottom: 1020}, 120},
			{editorRect{right: 3840, bottom: 2080}, 144},
			{editorRect{right: 768, bottom: 1024}, 192},
			{editorRect{right: 5120, bottom: 2880}, 240},
			{area, 96},
		} {
			w, h := layout.fit(tc.area, tc.dpi, false)
			s.resize(0, 0, w, h)
			rects := make([]editorRect, len(layout.controls))
			for i, c := range layout.controls {
				r := controlRect(c.id)
				if r.right <= r.left || r.bottom <= r.top {
					t.Fatalf("hasSets=%v dpi=%d control %d empty rect %+v", hasSets, tc.dpi, c.id, r)
				}
				if r.left < 0 || r.top < 0 || r.right > w+1 || r.bottom > h+1 {
					t.Fatalf("hasSets=%v dpi=%d control %d out of bounds %+v in %dx%d", hasSets, tc.dpi, c.id, r, w, h)
				}
				rects[i] = r
			}
			for i := range layout.controls {
				for j := i + 1; j < len(layout.controls); j++ {
					a, b := rects[i], rects[j]
					if a.left < b.right && b.left < a.right && a.top < b.bottom && b.top < a.bottom {
						t.Fatalf("hasSets=%v dpi=%d overlap between controls %d (%+v) and %d (%+v)",
							hasSets, tc.dpi, layout.controls[i].id, a, layout.controls[j].id, b)
					}
				}
			}
		}
		for _, c := range layout.controls {
			got := controlRect(c.id)
			if got != origin[c.id] {
				t.Fatalf("hasSets=%v control %d drifted after DPI round-trip: got %+v want %+v", hasSets, c.id, got, origin[c.id])
			}
		}
	}
}
