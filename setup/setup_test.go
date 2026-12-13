package setup

import (
	"context"
	"errors"
	"testing"
	"time"
)

type fakeSteam struct {
	running      bool
	cefReachable bool
	markerID     uint32
	markerErr    error
	createErr    error
	enableErr    error
	// markerAfterCreate is the app ID visible after CreateMarker succeeds.
	markerAfterCreate uint32

	created, enabled int
}

func (f *fakeSteam) MarkerAppID() (uint32, error)      { return f.markerID, f.markerErr }
func (f *fakeSteam) ClientRunning() bool               { return f.running }
func (f *fakeSteam) CEFReachable(context.Context) bool { return f.cefReachable }
func (f *fakeSteam) EnableCEF() (bool, error)          { f.enabled++; return true, f.enableErr }
func (f *fakeSteam) CreateMarker(context.Context) error {
	f.created++
	if f.createErr == nil {
		f.markerID = f.markerAfterCreate
	}
	return f.createErr
}

func newSetup(f *fakeSteam) *Setup {
	return &Setup{Steam: f, VisibleTimeout: 50 * time.Millisecond, PollInterval: time.Millisecond}
}

func TestMarkerFound(t *testing.T) {
	f := &fakeSteam{running: true, markerID: 42}
	res := newSetup(f).Step(t.Context())
	if res.Outcome != MarkerReady || res.AppID != 42 {
		t.Fatalf("got %+v", res)
	}
	if f.created != 0 || f.enabled != 0 {
		t.Fatal("must not touch Steam when the marker exists")
	}
}

func TestMarkerMissingCEFReachableCreatesMarker(t *testing.T) {
	f := &fakeSteam{running: true, cefReachable: true, markerAfterCreate: 77}
	res := newSetup(f).Step(t.Context())
	if res.Outcome != MarkerCreated || res.AppID != 77 || f.created != 1 {
		t.Fatalf("got %+v created=%d", res, f.created)
	}
}

func TestMarkerNotVisibleAfterCreateFails(t *testing.T) {
	f := &fakeSteam{running: true, cefReachable: true, markerAfterCreate: 0}
	res := newSetup(f).Step(t.Context())
	if res.Outcome != Failed || res.Err == nil {
		t.Fatalf("got %+v", res)
	}
}

func TestCreateErrorFails(t *testing.T) {
	f := &fakeSteam{running: true, cefReachable: true, createErr: errors.New("boom")}
	res := newSetup(f).Step(t.Context())
	if res.Outcome != Failed || !errors.Is(res.Err, f.createErr) {
		t.Fatalf("got %+v", res)
	}
}

func TestCEFUnreachableEnablesAndAsksForSteamRestart(t *testing.T) {
	f := &fakeSteam{running: true}
	res := newSetup(f).Step(t.Context())
	if res.Outcome != NeedsSteamRestart || f.enabled != 1 || f.created != 0 {
		t.Fatalf("got %+v enabled=%d created=%d", res, f.enabled, f.created)
	}
	// Even when the file cannot be written the user is told to restart Steam,
	// because PadRelay restarts Steam with -cef-enable-debugging.
	f = &fakeSteam{running: true, enableErr: errors.New("access denied")}
	if res := newSetup(f).Step(t.Context()); res.Outcome != NeedsSteamRestart {
		t.Fatalf("got %+v", res)
	}
}

func TestSteamNotRunningWaits(t *testing.T) {
	f := &fakeSteam{}
	if res := newSetup(f).Step(t.Context()); res.Outcome != WaitingForSteam || f.enabled != 0 {
		t.Fatalf("got %+v", res)
	}
	f = &fakeSteam{markerErr: errors.New("no user")}
	if res := newSetup(f).Step(t.Context()); res.Outcome != WaitingForSteam {
		t.Fatalf("got %+v", res)
	}
}

func TestNoSecondMarkerAfterSelfRestart(t *testing.T) {
	f := &fakeSteam{running: true, cefReachable: true, markerAfterCreate: 5}
	s := newSetup(f)
	s.AlreadyRestarted = true
	res := s.Step(t.Context())
	if res.Outcome != Failed || f.created != 0 {
		t.Fatalf("got %+v created=%d", res, f.created)
	}
}

// After Steam comes back with CEF debugging, Watch creates the marker.
func TestWatchFinishesAfterSteamRestart(t *testing.T) {
	f := &fakeSteam{running: true, markerAfterCreate: 9}
	s := newSetup(f)
	var seen []Outcome
	ctx, cancel := context.WithTimeout(t.Context(), 2*time.Second)
	defer cancel()
	res := s.Watch(ctx, time.Millisecond, func(r Result) {
		seen = append(seen, r.Outcome)
		if r.Outcome == NeedsSteamRestart {
			// Finish the simulated restart between polls, on the watcher thread.
			f.cefReachable = true
		}
	})
	if res.Outcome != MarkerCreated || res.AppID != 9 {
		t.Fatalf("got %+v", res)
	}
	if len(seen) != 2 || seen[0] != NeedsSteamRestart || seen[1] != MarkerCreated {
		t.Fatalf("callbacks: %v", seen)
	}
	if f.created != 1 {
		t.Fatalf("created %d markers", f.created)
	}
}

type fakeControl struct {
	running  bool
	log      []string
	exitErr  error
	loggedIn bool
	cefReady bool
}

func (f *fakeControl) ClientRunning() bool { return f.running }
func (f *fakeControl) Exit() error {
	f.log = append(f.log, "exit")
	f.running = false
	return f.exitErr
}
func (f *fakeControl) Start() error {
	f.log = append(f.log, "start")
	f.running = true
	f.loggedIn = true
	return nil
}
func (f *fakeControl) LoggedIn() bool { return f.loggedIn }
func (f *fakeControl) AllowCEFLaunch() error {
	f.log = append(f.log, "consent")
	return nil
}

func (f *fakeControl) CEFReady(context.Context) bool { return f.cefReady }

func fastTimings() RestartTimings {
	return RestartTimings{Poll: time.Millisecond, Attempts: 3, SleepFunc: func(context.Context, time.Duration) bool { return true }}
}

func TestRestartSteam(t *testing.T) {
	f := &fakeControl{running: true}
	if err := RestartSteam(t.Context(), f, fastTimings()); err != nil {
		t.Fatal(err)
	}
	want := []string{"consent", "exit", "start"}
	if len(f.log) != 3 || f.log[0] != want[0] || f.log[1] != want[1] || f.log[2] != want[2] {
		t.Fatalf("log: %v", f.log)
	}
	f = &fakeControl{running: true, exitErr: errors.New("nope")}
	if err := RestartSteam(t.Context(), f, fastTimings()); err == nil {
		t.Fatal("expected error")
	}
}

func TestRestartSteamSkippedWhenCEFReady(t *testing.T) {
	f := &fakeControl{running: true, cefReady: true}
	if err := RestartSteam(t.Context(), f, fastTimings()); err != nil {
		t.Fatal(err)
	}
	if len(f.log) != 0 {
		t.Fatalf("Steam was restarted: %v", f.log)
	}
}

func TestWatchStopsAfterFailure(t *testing.T) {
	f := &fakeSteam{running: true, cefReachable: true, createErr: errors.New("boom")}
	res := newSetup(f).Watch(t.Context(), time.Millisecond, nil)
	if res.Outcome != Failed || f.created != maxCreateAttempts {
		t.Fatalf("got %+v created=%d", res, f.created)
	}
}

// A create call that errors after the shortcut was made must not lead to a second marker.
func TestCreateErrorButMarkerAppearedIsSuccess(t *testing.T) {
	f := &fakeSteam{running: true, cefReachable: true, createErr: errors.New("timeout")}
	g := &lateMarker{fakeSteam: f}
	res := newSetup(f).withSteam(g).Step(t.Context())
	if res.Outcome != MarkerCreated || res.AppID != 8 {
		t.Fatalf("got %+v", res)
	}
}

type lateMarker struct{ *fakeSteam }

func (l *lateMarker) CreateMarker(ctx context.Context) error {
	l.created++
	l.markerID = 8 // shortcut was written although the call reported an error
	return l.createErr
}

func (s *Setup) withSteam(st Steam) *Setup { s.Steam = st; return s }
