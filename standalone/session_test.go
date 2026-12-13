package standalone

import (
	"context"
	"math"
	"testing"
	"testing/synctest"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

// Neither channel completes. Quit, unplug and timeouts must still wake the
// waiting worker, even when the transport has not returned to the bridge.
type stalledBridge struct {
	input.ViiperBridge
	calls int
}

func (b *stalledBridge) CreateDevice(context.Context, sdl.GamepadID, string) (chan *viiperdevice.Device, chan error) {
	b.calls++
	return nil, nil
}

func TestStandaloneAttachCancellation(t *testing.T) {
	for _, action := range []string{"quit", "timeout", "unplug"} {
		t.Run(action, func(t *testing.T) {
			synctest.Test(t, func(t *testing.T) {
				defer liveOutput.Store(liveOutput.Load())
				bridge := &stalledBridge{}
				wakes := 0
				s := session{
					bridge: bridge, attach: make(chan attachResult, 1),
					id: 1, device: &input.Device{}, nextAttach: time.Now(),
					wake: func() { wakes++ },
				}
				ctx, cancel := context.WithCancel(t.Context())
				defer cancel()
				s.pollOutput(ctx, time.Now())
				synctest.Wait()
				if bridge.calls != 1 || s.cancelAttach == nil || len(s.attach) != 0 {
					t.Fatal("expected one pending connection")
				}
				switch action {
				case "quit":
					before := time.Now()
					cancel()
					s.workers.Wait()
					if !time.Now().Equal(before) || wakes != 0 {
						t.Fatal("shutdown waited for the connection timeout or woke a stopped session")
					}
					return
				case "timeout":
					time.Sleep(attachTimeout)
				case "unplug":
					s.closeDevice()
				}
				s.workers.Wait()
				now := time.Now()
				s.pollOutput(ctx, now)
				if wakes != 1 || s.cancelAttach != nil || bridge.calls != 1 {
					t.Fatal("canceled connection did not release the pending request")
				}
				if action == "unplug" {
					if !s.nextAttach.IsZero() {
						t.Fatal("scheduled a retry without a controller")
					}
					s.id, s.device, s.nextAttach = 2, &input.Device{}, now
				} else {
					if liveOutput.Load() != outputUnavailable || !s.nextAttach.Equal(now.Add(attachRetry)) {
						t.Fatal("timeout did not report unavailable output and schedule a retry")
					}
					time.Sleep(attachRetry)
				}
				s.pollOutput(ctx, time.Now())
				if bridge.calls != 2 {
					t.Fatal("next connection was blocked")
				}
				cancel()
				s.workers.Wait()
			})
		})
	}
}

// A controller with A held and a finger on the right trackpad.
type heldPad struct{}

func (heldPad) GetButton(b sdl.GamepadButton) bool { return b == sdl.GamepadButtonSouth }

func (heldPad) GetTouchpadFinger(side, finger int) (bool, bool, float32, float32, float32) {
	return true, side == 1 && finger == 0, .5, .5, 0
}

func TestRestoreMomentaryShortcuts(t *testing.T) {
	now := time.Now()
	contacts := uint64(1)<<sourceIndex["lg-touch"] | 1<<sourceIndex["rs-touch"]
	for _, id := range []string{"a", "lg-touch", "rs-touch", "rpad-touch", "lt", "rt-soft"} {
		t.Run(id, func(t *testing.T) {
			p := newProfile("")
			p.Sets = []actionSet{{Name: "Aim", Hold: id}}
			e := newEngine(p)
			e.raw[4], e.raw[5] = math.MaxInt16, 14000
			e.restoreModifiers(heldPad{}, contacts, now)
			if e.activeSet != 1 || e.held != p.Sets[0].mask() {
				t.Fatalf("restored set %d, held %x", e.activeSet, e.held)
			}
			switch id {
			case "rpad-touch":
				e.setPad(1, false, vector{}, now)
			case "lt":
				e.setAxis(sdl.GamepadAxisLeftTrigger, 0, now)
			case "rt-soft":
				e.setAxis(sdl.GamepadAxisRightTrigger, 0, now)
			default:
				e.setButton(sourceIndex[id], false, now)
			}
			if e.activeSet != 0 || e.held != 0 || e.shortPulses != 0 {
				t.Fatalf("release left set %d, held %x, pulses %x", e.activeSet, e.held, e.shortPulses)
			}
		})
	}
}

func TestRestoreUsesProfileTriggerThresholds(t *testing.T) {
	for _, id := range []string{"lt", "rt-soft"} {
		p := newProfile("")
		p.Sets = []actionSet{{Name: "Aim", Hold: id}}
		for _, key := range []string{"left-trigger", "right-trigger"} {
			p.Axes[key] = axisOptions{Target: targetOff, Curve: curveLinear, Sensitivity: 100, Soft: 40, Threshold: 90}
		}
		e := newEngine(p)
		e.raw[4], e.raw[5] = 24576, 10000 // Above default thresholds, below this profile's.
		e.restoreModifiers(heldPad{}, 0, time.Now())
		if e.activeSet != 0 || e.held != 0 {
			t.Errorf("%s activated below the configured threshold", id)
		}
	}
}

func TestRestoreHeldChordDoesNotToggleOverlappingSet(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{
		{Name: "Toggle", Hold: "lt", Latch: true},
		{Name: "Aim", Hold: "lt", Second: "a", HoldMS: 150},
	}
	e := newEngine(p)
	now := time.Now()
	e.raw[4] = math.MaxInt16
	e.restoreModifiers(heldPad{}, 0, now)
	e.setAxis(sdl.GamepadAxisLeftTrigger, 32000, now)
	_, due := e.output(now)
	if e.latch != 0 || e.activeSet != 0 || !due.Equal(now.Add(150*time.Millisecond)) {
		t.Fatalf("restored toggle or skipped delay: latch=%d set=%d due=%v", e.latch, e.activeSet, due)
	}
	e.output(due)
	if e.activeSet != 2 {
		t.Fatal("complete momentary chord did not activate after its delay")
	}
	e.setButton(sourceIndex["a"], false, due)
	e.setAxis(sdl.GamepadAxisLeftTrigger, 0, due)
	if r, _ := e.output(due); e.activeSet != 0 || r != (report{}) {
		t.Fatalf("release left set %d and output %+v", e.activeSet, r)
	}
	e.setAxis(sdl.GamepadAxisLeftTrigger, math.MaxInt16, due)
	e.setAxis(sdl.GamepadAxisLeftTrigger, 0, due)
	if e.activeSet != 1 {
		t.Fatal("a fresh trigger press should still toggle the set")
	}
}

func TestRestoreIncompleteChordDoesNotSendOldTap(t *testing.T) {
	p := newProfile("")
	p.Sets = []actionSet{{Name: "Aim", Hold: "a", Second: "lg-touch"}}
	e := newEngine(p)
	now := time.Now()
	e.restoreModifiers(heldPad{}, 0, now)
	e.setButton(sourceIndex["a"], false, now)
	if r, _ := e.output(now); e.activeSet != 0 || r != (report{}) {
		t.Fatal("an old press leaked into the new profile")
	}
	e.setButton(sourceIndex["a"], true, now)
	e.setButton(sourceIndex["a"], false, now)
	if r, _ := e.output(now); r.pad.Buttons != xbox360.ButtonA {
		t.Fatal("a fresh tap should still send Xbox A")
	}
}
