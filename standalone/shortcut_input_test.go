package standalone

import (
	"slices"
	"testing"

	"padrelay.local/padrelay/sdl"
)

func testShortcutCapture(t testing.TB) *shortcutCapture {
	t.Helper()
	previous, pos, sticks := liveSnapshot.Load(), livePosition.Load(), liveSticks.Load()
	c := &shortcutCapture{}
	t.Cleanup(func() {
		c.stop()
		liveSnapshot.Store(previous)
		livePosition.Store(pos)
		liveSticks.Store(sticks)
	})
	publishLive(liveConnected)
	return c
}

func checkShortcutMasks(t *testing.T, c *shortcutCapture, want ...uint64) {
	t.Helper()
	var got []uint64
	if !c.drain(func(mask uint64) { got = append(got, mask) }) || !slices.Equal(got, want) {
		t.Fatalf("got shortcut masks %x, want %x", got, want)
	}
}

func TestShortcutCaptureBetweenRefreshes(t *testing.T) {
	c := testShortcutCapture(t)
	a, b := uint64(1)<<sourceIndex["a"], uint64(1)<<sourceIndex["b"]
	state := liveState{buttons: a}
	state.publish()
	if !c.start() {
		t.Fatal("could not arm while connected")
	}
	// More changes than the ring can hold, none of them intentional presses.
	for i := range 100 {
		state.capsense ^= 1 << sourceIndex["lg-touch"]
		state.setPad(0, i%2 == 0, 0.3, 0.8)
		state.setAxis(sdl.GamepadAxisLeftX, int16(i%2*25000))
		state.publish()
	}
	state.buttons |= b // A was already down when recording started.
	state.publish()
	state.setAxis(sdl.GamepadAxisRightTrigger, 18000)
	state.publish()
	state.setAxis(sdl.GamepadAxisRightTrigger, 22000)
	state.publish()
	state.buttons = a
	state.publish()
	state.setAxis(sdl.GamepadAxisRightTrigger, 0)
	state.publish()
	for _, buttons := range []uint64{0, a, 0, b, 0} {
		state.buttons = buttons
		state.publish()
	}
	rt := liveRightTrigger.bit
	checkShortcutMasks(t, c, b, b|rt, rt, 0, a, 0, b, 0)
	checkShortcutMasks(t, c)
}

func TestShortcutCaptureDiscardsInterruptedChord(t *testing.T) {
	for _, reason := range []string{"reconnect", "overflow"} {
		t.Run(reason, func(t *testing.T) {
			c := testShortcutCapture(t)
			publishLive(0)
			if c.start() {
				t.Fatal("armed without a controller")
			}
			publishLive(liveConnected)
			c.start()
			a, b := uint64(1)<<sourceIndex["a"], uint64(1)<<sourceIndex["b"]
			publishLive(liveConnected | a)
			checkShortcutMasks(t, c, a)
			if reason == "reconnect" {
				publishLive(0)
				publishLive(liveConnected | b)
			} else {
				for range len(c.queue.masks)/2 + 1 {
					publishLive(liveConnected | a | b)
					publishLive(liveConnected | a)
				}
			}
			if c.drain(func(uint64) { t.Fatal("delivered an incomplete chord") }) {
				t.Fatal("interrupted capture was accepted")
			}
			if !c.start() {
				t.Fatal("could not retry")
			}
			publishLive(liveConnected) // releasing leftovers is not a shortcut
			publishLive(liveConnected | b)
			publishLive(liveConnected)
			checkShortcutMasks(t, c, b, 0)
		})
	}
}

func TestShortcutCaptureCanRearmInsideDrain(t *testing.T) {
	c := testShortcutCapture(t)
	c.start()
	old := c.queue
	a, b := uint64(1)<<sourceIndex["a"], uint64(1)<<sourceIndex["b"]
	publishLive(liveConnected | a)
	publishLive(liveConnected)
	var first []uint64
	if !c.drain(func(mask uint64) {
		first = append(first, mask)
		c.start()
	}) || !slices.Equal(first, []uint64{a}) {
		t.Fatalf("rearming delivered stale masks %x", first)
	}
	// A producer can have loaded the old pointer just before the rearm.
	old.record(liveConnected, 0)
	publishLive(liveConnected | b)
	publishLive(liveConnected)
	checkShortcutMasks(t, c, b, 0)
	c.stop()
	c.stop()
	if armedShortcut.Load() != nil {
		t.Fatal("recording stayed armed")
	}
}

func TestShortcutCaptureWrapsWithoutAllocating(t *testing.T) {
	c := testShortcutCapture(t)
	c.start()
	a := uint64(1) << sourceIndex["a"]
	count := 0
	accept := func(mask uint64) {
		if count%2 == 0 && mask != a || count%2 == 1 && mask != 0 {
			t.Fatalf("transition %d: %x", count, mask)
		}
		count++
	}
	allocs := testing.AllocsPerRun(1000, func() {
		publishLive(liveConnected | a)
		publishLive(liveConnected)
		if !c.drain(accept) {
			t.Fatal("capture interrupted")
		}
	})
	if allocs != 0 || count != 2002 { // AllocsPerRun includes one warm-up.
		t.Fatalf("%v allocations per tap, %d transitions", allocs, count)
	}
}

func TestShortcutCaptureNestedRefresh(t *testing.T) {
	c := testShortcutCapture(t)
	c.start()
	a := uint64(1) << sourceIndex["a"]
	publishLive(liveConnected | a)
	publishLive(liveConnected)
	var got []uint64
	collect := func(mask uint64) { got = append(got, mask) }
	c.drain(func(mask uint64) {
		collect(mask)
		c.drain(collect)
	})
	if !slices.Equal(got, []uint64{a, 0}) {
		t.Fatalf("nested delivery replayed a transition: %x", got)
	}
}

func TestShortcutCaptureConcurrentReports(t *testing.T) {
	c := testShortcutCapture(t)
	c.start()
	a := uint64(1) << sourceIndex["a"]
	const taps = 1000
	wake := make(chan struct{})
	go func() {
		defer close(wake)
		for range taps {
			publishLive(liveConnected | a)
			// Bound the test backlog while allowing the release and next
			// press to arrive during the editor's drain.
			wake <- struct{}{}
			publishLive(liveConnected)
		}
	}()
	var got []uint64
	collect := func(mask uint64) { got = append(got, mask) }
	for range wake {
		if !c.drain(collect) {
			t.Error("unexpected interruption")
		}
	}
	c.drain(collect)
	if len(got) != 2*taps {
		t.Fatalf("got %d transitions, want %d", len(got), 2*taps)
	}
	for i := 0; i < len(got); i += 2 {
		if got[i] != a || got[i+1] != 0 {
			t.Fatalf("unexpected transition at %d: %x", i, got[i:i+2])
		}
	}
}

// One changed snapshot per operation, without a window or SDL device.
// While armed, consume every eight taps as one editor notification.
func BenchmarkShortcutCapture(b *testing.B) {
	for _, tc := range []struct {
		name, id string
		armed    bool
	}{
		{"Off", "a", false},
		{"Armed", "a", true},
		{"PassiveTouch", "lg-touch", true},
	} {
		b.Run(tc.name, func(b *testing.B) {
			c := testShortcutCapture(b)
			if tc.armed {
				c.start()
			}
			state, bit := liveConnected, uint64(1)<<sourceIndex[tc.id]
			b.ReportAllocs()
			var n uint
			for b.Loop() {
				state ^= bit
				publishLive(state)
				n++
				if tc.armed && n%16 == 0 && !c.drain(func(uint64) {}) {
					b.Fatal("unexpected interruption")
				}
			}
		})
	}
}
