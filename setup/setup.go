// Package setup performs PadRelay's automatic first run: it makes sure a
// "PadRelay Marker" shortcut exists in Steam, without any UI and without
// touching shortcuts that belong to other programs.
package setup

import (
	"context"
	"errors"
	"fmt"
	"log/slog"
	"time"
)

// Outcome is the result of one setup step.
type Outcome int

const (
	// MarkerReady means the marker shortcut exists; setup is complete.
	MarkerReady Outcome = iota
	// MarkerCreated means the shortcut is now visible. A session that
	// already initialized the overlay must restart to apply its identity.
	MarkerCreated
	// NeedsSteamRestart means Steam's CEF remote debugging is not reachable
	// and Steam has to be restarted before the marker can be created.
	NeedsSteamRestart
	// WaitingForSteam means Steam (or its login) is not available yet.
	WaitingForSteam
	// Failed means setup hit an error; the error is in Result.Err.
	Failed
)

func (o Outcome) String() string {
	switch o {
	case MarkerReady:
		return "marker ready"
	case MarkerCreated:
		return "marker created"
	case NeedsSteamRestart:
		return "needs Steam restart"
	case WaitingForSteam:
		return "waiting for Steam"
	case Failed:
		return "failed"
	}
	return "unknown"
}

// Result is what Step returns.
type Result struct {
	Outcome Outcome
	AppID   uint32
	Err     error
}

// Steam is everything setup needs from the Steam client. Tests use fakes.
type Steam interface {
	// MarkerAppID returns PadRelay's marker app ID, or 0 if there is none.
	MarkerAppID() (uint32, error)
	ClientRunning() bool
	CEFReachable(ctx context.Context) bool
	// EnableCEF writes Steam's .cef-enable-remote-debugging file.
	EnableCEF() (created bool, err error)
	// CreateMarker creates the PadRelay Marker shortcut through CEF.
	CreateMarker(ctx context.Context) error
}

// Setup runs the setup steps.
type Setup struct {
	Steam Steam
	// AlreadyRestarted is true when this process was started by PadRelay right
	// after creating the marker; it prevents creating a second marker.
	AlreadyRestarted bool
	// VisibleTimeout is how long to wait for the new marker to show up in
	// shortcuts.vdf after creating it.
	VisibleTimeout time.Duration
	PollInterval   time.Duration

	last     Outcome
	hasLast  bool
	failures int
}

// maxCreateAttempts is how often Watch tries to create the marker before it gives up.
const maxCreateAttempts = 3

// note logs msg at info level the first time an outcome is reached and at
// debug level while polling keeps reaching it, so the log stays quiet.
func (s *Setup) note(o Outcome, msg string, args ...any) {
	level := slog.LevelInfo
	if s.hasLast && s.last == o {
		level = slog.LevelDebug
	}
	slog.Log(context.Background(), level, msg, args...)
}

func (s *Setup) done(r Result) Result {
	s.last, s.hasLast = r.Outcome, true
	return r
}

// Step performs one pass of the setup state machine.
func (s *Setup) Step(ctx context.Context) Result {
	id, err := s.Steam.MarkerAppID()
	if err != nil {
		if !s.Steam.ClientRunning() {
			s.note(WaitingForSteam, "Setup: Steam is not running yet, waiting", "reason", err)
			return s.done(Result{Outcome: WaitingForSteam})
		}
		if !(s.hasLast && s.last == WaitingForSteam) {
			slog.Error("Setup: could not look up the PadRelay marker shortcut", "error", err)
		}
		return s.done(Result{Outcome: WaitingForSteam, Err: err})
	}
	if id != 0 {
		slog.Info("Setup: PadRelay marker shortcut found", "appID", id)
		return s.done(Result{Outcome: MarkerReady, AppID: id})
	}
	s.note(WaitingForSteam, "Setup: PadRelay marker shortcut not found")

	if !s.Steam.ClientRunning() {
		s.note(WaitingForSteam, "Setup: Steam is not running, waiting for it to start")
		return s.done(Result{Outcome: WaitingForSteam})
	}

	if !s.Steam.CEFReachable(ctx) {
		s.note(NeedsSteamRestart, "Setup: Steam's CEF remote debugging is not reachable, enabling it")
		created, err := s.Steam.EnableCEF()
		if err != nil {
			s.note(NeedsSteamRestart, "Setup: could not write Steam's .cef-enable-remote-debugging file; "+
				"PadRelay will request CEF debugging when it restarts Steam", "error", err)
			if !(s.hasLast && s.last == NeedsSteamRestart) {
				slog.Error("Setup: writing Steam's .cef-enable-remote-debugging file failed", "error", err)
			}
		} else if created {
			slog.Info("Setup: wrote Steam's .cef-enable-remote-debugging file")
		} else {
			s.note(NeedsSteamRestart, "Setup: Steam's .cef-enable-remote-debugging file is already present")
		}
		s.note(NeedsSteamRestart, "Setup: Steam must be restarted to finish PadRelay setup")
		return s.done(Result{Outcome: NeedsSteamRestart})
	}

	if s.AlreadyRestarted {
		err := errors.New("marker still missing after PadRelay restarted itself; not creating another one")
		slog.Error("Setup failed", "error", err)
		return s.done(Result{Outcome: Failed, Err: err})
	}

	slog.Info("Setup: creating the PadRelay Marker shortcut through Steam")
	createErr := s.Steam.CreateMarker(ctx)
	if createErr != nil {
		slog.Error("Setup: could not create the PadRelay Marker shortcut", "error", createErr)
	}
	// Even after an error the shortcut may exist; never create a second one.
	id, err = s.waitForMarker(ctx)
	if err != nil {
		s.failures++
		if createErr == nil {
			createErr = err
		}
		slog.Error("Setup: the PadRelay marker did not appear in Steam's shortcuts", "error", err, "attempt", s.failures)
		return s.done(Result{Outcome: Failed, Err: fmt.Errorf("create marker: %w", createErr)})
	}
	slog.Info("Setup: PadRelay marker shortcut created", "appID", id)
	return s.done(Result{Outcome: MarkerCreated, AppID: id})
}

func (s *Setup) waitForMarker(ctx context.Context) (uint32, error) {
	timeout := s.VisibleTimeout
	if timeout <= 0 {
		timeout = 20 * time.Second
	}
	interval := s.PollInterval
	if interval <= 0 {
		interval = 500 * time.Millisecond
	}
	deadline := time.NewTimer(timeout)
	defer deadline.Stop()
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for {
		if id, err := s.Steam.MarkerAppID(); err == nil && id != 0 {
			return id, nil
		}
		select {
		case <-ctx.Done():
			return 0, ctx.Err()
		case <-deadline.C:
			return 0, errors.New("timed out waiting for shortcuts.vdf to list the marker")
		case <-ticker.C:
		}
	}
}

// Watch runs Step every interval until the setup is complete, has failed or ctx
// ends. A failure is final so that a marker is never created twice.
// onResult is called after every step whose outcome differs from the previous
// one (and always for terminal outcomes). It returns the final result.
func (s *Setup) Watch(ctx context.Context, interval time.Duration, onResult func(Result)) Result {
	var last *Outcome
	for {
		res := s.Step(ctx)
		terminal := res.Outcome == MarkerReady || res.Outcome == MarkerCreated ||
			(res.Outcome == Failed && s.failures >= maxCreateAttempts)
		if last == nil || *last != res.Outcome || terminal {
			o := res.Outcome
			last = &o
			if onResult != nil {
				onResult(res)
			}
		}
		if terminal || ctx.Err() != nil {
			return res
		}
		select {
		case <-ctx.Done():
			return res
		case <-time.After(interval):
		}
	}
}
