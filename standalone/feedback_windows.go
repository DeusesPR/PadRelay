package standalone

import (
	"context"
	"errors"
	"strings"
	"sync/atomic"
	"time"

	"padrelay.local/padrelay/input"
)

// Only set during an active editor session. Device.Vibrate shares the
// device lock with hot-unplug and the game's own Xbox rumble commands.
var editorDevice atomic.Pointer[input.Device]

const builtInSound = "chime"

var pulseLengths = []int{0, 60, 220} // 0 is the standard 120 ms pulse.
var pulseStrengths = []int{0, 25, 50, 85}

func (s actionSet) validateFeedback() error {
	if s.Vibration < 0 || s.Vibration >= len(pulseStrengths) || (s.PulseMS != 0 && s.PulseMS != 60 && s.PulseMS != 220) {
		return errors.New("choose a valid vibration strength and length")
	}
	for _, sound := range []string{s.OnSound, s.OffSound} {
		if sound != builtInSound && !validFeedbackSound(sound) {
			return errors.New("choose a sound from this PC")
		}
	}
	return nil
}

func (s actionSet) feedbackSummary() string {
	var effects []string
	if s.Notice != 4 {
		effects = append(effects, "Pop-up")
	}
	if s.OnSound != "" || s.OffSound != "" {
		effects = append(effects, "Sound")
	}
	if s.Vibration != 0 {
		effects = append(effects, "Vibration")
	}
	if len(effects) == 0 {
		return "Off"
	}
	return strings.Join(effects, " + ")
}

type switchFeedback struct {
	notice   setNotice
	sound    string // empty disables audio, "chime" uses the built-in tone
	strength int
	length   time.Duration
}

func (s actionSet) cue(enabled bool) switchFeedback {
	label, sound, state := "Base controls", s.OffSound, noticeRestored
	if enabled {
		label, sound, state = s.Name, s.OnSound, noticeActive
	}
	ms := s.PulseMS
	if ms == 0 {
		ms = 120
	}
	return switchFeedback{
		notice: setNotice{label, s.Notice, state}, sound: sound,
		strength: pulseStrengths[s.Vibration], length: time.Duration(ms) * time.Millisecond,
	}
}

// A direct switch between sets announces the destination just once.
// Returning to Base uses the previous set's off sound and corner.
func (p profile) switchCue(previous, current int) (switchFeedback, bool) {
	if previous == current {
		return switchFeedback{}, false
	}
	i := current
	if i == 0 {
		i = previous
	}
	if i <= 0 || i > len(p.Sets) {
		return switchFeedback{}, false
	}
	return p.Sets[i-1].cue(current != 0), true
}

func (f switchFeedback) audioID() string {
	if f.sound == builtInSound {
		return ""
	}
	return f.sound
}

func (f switchFeedback) vibrate(device *input.Device) bool {
	if f.strength == 0 {
		return true
	}
	// Give on and off a different feel, without a second timer or a gap
	// that could run into a quick subsequent switch.
	power := uint16(65535 * f.strength / 100)
	if f.notice.state == noticeActive {
		return device.Vibrate(power/2, power, f.length)
	}
	return device.Vibrate(power, power/2, f.length)
}

func (f switchFeedback) play(ctx context.Context, n *notifier, device *input.Device) {
	n.show(ctx, f.notice)
	if f.sound != "" {
		playFeedbackSound(f.audioID(), f.notice.state == noticeActive)
	}
	f.vibrate(device)
}

func (f switchFeedback) preview(ctx context.Context, n *notifier, device *input.Device) string {
	n.show(ctx, f.notice)
	var info []string
	if f.sound != "" {
		if err := previewFeedbackSound(f.audioID(), f.notice.state == noticeActive); err != nil {
			info = append(info, err.Error())
		}
	}
	if !f.vibrate(device) {
		info = append(info, "Connect a controller that supports vibration.")
	}
	if len(info) > 0 {
		return strings.Join(info, " ")
	}
	if f.strength == 0 && f.sound == "" && f.notice.corner == 4 {
		return "All feedback is off for this switch."
	}
	return "Preview only. Save changes in the editor to use these settings."
}
