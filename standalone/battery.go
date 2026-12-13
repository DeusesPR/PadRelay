package standalone

import "padrelay.local/padrelay/sdl"

// Only the SDL thread mutates this state. It stays with the physical device
// across profile changes and while the editor (and its radio meter) is closed.
type batteryMonitor struct {
	reading   batteryReading
	timestamp uint64
	wired     bool
	threshold int
	warned    bool
}

type batteryReading struct {
	state   int
	percent int // -1 if the device did not supply a valid percentage
}

func (s *session) startBattery(pad *sdl.Gamepad) {
	s.battery = batteryMonitor{wired: pad.Product() == 0x1302}
	// PowerInfo is SDL's current snapshot. Older messages may still be queued
	// from opening the device. SDL sends subsequent events only on changes, so
	// an unchanged level has no heartbeat and must not expire on a timer.
	at := sdl.GetTicksNS()
	state, percent := pad.PowerInfo()
	s.recordBattery(at, state, percent)
}

func controllerBattery(state, percent int) batteryReading {
	reading := batteryReading{state: state, percent: -1}
	switch state {
	case sdl.PowerStateOnBattery, sdl.PowerStateCharging:
		if percent >= 0 && percent <= 100 {
			reading.percent = percent
		}
	case sdl.PowerStateCharged, sdl.PowerStateNoBattery:
		// The state is meaningful even without a percentage.
	default:
		reading.state = sdl.PowerStateUnknown
	}
	return reading
}

func (s *session) recordBattery(at uint64, state, percent int) {
	b := &s.battery
	if at < b.timestamp {
		return
	}
	b.timestamp = at
	reading := controllerBattery(state, percent)
	if b.reading == reading {
		return
	}
	b.reading = reading
	if s.meter != nil {
		s.meter.setBattery(reading)
		updateSignal()
	}
	s.checkBattery()
}

func (r batteryReading) low(limit int) bool {
	return r.state == sdl.PowerStateOnBattery && limit > 0 && r.percent >= 0 && r.percent < 100 && r.percent <= limit
}

// Alert once during play. A brief excursion above the threshold or a missing
// reading should not cause another warning when the next packet arrives.
func (s *session) checkBattery() {
	b := &s.battery
	limit := s.profiles.BatteryAlert
	if limit != b.threshold {
		b.threshold, b.warned = limit, false
	}
	level := b.reading
	switch level.state {
	case sdl.PowerStateCharging, sdl.PowerStateCharged, sdl.PowerStateNoBattery:
		b.warned = false
	case sdl.PowerStateOnBattery:
		if level.percent >= min(100, limit+5) {
			b.warned = false
		}
		if !b.wired && !s.editing && !b.warned && level.low(limit) && s.device != nil && s.warnBattery != nil {
			b.warned = true
			s.warnBattery(level.percent)
		}
	}
}
