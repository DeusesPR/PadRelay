package standalone

import (
	"context"
	"os"
	"path/filepath"
	"strings"
	"testing"
	"time"

	"padrelay.local/padrelay/settings"
)

func stubUpdateSettings(t *testing.T, st *settings.Settings, now time.Time) string {
	t.Helper()
	path := filepath.Join(t.TempDir(), settings.FileName)
	if st != nil {
		if err := st.Save(path); err != nil {
			t.Fatalf("save settings: %v", err)
		}
	}
	oldPath, oldClock := updateSettingsPath, updateClock
	updateSettingsPath = func() (string, error) { return path, nil }
	updateClock = func() time.Time { return now }
	t.Cleanup(func() {
		updateSettingsPath = oldPath
		updateClock = oldClock
	})
	return path
}

func TestUpdateActionsStaySeparate(t *testing.T) {
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	requests := make(chan struct{}, 1)
	e := editor{ctx: ctx, updateRequests: requests}
	e.hwnd.Store(31)
	opened, abouts := 0, 0
	open := func(owner uintptr) {
		if owner != 31 {
			t.Errorf("wrong owner %d", owner)
		}
		opened++
	}
	showAbout := func(owner uintptr) {
		if owner != 31 {
			t.Errorf("wrong about owner %d", owner)
		}
		abouts++
	}
	e.handleUpdateChoice(0, open, showAbout)
	e.handleUpdateChoice(cancelButton, open, showAbout)
	if len(requests) != 0 || opened != 0 || abouts != 0 {
		t.Fatal("cancel started an action")
	}
	e.handleUpdateChoice(checkAppButton, open, showAbout)
	e.handleUpdateChoice(checkAppButton, open, showAbout)
	if len(requests) != 1 || opened != 0 || abouts != 0 {
		t.Fatal("app check launched Steam, opened About or missed the tray")
	}
	<-requests
	e.handleUpdateChoice(openSteamButton, open, showAbout)
	if len(requests) != 0 || opened != 1 || abouts != 0 {
		t.Fatal("device update action didn't open Steam once")
	}
	e.handleUpdateChoice(updateAboutButton, open, showAbout)
	if len(requests) != 0 || opened != 1 || abouts != 1 {
		t.Fatal("About action didn't open About once")
	}
	cancel()
	e.handleUpdateChoice(checkAppButton, open, showAbout)
	e.handleUpdateChoice(openSteamButton, open, showAbout)
	e.handleUpdateChoice(updateAboutButton, open, showAbout)
	if len(requests) != 0 || opened != 1 || abouts != 1 {
		t.Fatal("shutting down should cancel all choices")
	}
}

func TestUpdateVisibleAfterMissedNotification(t *testing.T) {
	stubUpdateSettings(t, nil, time.Date(2026, 12, 13, 21, 15, 0, 0, time.UTC))
	old := availableVersion.Swap(nil)
	oldNext := availableNextVersion.Swap(nil)
	t.Cleanup(func() {
		availableVersion.Store(old)
		availableNextVersion.Store(oldNext)
	})
	NotifyUpdate("2.0.1")
	e := offlineEditor(t, newProfile(""))
	if got := windowText(e.style.control(updatesButton)); got != "Update" {
		t.Fatalf("editor action: %q", got)
	}
	d := &editor{ctx: t.Context()}
	hiddenDialog(t, d, updatesLayout("v2.0.0").template(), updatesProc)
	if windowText(d.style.control(updateAppHint)) != "PadRelay v2.0.1 is available." ||
		windowText(d.style.control(checkAppButton)) != "Review update" {
		t.Fatal("missing pending release details")
	}
}

func TestNotifyUpdateClearResetsDialogAndBadge(t *testing.T) {
	stubUpdateSettings(t, nil, time.Date(2026, 12, 13, 21, 15, 0, 0, time.UTC))
	old := availableVersion.Swap(nil)
	oldNext := availableNextVersion.Swap(nil)
	t.Cleanup(func() {
		availableVersion.Store(old)
		availableNextVersion.Store(oldNext)
	})

	NotifyUpdate("2.0.1")
	if availableVersion.Load() == nil {
		t.Fatal("expected available version")
	}
	NotifyUpdate("")
	if availableVersion.Load() != nil {
		t.Fatalf("expected cleared available version, got %q", *availableVersion.Load())
	}

	e := offlineEditor(t, newProfile(""))
	if got := windowText(e.style.control(updatesButton)); got != "Updates" {
		t.Fatalf("editor action after clear: %q", got)
	}
	d := &editor{ctx: t.Context()}
	hiddenDialog(t, d, updatesLayout("v2.0.0").template(), updatesProc)
	if got := windowText(d.style.control(updateAppHint)); got != "Check GitHub for Legacy or PadRelay 2 updates." {
		t.Fatalf("hint after clear: %q", got)
	}
	if got := windowText(d.style.control(checkAppButton)); got != "Check for updates" {
		t.Fatalf("button after clear: %q", got)
	}
}

func TestNotifyNextUpdatesDialogAndBadge(t *testing.T) {
	stubUpdateSettings(t, nil, time.Date(2026, 12, 13, 21, 15, 0, 0, time.UTC))
	old := availableVersion.Swap(nil)
	oldNext := availableNextVersion.Swap(nil)
	t.Cleanup(func() {
		availableVersion.Store(old)
		availableNextVersion.Store(oldNext)
	})

	NotifyNext("2.0.1")
	e := offlineEditor(t, newProfile(""))
	if got := windowText(e.style.control(updatesButton)); got != "Update" {
		t.Fatalf("editor action for next: %q", got)
	}
	d := &editor{ctx: t.Context()}
	hiddenDialog(t, d, updatesLayout("v1.2.2").template(), updatesProc)
	if got := windowText(d.style.control(updateAppHint)); got != "PadRelay 2.0.1 (Rust rewrite) is available." {
		t.Fatalf("next hint = %q", got)
	}
	if got := windowText(d.style.control(checkAppButton)); got != "Review update" {
		t.Fatalf("next button = %q", got)
	}

	NotifyNext("")
	e2 := offlineEditor(t, newProfile(""))
	if got := windowText(e2.style.control(updatesButton)); got != "Updates" {
		t.Fatalf("editor action after next clear: %q", got)
	}
}

func TestUpdatesDialogLoadsAutoCheckStatus(t *testing.T) {
	old := availableVersion.Swap(nil)
	oldNext := availableNextVersion.Swap(nil)
	t.Cleanup(func() {
		availableVersion.Store(old)
		availableNextVersion.Store(oldNext)
	})
	now := time.Date(2026, 12, 13, 21, 15, 0, 0, time.UTC)

	for _, tc := range []struct {
		name string
		st   *settings.Settings
		want string
	}{
		{
			name: "missing settings defaults to never and due now",
			st:   nil,
			want: "Last automatic check: Never\nNext automatic check: Due now",
		},
		{
			name: "enabled and checked recently shows next due time",
			st: &settings.Settings{
				ControllerType:  "xbox360",
				Standalone:      true,
				AutoUpdate:      true,
				LastUpdateCheck: now.Add(-2 * time.Hour).Unix(),
			},
			want: "Last automatic check: Dec 13, 2026, 7:15 PM\nNext automatic check: Dec 14, 2026, 7:15 PM",
		},
		{
			name: "enabled and overdue shows due now",
			st: &settings.Settings{
				ControllerType:  "xbox360",
				Standalone:      true,
				AutoUpdate:      true,
				LastUpdateCheck: now.Add(-25 * time.Hour).Unix(),
			},
			want: "Last automatic check: Dec 12, 2026, 8:15 PM\nNext automatic check: Due now",
		},
		{
			name: "enabled with future timestamp counts as due now",
			st: &settings.Settings{
				ControllerType:  "xbox360",
				Standalone:      true,
				AutoUpdate:      true,
				LastUpdateCheck: now.Add(24 * time.Hour).Unix(),
			},
			want: "Last automatic check: Dec 14, 2026, 9:15 PM\nNext automatic check: Due now",
		},
		{
			name: "disabled and never checked",
			st: &settings.Settings{
				ControllerType: "xbox360",
				Standalone:     true,
				AutoUpdate:     false,
			},
			want: "Last automatic check: Never\nNext automatic check: Disabled",
		},
		{
			name: "disabled after previous check keeps last time",
			st: &settings.Settings{
				ControllerType:  "xbox360",
				Standalone:      true,
				AutoUpdate:      false,
				LastUpdateCheck: now.Add(-2 * time.Hour).Unix(),
			},
			want: "Last automatic check: Dec 13, 2026, 7:15 PM\nNext automatic check: Disabled",
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			stubUpdateSettings(t, tc.st, now)
			d := &editor{ctx: t.Context()}
			hiddenDialog(t, d, updatesLayout("v1.0.0").template(), updatesProc)
			if got := windowText(d.style.control(updateScheduleLabel)); got != tc.want {
				t.Fatalf("schedule text = %q, want %q", got, tc.want)
			}
		})
	}

	t.Run("reloads persisted settings on each dialog open", func(t *testing.T) {
		st := settings.Default()
		st.AutoUpdate = false
		path := stubUpdateSettings(t, &st, now)

		d1 := &editor{ctx: t.Context()}
		hiddenDialog(t, d1, updatesLayout("v1.0.0").template(), updatesProc)
		if got := windowText(d1.style.control(updateScheduleLabel)); got != "Last automatic check: Never\nNext automatic check: Disabled" {
			t.Fatalf("first open = %q", got)
		}

		st.AutoUpdate = true
		st.LastUpdateCheck = now.Add(-3 * time.Hour).Unix()
		if err := st.Save(path); err != nil {
			t.Fatalf("save updated settings: %v", err)
		}

		d2 := &editor{ctx: t.Context()}
		hiddenDialog(t, d2, updatesLayout("v1.0.0").template(), updatesProc)
		want := "Last automatic check: Dec 13, 2026, 6:15 PM\nNext automatic check: Dec 14, 2026, 6:15 PM"
		if got := windowText(d2.style.control(updateScheduleLabel)); got != want {
			t.Fatalf("second open = %q, want %q", got, want)
		}
	})

	t.Run("corrupt settings file reports unavailable", func(t *testing.T) {
		path := stubUpdateSettings(t, nil, now)
		if err := os.WriteFile(path, []byte("{bad json"), 0o644); err != nil {
			t.Fatalf("write corrupt settings: %v", err)
		}
		d := &editor{ctx: t.Context()}
		hiddenDialog(t, d, updatesLayout("v1.0.0").template(), updatesProc)
		if got := windowText(d.style.control(updateScheduleLabel)); got != "Automatic check status unavailable." {
			t.Fatalf("corrupt settings = %q", got)
		}
	})
}

func TestUpdatesAtDisplayScales(t *testing.T) {
	old := availableVersion.Swap(nil)
	oldNext := availableNextVersion.Swap(nil)
	t.Cleanup(func() {
		availableVersion.Store(old)
		availableNextVersion.Store(oldNext)
	})
	now := time.Date(2026, 9, 28, 13, 59, 0, 0, time.UTC)

	for _, tc := range []struct {
		name          string
		available     string
		availableNext string
		st            *settings.Settings
	}{
		{
			name: "scheduled timestamps",
			st: &settings.Settings{
				ControllerType:  "xbox360",
				Standalone:      true,
				AutoUpdate:      true,
				LastUpdateCheck: time.Date(2026, 9, 28, 12, 59, 0, 0, time.UTC).Unix(),
			},
		},
		{
			name:      "available update and disabled",
			available: "2.0.1",
			st: &settings.Settings{
				ControllerType:  "xbox360",
				Standalone:      true,
				AutoUpdate:      false,
				LastUpdateCheck: time.Date(2026, 9, 28, 12, 59, 0, 0, time.UTC).Unix(),
			},
		},
		{
			name:          "PadRelay 2 available",
			availableNext: "2.0.1",
			st: &settings.Settings{
				ControllerType:  "xbox360",
				Standalone:      true,
				AutoUpdate:      true,
				LastUpdateCheck: time.Date(2026, 9, 28, 12, 59, 0, 0, time.UTC).Unix(),
			},
		},
	} {
		t.Run(tc.name, func(t *testing.T) {
			stubUpdateSettings(t, tc.st, now)
			NotifyUpdate(tc.available)
			NotifyNext(tc.availableNext)
			layout := updatesLayout("v1.2.2")
			d := &editor{ctx: t.Context()}
			hiddenDialog(t, d, layout.template(), updatesProc)
			s := d.style
			if windowText(s.control(updateAboutButton)) != "About PadRelay" {
				t.Fatalf("unexpected About label: %q", windowText(s.control(updateAboutButton)))
			}
			b := newMapBitmap(0, 32, 32)
			defer b.close()
			for _, dpi := range []int32{96, 120, 144, 168, 192, 288} {
				w, h := layout.fit(editorRect{right: 3840, bottom: 2160}, dpi, false)
				s.resize(0, 0, w, h)
				for _, c := range layout.controls {
					if c.id == windowClose {
						continue
					}
					text := windowText(s.control(int(c.id)))
					r := s.fieldRect(s.control(int(c.id))).inset(s.px(6))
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
							t.Errorf("clipped caption at %d DPI: %q", dpi, text)
						}
					} else if wrapped(b.dc, font, r, 0, text, true) > r.bottom-r.top {
						t.Errorf("clipped hint at %d DPI: %q (need %d, have %d)", dpi, text, wrapped(b.dc, font, r, 0, text, true), r.bottom-r.top)
					}
				}
				brandRect := s.fieldRect(s.control(brandLabel)).inset(s.px(6))
				aboutRect := s.fieldRect(s.control(updateAboutButton)).inset(s.px(6))
				closeRect := s.fieldRect(s.control(windowClose)).inset(s.px(6))
				if brandRect.right > aboutRect.left || aboutRect.right > closeRect.left {
					t.Errorf("overlapping header controls at %d DPI: brand=%+v about=%+v close=%+v", dpi, brandRect, aboutRect, closeRect)
				}
				appTitleRect := s.fieldRect(s.control(updateAppTitle)).inset(s.px(6))
				appHintRect := s.fieldRect(s.control(updateAppHint)).inset(s.px(6))
				checkRect := s.fieldRect(s.control(checkAppButton)).inset(s.px(6))
				scheduleRect := s.fieldRect(s.control(updateScheduleLabel)).inset(s.px(6))
				deviceTitleRect := s.fieldRect(s.control(updateDeviceTitle)).inset(s.px(6))
				deviceHintRect := s.fieldRect(s.control(updateDeviceHint)).inset(s.px(6))
				if appTitleRect.bottom > appHintRect.top ||
					appHintRect.bottom > scheduleRect.top ||
					checkRect.bottom > scheduleRect.top ||
					scheduleRect.bottom > s.footerTop ||
					s.footerTop > deviceTitleRect.top ||
					deviceTitleRect.bottom > deviceHintRect.top {
					t.Errorf("overlapping vertical layout at %d DPI: appTitle=%+v appHint=%+v check=%+v schedule=%+v footerTop=%d deviceTitle=%+v deviceHint=%+v",
						dpi, appTitleRect, appHintRect, checkRect, scheduleRect, s.footerTop, deviceTitleRect, deviceHintRect)
				}
			}
		})
	}
}

func TestUpdatesPreview(t *testing.T) {
	dir := previewDirectory(t)
	now := time.Date(2026, 12, 13, 21, 15, 0, 0, time.UTC)
	st := settings.Default()
	st.LastUpdateCheck = now.Add(-2 * time.Hour).Unix()
	stubUpdateSettings(t, &st, now)
	old := availableVersion.Swap(nil)
	oldNext := availableNextVersion.Swap(nil)
	t.Cleanup(func() {
		availableVersion.Store(old)
		availableNextVersion.Store(oldNext)
	})
	d := &editor{ctx: t.Context()}
	hiddenDialog(t, d, updatesLayout("v1.2.2").template(), updatesProc)
	if windowText(d.style.control(checkAppButton)) != "Check for updates" || windowText(d.style.control(openSteamButton)) != "Open Steam Settings" || windowText(d.style.control(updateAboutButton)) != "About PadRelay" {
		t.Fatal("ambiguous update actions")
	}
	if strings.Contains(windowText(d.style.control(updateAppHint)), "Steam") || !strings.Contains(windowText(d.style.control(updateDeviceHint)), "Controller") {
		t.Fatal("update destinations not separated")
	}
	captureDialog(t, dir, "updates", d.style)
}
