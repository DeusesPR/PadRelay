package standalone

import (
	"errors"
	"fmt"
	"math"
	"slices"
	"strings"
	"time"
)

const (
	radToDeg = 180 / math.Pi

	maxStickCenterOffset = 0.35
	maxStickSampleJitter = 0.25
	maxGyroBiasRad       = 2.0
	maxGyroSampleSpread  = 0.35
	maxGyroRestMagnitude = 1.0
	diagIdleCutoff       = 500 * time.Millisecond
	diagMinGapThreshold  = 25 * time.Millisecond
	diagMaxGapThreshold  = 60 * time.Millisecond
	diagRateWindow       = 2 * time.Second
)

// stickOffset stores a resting center offset in normalized [-1, 1] stick units.
type stickOffset struct {
	X float64 `json:"x,omitempty"`
	Y float64 `json:"y,omitempty"`
}

func (o stickOffset) isZero() bool { return o.X == 0 && o.Y == 0 }

func (o stickOffset) validate(name string) error {
	if math.IsNaN(o.X) || math.IsInf(o.X, 0) || math.IsNaN(o.Y) || math.IsInf(o.Y, 0) ||
		math.Abs(o.X) > maxStickCenterOffset || math.Abs(o.Y) > maxStickCenterOffset {
		return fmt.Errorf("%s center offset must stay within ±%.0f%%", name, maxStickCenterOffset*100)
	}
	return nil
}

// triggerCal stores resting floor and full-squeeze ceiling in percent (0–100).
// Zero values represent uncalibrated full 0–100% travel.
type triggerCal struct {
	Min int `json:"min,omitempty"`
	Max int `json:"max,omitempty"`
}

func (c triggerCal) isZero() bool { return c.Min == 0 && (c.Max == 0 || c.Max == 100) }

func (c triggerCal) effectiveMax() int {
	if c.Max == 0 {
		return 100
	}
	return c.Max
}

func (c triggerCal) validate(name string) error {
	if c.Min < 0 || c.Min > 50 {
		return fmt.Errorf("%s rest floor must be between 0%% and 50%%", name)
	}
	if c.Max != 0 && (c.Max < 20 || c.Max > 100) {
		return fmt.Errorf("%s maximum pull must be between 20%% and 100%%", name)
	}
	if c.Max != 0 && c.Min >= c.Max {
		return fmt.Errorf("%s rest floor must stay below maximum pull", name)
	}
	return nil
}

// gyroBias stores resting gyroscope bias in rad/s in engine.setGyro coordinates:
// X = yaw (-Data1), Y = pitch (-Data0), Z = roll (Data2).
type gyroBias struct {
	X float64 `json:"x,omitempty"`
	Y float64 `json:"y,omitempty"`
	Z float64 `json:"z,omitempty"`
}

func (b gyroBias) isZero() bool { return b.X == 0 && b.Y == 0 && b.Z == 0 }

func (b gyroBias) validate() error {
	for _, v := range [3]float64{b.X, b.Y, b.Z} {
		if math.IsNaN(v) || math.IsInf(v, 0) || math.Abs(v) > maxGyroBiasRad {
			return errors.New("gyro bias values are out of range")
		}
	}
	return nil
}

// deviceCalibration holds local hardware calibration shared across games
// (analogous to profileSet.BatteryAlert). Its zero value is the identity.
type deviceCalibration struct {
	Sticks   [2]stickOffset `json:"sticks,omitempty"`
	Triggers [2]triggerCal  `json:"triggers,omitempty"`
	Gyro     gyroBias       `json:"gyro,omitempty"`
}

func (c deviceCalibration) isZero() bool {
	return c.Sticks[0].isZero() && c.Sticks[1].isZero() &&
		c.Triggers[0].isZero() && c.Triggers[1].isZero() &&
		c.Gyro.isZero()
}

func (c deviceCalibration) validate() error {
	if err := c.Sticks[0].validate("left stick"); err != nil {
		return err
	}
	if err := c.Sticks[1].validate("right stick"); err != nil {
		return err
	}
	if err := c.Triggers[0].validate("left trigger"); err != nil {
		return err
	}
	if err := c.Triggers[1].validate("right trigger"); err != nil {
		return err
	}
	return c.Gyro.validate()
}

// recalibrateStickAxis subtracts a resting center offset and rescales each
// side so full physical deflection still reaches ±1.0.
func recalibrateStickAxis(v, center float64) float64 {
	if center == 0 {
		return v
	}
	d := v - center
	if d >= 0 {
		return min(1, d/(1-center))
	}
	return max(-1, d/(1+center))
}

// calibrateTriggerRaw remaps a raw [0, MaxInt16] trigger reading using
// calibrated rest floor and full-pull ceiling percentages.
func calibrateTriggerRaw(raw int16, cal triggerCal) int16 {
	if raw <= 0 {
		return 0
	}
	if cal.Min == 0 && (cal.Max == 0 || cal.Max == 100) {
		return raw
	}
	lo := cal.Min * math.MaxInt16 / 100
	hi := math.MaxInt16
	if cal.Max > 0 && cal.Max < 100 {
		hi = cal.Max * math.MaxInt16 / 100
	}
	if hi <= lo || int(raw) <= lo {
		return 0
	}
	if int(raw) >= hi {
		return math.MaxInt16
	}
	return int16((int(raw) - lo) * math.MaxInt16 / (hi - lo))
}

func round4(v float64) float64 { return math.Round(v*10000) / 10000 }

// --- Stick drift measurement ---

type stickSideDrift struct {
	samples    int
	sumX, sumY float64
	minX, maxX float64
	minY, maxY float64
	peakRaw    float64
	points     []vector
}

type stickDriftResult struct {
	Samples             int
	Center              stickOffset
	PeakDrift           float64 // Peak radial deflection from 0,0 in [0, 1]
	PeakJitter          float64 // Peak radial scatter around rest center in [0, 1]
	RecommendedDeadzone int     // Suggested deadzone % after applying Center
	DeadzoneWithoutBias int     // Suggested deadzone % if Center is left at 0
	Moved               bool    // True if the stick appeared actively moved during sampling
}

type stickDriftSampler struct {
	active  bool
	started time.Time
	window  time.Duration
	sides   [2]stickSideDrift
}

func (s *stickDriftSampler) start(now time.Time, window time.Duration) {
	if window <= 0 {
		window = 1500 * time.Millisecond
	}
	*s = stickDriftSampler{active: true, started: now, window: window}
}

func (s *stickDriftSampler) add(raw [4]int16) {
	if !s.active {
		return
	}
	for side := range 2 {
		x, y := normalize(raw[side*2]), normalize(raw[side*2+1])
		d := &s.sides[side]
		if d.samples == 0 {
			d.minX, d.maxX, d.minY, d.maxY = x, x, y, y
		} else {
			d.minX, d.maxX = min(d.minX, x), max(d.maxX, x)
			d.minY, d.maxY = min(d.minY, y), max(d.maxY, y)
		}
		d.sumX += x
		d.sumY += y
		d.samples++
		d.peakRaw = max(d.peakRaw, math.Hypot(x, y))
		if len(d.points) < 256 {
			d.points = append(d.points, vector{x, y})
		}
	}
}

func (s *stickDriftSampler) progress(now time.Time) float64 {
	if !s.active || s.window <= 0 {
		return 0
	}
	return min(1, max(0, float64(now.Sub(s.started))/float64(s.window)))
}

func (s *stickDriftSampler) done(now time.Time) bool {
	return s.active && now.Sub(s.started) >= s.window
}

func (s *stickDriftSampler) finish() [2]stickDriftResult {
	s.active = false
	var out [2]stickDriftResult
	for side := range 2 {
		d := &s.sides[side]
		if d.samples == 0 {
			continue
		}
		mx, my := d.sumX/float64(d.samples), d.sumY/float64(d.samples)
		var peakJitter float64
		for _, pt := range d.points {
			peakJitter = max(peakJitter, math.Hypot(pt.x-mx, pt.y-my))
		}
		if len(d.points) == 0 {
			peakJitter = math.Hypot(d.maxX-d.minX, d.maxY-d.minY) / 2
		}
		centerMag := math.Hypot(mx, my)
		moved := peakJitter > maxStickSampleJitter || centerMag > maxStickCenterOffset
		var center stickOffset
		if !moved && centerMag >= 0.01 {
			center = stickOffset{X: round4(mx), Y: round4(my)}
		}
		recBias := recommendedStickDeadzone(peakJitter)
		recRaw := recommendedStickDeadzone(d.peakRaw)
		if !center.isZero() {
			recBias = max(3, recBias)
		} else {
			recBias = recRaw
		}
		out[side] = stickDriftResult{
			Samples:             d.samples,
			Center:              center,
			PeakDrift:           d.peakRaw,
			PeakJitter:          peakJitter,
			RecommendedDeadzone: recBias,
			DeadzoneWithoutBias: recRaw,
			Moved:               moved,
		}
	}
	return out
}

func recommendedStickDeadzone(peak float64) int {
	if peak < 0.005 {
		return 0
	}
	pct := int(math.Ceil(peak*100)) + 3
	return min(40, max(2, pct))
}

// --- Trigger range calibration ---

type triggerSideCal struct {
	samples    int
	restMax    int // highest resting % observed before first real pull
	peak       int // highest squeeze % observed
	sawRelease bool
	pulled     bool
}

type triggerCalResult struct {
	Calibrated bool
	RestFloor  int
	PeakPull   int
	Cal        triggerCal
}

type triggerCalibrator struct {
	active  bool
	started time.Time
	sides   [2]triggerSideCal
}

func (c *triggerCalibrator) start(now time.Time) {
	*c = triggerCalibrator{active: true, started: now}
}

func (c *triggerCalibrator) add(raw [2]int16, now time.Time) {
	if !c.active {
		return
	}
	for side := range 2 {
		pct := triggerRawPercent(raw[side])
		s := &c.sides[side]
		s.samples++
		if pct <= 20 && !s.pulled {
			s.sawRelease = true
			s.restMax = max(s.restMax, pct)
		}
		if pct >= 30 {
			s.pulled = true
		}
		s.peak = max(s.peak, pct)
	}
}

func (c *triggerCalibrator) finish() [2]triggerCalResult {
	c.active = false
	var out [2]triggerCalResult
	for side := range 2 {
		s := &c.sides[side]
		res := triggerCalResult{RestFloor: s.restMax, PeakPull: s.peak}
		if s.samples > 0 && s.pulled && s.peak >= s.restMax+20 {
			minPct := 0
			if s.restMax > 0 {
				minPct = min(40, s.restMax+1)
			}
			maxPct := 100
			if s.peak < 99 {
				maxPct = max(minPct+15, min(100, s.peak-1))
			}
			res.Calibrated = true
			res.Cal = triggerCal{Min: minPct, Max: maxPct}
		}
		out[side] = res
	}
	return out
}

func triggerRawPercent(raw int16) int {
	if raw <= 0 {
		return 0
	}
	return min(100, (int(raw)*100+math.MaxInt16/2)/math.MaxInt16)
}

// --- Gyro bias calibration & sensitivity presets ---

type gyroPreset struct {
	Name        string
	Description string
	Sensitivity int
	Curve       curve
	Deadzone    int
}

var gyroPresets = []gyroPreset{
	{Name: "Precision", Description: "Fine aim with soft center", Sensitivity: 60, Curve: curvePrecision, Deadzone: 4},
	{Name: "Balanced", Description: "Standard linear response", Sensitivity: 100, Curve: curveLinear, Deadzone: 4},
	{Name: "Fast", Description: "Quick turns and tracking", Sensitivity: 165, Curve: curveAggressive, Deadzone: 3},
	{Name: "High", Description: "High sensitivity flicks", Sensitivity: 230, Curve: curveLinear, Deadzone: 3},
}

func matchingGyroPreset(a axisOptions) int {
	for i, preset := range gyroPresets {
		if a.Sensitivity == preset.Sensitivity && a.Curve == preset.Curve && a.Deadzone == preset.Deadzone {
			return i
		}
	}
	return -1
}

func applyGyroPreset(a axisOptions, index int) axisOptions {
	if index < 0 || index >= len(gyroPresets) {
		return a
	}
	p := gyroPresets[index]
	a.Sensitivity = p.Sensitivity
	a.Curve = p.Curve
	a.Deadzone = p.Deadzone
	return a
}

type gyroBiasResult struct {
	Samples             int
	Bias                gyroBias
	PeakJitterRad       float64
	RecommendedDeadzone int
	Moved               bool
	Insufficient        bool
}

type gyroCalibrator struct {
	active           bool
	started          time.Time
	window           time.Duration
	samples          int
	sumX, sumY, sumZ float64
	minX, maxX       float64
	minY, maxY       float64
	minZ, maxZ       float64
	lastSeq          uint64
}

func (g *gyroCalibrator) start(now time.Time, window time.Duration, startSeq uint64) {
	if window <= 0 {
		window = 1500 * time.Millisecond
	}
	*g = gyroCalibrator{active: true, started: now, window: window, lastSeq: startSeq}
}

// addSample consumes raw SDL gyroscope values (Data0=pitch, Data1=yaw, Data2=roll)
// in rad/s and converts them to engine.setGyro coordinates.
func (g *gyroCalibrator) addSample(d0, d1, d2 float32) {
	if !g.active {
		return
	}
	rx, ry, rz := -float64(d1), -float64(d0), float64(d2)
	if g.samples == 0 {
		g.minX, g.maxX = rx, rx
		g.minY, g.maxY = ry, ry
		g.minZ, g.maxZ = rz, rz
	} else {
		g.minX, g.maxX = min(g.minX, rx), max(g.maxX, rx)
		g.minY, g.maxY = min(g.minY, ry), max(g.maxY, ry)
		g.minZ, g.maxZ = min(g.minZ, rz), max(g.maxZ, rz)
	}
	g.sumX += rx
	g.sumY += ry
	g.sumZ += rz
	g.samples++
}

func (g *gyroCalibrator) progress(now time.Time) float64 {
	if !g.active || g.window <= 0 {
		return 0
	}
	return min(1, max(0, float64(now.Sub(g.started))/float64(g.window)))
}

func (g *gyroCalibrator) done(now time.Time) bool {
	return g.active && now.Sub(g.started) >= g.window
}

func (g *gyroCalibrator) finish() gyroBiasResult {
	g.active = false
	if g.samples < 8 {
		return gyroBiasResult{Samples: g.samples, Insufficient: true}
	}
	n := float64(g.samples)
	mx, my, mz := g.sumX/n, g.sumY/n, g.sumZ/n
	spread := max(g.maxX-g.minX, max(g.maxY-g.minY, g.maxZ-g.minZ))
	mag := math.Sqrt(mx*mx + my*my + mz*mz)
	if spread > maxGyroSampleSpread || mag > maxGyroRestMagnitude {
		return gyroBiasResult{Samples: g.samples, Moved: true, PeakJitterRad: spread / 2}
	}
	// Peak deviation in the 2D aim plane (yaw/pitch) drives recommended deadzone.
	dx := max(math.Abs(g.maxX-mx), math.Abs(g.minX-mx))
	dy := max(math.Abs(g.maxY-my), math.Abs(g.minY-my))
	jitter := math.Hypot(dx, dy)
	recDZ := min(20, max(2, int(math.Ceil((jitter/3.5)*100))+2))
	return gyroBiasResult{
		Samples:             g.samples,
		Bias:                gyroBias{X: round4(mx), Y: round4(my), Z: round4(mz)},
		PeakJitterRad:       jitter,
		RecommendedDeadzone: recDZ,
	}
}

// --- Real input rate & gap diagnostics ---

type inputDiagSnapshot struct {
	TotalReports    uint64
	WindowReports   int
	RateHz          float64
	AvgInterval     time.Duration
	PeakInterval    time.Duration
	GapThreshold    time.Duration
	TotalGaps       uint64
	WindowGaps      int
	MaxGap          time.Duration
	LastAge         time.Duration
	Streaming       bool
	Idle            bool
	RecentIntervals [32]time.Duration
	RecentCount     int
}

// inputDiagTracker computes real report rate and active-stream input gaps
// from monotonic nanosecond event timestamps without heap allocations.
type inputDiagTracker struct {
	stamps       [256]uint64
	head         int
	count        int
	lastTS       uint64
	intervals    [64]time.Duration
	intHead      int
	intCount     int
	totalReports uint64
	totalGaps    uint64
	maxGap       time.Duration
}

func (t *inputDiagTracker) reset() {
	*t = inputDiagTracker{}
}

func (t *inputDiagTracker) add(ts uint64) {
	if ts == 0 || ts <= t.lastTS {
		return
	}
	if t.lastTS != 0 {
		dt := time.Duration(ts - t.lastTS)
		if dt < diagIdleCutoff {
			threshold := t.gapThreshold()
			t.intervals[t.intHead] = dt
			t.intHead = (t.intHead + 1) % len(t.intervals)
			if t.intCount < len(t.intervals) {
				t.intCount++
			}
			if dt >= threshold {
				t.totalGaps++
				if dt > t.maxGap {
					t.maxGap = dt
				}
			}
		}
	}
	t.stamps[t.head] = ts
	t.head = (t.head + 1) % len(t.stamps)
	if t.count < len(t.stamps) {
		t.count++
	}
	t.lastTS = ts
	t.totalReports++
}

func (t *inputDiagTracker) gapThreshold() time.Duration {
	if t.intCount < 8 {
		return diagMinGapThreshold
	}
	var sample [16]time.Duration
	n := min(t.intCount, len(sample))
	for i := range n {
		idx := (t.intHead - 1 - i + len(t.intervals)) % len(t.intervals)
		sample[i] = t.intervals[idx]
	}
	slices.Sort(sample[:n])
	median := sample[n/2]
	if median <= 0 {
		return diagMinGapThreshold
	}
	return max(diagMinGapThreshold, min(diagMaxGapThreshold, median*3))
}

func (t *inputDiagTracker) snapshot(nowTS uint64) inputDiagSnapshot {
	snap := inputDiagSnapshot{
		TotalReports: t.totalReports,
		TotalGaps:    t.totalGaps,
		MaxGap:       t.maxGap,
		GapThreshold: t.gapThreshold(),
	}
	if t.lastTS == 0 {
		return snap
	}
	if nowTS < t.lastTS {
		nowTS = t.lastTS
	}
	snap.LastAge = time.Duration(nowTS - t.lastTS)
	snap.Streaming = snap.LastAge < diagIdleCutoff
	snap.Idle = !snap.Streaming

	cutoff := uint64(0)
	if nowTS > uint64(diagRateWindow) {
		cutoff = nowTS - uint64(diagRateWindow)
	}
	var oldest, newest, prev uint64
	var activeSum time.Duration
	var activePairs int
	start := (t.head - t.count + len(t.stamps)) % len(t.stamps)
	for i := range t.count {
		ts := t.stamps[(start+i)%len(t.stamps)]
		if ts < cutoff {
			continue
		}
		if oldest == 0 {
			oldest = ts
		}
		newest = ts
		snap.WindowReports++
		if prev != 0 {
			dt := time.Duration(ts - prev)
			if dt < diagIdleCutoff {
				activeSum += dt
				activePairs++
				if dt > snap.PeakInterval {
					snap.PeakInterval = dt
				}
				if dt >= snap.GapThreshold {
					snap.WindowGaps++
				}
			}
		}
		prev = ts
	}
	if snap.WindowReports >= 2 {
		span := time.Duration(newest - oldest)
		if !snap.Streaming {
			span = max(span, time.Duration(nowTS-oldest))
		}
		if span > 0 {
			snap.RateHz = float64(snap.WindowReports-1) / span.Seconds()
		}
	}
	if activePairs > 0 {
		snap.AvgInterval = activeSum / time.Duration(activePairs)
	}
	n := min(t.intCount, len(snap.RecentIntervals))
	for i := range n {
		idx := (t.intHead - n + i + len(t.intervals)) % len(t.intervals)
		snap.RecentIntervals[i] = t.intervals[idx]
	}
	snap.RecentCount = n
	return snap
}

// --- Connection, battery, signal & diagnostic text helpers ---

type linkSnapshot struct {
	Connected    bool
	Product      uint16
	DeviceName   string
	OutputStatus uint32
	Battery      batteryReading
	BatteryAlert int
	DBM          int32
	MinDBM       int32
	MaxDBM       int32
	RSSISamples  uint32
	RSSIDrops    uint32
	HasGyro      bool
	GyroRateHz   float32
}

func (l linkSnapshot) transportName() string {
	if !l.Connected {
		return "Disconnected"
	}
	switch l.Product {
	case 0x1302:
		return "USB cable"
	case 0x1303:
		return "Bluetooth"
	case 0x1304:
		return "Wireless puck (2.4 GHz)"
	default:
		return "Connected controller"
	}
}

func (l linkSnapshot) outputName() string {
	if !l.Connected {
		return "Idle"
	}
	switch l.OutputStatus {
	case outputReady:
		return "Xbox output ready"
	case outputStarting:
		return "Preparing Xbox output"
	case outputUnavailable:
		return "Xbox output offline"
	default:
		return "Unknown"
	}
}

func (l linkSnapshot) signalSummary() string {
	if !l.Connected {
		return "No controller"
	}
	switch l.Product {
	case 0x1302:
		return "Wired USB (direct)"
	case 0x1303:
		return "Bluetooth (RSSI unavailable)"
	case 0x1304:
		if signalBars(l.DBM) == 0 {
			return "Waiting for puck signal"
		}
		if l.MinDBM < 0 && l.MaxDBM < 0 && l.MinDBM != l.MaxDBM {
			return fmt.Sprintf("%d dBm (%d to %d dBm)", l.DBM, l.MinDBM, l.MaxDBM)
		}
		return fmt.Sprintf("%d dBm (%d/4 bars)", l.DBM, signalBars(l.DBM))
	default:
		return "Connected"
	}
}

func (l linkSnapshot) batterySummary() string {
	if !l.Connected {
		return "Unavailable"
	}
	title, value := l.Battery.labels()
	if title == "Charging" {
		return "Charging " + value
	}
	return value
}

func diagHealthSummary(link linkSnapshot, diag inputDiagSnapshot) string {
	if !link.Connected {
		return "Connect a controller to view live battery, signal, input rate, and gap diagnostics."
	}
	if link.Product == 0x1304 && link.RSSIDrops > 0 {
		return fmt.Sprintf("%d wireless puck status timeouts detected. Check puck placement and line of sight.", link.RSSIDrops)
	}
	if diag.TotalGaps > 0 {
		return fmt.Sprintf("%d input gap(s) over %d ms detected (max %.1f ms). Check cable or wireless interference.",
			diag.TotalGaps, diag.GapThreshold.Milliseconds(), float64(diag.MaxGap)/float64(time.Millisecond))
	}
	if diag.Streaming && diag.RateHz > 0 {
		return fmt.Sprintf("Steady input stream at %.0f Hz (avg %.1f ms, peak %.1f ms).",
			diag.RateHz, float64(diag.AvgInterval)/float64(time.Millisecond), float64(diag.PeakInterval)/float64(time.Millisecond))
	}
	if diag.TotalReports > 0 {
		return "Controller idle. Move a stick, pull a trigger, or tilt the controller to measure live rate."
	}
	return "Move a stick, pull a trigger, or press a button to measure live input rate and gaps."
}

func formatDiagnosticReport(profileName string, link linkSnapshot, diag inputDiagSnapshot, cal deviceCalibration, p profile) string {
	var b strings.Builder
	fmt.Fprintf(&b, "PadRelay Calibration & Diagnostics\r\n")
	fmt.Fprintf(&b, "Profile: %s\r\n", profileName)
	fmt.Fprintf(&b, "Connection: %s (%s)\r\n", link.transportName(), link.outputName())
	fmt.Fprintf(&b, "Signal: %s", link.signalSummary())
	if link.Product == 0x1304 {
		fmt.Fprintf(&b, " · %d status packets · %d dropouts", link.RSSISamples, link.RSSIDrops)
	}
	b.WriteString("\r\n")
	fmt.Fprintf(&b, "Battery: %s", link.batterySummary())
	if link.BatteryAlert > 0 {
		fmt.Fprintf(&b, " (low alert at %d%%)", link.BatteryAlert)
	}
	b.WriteString("\r\n")
	if diag.RateHz > 0 {
		fmt.Fprintf(&b, "Input rate: %.0f Hz (avg %.2f ms, peak %.2f ms)\r\n",
			diag.RateHz, float64(diag.AvgInterval)/float64(time.Millisecond), float64(diag.PeakInterval)/float64(time.Millisecond))
	} else {
		fmt.Fprintf(&b, "Input rate: idle (%d reports seen)\r\n", diag.TotalReports)
	}
	fmt.Fprintf(&b, "Input gaps (>= %d ms): %d total (max %.1f ms)\r\n",
		diag.GapThreshold.Milliseconds(), diag.TotalGaps, float64(diag.MaxGap)/float64(time.Millisecond))
	if link.HasGyro {
		if link.GyroRateHz > 0 {
			fmt.Fprintf(&b, "Gyro sensor: present (%.0f Hz)\r\n", link.GyroRateHz)
		} else {
			fmt.Fprintf(&b, "Gyro sensor: present\r\n")
		}
	}
	ls, rs := p.axis(leftStick), p.axis(rightStick)
	lt, rt := p.axis(leftTrigger), p.axis(rightTrigger)
	gy := p.axis(gyro)
	fmt.Fprintf(&b, "Left stick: deadzone %d%%, offset (%+.2f%%, %+.2f%%)\r\n", ls.Deadzone, cal.Sticks[0].X*100, cal.Sticks[0].Y*100)
	fmt.Fprintf(&b, "Right stick: deadzone %d%%, offset (%+.2f%%, %+.2f%%)\r\n", rs.Deadzone, cal.Sticks[1].X*100, cal.Sticks[1].Y*100)
	fmt.Fprintf(&b, "Left trigger: deadzone %d%%, soft %d%%, full %d%%, range %d%%-%d%%\r\n", lt.Deadzone, lt.softThreshold(), lt.Threshold, cal.Triggers[0].Min, cal.Triggers[0].effectiveMax())
	fmt.Fprintf(&b, "Right trigger: deadzone %d%%, soft %d%%, full %d%%, range %d%%-%d%%\r\n", rt.Deadzone, rt.softThreshold(), rt.Threshold, cal.Triggers[1].Min, cal.Triggers[1].effectiveMax())
	fmt.Fprintf(&b, "Gyro: sensitivity %d%%, curve %s, deadzone %d%%, bias (yaw %+.2f°/s, pitch %+.2f°/s)\r\n",
		gy.Sensitivity, gy.Curve, gy.Deadzone, cal.Gyro.X*radToDeg, cal.Gyro.Y*radToDeg)
	return b.String()
}
