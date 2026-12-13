package standalone

import (
	"path/filepath"
	"strings"
	"testing"
	"time"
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
