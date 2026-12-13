package padrelay

import (
	"os"
	"strings"
	"sync/atomic"
	"time"
)

const (
	overlayUnknown int32 = iota
	overlayOpen
	overlayClosed
)

// overlayGraceDuration keeps rendering at full rate for a short while after
// the overlay reports closed, so its closing animation is not cut off.
const overlayGraceDuration = 2 * time.Second

// overlayGate tracks whether the Steam overlay is open. Until a source reports
// a state it stays unknown and the window renders at the full frame rate.
type overlayGate struct {
	state     atomic.Int32
	closedAt  atomic.Int64 // unix nanoseconds of the last open -> closed change
	onChange  func()       // wakes the event loop; may be nil
	graceTime time.Duration

	// assumeClosed treats an unknown state as closed (experimental, only set
	// when the idle rate was given explicitly).
	assumeClosed bool
	boostUntil   atomic.Int64 // unix nanoseconds; full rate until then
}

// inputBoostDuration is how long full-rate presents last after a button event.
const inputBoostDuration = 3 * time.Second

// idleFPSExplicit reports whether the idle rate was set on the command line or
// through the environment.
func idleFPSExplicit() bool {
	if os.Getenv("PADRELAY_IDLE_FPS") != "" {
		return true
	}
	for _, a := range os.Args[1:] {
		if strings.HasPrefix(a, "--window.idle-fps") || strings.HasPrefix(a, "-window.idle-fps") {
			return true
		}
	}
	return false
}

// NoteInput re-arms the full-rate window after a controller button event.
func (g *overlayGate) NoteInput(now time.Time) {
	g.boostUntil.Store(now.Add(inputBoostDuration).UnixNano())
}

func newOverlayGate(onChange func()) *overlayGate {
	return &overlayGate{onChange: onChange, graceTime: overlayGraceDuration}
}

// SetOpen records a state change reported by a state source. It is safe to
// call from any goroutine.
func (g *overlayGate) SetOpen(open bool) {
	next := overlayClosed
	if open {
		next = overlayOpen
	} else {
		g.closedAt.Store(time.Now().UnixNano())
	}
	if g.state.Swap(next) != next && g.onChange != nil {
		g.onChange()
	}
}

// Idle reports whether rendering may drop to the idle rate: the state is known
// to be closed and the grace period has elapsed.
func (g *overlayGate) Idle(now time.Time) bool {
	if now.UnixNano() < g.boostUntil.Load() {
		return false
	}
	switch g.state.Load() {
	case overlayClosed:
	case overlayUnknown:
		return g.assumeClosed
	default:
		return false
	}
	return g.state.Load() == overlayUnknown || now.Sub(time.Unix(0, g.closedAt.Load())) >= g.graceTime
}

// idleWait returns the wait for one idle iteration. block is true when no
// presents are wanted at all.
func idleWait(idleFPS uint32) (d time.Duration, block bool) {
	if idleFPS == 0 {
		return 0, true
	}
	return time.Second / time.Duration(idleFPS), false
}
