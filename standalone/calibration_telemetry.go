package standalone

import (
	"math"
	"sync"
	"sync/atomic"
	"time"
)

// Live calibration and diagnostic telemetry shared lock-free (or guarded by
// a fast atomic gate) between the SDL input thread and the calibration UI.
// During normal gameplay, calibrationActive is false so hot-path checks cost
// a single atomic load and zero allocations.
var (
	calibrationActive     atomic.Bool
	calibrationGyroNeeded atomic.Bool

	// Full-resolution raw int16 axes packed atomically so the calibration
	// view sees sub-percent stick drift without waking the main editor photo.
	liveRawSticks   atomic.Uint64
	liveRawTriggers atomic.Uint32

	// Latest raw SDL gyroscope sample (Data0=pitch, Data1=yaw, Data2=roll rad/s)
	// stored in atomics for zero-allocation publishing at 250-500 Hz.
	liveGyro0   atomic.Uint32
	liveGyro1   atomic.Uint32
	liveGyro2   atomic.Uint32
	liveGyroTS  atomic.Uint64
	liveGyroSeq atomic.Uint64

	diagState struct {
		mu       sync.Mutex
		tracker  inputDiagTracker
		gyro     gyroCalibrator
		gyroDone bool
		gyroRes  gyroBiasResult
	}
)

func packRawSticks(axes [6]int16) uint64 {
	return uint64(uint16(axes[0])) |
		uint64(uint16(axes[1]))<<16 |
		uint64(uint16(axes[2]))<<32 |
		uint64(uint16(axes[3]))<<48
}

func unpackRawSticks(packed uint64) [4]int16 {
	return [4]int16{
		int16(uint16(packed)),
		int16(uint16(packed >> 16)),
		int16(uint16(packed >> 32)),
		int16(uint16(packed >> 48)),
	}
}

func packRawTriggers(axes [6]int16) uint32 {
	return uint32(uint16(axes[4])) | uint32(uint16(axes[5]))<<16
}

func unpackRawTriggers(packed uint32) [2]int16 {
	return [2]int16{
		int16(uint16(packed)),
		int16(uint16(packed >> 16)),
	}
}

func publishRawAxes(axes [6]int16) {
	liveRawSticks.Store(packRawSticks(axes))
	liveRawTriggers.Store(packRawTriggers(axes))
}

func clearRawTelemetry() {
	liveRawSticks.Store(0)
	liveRawTriggers.Store(0)
	liveGyro0.Store(0)
	liveGyro1.Store(0)
	liveGyro2.Store(0)
	liveGyroTS.Store(0)
}

func readRawSticks() [4]int16 { return unpackRawSticks(liveRawSticks.Load()) }

func readRawTriggers() [2]int16 { return unpackRawTriggers(liveRawTriggers.Load()) }

type rawGyroReading struct {
	d0, d1, d2 float32
	timestamp  uint64
	seq        uint64
}

func readLiveGyro() rawGyroReading {
	seq := liveGyroSeq.Load()
	return rawGyroReading{
		d0:        math.Float32frombits(liveGyro0.Load()),
		d1:        math.Float32frombits(liveGyro1.Load()),
		d2:        math.Float32frombits(liveGyro2.Load()),
		timestamp: liveGyroTS.Load(),
		seq:       seq,
	}
}

// calibrationWantsGyro reports whether the calibration & diagnostics dialog
// needs the controller's gyroscope enabled even if the current profile has
// gyro mapped to Off. Call from session.configureGyro().
func calibrationWantsGyro() bool {
	return calibrationGyroNeeded.Load()
}

// recordInputTimestamp records a real controller event timestamp (nanoseconds)
// for input rate and gap diagnostics. Costs one atomic load when the
// calibration & diagnostics dialog is closed.
func recordInputTimestamp(ts uint64) {
	if ts == 0 || !calibrationActive.Load() {
		return
	}
	diagState.mu.Lock()
	diagState.tracker.add(ts)
	diagState.mu.Unlock()
}

// publishLiveGyro publishes a raw SDL gyroscope sample for live calibration
// visualization and bias sampling. Costs one atomic load when closed.
func publishLiveGyro(d0, d1, d2 float32, sensorTS uint64) {
	if !calibrationActive.Load() {
		return
	}
	liveGyro0.Store(math.Float32bits(d0))
	liveGyro1.Store(math.Float32bits(d1))
	liveGyro2.Store(math.Float32bits(d2))
	liveGyroTS.Store(sensorTS)
	liveGyroSeq.Add(1)

	if diagState.mu.TryLock() {
		if diagState.gyro.active {
			diagState.gyro.addSample(d0, d1, d2)
		}
		diagState.mu.Unlock()
	}
}

func startCalibrationSession(wantGyro bool) {
	diagState.mu.Lock()
	diagState.tracker.reset()
	diagState.gyro = gyroCalibrator{}
	diagState.gyroDone = false
	diagState.gyroRes = gyroBiasResult{}
	diagState.mu.Unlock()
	calibrationActive.Store(true)
	calibrationGyroNeeded.Store(wantGyro)
	wakeTest()
}

func stopCalibrationSession() {
	calibrationGyroNeeded.Store(false)
	calibrationActive.Store(false)
	diagState.mu.Lock()
	diagState.gyro.active = false
	diagState.mu.Unlock()
	wakeTest()
}

func resetInputDiagnostics() {
	diagState.mu.Lock()
	diagState.tracker.reset()
	diagState.mu.Unlock()
	if m := editorMeter.Load(); m != nil {
		m.resetDiagStats()
	}
}

func readInputDiagnostics(nowTS uint64) inputDiagSnapshot {
	diagState.mu.Lock()
	snap := diagState.tracker.snapshot(nowTS)
	diagState.mu.Unlock()
	return snap
}

func beginGyroBiasSampling(now time.Time, window time.Duration) {
	seq := liveGyroSeq.Load()
	diagState.mu.Lock()
	diagState.gyro.start(now, window, seq)
	diagState.gyroDone = false
	diagState.gyroRes = gyroBiasResult{}
	diagState.mu.Unlock()
}

func cancelGyroBiasSampling() {
	diagState.mu.Lock()
	diagState.gyro.active = false
	diagState.mu.Unlock()
}

func pollGyroBiasSampling(now time.Time) (active bool, progress float64, samples int, done bool, res gyroBiasResult) {
	diagState.mu.Lock()
	defer diagState.mu.Unlock()
	if !diagState.gyro.active {
		return false, 0, 0, diagState.gyroDone, diagState.gyroRes
	}
	if diagState.gyro.done(now) {
		res = diagState.gyro.finish()
		diagState.gyroDone = true
		diagState.gyroRes = res
		return false, 1, res.Samples, true, res
	}
	return true, diagState.gyro.progress(now), diagState.gyro.samples, false, gyroBiasResult{}
}
