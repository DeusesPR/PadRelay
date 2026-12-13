package input

import (
	"math"
	"time"
)

// All access is under Device.mtx. Keep game rumble and short action-set
// cues independent: muting game effects must not mute a chosen shortcut
// and a cue must never turn off an effect that is still playing.
type vibration struct {
	game, cue  [2]uint16
	reduction  int
	until      time.Time
	timer      *time.Timer
	generation uint64
}

func (v *vibration) mix(now time.Time) (uint16, uint16, uint32) {
	levels := v.game
	for i := range levels {
		levels[i] = uint16(int(levels[i]) * (100 - v.reduction) / 100)
	}
	duration := uint32(math.MaxUint32)
	if left := v.until.Sub(now); left > 0 {
		duration = uint32((left + time.Millisecond - 1) / time.Millisecond)
		for i := range levels {
			levels[i] = max(levels[i], v.cue[i])
		}
	}
	return levels[0], levels[1], duration
}

func (v *vibration) stopCue() {
	if v.timer != nil {
		v.timer.Stop()
		v.timer = nil
	}
	v.generation++
	v.cue, v.until = [2]uint16{}, time.Time{}
}

func (d *Device) applyVibration() bool {
	if d.RealGamepad == nil || d.SteamVirtualGamepad != nil {
		return false
	}
	return d.RealGamepad.Rumble(d.vibration.mix(time.Now()))
}

// ReduceGameVibration sets the percentage of game rumble to remove.
// Zero (and the zero value of Device) preserves the game's original output.
func (d *Device) ReduceGameVibration(percent int) {
	d.mtx.Lock()
	defer d.mtx.Unlock()
	if d.vibration.reduction != percent {
		d.vibration.reduction = min(100, max(0, percent))
		if d.vibration.game != [2]uint16{} {
			d.applyVibration()
		}
	}
}

// Vibrate briefly on the physical controller, restoring the latest game
// command when the pulse ends. SDL also enforces the time limit in case
// the process stops or the timer is delayed.
func (d *Device) Vibrate(low, high uint16, duration time.Duration) bool {
	if d == nil || duration <= 0 || duration > time.Second {
		return false
	}
	d.mtx.Lock()
	defer d.mtx.Unlock()
	v := &d.vibration
	v.stopCue()
	v.cue, v.until = [2]uint16{low, high}, time.Now().Add(duration)
	if !d.applyVibration() {
		v.stopCue()
		return false
	}
	generation := v.generation
	v.timer = time.AfterFunc(duration, func() {
		d.mtx.Lock()
		defer d.mtx.Unlock()
		if generation == v.generation {
			v.stopCue()
			d.applyVibration()
		}
	})
	return true
}
