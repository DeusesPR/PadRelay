package viiperdevice

import (
	"context"
	"sync/atomic"

	"github.com/Alia5/VIIPER/device/xbox360"
)

// Keep enough room for half a second of 250 Hz button transitions while
// the host stalls. The buffer is fixed per Xbox endpoint and adds no delay
// to a ready reader. Other device types have independent queues.
const xboxQueueSize = 128

// queueMu protects the snapshots. ready wakes a single waiting reader.
// Stick movement can replace an older position, but a release must never
// overwrite a pending press just because the writer is busy.
type xboxQueue struct {
	ready       chan struct{}
	reports     [xboxQueueSize]xbox360.InputState
	head, count int
	overflows   uint64
	final       atomic.Pointer[chan struct{}]
}

func (q *xboxQueue) push(s xbox360.InputState) {
	tail := (q.head + q.count) % len(q.reports)
	if q.count != 0 {
		last := &q.reports[(tail+len(q.reports)-1)%len(q.reports)]
		if last.Buttons == s.Buttons && last.Reserved == s.Reserved {
			if last.LT == s.LT && last.RT == s.RT {
				*last = s
				return
			}
			// Compact a continuous squeeze while the host is behind. Keep
			// both ends and every turn so a tap, peak or release survives.
			if q.count >= 2 {
				prev := &q.reports[(tail+len(q.reports)-2)%len(q.reports)]
				if prev.Buttons == s.Buttons && prev.Reserved == s.Reserved &&
					continues(prev.LT, last.LT, s.LT) && continues(prev.RT, last.RT, s.RT) {
					*last = s
					return
				}
			}
		}
	}
	if q.count == len(q.reports) {
		// If output stalls for an entire queue, prefer the latest absolute
		// state. This keeps the input thread responsive and retains releases.
		q.overflows++
		q.head = (q.head + 1) % len(q.reports)
	} else {
		q.count++
	}
	q.reports[tail] = s
	if q.count == 1 {
		q.signal()
	}
}

func continues(a, b, c uint8) bool {
	return a == b && b == c || a < b && b < c || a > b && b > c
}

// XboxOverflows counts reports displaced when the host stopped keeping up.
// Normal stick updates and continuous trigger motion are not overflows.
func (d *Device) XboxOverflows() uint64 {
	d.queueMu.Lock()
	defer d.queueMu.Unlock()
	if d.xbox == nil {
		return 0
	}
	return d.xbox.overflows
}

func (q *xboxQueue) pop() xbox360.InputState {
	s := q.reports[q.head]
	q.head = (q.head + 1) % len(q.reports)
	q.count--
	return s
}

// One outstanding signal grants one consumer the next snapshot. The USB
// server may cancel an idle read every endpoint interval. A canceled read
// must leave its button transition for the next request.
func (q *xboxQueue) signal() {
	select {
	case q.ready <- struct{}{}:
	default:
	}
}

func (d *Device) nextXbox(ctx context.Context) (xbox360.InputState, bool) {
	q := d.xbox
	select {
	case <-d.done:
		return xbox360.InputState{}, false
	case <-ctx.Done():
		return xbox360.InputState{}, false
	case <-q.ready:
	}
	d.queueMu.Lock()
	defer d.queueMu.Unlock()
	if d.IsClosed() || ctx.Err() != nil {
		q.signal()
		return xbox360.InputState{}, false
	}
	state := q.pop()
	if q.count > 0 {
		q.signal()
	}
	return state, true
}
