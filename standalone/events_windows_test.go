package standalone

import (
	"errors"
	"runtime"
	"testing"
	"time"

	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/sdl"
)

func TestEditorDistinguishesGameOutputFromPhysicalInput(t *testing.T) {
	previous := liveOutput.Load()
	t.Cleanup(func() { liveOutput.Store(previous) })
	e := offlineEditor(t, newProfile(""))
	label := func(id int) string { return windowText(e.style.control(id)) }
	if label(playButton) != "How to connect" {
		t.Fatal("missing first connection help")
	}
	publishLive(liveConnected)
	publishOutputStatus(outputStarting)
	e.refresh(false)
	if !e.connected || label(playButton) != "Connecting…" {
		t.Fatal("offered to play before the virtual controller was available")
	}
	s := session{id: 1, device: &input.Device{}, attach: make(chan attachResult, 1)}
	s.attach <- attachResult{id: 1, physical: s.device, err: errors.New("test driver unavailable")}
	now := time.Now()
	s.pollOutput(t.Context(), now)
	e.refresh(false)
	if label(statusLabel) != "Xbox output offline" || label(playButton) != "Get help" || !s.nextAttach.Equal(now.Add(attachRetry)) {
		t.Fatalf("missed retry or help: %q, %q, %v", label(statusLabel), label(playButton), s.nextAttach)
	}
	e.command(testButton, 0)
	if !e.testing || e.tester == nil || !e.connected {
		t.Fatal("local testing must remain available")
	}
	publishOutputStatus(outputReady)
	e.refresh(false)
	if label(playButton) != "Minimize to play" || label(statusLabel) == "Xbox output offline" {
		t.Fatal("editor did not recover after reconnecting")
	}
	publishLive(0)
	e.refresh(false)
	if label(playButton) != "How to connect" {
		t.Fatal("disconnect did not restore connection help")
	}
}

func TestControllerEventsWakeAndReconnect(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	if err := sdl.Init(sdl.InitFlagEvents); err != nil {
		t.Fatal(err)
	}
	defer sdl.Quit()
	event, err := sdl.RegisterUserEvent()
	if err != nil {
		t.Fatal(err)
	}
	e := controllerEvents{notification: event, changed: make(chan struct{}, 1)}
	// Drain initialization events before checking the disconnected timer.
	for {
		if _, ok := e.Poll(); !ok {
			break
		}
	}
	if _, err := e.next(false, 0); err != nil || e.idle == nil {
		t.Fatalf("idle timer not used: %v", err)
	}
	idle := e.idle
	e.wake()
	e.wake()
	if len(e.changed) != 1 {
		t.Fatal("tray wakes were not coalesced")
	}
	// A tray change arriving alongside queued events must be observed even
	// if the user event has already been removed from SDL's queue.
	for range 6 {
		if len(e.changed) == 0 {
			break
		}
		if _, err := e.next(false, 0); err != nil {
			t.Fatal(err)
		}
	}
	if len(e.changed) != 0 || e.idle != idle {
		t.Fatal("pending wake lost, or allocated a new idle timer")
	}
	// The live and timed paths use SDL waits even after entering standby.
	for _, connected := range []bool{false, true} {
		e.wake()
		if _, err := e.next(connected, 100*time.Millisecond); err != nil {
			t.Fatal(err)
		}
		if len(e.changed) != 1 {
			t.Fatal("active input took the standby path")
		}
		<-e.changed
	}
}
