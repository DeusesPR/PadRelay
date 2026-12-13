package standalone

import "sync/atomic"

// Physical buttons and trigger pulls only. A resting finger, stick motion
// or trackpad position should never become part of a shortcut.
var shortcutButtons = func() uint64 {
	mask := liveLeftTrigger.bit | liveRightTrigger.bit
	for _, i := range sdlSource {
		mask |= uint64(1) << i
	}
	return mask
}()

var armedShortcut atomic.Pointer[shortcutQueue]

// Only the editor owns the capture. Every start gets a fresh queue so an
// in-flight SDL event can never write into the next recording.
type shortcutCapture struct {
	queue *shortcutQueue
}

type shortcutQueue struct {
	down        uint64 // SDL thread only
	masks       [32]uint64
	read, write atomic.Uint32
}

func (c *shortcutCapture) start() bool {
	c.queue = &shortcutQueue{}
	armedShortcut.Store(c.queue)
	if _, connected := liveInputs(); !connected || armedShortcut.Load() != c.queue {
		c.stop()
		return false
	}
	return true
}

func (c *shortcutCapture) stop() {
	if c.queue != nil {
		armedShortcut.CompareAndSwap(c.queue, nil)
		c.queue = nil
	}
}

// One SDL producer, one editor consumer. Admit only new presses after
// arming. A button already held must be released before it can join.
func (q *shortcutQueue) record(previous, state uint64) {
	if previous&state&liveConnected == 0 {
		armedShortcut.CompareAndSwap(q, nil)
		return
	}
	down := (q.down | (state &^ previous)) & state & shortcutButtons
	if down == q.down {
		return
	}
	w := q.write.Load()
	if w-q.read.Load() == uint32(len(q.masks)) {
		// A partial chord could be mistaken for a different shortcut.
		armedShortcut.CompareAndSwap(q, nil)
		return
	}
	q.down = down
	q.masks[w%uint32(len(q.masks))] = down
	q.write.Store(w + 1)
}

// Drain one bounded batch, including zero for the last release. On false
// discard any unfinished chord. The callback may stop or rearm the capture.
func (c *shortcutCapture) drain(accept func(uint64)) bool {
	q := c.queue
	if q == nil {
		return true
	}
	end := q.write.Load()
	for r := q.read.Load(); ; r++ {
		if armedShortcut.Load() != q || liveSnapshot.Load()&liveConnected == 0 {
			c.stop()
			return false
		}
		if r == end {
			return true
		}
		mask := q.masks[r%uint32(len(q.masks))]
		q.read.Store(r + 1)
		accept(mask)
		// A native callback can also pump a nested editor message.
		if c.queue != q || q.read.Load() != r+1 {
			return true
		}
	}
}
