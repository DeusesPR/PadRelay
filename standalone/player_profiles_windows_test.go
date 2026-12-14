package standalone

import (
	"context"
	"slices"
	"strings"
	"testing"
	"time"
)

func TestPlayerProfileChoiceResolutionAndSnapshot(t *testing.T) {
	def := newProfile("")
	alpha := newProfile(`C:\Games\Alpha\alpha.exe`)
	alpha.Title = "Alpha"
	alpha.Aliases = []string{`C:\Games\Alpha\alpha64.exe`}
	beta := newProfile(`C:\Games\Beta\beta.exe`)
	beta.Title = "Beta"
	set := profileSet{Default: def, Games: []profile{alpha, beta}}

	if got := (playerProfileChoice{mode: playerProfileAuto}).resolve(set, 2); got != 2 {
		t.Fatalf("auto resolve = %d, want 2", got)
	}
	if got := (playerProfileChoice{mode: playerProfileDefault}).resolve(set, 2); got != 0 {
		t.Fatalf("default resolve = %d, want 0", got)
	}
	if got := (playerProfileChoice{mode: playerProfileGame, executable: `c:\games\alpha\alpha64.exe`}).resolve(set, 2); got != 1 {
		t.Fatalf("alias game resolve = %d, want 1", got)
	}
	if got := (playerProfileChoice{mode: playerProfileGame, executable: `C:\Games\Missing\missing.exe`}).resolve(set, 2); got != 2 {
		t.Fatalf("missing game fallback = %d, want auto (2)", got)
	}
	if got := (playerProfileChoice{mode: playerProfileGame, executable: "not-a-path"}).normalized(); got.mode != playerProfileAuto {
		t.Fatalf("invalid executable normalized to %+v, want Auto", got)
	}

	snap := &playerProfilesSnapshot{
		connected: [maxPlayers]bool{true, false, true, false},
		active:    1,
		choices: [maxPlayers]playerProfileChoice{
			{mode: playerProfileAuto},
			{mode: playerProfileDefault},
			{mode: playerProfileGame, executable: beta.Executable},
			{mode: playerProfileAuto},
		},
		resolved: [maxPlayers]int{1, 0, 2, 1},
		names:    set.profileNames(),
		execs:    []string{"", alpha.Executable, beta.Executable},
	}
	wantOptions := []string{"Automatic", "Default profile", "Alpha", "Beta"}
	if got := snap.options(); !slices.Equal(got, wantOptions) {
		t.Fatalf("options = %v, want %v", got, wantOptions)
	}
	for slot, want := range [maxPlayers]int{0, 1, 3, 0} {
		if got := snap.choiceIndex(slot); got != want {
			t.Fatalf("choiceIndex(%d) = %d, want %d", slot, got, want)
		}
	}
	if got := snap.choiceForRow(3); got.mode != playerProfileGame || !strings.EqualFold(got.executable, beta.Executable) {
		t.Fatalf("choiceForRow(3) = %+v", got)
	}
	if !snap.hasOverride() {
		t.Fatal("expected override to be reported")
	}
	if got := snap.autoSummary(); !strings.Contains(got, "Alpha") {
		t.Fatalf("autoSummary = %q", got)
	}
	if got := snap.slotLabel(0); !strings.Contains(got, "Connected") {
		t.Fatalf("slotLabel(0) = %q", got)
	}
	if got := snap.slotLabel(1); !strings.Contains(got, "Not connected") {
		t.Fatalf("slotLabel(1) = %q", got)
	}
}

func TestPlayerProfilesDialogInteraction(t *testing.T) {
	def := newProfile("")
	alpha := newProfile(`C:\Games\Alpha\alpha.exe`)
	alpha.Title = "Alpha"
	beta := newProfile(`C:\Games\Beta\beta.exe`)
	beta.Title = "Beta"

	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()

	prevSnap := livePlayerProfiles.Load()
	clearPlayerProfileRequests()
	t.Cleanup(func() {
		livePlayerProfiles.Store(prevSnap)
		clearPlayerProfileRequests()
	})

	woken := 0
	g := newControllerGroup(ctx, &stalledBridge{}, func() { woken++ }, profileSet{Default: def, Games: []profile{alpha, beta}})
	g.foregroundApp = func() string { return "" }
	t.Cleanup(g.close)

	d := &playerProfilesDialog{snap: livePlayerProfiles.Load()}
	d.ctx = ctx
	hiddenDialog(t, d, playerProfilesLayout().template(), playerProfilesProc)

	// All 4 combos start on Automatic with 4 options and All Automatic disabled.
	for i := range maxPlayers {
		id := playerSlotCombo0 + i
		if count := int(d.send(id, cbGetCount, 0, 0)); count != 4 {
			t.Fatalf("slot %d option count = %d, want 4", i+1, count)
		}
		if sel := d.selection(id); sel != 0 {
			t.Fatalf("slot %d initial selection = %d, want 0", i+1, sel)
		}
	}
	if enabled, _, _ := editorIsWindowEnabled.Call(d.style.control(resetButton)); enabled != 0 {
		t.Fatal("All Automatic should start disabled")
	}

	// Pick Beta for Pad 2 and Default profile for Pad 1 through the native combos.
	d.send(playerSlotCombo1, cbSetCurSel, 3, 0)
	sendMessage.Call(d.hwnd.Load(), wmCommand, uintptr(selectChanged<<16|playerSlotCombo1), d.style.control(playerSlotCombo1))
	d.send(playerSlotCombo0, cbSetCurSel, 1, 0)
	sendMessage.Call(d.hwnd.Load(), wmCommand, uintptr(selectChanged<<16|playerSlotCombo0), d.style.control(playerSlotCombo0))

	if woken < 2 {
		t.Fatalf("expected SDL thread wake on selection, got %d", woken)
	}
	g.advance(ctx, time.Now())
	if g.choices[0].mode != playerProfileDefault || g.choices[1].mode != playerProfileGame || g.players[1].active != 2 {
		t.Fatalf("group did not apply dialog choices: choices=%+v active=%d", g.choices, g.players[1].active)
	}
	if enabled, _, _ := editorIsWindowEnabled.Call(d.style.control(resetButton)); enabled == 0 {
		t.Fatal("All Automatic should be enabled when overrides exist")
	}

	// Live refresh reflects newly saved profiles and foreground changes.
	gamma := newProfile(`C:\Games\Gamma\gamma.exe`)
	gamma.Title = "Gamma"
	updated := profileSet{Default: def, Games: []profile{alpha, beta, gamma}}
	g.setEditing(true, nil)
	g.setEditing(false, &updated)
	g.foregroundApp = func() string { return gamma.Executable }
	g.nextProfile = time.Time{}
	g.advance(ctx, time.Now())
	sendMessage.Call(d.hwnd.Load(), wmPlayerProfilesChanged, 0, 0)

	if count := int(d.send(playerSlotCombo0, cbGetCount, 0, 0)); count != 5 {
		t.Fatalf("combo did not pick up added game profile: count=%d", count)
	}
	if sel := d.selection(playerSlotCombo1); sel != 3 {
		t.Fatalf("slot 2 selection drifted after refresh: got %d, want 3", sel)
	}

	// Clicking All Automatic resets all 4 slots cleanly.
	sendMessage.Call(d.hwnd.Load(), wmCommand, uintptr(resetButton), d.style.control(resetButton))
	g.advance(ctx, time.Now())
	sendMessage.Call(d.hwnd.Load(), wmPlayerProfilesChanged, 0, 0)
	for i := range maxPlayers {
		if g.choices[i].mode != playerProfileAuto || d.selection(playerSlotCombo0+i) != 0 {
			t.Fatalf("slot %d not reset to Auto: choice=%+v sel=%d", i+1, g.choices[i], d.selection(playerSlotCombo0+i))
		}
	}
	if enabled, _, _ := editorIsWindowEnabled.Call(d.style.control(resetButton)); enabled != 0 {
		t.Fatal("All Automatic should disable after reset")
	}
}

func TestPlayerProfilesDialogAtDisplayScales(t *testing.T) {
	alpha := newProfile(`C:\Games\Alpha\alpha.exe`)
	alpha.Title = "Alpha"
	snap := &playerProfilesSnapshot{
		connected: [maxPlayers]bool{true, false, true, false},
		active:    1,
		names:     []string{"Default profile", "Alpha"},
		execs:     []string{"", alpha.Executable},
	}

	layout := playerProfilesLayout()
	d := &playerProfilesDialog{snap: snap}
	d.ctx = t.Context()
	hiddenDialog(t, d, layout.template(), playerProfilesProc)
	s := d.style
	b := newMapBitmap(0, 32, 32)
	defer b.close()

	for _, dpi := range []int32{96, 120, 144, 168, 192, 288} {
		w, h := layout.fit(editorRect{right: 3840, bottom: 2160}, dpi, false)
		s.resize(0, 0, w, h)
		for _, c := range layout.controls {
			if c.id == windowClose {
				continue
			}
			ctrl := s.control(int(c.id))
			r := s.fieldRect(ctrl).inset(s.px(6))
			text := windowText(ctrl)
			if text == "" {
				continue
			}
			font := s.faceFor(int(c.id))
			if c.class == 0x80 {
				font = s.medium
				if textWidth(b.dc, font, text) > r.right-r.left-s.px(8) {
					t.Errorf("clipped button at %d DPI: %q (box width %d)", dpi, text, r.right-r.left)
				}
				continue
			}
			if c.class != 0x82 {
				continue
			}
			if c.style&0x200 != 0 {
				if textWidth(b.dc, font, text) > r.right-r.left {
					t.Errorf("clipped caption at %d DPI: %q (box width %d)", dpi, text, r.right-r.left)
				}
			} else if wrapped(b.dc, font, r, 0, text, true) > r.bottom-r.top {
				t.Errorf("clipped hint at %d DPI: %q", dpi, text)
			}
		}
		brandRect := s.fieldRect(s.control(brandLabel)).inset(s.px(6))
		badgeRect := s.fieldRect(s.control(layoutPath)).inset(s.px(6))
		closeRect := s.fieldRect(s.control(windowClose)).inset(s.px(6))
		if brandRect.right > badgeRect.left || badgeRect.right > closeRect.left {
			t.Errorf("overlapping header at %d DPI: brand=%+v badge=%+v close=%+v", dpi, brandRect, badgeRect, closeRect)
		}
		statusRect := s.fieldRect(s.control(statusLabel)).inset(s.px(6))
		resetRect := s.fieldRect(s.control(resetButton)).inset(s.px(6))
		doneRect := s.fieldRect(s.control(playButton)).inset(s.px(6))
		if statusRect.right > resetRect.left || resetRect.right > doneRect.left {
			t.Errorf("overlapping footer at %d DPI: status=%+v reset=%+v close=%+v", dpi, statusRect, resetRect, doneRect)
		}
	}
}

func TestShowPlayerProfilesNoLiveSessionIsSafe(t *testing.T) {
	prev := livePlayerProfiles.Swap(nil)
	t.Cleanup(func() { livePlayerProfiles.Store(prev) })
	ShowPlayerProfiles()
	if playerProfilesOpen.Load() {
		t.Fatal("opened dialog with no active Standalone session")
	}
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	livePlayerProfiles.Store(&playerProfilesSnapshot{ctx: ctx})
	ShowPlayerProfiles()
	if playerProfilesOpen.Load() {
		t.Fatal("opened dialog for canceled context")
	}
}
