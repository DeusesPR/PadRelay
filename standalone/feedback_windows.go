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

type hapticBalance struct {
	name            string
	onLow, onHigh   int
	offLow, offHigh int
}

// Index 0 keeps the directional feel stored by Vibration values 1..3.
// Additional motor balances encode in the tens digit (balance*10 + strength).
var hapticBalances = []hapticBalance{
	{name: "Auto (on / off)", onLow: 50, onHigh: 100, offLow: 100, offHigh: 50},
	{name: "Even (both)", onLow: 100, onHigh: 100, offLow: 100, offHigh: 100},
	{name: "Left only (heavy)", onLow: 100, onHigh: 0, offLow: 100, offHigh: 0},
	{name: "More left", onLow: 100, onHigh: 40, offLow: 100, offHigh: 40},
	{name: "More right", onLow: 40, onHigh: 100, offLow: 40, offHigh: 100},
	{name: "Right only (crisp)", onLow: 0, onHigh: 100, offLow: 0, offHigh: 100},
}

type hapticPreset struct {
	name     string
	strength int
	balance  int
	pulseMS  int
}

var hapticPresets = []hapticPreset{
	{name: "Off", strength: 0, balance: 0, pulseMS: 0},
	{name: "Subtle tap", strength: 1, balance: 5, pulseMS: 60},
	{name: "Crisp click", strength: 2, balance: 5, pulseMS: 60},
	{name: "Balanced (on / off)", strength: 2, balance: 0, pulseMS: 0},
	{name: "Heavy thump", strength: 3, balance: 2, pulseMS: 0},
	{name: "Strong pulse", strength: 3, balance: 1, pulseMS: 220},
}

func decodeVibration(v int) (strength, balance int, ok bool) {
	if v == 0 {
		return 0, 0, true
	}
	if v < 0 {
		return 0, 0, false
	}
	strength, balance = v%10, v/10
	if strength < 1 || strength >= len(pulseStrengths) || balance < 0 || balance >= len(hapticBalances) {
		return 0, 0, false
	}
	return strength, balance, true
}

func encodeVibration(strength, balance int) int {
	if strength <= 0 {
		return 0
	}
	return balance*10 + strength
}

func matchHapticPreset(vibration, pulseMS int) int {
	strength, balance, ok := decodeVibration(vibration)
	if !ok || strength == 0 {
		return 0
	}
	for i, preset := range hapticPresets[1:] {
		if preset.strength == strength && preset.balance == balance && preset.pulseMS == pulseMS {
			return i + 1
		}
	}
	return -1
}

func (s actionSet) validateFeedback() error {
	if _, _, ok := decodeVibration(s.Vibration); !ok || (s.PulseMS != 0 && s.PulseMS != 60 && s.PulseMS != 220) {
		return errors.New("choose a valid vibration strength, balance and length")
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
	balance  int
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
	strength, balance, ok := decodeVibration(s.Vibration)
	if !ok {
		strength, balance = 0, 0
	}
	return switchFeedback{
		notice: setNotice{label, s.Notice, state}, sound: sound,
		strength: pulseStrengths[strength], balance: balance,
		length: time.Duration(ms) * time.Millisecond,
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

func (f switchFeedback) motors() (low, high uint16) {
	if f.strength <= 0 {
		return 0, 0
	}
	balance := hapticBalances[0]
	if f.balance >= 0 && f.balance < len(hapticBalances) {
		balance = hapticBalances[f.balance]
	}
	lowPct, highPct := balance.offLow, balance.offHigh
	if f.notice.state == noticeActive {
		lowPct, highPct = balance.onLow, balance.onHigh
	}
	power := uint16(65535 * f.strength / 100)
	return uint16(int(power) * lowPct / 100), uint16(int(power) * highPct / 100)
}

func (f switchFeedback) vibrate(device *input.Device) bool {
	if f.strength == 0 {
		return true
	}
	low, high := f.motors()
	return device.Vibrate(low, high, f.length)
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
	return "Preview only. Save in the editor to use these settings."
}
