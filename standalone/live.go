package standalone

import (
	"sync/atomic"

	"padrelay.local/padrelay/sdl"
)

// The SDL thread publishes a single consistent snapshot for the editor.
// The remaining bits are indexed by sourceIndex.
const liveConnected = uint64(1) << 63

var liveSnapshot atomic.Uint64
var liveEditor atomic.Uintptr
var livePosition atomic.Uint64
var livePending atomic.Bool
var liveSticks atomic.Uint32

// Physical input and the virtual controller can become available at different
// times. A failed virtual attachment must not disable local mapping tests.
const (
	outputReady uint32 = iota
	outputStarting
	outputUnavailable
)

var liveOutput atomic.Uint32

func publishOutputStatus(state uint32) {
	if liveOutput.Swap(state) != state {
		requestLiveRefresh()
	}
}

func axisPercent(raw int16) int8 {
	n := int(raw) * 100
	if n < 0 {
		return int8((n - 16383) / 32767)
	}
	return int8((n + 16383) / 32767)
}

func stickAtRest(x, y int16) bool {
	return x > -1200 && x < 1200 && y > -1200 && y < 1200
}

// Quantize only the preview, never the reports sent to a game. Ignore
// neutral jitter so an untouched stick doesn't keep repainting the map.
func stickPose(axes [6]int16) uint32 {
	var packed uint32
	for i := 0; i < 4; i += 2 {
		// Only suppress noise when the whole stick is centered. Clipping
		// each component separately creates a hitch at the cardinal axes.
		if stickAtRest(axes[i], axes[i+1]) {
			continue
		}
		for k := i; k < i+2; k++ {
			packed |= uint32(byte(axisPercent(axes[k]))) << (k * 8)
		}
	}
	return packed
}
func stickDeflection(packed uint32, side int) (x, y float64) {
	xy := packed >> (side * 16)
	return float64(int8(xy)) * .01, float64(int8(xy>>8)) * .01
}

const wmLiveInput = 0x8000 + 47

// Post only on changes. The dialog reads the latest state even if a burst of
// messages arrived while a photo was being decoded.
func publishLive(state uint64) {
	if state == 0 {
		clearRawTelemetry()
	}
	publishSample(state, 0, 0)
}

func publishSample(state, position uint64, sticks uint32) {
	previous := liveSnapshot.Load()
	if previous == state && livePosition.Load() == position && liveSticks.Load() == sticks {
		return
	}
	// The picture needs only the latest pose. A shortcut can start and end
	// entirely between two repaints, so keep its edges before waking the UI.
	if (previous^state)&(shortcutButtons|liveConnected) != 0 {
		if q := armedShortcut.Load(); q != nil {
			q.record(previous, state)
		}
	}
	liveSticks.Store(sticks)
	livePosition.Store(position)
	liveSnapshot.Store(state)
	requestLiveRefresh()
}
func requestLiveRefresh() {
	if hwnd := liveEditor.Load(); hwnd != 0 && !livePending.Swap(true) {
		postMessage.Call(hwnd, wmLiveInput, 0, 0)
	}
}

func liveInputs() (mask uint64, connected bool) {
	state := liveSnapshot.Load()
	return state &^ liveConnected, state&liveConnected != 0
}

type liveState struct {
	buttons, capsense, motion uint64
	pads                      [2]uint64
	points                    [2]uint16
	fingers                   [2]vector
	axes                      [6]int16
}

func (l *liveState) publish() {
	publishRawAxes(l.axes)
	mask, position, sticks := l.pose()
	publishSample(liveConnected|mask, position, sticks)
}

func (l *liveState) pose() (mask, position uint64, sticks uint32) {
	mask = l.buttons | l.capsense | l.motion | l.pads[0] | l.pads[1]
	position = uint64(l.points[0]) | uint64(l.points[1])<<16
	for i := range 2 {
		position |= uint64(axisPercent(max(0, l.axes[4+i]))) << (32 + 8*i)
	}
	return mask, position, stickPose(l.axes)
}

func setLiveBit(mask, bit uint64, down bool) uint64 {
	if down {
		return mask | bit
	}
	return mask &^ bit
}

type liveAxis struct {
	bit          uint64
	start, count int
}

var (
	liveLeftStick    = liveAxis{1 << sourceIndex["ls-touch"], int(sdl.GamepadAxisLeftX), 2}
	liveRightStick   = liveAxis{1 << sourceIndex["rs-touch"], int(sdl.GamepadAxisRightX), 2}
	liveLeftTrigger  = liveAxis{1 << sourceIndex["lt"], int(sdl.GamepadAxisLeftTrigger), 1}
	liveRightTrigger = liveAxis{1 << sourceIndex["rt"], int(sdl.GamepadAxisRightTrigger), 1}
)

func (l *liveState) setAxis(axis sdl.GamepadAxis, value int16) {
	var part liveAxis
	switch axis {
	case sdl.GamepadAxisLeftX, sdl.GamepadAxisLeftY:
		part = liveLeftStick
	case sdl.GamepadAxisRightX, sdl.GamepadAxisRightY:
		part = liveRightStick
	case sdl.GamepadAxisLeftTrigger:
		part = liveLeftTrigger
	case sdl.GamepadAxisRightTrigger:
		part = liveRightTrigger
	default:
		return
	}
	l.axes[axis] = value
	// A small fixed deadzone and hysteresis keep a neutral stick from
	// flickering regardless of the mapping currently being edited.
	const engage, release int16 = 2621, 1966 // 8% and 6% of full travel
	threshold := engage
	if l.motion&part.bit != 0 {
		threshold = release
	}
	var down bool
	for _, component := range l.axes[part.start : part.start+part.count] {
		if component >= threshold || (part.count == 2 && component <= -threshold) {
			down = true
			break
		}
	}
	l.motion = setLiveBit(l.motion, part.bit, down)
}

var livePadTouch = [2]uint64{1 << sourceIndex["lpad-touch"], 1 << sourceIndex["rpad-touch"]}
var livePadClick = [2]int{sourceIndex["lpad-click"], sourceIndex["rpad-click"]}

func (l *liveState) setPad(index int, touching bool, x, y float32) {
	l.pads[index] = setLiveBit(0, livePadTouch[index], touching)
	// A draft test can start midway through a touch. Seed the mapper with
	// the original coordinates, not the rounded percentages used to draw it.
	l.fingers[index] = vector{float64(x)*2 - 1, float64(y)*2 - 1}
	l.points[index] = 0
	if touching {
		pct := func(v float32) uint16 { return uint16(min(100, max(0, int(v*100+.5)))) }
		l.points[index] = pct(x) | pct(y)<<8
	}
}

func (l *liveState) start(pad *sdl.Gamepad) {
	// Capacitive contact has already been tracked as SDL events. Sample
	// the other sources once so an input held while opening is visible.
	*l = liveState{capsense: l.capsense}
	for button, index := range sdlSource {
		l.buttons = setLiveBit(l.buttons, uint64(1)<<index, pad.GetButton(button))
	}
	for i := range l.axes {
		axis := sdl.GamepadAxis(i)
		l.setAxis(axis, pad.GetAxis(axis))
	}
	for index := range min(len(l.pads), pad.NumTouchpads()) {
		ok, touching, x, y, _ := pad.GetTouchpadFinger(index, 0)
		l.setPad(index, ok && touching, x, y)
	}
	l.publish()
}
