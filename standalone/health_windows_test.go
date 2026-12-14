package standalone

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"runtime"
	"strings"
	"sync/atomic"
	"testing"
	"time"

	"golang.org/x/sys/windows"
)

func TestDesktopSendRateLimitsAndRecovers(t *testing.T) {
	now := time.Date(2026, 12, 13, 12, 0, 0, 0, time.UTC)
	type logEntry struct {
		level slog.Level
		msg   string
		args  []any
	}
	var logs []logEntry
	var alerts []sendAlert

	oldKey, oldBtn, oldMove := osSendKey, osSendButton, osMoveMouse
	oldNow, oldLog, oldAlert := desktopSend.now, desktopSend.log, desktopSend.alert
	oldLogCool, oldAlertCool := desktopSend.logCooldown, desktopSend.alertCool
	t.Cleanup(func() {
		osSendKey, osSendButton, osMoveMouse = oldKey, oldBtn, oldMove
		desktopSend.now, desktopSend.log, desktopSend.alert = oldNow, oldLog, oldAlert
		desktopSend.logCooldown, desktopSend.alertCool = oldLogCool, oldAlertCool
		desktopSend.reset()
	})

	desktopSend.reset()
	desktopSend.now = func() time.Time { return now }
	desktopSend.logCooldown = 60 * time.Second
	desktopSend.alertCool = 5 * time.Minute
	desktopSend.log = func(level slog.Level, msg string, args ...any) {
		logs = append(logs, logEntry{level: level, msg: msg, args: append([]any(nil), args...)})
	}
	desktopSend.alert = func(title, body string) {
		alerts = append(alerts, sendAlert{title: title, body: body})
	}

	failCode := uint32(windows.ERROR_ACCESS_DENIED)
	succeed := false
	osSendKey = func(uint16, bool) (bool, uint32) {
		if succeed {
			return true, 0
		}
		return false, failCode
	}
	osSendButton = func(int, bool) (bool, uint32) {
		if succeed {
			return true, 0
		}
		return false, failCode
	}
	osMoveMouse = func(int32, int32) (bool, uint32) {
		if succeed {
			return true, 0
		}
		return false, failCode
	}

	goroutinesBefore := runtime.NumGoroutine()

	// Burst of 1000 failed inputs within 10 seconds should emit 1 log and 1 alert.
	for i := 0; i < 1000; i++ {
		if i%3 == 0 {
			var before, after report
			after.keys[0] = 1 << 4 // VK_A-like synthetic bit
			updateKeyboardMouse(before, after)
		} else if i%3 == 1 {
			var before, after report
			after.mouse = 1 << 0
			updateKeyboardMouse(before, after)
		} else {
			moveMouse(4, -2)
		}
		now = now.Add(10 * time.Millisecond)
	}

	if got := runtime.NumGoroutine(); got > goroutinesBefore+1 {
		t.Fatalf("goroutines grew during input burst: before=%d after=%d", goroutinesBefore, got)
	}
	if len(logs) != 1 || logs[0].level != slog.LevelWarn {
		t.Fatalf("expected 1 warning log during burst, got %d (%+v)", len(logs), logs)
	}
	if len(alerts) != 1 {
		t.Fatalf("expected 1 rate-limited alert during burst, got %d", len(alerts))
	}
	if !strings.Contains(alerts[0].body, "administrator") {
		t.Fatalf("expected UIPI hint in alert body, got %q", alerts[0].body)
	}

	snap := desktopSend.snapshot()
	if !snap.Active || snap.TotalFailed != 1000 || snap.LastCode != failCode {
		t.Fatalf("unexpected failure snapshot: %+v", snap)
	}

	// After log cooldown (60s) but before alert cooldown (5m): second log with suppressed count, still 1 alert.
	now = now.Add(60 * time.Second)
	failCode = 0 // UIPI often leaves GetLastError == 0
	moveMouse(1, 1)
	if len(logs) != 2 {
		t.Fatalf("expected 2nd log after cooldown, got %d", len(logs))
	}
	if len(alerts) != 1 {
		t.Fatalf("alert fired before 5m cooldown: %d", len(alerts))
	}
	if got := fmt.Sprint(logs[1].args); !strings.Contains(got, "suppressed 999") {
		t.Fatalf("expected suppressed count 999 in 2nd log, got %v", logs[1].args)
	}

	// After alert cooldown (5m): second alert fires.
	now = now.Add(5 * time.Minute)
	moveMouse(1, 0)
	if len(alerts) != 2 {
		t.Fatalf("expected 2nd alert after alert cooldown, got %d", len(alerts))
	}

	// Recovery on next successful send emits one info log and clears Active.
	succeed = true
	moveMouse(2, 0)
	moveMouse(3, 0)
	if len(logs) != 4 { // 3 warns + 1 recovery info
		t.Fatalf("expected exactly 1 recovery log, got %d total logs: %+v", len(logs), logs)
	}
	if logs[3].level != slog.LevelInfo || !strings.Contains(logs[3].msg, "resumed") {
		t.Fatalf("unexpected recovery log: %+v", logs[3])
	}
	snap = desktopSend.snapshot()
	if snap.Active || snap.TotalFailed != 1002 {
		t.Fatalf("unexpected post-recovery snapshot: %+v", snap)
	}
}

func TestWheelReleaseDoesNotTriggerSendOrRecovery(t *testing.T) {
	oldBtn := osSendButton
	oldLog, oldAlert := desktopSend.log, desktopSend.alert
	t.Cleanup(func() {
		osSendButton = oldBtn
		desktopSend.log, desktopSend.alert = oldLog, oldAlert
		desktopSend.reset()
	})
	desktopSend.reset()
	desktopSend.log = func(slog.Level, string, ...any) {}
	desktopSend.alert = func(string, string) {}

	calls := 0
	osSendButton = func(int, bool) (bool, uint32) {
		calls++
		return false, uint32(windows.ERROR_ACCESS_DENIED)
	}

	// Press wheel up (bit 5) -> fails and marks input blocked.
	updateKeyboardMouse(report{}, report{mouse: 1 << 5})
	if calls != 1 || !desktopSend.snapshot().Active {
		t.Fatalf("expected wheel press failure, calls=%d active=%v", calls, desktopSend.snapshot().Active)
	}

	// Release wheel up (bit 5) -> no-op, must not call OS or clear Active.
	updateKeyboardMouse(report{mouse: 1 << 5}, report{})
	if calls != 1 {
		t.Fatalf("wheel release unexpectedly called osSendButton (%d calls)", calls)
	}
	if !desktopSend.snapshot().Active {
		t.Fatal("wheel release falsely cleared blocked state")
	}
}

func TestUpdateKeyboardMouseContinuesAfterFailure(t *testing.T) {
	oldKey, oldBtn := osSendKey, osSendButton
	oldLog, oldAlert := desktopSend.log, desktopSend.alert
	t.Cleanup(func() {
		osSendKey, osSendButton = oldKey, oldBtn
		desktopSend.log, desktopSend.alert = oldLog, oldAlert
		desktopSend.reset()
	})
	desktopSend.reset()
	desktopSend.log = func(slog.Level, string, ...any) {}
	desktopSend.alert = func(string, string) {}

	var events []string
	osSendKey = func(vk uint16, down bool) (bool, uint32) {
		events = append(events, fmt.Sprintf("key:%d:%v", vk, down))
		return false, uint32(windows.ERROR_ACCESS_DENIED)
	}
	osSendButton = func(btn int, down bool) (bool, uint32) {
		events = append(events, fmt.Sprintf("btn:%d:%v", btn, down))
		return false, uint32(windows.ERROR_ACCESS_DENIED)
	}

	// Release VK_A (65) + VK_LSHIFT (160) + LMB, then press VK_LCONTROL (162) + VK_C (67) + RMB.
	var before, after report
	before.keys[1] = 1 << (65 - 64)
	before.keys[2] = 1 << (160 - 128)
	before.mouse = 1 << 0
	after.keys[1] = 1 << (67 - 64)
	after.keys[2] = 1 << (162 - 128)
	after.mouse = 1 << 1

	updateKeyboardMouse(before, after)

	want := []string{
		"key:65:false",  // non-modifier released before modifier
		"key:160:false", // modifier released last
		"btn:0:false",
		"key:162:true", // modifier pressed first
		"key:67:true",  // partner pressed after modifier
		"btn:1:true",
	}
	if strings.Join(events, ",") != strings.Join(want, ",") {
		t.Fatalf("unexpected send order:\ngot:  %v\nwant: %v", events, want)
	}
	if got := desktopSend.snapshot().TotalFailed; got != uint64(len(want)) {
		t.Fatalf("expected %d failures recorded, got %d", len(want), got)
	}
}

func TestMoveMouseHealthyZeroAllocs(t *testing.T) {
	oldMove := osMoveMouse
	t.Cleanup(func() {
		osMoveMouse = oldMove
		desktopSend.reset()
	})
	desktopSend.reset()
	osMoveMouse = func(int32, int32) (bool, uint32) { return true, 0 }

	allocs := testing.AllocsPerRun(200, func() {
		moveMouse(5, -3)
	})
	if allocs != 0 {
		t.Fatalf("healthy moveMouse allocated %.1f times per call", allocs)
	}
}

func TestInputSendAlertWorkerSingleGoroutine(t *testing.T) {
	got := make(chan sendAlert, 4)
	var called atomic.Int32

	var g inputSendGuard
	g.balloon = func(title, body string) {
		called.Add(1)
		select {
		case got <- sendAlert{title: title, body: body}:
		default:
		}
	}
	g.log = func(slog.Level, string, ...any) {}
	g.alertCool = time.Nanosecond
	now := time.Date(2026, 12, 13, 12, 0, 0, 0, time.UTC)
	g.now = func() time.Time { return now }
	t.Cleanup(g.stopAlertWorker)

	// Prime the single worker on the first alert, then record goroutine baseline.
	g.record(sendKindKeyboard, false, uint32(windows.ERROR_ACCESS_DENIED))
	select {
	case a := <-got:
		if a.title != "PadRelay input blocked" {
			t.Fatalf("unexpected alert title: %q", a.title)
		}
	case <-time.After(time.Second):
		t.Fatal("timed out waiting for first alert")
	}

	baseGoroutines := runtime.NumGoroutine()
	for i := 0; i < 100; i++ {
		now = now.Add(time.Second)
		g.record(sendKindMouseMove, false, 0)
	}
	if after := runtime.NumGoroutine(); after > baseGoroutines+1 {
		t.Fatalf("alert worker spawned extra goroutines: before=%d after=%d", baseGoroutines, after)
	}
	if called.Load() < 1 {
		t.Fatal("expected alert callback to run")
	}
}

func TestOpenHealthRespectsCanceledContext(t *testing.T) {
	ctx, cancel := context.WithCancel(t.Context())
	cancel()
	e := &editor{ctx: ctx}
	e.openHealth()

	e2 := &editor{ctx: t.Context()}
	e2.ending.Store(true)
	e2.openHealth()
}

func TestMatchConflictingProcesses(t *testing.T) {
	procs := []string{
		"System",
		"explorer.exe",
		"reWASDEngine.exe",
		"notepad.exe",
		"STEAM.EXE",
		"reWASD.exe",
		"reWASDGUI.exe",
		"DS4Windows.exe",
		"my-private-app.exe",
		"HidHideClient.exe",
	}
	got := matchConflictingProcesses(procs)
	var names []string
	for _, app := range got {
		names = append(names, app.Name)
	}
	want := []string{"Steam", "DS4Windows", "reWASD", "HidHide"}
	if strings.Join(names, ",") != strings.Join(want, ",") {
		t.Fatalf("unexpected conflict matches: got %v, want %v", names, want)
	}

	if none := matchConflictingProcesses([]string{"explorer.exe", "PadRelay.exe", "game.exe"}); len(none) != 0 {
		t.Fatalf("unexpected matches for benign processes: %+v", none)
	}
}

func TestHealthProbeScenarios(t *testing.T) {
	now := time.Date(2026, 12, 13, 18, 0, 0, 0, time.UTC)

	t.Run("all ready", func(t *testing.T) {
		r := (healthProbe{
			driver:    func() driverStatus { return driverStatus{Installed: true, Version: "0.9.8.1"} },
			conflicts: func() ([]conflictApp, error) { return nil, nil },
			output:    func() (bool, uint32) { return true, outputReady },
			input:     func() inputSendSnapshot { return inputSendSnapshot{} },
			now:       func() time.Time { return now },
		}).run()
		if r.HasWarnings() || r.DriverMissing || r.ConflictCount != 0 || r.InputBlocked {
			t.Fatalf("expected all-clear report, got %+v", r)
		}
		if !strings.Contains(r.Driver.Detail, "0.9.8.1") {
			t.Fatalf("expected driver version in detail, got %q", r.Driver.Detail)
		}
	})

	t.Run("missing driver, conflicts, and active input block", func(t *testing.T) {
		r := (healthProbe{
			driver: func() driverStatus { return driverStatus{Installed: false} },
			conflicts: func() ([]conflictApp, error) {
				return matchConflictingProcesses([]string{
					"steam.exe", "ds4windows.exe", "rewasd.exe", "joytokey.exe", "xpadder.exe", "x360ce.exe",
				}), nil
			},
			output: func() (bool, uint32) { return false, outputReady },
			input: func() inputSendSnapshot {
				return inputSendSnapshot{
					Active:      true,
					TotalFailed: 14,
					LastKind:    sendKindMouseMove,
					LastCode:    uint32(windows.ERROR_ACCESS_DENIED),
					LastFailure: now.Add(-20 * time.Second),
				}
			},
			now: func() time.Time { return now },
		}).run()
		if !r.HasWarnings() || !r.DriverMissing || r.ConflictCount != 6 || !r.InputBlocked {
			t.Fatalf("unexpected warning flags: %+v", r)
		}
		if r.Driver.Severity != healthWarn || !strings.Contains(r.Driver.Detail, "PadRelay Setup") {
			t.Fatalf("unexpected driver item: %+v", r.Driver)
		}
		if r.Conflicts.Severity != healthWarn || !strings.Contains(r.Conflicts.Detail, "+2 more") {
			t.Fatalf("expected capped conflict list, got %+v", r.Conflicts)
		}
		if r.Input.Severity != healthWarn || !strings.Contains(r.Input.Detail, "administrator") || !strings.Contains(r.Input.Detail, "20s ago") {
			t.Fatalf("unexpected input item: %+v", r.Input)
		}
	})

	t.Run("installed driver offline, single conflict, recovered input", func(t *testing.T) {
		r := (healthProbe{
			driver: func() driverStatus { return driverStatus{Installed: true, Version: "0.9.8.1"} },
			conflicts: func() ([]conflictApp, error) {
				return matchConflictingProcesses([]string{"steam.exe"}), nil
			},
			output: func() (bool, uint32) { return true, outputUnavailable },
			input: func() inputSendSnapshot {
				return inputSendSnapshot{
					Active:      false,
					TotalFailed: 1,
					LastKind:    sendKindKeyboard,
					LastCode:    0,
					LastFailure: now.Add(-3 * time.Minute),
				}
			},
			now: func() time.Time { return now },
		}).run()
		if r.Driver.Severity != healthWarn || !strings.Contains(r.Driver.Title, "offline") {
			t.Fatalf("expected offline driver warning, got %+v", r.Driver)
		}
		if r.Conflicts.Severity != healthWarn || !strings.Contains(r.Conflicts.Title, "Steam") {
			t.Fatalf("expected Steam conflict warning, got %+v", r.Conflicts)
		}
		if r.Input.Severity != healthInfo || !strings.Contains(r.Input.Detail, "3m ago") {
			t.Fatalf("expected recovered input info, got %+v", r.Input)
		}
	})

	t.Run("process scan error and non-UIPI send error", func(t *testing.T) {
		r := (healthProbe{
			driver:    func() driverStatus { return driverStatus{Installed: true} },
			conflicts: func() ([]conflictApp, error) { return nil, errors.New("snapshot denied") },
			output:    func() (bool, uint32) { return false, outputReady },
			input: func() inputSendSnapshot {
				return inputSendSnapshot{
					Active:      true,
					TotalFailed: 2,
					LastKind:    sendKindMouseButton,
					LastCode:    87,
					LastFailure: now,
				}
			},
			now: func() time.Time { return now },
		}).run()
		if r.Conflicts.Severity != healthInfo {
			t.Fatalf("expected info severity on scan error, got %+v", r.Conflicts)
		}
		if r.Input.Severity != healthWarn || !strings.Contains(r.Input.Detail, "error 87") {
			t.Fatalf("expected numeric error code in input detail, got %+v", r.Input)
		}
	})
}

func TestStartupHealthNeverLogsProcessLists(t *testing.T) {
	var lines []string
	probe := healthProbe{
		driver: func() driverStatus { return driverStatus{Installed: false} },
		conflicts: func() ([]conflictApp, error) {
			return matchConflictingProcesses([]string{
				"secret-browser.exe",
				"steam.exe",
				"ds4windows.exe",
				"my-bank-app.exe",
			}), nil
		},
		output: func() (bool, uint32) { return false, outputReady },
		input:  func() inputSendSnapshot { return inputSendSnapshot{} },
	}
	report := checkStartupHealthWith(probe, func(level slog.Level, msg string, args ...any) {
		lines = append(lines, fmt.Sprintf("%s %s %v", level, msg, args))
	})
	if !report.DriverMissing || report.ConflictCount != 2 {
		t.Fatalf("unexpected startup report: %+v", report)
	}
	if len(lines) != 2 {
		t.Fatalf("expected 2 summary logs, got %d: %v", len(lines), lines)
	}
	joined := strings.ToLower(strings.Join(lines, "\n"))
	for _, forbidden := range []string{"secret-browser", "my-bank-app", "steam.exe", "ds4windows.exe", "steam", "ds4windows"} {
		if strings.Contains(joined, forbidden) {
			t.Fatalf("startup log leaked process name %q:\n%s", forbidden, joined)
		}
	}
	if !strings.Contains(joined, "count 2") {
		t.Fatalf("expected safe conflict count in log, got:\n%s", joined)
	}
}

func TestHealthDialogRecheckAndCopy(t *testing.T) {
	now := time.Date(2026, 12, 13, 18, 0, 0, 0, time.UTC)
	fixed := false
	probe := healthProbe{
		driver: func() driverStatus {
			if fixed {
				return driverStatus{Installed: true, Version: "0.9.8.1"}
			}
			return driverStatus{Installed: false}
		},
		conflicts: func() ([]conflictApp, error) {
			if fixed {
				return nil, nil
			}
			return matchConflictingProcesses([]string{"steam.exe", "notepad.exe"}), nil
		},
		output: func() (bool, uint32) { return true, outputReady },
		input: func() inputSendSnapshot {
			if fixed {
				return inputSendSnapshot{}
			}
			return inputSendSnapshot{
				Active:      true,
				TotalFailed: 3,
				LastKind:    sendKindKeyboard,
				LastCode:    uint32(windows.ERROR_ACCESS_DENIED),
				LastFailure: now.Add(-15 * time.Second),
			}
		},
		now: func() time.Time { return now },
	}

	d := newHealthForm(t.Context(), probe)
	var copied string
	var copyErr error
	d.copyText = func(_ uintptr, text string) error {
		if copyErr != nil {
			return copyErr
		}
		copied = text
		return nil
	}

	hiddenDialog(t, d, d.layout.template(), healthProc)

	if got := windowText(d.style.control(healthDriverTitle)); !strings.Contains(got, "missing") {
		t.Fatalf("unexpected initial driver title: %q", got)
	}
	if got := windowText(d.style.control(healthConflictTitle)); !strings.Contains(got, "Steam") {
		t.Fatalf("unexpected initial conflict title: %q", got)
	}
	if got := windowText(d.style.control(healthInputTitle)); !strings.Contains(got, "blocked") {
		t.Fatalf("unexpected initial input title: %q", got)
	}

	// Copy summary updates hint and omits unrelated process names.
	sendMessage.Call(d.hwnd.Load(), wmCommand, healthCopyButton, 0)
	if !strings.Contains(copied, "PadRelay Setup Check") || !strings.Contains(copied, "Steam") {
		t.Fatalf("unexpected copied summary:\n%s", copied)
	}
	if strings.Contains(strings.ToLower(copied), "notepad") || strings.Contains(strings.ToLower(copied), ".exe") {
		t.Fatalf("copied summary leaked raw process names:\n%s", copied)
	}
	if got := windowText(d.style.control(setHint)); got != "Copied to clipboard." {
		t.Fatalf("unexpected copy hint: %q", got)
	}

	// Copy failure shows clean fallback hint.
	copyErr = errors.New("clipboard busy")
	sendMessage.Call(d.hwnd.Load(), wmCommand, healthCopyButton, 0)
	if got := windowText(d.style.control(setHint)); got != "Couldn't copy summary." {
		t.Fatalf("unexpected copy error hint: %q", got)
	}

	// Recheck refreshes dialog on demand without polling.
	fixed = true
	sendMessage.Call(d.hwnd.Load(), wmCommand, healthRecheckButton, 0)
	if got := windowText(d.style.control(healthDriverTitle)); !strings.Contains(got, "ready") {
		t.Fatalf("driver title did not refresh: %q", got)
	}
	if got := windowText(d.style.control(healthConflictTitle)); !strings.Contains(got, "No conflicting") {
		t.Fatalf("conflict title did not refresh: %q", got)
	}
	if got := windowText(d.style.control(healthInputTitle)); !strings.Contains(got, "working") {
		t.Fatalf("input title did not refresh: %q", got)
	}
	if got := windowText(d.style.control(setHint)); got != "Checked just now." {
		t.Fatalf("unexpected recheck hint: %q", got)
	}
}

func TestHealthDialogAtDisplayScales(t *testing.T) {
	now := time.Date(2026, 12, 13, 18, 0, 0, 0, time.UTC)
	cases := []struct {
		name  string
		probe healthProbe
	}{
		{
			name: "ready",
			probe: healthProbe{
				driver:    func() driverStatus { return driverStatus{Installed: true, Version: "0.9.8.1"} },
				conflicts: func() ([]conflictApp, error) { return nil, nil },
				output:    func() (bool, uint32) { return true, outputReady },
				input:     func() inputSendSnapshot { return inputSendSnapshot{} },
				now:       func() time.Time { return now },
			},
		},
		{
			name: "warnings",
			probe: healthProbe{
				driver: func() driverStatus { return driverStatus{Installed: false} },
				conflicts: func() ([]conflictApp, error) {
					return matchConflictingProcesses([]string{
						"steam.exe", "ds4windows.exe", "rewasd.exe", "controllercompanion.exe", "antimicrox.exe", "joytokey.exe",
					}), nil
				},
				output: func() (bool, uint32) { return true, outputUnavailable },
				input: func() inputSendSnapshot {
					return inputSendSnapshot{
						Active:      true,
						TotalFailed: 1234,
						LastKind:    sendKindMouseMove,
						LastCode:    uint32(windows.ERROR_ACCESS_DENIED),
						LastFailure: now.Add(-45 * time.Second),
					}
				},
				now: func() time.Time { return now },
			},
		},
		{
			name: "offline_and_recovered",
			probe: healthProbe{
				driver: func() driverStatus { return driverStatus{Installed: true, Version: "0.9.8.1"} },
				conflicts: func() ([]conflictApp, error) {
					return matchConflictingProcesses([]string{"controllercompanion.exe"}), nil
				},
				output: func() (bool, uint32) { return true, outputUnavailable },
				input: func() inputSendSnapshot {
					return inputSendSnapshot{
						Active:      false,
						TotalFailed: 27,
						LastKind:    sendKindKeyboard,
						LastCode:    0,
						LastFailure: now.Add(-12 * time.Minute),
					}
				},
				now: func() time.Time { return now },
			},
		},
	}

	b := newMapBitmap(0, 32, 32)
	defer b.close()

	for _, tc := range cases {
		t.Run(tc.name, func(t *testing.T) {
			d := newHealthForm(t.Context(), tc.probe)
			d.copyText = func(uintptr, string) error { return nil }
			hiddenDialog(t, d, d.layout.template(), healthProc)
			s := d.style
			// Exercise painting of badges and custom footer buttons.
			_ = dialogPixels(t, s)

			for _, dpi := range []int32{96, 120, 144, 168, 192, 288} {
				w, h := d.layout.fit(editorRect{right: 3840, bottom: 2160}, dpi, false)
				s.resize(0, 0, w, h)
				for _, c := range d.layout.controls {
					if c.id == windowClose {
						continue
					}
					hwnd := s.control(int(c.id))
					label := windowText(hwnd)
					r := s.fieldRect(hwnd).inset(s.px(6))
					font, _, _ := sendDialogMessage.Call(s.hwnd, uintptr(c.id), editorGetFont, 0, 0)
					if c.class == 0x80 {
						if textWidth(b.dc, s.medium, label) > r.right-r.left-s.px(8) {
							t.Errorf("clipped button at %d DPI: %q (box width %d)", dpi, label, r.right-r.left)
						}
						continue
					}
					if c.class != 0x82 {
						continue
					}
					if c.style&0x200 != 0 {
						if textWidth(b.dc, font, label) > r.right-r.left {
							t.Errorf("clipped heading/hint at %d DPI: %q (width %d > %d)", dpi, label, textWidth(b.dc, font, label), r.right-r.left)
						}
					} else if wrapped(b.dc, font, r, 0, label, true) > r.bottom-r.top {
						t.Errorf("clipped body at %d DPI: %q (height %d > %d)", dpi, label, wrapped(b.dc, font, r, 0, label, true), r.bottom-r.top)
					}
				}
				hintRect := s.fieldRect(s.control(setHint)).inset(s.px(6))
				for _, hint := range []string{"Local check only.", "Checked just now.", "Copied to clipboard.", "Couldn't copy summary."} {
					if textWidth(b.dc, s.small, hint) > hintRect.right-hintRect.left {
						t.Errorf("clipped footer hint at %d DPI: %q", dpi, hint)
					}
				}
				copyRect := s.fieldRect(s.control(healthCopyButton)).inset(s.px(6))
				recheckRect := s.fieldRect(s.control(healthRecheckButton)).inset(s.px(6))
				closeRect := s.fieldRect(s.control(cancelButton)).inset(s.px(6))
				if hintRect.right > copyRect.left || copyRect.right > recheckRect.left || recheckRect.right > closeRect.left {
					t.Errorf("overlapping footer controls at %d DPI: hint=%+v copy=%+v recheck=%+v close=%+v",
						dpi, hintRect, copyRect, recheckRect, closeRect)
				}
			}
		})
	}
}
