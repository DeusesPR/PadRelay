package tray

import (
	"context"
	"errors"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/settings"
)

func TestExternalTrayClosureHonorsEditorLifecycle(t *testing.T) {
	ctx, cancel := context.WithCancel(t.Context())
	defer cancel()
	quits, editors := 0, 0
	tr := tray{Options: Options{Context: &cmd.Context{QuitFn: func() { quits++ }}}}
	tr.onExit(ctx)
	tr.TrayClosed = func() { editors++ }
	tr.onExit(ctx)
	cancel()
	tr.onExit(ctx)
	if quits != 1 || editors != 1 {
		t.Fatalf("unexpected exit handling: quits=%d, editor handoffs=%d", quits, editors)
	}
}

func TestModeChangeCommitsOnlyWhenReady(t *testing.T) {
	for _, tc := range []struct {
		name              string
		standalone, allow bool
		checks, restarts  int
	}{
		{"decline", true, false, 1, 0}, {"accept", true, true, 1, 1}, {"return to Standalone", false, false, 0, 1},
	} {
		t.Run(tc.name, func(t *testing.T) {
			path := filepath.Join(t.TempDir(), "padrelay.json")
			s := settings.Default()
			s.Standalone = tc.standalone
			s.Overlay = true
			if err := s.Save(path); err != nil {
				t.Fatal(err)
			}
			before, _ := os.ReadFile(path)
			calls, restarts := 0, 0
			tr := tray{Options: Options{Settings: s, SettingsPath: path, Context: &cmd.Context{RestartFn: func() { restarts++ }}, PrepareSteamInput: func(context.Context) (bool, error) {
				calls++
				data, err := os.ReadFile(path)
				if err != nil || string(data) != string(before) || restarts != 0 {
					t.Fatal("session changed before decision")
				}
				return tc.allow, nil
			}}}
			tr.handleStandalone(t.Context())
			actual, exists, err := settings.Load(path)
			want := s
			if tc.restarts == 1 {
				want.Standalone = !s.Standalone
			}
			if calls != tc.checks || restarts != tc.restarts || err != nil || !exists || actual != want || tr.Settings != want {
				t.Fatalf("got %+v, checks=%d, restarts=%d, err=%v", actual, calls, restarts, err)
			}
		})
	}
}

func TestSteamActivationBeforeLoginCanReopenStandalone(t *testing.T) {
	for _, accept := range []bool{false, true} {
		want := settings.Default()
		want.Standalone = false
		want.AutoUpdate = false
		want.Overlay = true
		want.LastUpdateCheck = 1234
		path := filepath.Join(t.TempDir(), "padrelay.json")
		if err := want.Save(path); err != nil {
			t.Fatal(err)
		}
		opened := false
		tr := tray{Options: Options{
			Settings: want, SettingsPath: path,
			OpenStandalone: func() {
				got, _, err := settings.Load(path)
				if err != nil || !got.Standalone {
					t.Fatal("editor activated before save")
				}
				opened = true
			},
		}, confirmBox: func(text string, flags uintptr) bool {
			if !strings.Contains(text, "Standalone") || flags&mbDefButton2 == 0 {
				t.Fatal("missing recovery choice")
			}
			return accept
		}}
		tr.handleActivation(t.Context())
		want.Standalone = accept
		if got, _, err := settings.Load(path); err != nil || got != want || opened != accept {
			t.Fatalf("accept=%v, got=%+v, opened=%v, err=%v", accept, got, opened, err)
		}
	}
}

func TestQuitAndSwitchAskTheEditorFirst(t *testing.T) {
	for _, allow := range []bool{false, true} {
		quits, restarts, prepares := 0, 0, 0
		var asked []bool
		s := settings.Default()
		s.Standalone = true
		path := filepath.Join(t.TempDir(), "padrelay.json")
		tr := tray{Options: Options{Settings: s, SettingsPath: path,
			Context:       &cmd.Context{QuitFn: func() { quits++ }, RestartFn: func() { restarts++ }},
			ReleaseEditor: func(switching bool) bool { asked = append(asked, switching); return allow },
			PrepareSteamInput: func(context.Context) (bool, error) {
				prepares++
				return true, nil
			}}}
		tr.handleQuit()
		tr.handleStandalone(t.Context())
		want := 0
		if allow {
			want = 1
		}
		if len(asked) != 2 || asked[0] || !asked[1] || quits != want || restarts != want || prepares != want {
			t.Fatalf("allow=%v asked=%v quits=%d restarts=%d prepares=%d", allow, asked, quits, restarts, prepares)
		}
	}
}

func TestRestartSteamRequiresConfirmationDefaultNo(t *testing.T) {
	t.Run("declined", func(t *testing.T) {
		var prompts []string
		var flagsSeen []uintptr
		var statuses, balloons []string
		restarts := 0
		tr := &tray{Options: Options{
			RestartSteam: func(context.Context) error { restarts++; return nil },
		}}
		tr.confirmBox = func(text string, flags uintptr) bool {
			prompts = append(prompts, text)
			flagsSeen = append(flagsSeen, flags)
			return false
		}
		tr.setStatus = func(s string) { statuses = append(statuses, s) }
		tr.balloon = func(_, text string) { balloons = append(balloons, text) }

		tr.handleRestartSteam(t.Context())
		if len(prompts) != 1 || restarts != 0 || len(statuses) != 0 || len(balloons) != 0 {
			t.Fatalf("prompts=%d restarts=%d statuses=%v balloons=%v", len(prompts), restarts, statuses, balloons)
		}
		wantFlags := uintptr(mbYesNo | mbDefButton2 | mbIconWarning)
		if flagsSeen[0]&wantFlags != wantFlags {
			t.Fatalf("flags=%#x, want Yes/No default No warning (%#x)", flagsSeen[0], wantFlags)
		}
		lower := strings.ToLower(prompts[0])
		for _, want := range []string{"local debugging", "whenever it starts steam", "save your game"} {
			if !strings.Contains(lower, want) {
				t.Fatalf("prompt %q missing %q", prompts[0], want)
			}
		}
	})

	t.Run("accepted", func(t *testing.T) {
		var statuses, balloons []string
		restarts := 0
		tr := &tray{Options: Options{
			RestartSteam: func(context.Context) error { restarts++; return nil },
		}}
		tr.confirmBox = func(string, uintptr) bool { return true }
		tr.setStatus = func(s string) { statuses = append(statuses, s) }
		tr.balloon = func(_, text string) { balloons = append(balloons, text) }

		tr.handleRestartSteam(t.Context())
		if restarts != 1 || !slices.Equal(statuses, []string{"Setup: restarting Steam", "Setup: finishing"}) || len(balloons) != 0 {
			t.Fatalf("restarts=%d statuses=%v balloons=%v", restarts, statuses, balloons)
		}
	})

	t.Run("restart error", func(t *testing.T) {
		var statuses, balloons []string
		tr := &tray{Options: Options{
			RestartSteam: func(context.Context) error { return errors.New("boom") },
		}}
		tr.confirmBox = func(string, uintptr) bool { return true }
		tr.setStatus = func(s string) { statuses = append(statuses, s) }
		tr.balloon = func(_, text string) { balloons = append(balloons, text) }

		tr.handleRestartSteam(t.Context())
		if !slices.Equal(statuses, []string{"Setup: restarting Steam", "Setup: Steam restart failed"}) ||
			!slices.Equal(balloons, []string{"Steam did not restart: boom"}) {
			t.Fatalf("statuses=%v balloons=%v", statuses, balloons)
		}
	})

	t.Run("canceled while confirming", func(t *testing.T) {
		ctx, cancel := context.WithCancel(t.Context())
		restarts := 0
		tr := &tray{Options: Options{
			RestartSteam: func(context.Context) error { restarts++; return nil },
		}}
		tr.confirmBox = func(string, uintptr) bool {
			cancel()
			return true
		}

		tr.handleRestartSteam(ctx)
		if restarts != 0 {
			t.Fatalf("restarted after cancellation: %d", restarts)
		}
	})

	t.Run("concurrent clicks ignored", func(t *testing.T) {
		inPrompt, release := make(chan struct{}), make(chan struct{})
		prompts, restarts := 0, 0
		tr := &tray{Options: Options{
			RestartSteam: func(context.Context) error { restarts++; return nil },
		}}
		tr.confirmBox = func(string, uintptr) bool {
			prompts++
			close(inPrompt)
			<-release
			return false
		}

		done := make(chan struct{})
		go func() {
			defer close(done)
			tr.handleRestartSteam(t.Context())
		}()
		<-inPrompt
		tr.handleRestartSteam(t.Context())
		close(release)
		<-done
		if prompts != 1 || restarts != 0 {
			t.Fatalf("prompts=%d restarts=%d", prompts, restarts)
		}
	})
}
