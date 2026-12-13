package standalone

import (
	"math/bits"
	"time"
)

func (s actionSet) mask() uint64 {
	mask := uint64(1) << sourceIndex[s.Hold]
	if s.Second != "" {
		mask |= uint64(1) << sourceIndex[s.Second]
	}
	return mask
}

type setSwitch struct {
	mask           uint64
	delay          time.Duration
	latch          bool
	due, activated time.Time
	armed          bool
}

func (e *engine) handleModifier(i int, bit uint64, down bool, now time.Time) {
	// Handle an expiration even when release and the timer arrive together.
	e.updateSwitches(now)
	e.held = setLiveBit(e.held, bit, down)
	if down {
		e.consumed &^= bit
		if e.shortPulses&bit != 0 {
			e.drive(i, false, now)
			e.shortPulses &^= bit
		}
	}
	for j := range e.switches {
		s := &e.switches[j]
		if s.mask&bit == 0 {
			continue
		}
		if !down {
			s.armed = false
			s.due, s.activated = time.Time{}, time.Time{}
		} else if e.held&s.mask == s.mask {
			s.armed = true
			s.due = now.Add(s.delay)
		}
	}
	e.updateSwitches(now)
	if !down && e.consumed&bit == 0 {
		// A short press that didn't activate a set remains a normal button.
		e.drive(i, true, now)
		e.shortPulses |= bit
		e.pulseEnd[i] = now.Add(45 * time.Millisecond)
	}
}

func (e *engine) updateSwitches(now time.Time) time.Time {
	if len(e.switches) == 0 {
		return time.Time{}
	}
	var next, latest time.Time
	held := 0
	for j := range e.switches {
		s := &e.switches[j]
		if !s.armed {
			continue
		}
		if !s.due.IsZero() {
			if now.Before(s.due) {
				next = earlier(next, s.due)
				continue
			}
			// An overlapping two-button chord wins over a pending single hold.
			if bits.OnesCount64(s.mask) == 1 {
				superseded := false
				for k := range e.switches {
					other := &e.switches[k]
					if other.armed && other.mask != s.mask && other.mask&s.mask != 0 {
						superseded = true
						break
					}
				}
				if superseded {
					s.armed = false
					continue
				}
			}
			s.activated, s.due = s.due, time.Time{}
			e.consumed |= s.mask
			if s.latch {
				if e.latch == j+1 {
					e.latch = 0
				} else {
					e.latch = j + 1
				}
			}
		}
		if !s.latch && (held == 0 || s.activated.After(latest) ||
			s.activated.Equal(latest) && bits.OnesCount64(s.mask) >= bits.OnesCount64(e.switches[held-1].mask)) {
			held = j + 1
			latest = s.activated
		}
	}
	if held == 0 {
		held = e.latch
	}
	if held != e.activeSet {
		e.switchTo(held, now)
	}
	for b := e.shortPulses; b != 0; b &= b - 1 {
		i := bits.TrailingZeros64(b)
		if now.Before(e.pulseEnd[i]) {
			next = earlier(next, e.pulseEnd[i])
			continue
		}
		e.drive(i, false, now)
		e.shortPulses &^= uint64(1) << i
	}
	return next
}
