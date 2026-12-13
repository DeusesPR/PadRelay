package padrelay

import (
	"testing"
	"time"
)

func TestOverlayGate(t *testing.T) {
	wakes := 0
	g := newOverlayGate(func() { wakes++ })
	g.graceTime = time.Second
	now := time.Now()

	if g.Idle(now.Add(time.Hour)) {
		t.Fatal("unknown state must never be idle")
	}
	g.SetOpen(true)
	if g.Idle(now.Add(time.Hour)) || wakes != 1 {
		t.Fatalf("open: idle or wake count wrong (wakes=%d)", wakes)
	}
	g.SetOpen(true)
	if wakes != 1 {
		t.Fatal("repeated state must not wake")
	}
	g.SetOpen(false)
	if wakes != 2 {
		t.Fatal("close must wake")
	}
	if g.Idle(time.Now()) {
		t.Fatal("idle during grace period")
	}
	if !g.Idle(time.Now().Add(2 * time.Second)) {
		t.Fatal("not idle after grace period")
	}
}

func TestIdleWait(t *testing.T) {
	if _, block := idleWait(0); !block {
		t.Fatal("0 fps must block")
	}
	if d, block := idleWait(4); block || d != 250*time.Millisecond {
		t.Fatalf("got %v %v", d, block)
	}
}

func TestOverlayGateExperimental(t *testing.T) {
	g := newOverlayGate(nil)
	g.assumeClosed = true
	now := time.Now()
	if !g.Idle(now) {
		t.Fatal("unknown + explicit idle fps must be idle")
	}
	g.NoteInput(now)
	if g.Idle(now.Add(time.Second)) {
		t.Fatal("must be full rate within 3 s of a button event")
	}
	if !g.Idle(now.Add(4 * time.Second)) {
		t.Fatal("must return to idle after the boost")
	}
	g.SetOpen(true)
	if g.Idle(now.Add(time.Hour)) {
		t.Fatal("open must never be idle")
	}
}
