package input

import (
	"math"
	"testing"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/input/viiperdevice"
)

func TestVibrationMix(t *testing.T) {
	now := time.Unix(300, 0)
	v := vibration{game: [2]uint16{65535, 16000}}
	check := func(at time.Time, wantL, wantR uint16, wantDuration uint32) {
		t.Helper()
		if l, r, ms := v.mix(at); l != wantL || r != wantR || ms != wantDuration {
			t.Fatalf("got %d/%d for %d ms, want %d/%d for %d ms", l, r, ms, wantL, wantR, wantDuration)
		}
	}
	check(now, 65535, 16000, math.MaxUint32)
	v.reduction = 50
	check(now, 32767, 8000, math.MaxUint32)
	v.cue = [2]uint16{10000, 30000}
	v.until = now.Add(120 * time.Millisecond)
	check(now, 32767, 30000, 120)
	check(v.until.Add(-time.Nanosecond), 32767, 30000, 1)
	v.reduction = 100
	check(now, 10000, 30000, 120)
	check(v.until, 0, 0, math.MaxUint32)
	v.reduction = 25
	v.game = [2]uint16{100, 200}
	check(v.until, 75, 150, math.MaxUint32)
	v.stopCue()
	check(now, 75, 150, math.MaxUint32)
}

func TestDisconnectedVibrationAndStaleFeedback(t *testing.T) {
	var d *Device
	if d.Vibrate(1, 1, time.Millisecond) {
		t.Fatal("nil controller accepted a pulse")
	}
	d = &Device{ViiperDevice: &viiperdevice.Device{}}
	if d.Vibrate(1, 1, time.Millisecond) || d.vibration.timer != nil || !d.vibration.until.IsZero() {
		t.Fatal("disconnected controller retained a vibration")
	}
	d.ReduceGameVibration(140)
	if d.vibration.reduction != 100 {
		t.Fatal("reduction not clamped")
	}
	d.handleXbox360Feedback(&viiperdevice.Device{}, &xbox360.XRumbleState{LeftMotor: 255})
	if d.vibration.game != [2]uint16{} {
		t.Fatal("old virtual controller changed current vibration")
	}
	d.handleXbox360Feedback(d.ViiperDevice, &xbox360.XRumbleState{LeftMotor: 255, RightMotor: 64})
	if d.vibration.game != [2]uint16{65535, 16448} {
		t.Fatal(d.vibration.game)
	}
}
