package standalone

import (
	"context"
	"fmt"
	"log/slog"
	"math"
	"path/filepath"
	"runtime"
	"sync"
	"sync/atomic"
	"time"

	"github.com/Alia5/VIIPER/device/xbox360"
	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/helper"
	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/input/viiperdevice"
	"padrelay.local/padrelay/sdl"
)

const (
	attachRetry   = 3 * time.Second
	attachTimeout = 12 * time.Second
	profilePoll   = 250 * time.Millisecond
	hotplugPoll   = 75 * time.Millisecond
)

// With no SDL window, SDL_WaitEvent pumps devices every millisecond. Only
// use that path for live input or a timed action. While disconnected, check
// for hotplug less often and wake immediately on a tray or shutdown request.
type controllerEvents struct {
	sdl.GamepadEventBuffer
	notification sdl.EventType
	changed      chan struct{}
	idle         *time.Timer
}

func (e *controllerEvents) wake() {
	sdl.PushUserEvent(e.notification)
	select {
	case e.changed <- struct{}{}:
	default:
	}
}

func (e *controllerEvents) next(connected bool, timeout time.Duration) (sdl.Event, error) {
	if ev, ok := e.Poll(); ok {
		return ev, nil
	}
	if connected || timeout > 0 {
		// Finish each queued SDL burst without interruption. Before this
		// locked thread blocks in C, give a newly woken Xbox reader a
		// chance to run even when only one Go worker is available.
		runtime.Gosched()
		return e.Wait(timeout)
	}
	if e.idle == nil {
		e.idle = time.NewTimer(hotplugPoll)
	} else {
		e.idle.Reset(hotplugPoll)
	}
	select {
	case <-e.changed:
		e.idle.Stop()
	case <-e.idle.C:
	}
	return nil, nil
}

type attachResult struct {
	physical *input.Device
	id       sdl.GamepadID
	virtual  *viiperdevice.Device
	err      error
}

type session struct {
	group        *controllerGroup
	slot         int
	outputStatus uint32
	dirty        bool
	deadline     time.Time
	meter        *signalMeter
	battery      batteryMonitor
	warnBattery  func(int)
	bridge       input.ViiperBridge
	wake         func()

	profiles profileSet
	active   int
	engine   engine

	device       *input.Device
	id           sdl.GamepadID
	attach       chan attachResult
	cancelAttach context.CancelFunc
	nextAttach   time.Time
	workers      sync.WaitGroup

	last                      report
	sent                      xbox360.InputState
	haveSent                  bool
	editing                   bool
	calibratingGyro           bool
	returnButtons, returnHeld uint64
	live                      liveState
	test                      *testRun
	lastSet                   int
}

// Run maps each Steam Controller to its own virtual Xbox controller. It
// runs on the SDL thread and starts the tray after initializing input.
func Run(parent context.Context, cfg *config.Viiper, startTray func(edit func(), releaseEditor func(switching bool) bool, updates <-chan struct{}, trayClosed func())) error {
	// Keep unrelated gamepads (including our own Xbox outputs) out of
	// Standalone's SDL event pump. This is local to the PadRelay process.
	if err := sdl.SetHint(sdl.HintGamecontrollerIgnoreDevicesExcept, standaloneControllers); err != nil {
		slog.Debug("Using the existing SDL gamepad filter", "error", err)
	}
	for _, hint := range []sdl.Hint{sdl.HintJoystickHIDAPI, sdl.HintJoystickHIDAPISteam, sdl.HintJoystickAllowBackgroundEvents} {
		if err := sdl.SetHint(hint, "1"); err != nil {
			return fmt.Errorf("set SDL hint %s: %w", hint, err)
		}
	}
	if err := sdl.Init(sdl.InitFlagGamepad); err != nil {
		return fmt.Errorf("initialize SDL controller input: %w", err)
	}
	defer sdl.Quit()

	event, err := sdl.RegisterUserEvent()
	if err != nil {
		return err
	}
	events := controllerEvents{notification: event, changed: make(chan struct{}, 1)}
	wake := events.wake
	dataDir, err := helper.GetDataDir()
	if err != nil {
		return err
	}
	path := filepath.Join(dataDir, profilesFile)
	profiles, err := loadProfiles(path)
	if err != nil {
		slog.Warn("Could not load Standalone profiles", "error", err)
		profiles = profileSet{Default: newProfile("")}
	}

	ctx, cancel := context.WithCancel(parent)
	defer cancel()
	bridge, stopBridge, err := input.NewViiperBridge(ctx, cfg, nil)
	if err != nil {
		return err
	}
	defer stopBridge()
	stopWake := context.AfterFunc(ctx, wake)
	defer stopWake()

	controllers := newControllerGroup(ctx, bridge, wake, profiles)
	defer func() {
		cancel()
		controllers.close()
	}()

	var open, minimized, trayClosed atomic.Bool
	var edited atomic.Pointer[profileSet]
	setTestWake(wake)
	defer setTestWake(nil)
	updates := make(chan struct{}, 1)
	showEditor := func(game string, fromPad bool) {
		if ctx.Err() != nil || trayClosed.Load() {
			return
		}
		if !open.CompareAndSwap(false, true) {
			if hwnd := liveEditor.Load(); hwnd != 0 {
				if iconic, _, _ := user32.NewProc("IsIconic").Call(hwnd); iconic != 0 {
					if fromPad {
						restoreGame.Store(&game)
					}
					user32.NewProc("ShowWindowAsync").Call(hwnd, 9)
				}
				if popup, _, _ := user32.NewProc("GetLastActivePopup").Call(hwnd); popup != 0 {
					hwnd = popup
				}
				user32.NewProc("SetForegroundWindow").Call(hwnd)
			}
			return
		}
		wake()
		go func() {
			defer func() {
				minimized.Store(false)
				open.Store(false)
				wake()
			}()
			current, err := loadEditorProfiles(path, func(recovered profileSet) {
				snapshot := recovered.clone()
				edited.Store(&snapshot)
			})
			if err == errBackupRecoveryCancelled {
				return
			}
			if err != nil {
				profileError(0, err)
				return
			}
			err = editProfiles(ctx, current, current.profileIndex(game), updates, func(down bool) {
				if minimized.Swap(down) != down {
					wake()
				}
			}, func(updated profileSet) error {
				if err := updated.save(path); err != nil {
					return err
				}
				// The editor can stay open and mutate its maps after Save.
				snapshot := updated.clone()
				edited.Store(&snapshot)
				return nil
			})
			if err != nil {
				profileError(0, err)
			}
		}()
	}
	// Restoring an existing window may wait for the Windows UI thread.
	controllers.openEditor = func() {
		// Capture the active game's identity before focus moves to PadRelay.
		rememberPlayWindow()
		go showEditor(controllers.profiles.at(controllers.selectedProfile()).Executable, true)
	}
	controllers.minimizeEditor = func() {
		if hwnd := liveEditor.Load(); hwnd != 0 {
			postMessage.Call(hwnd, wmReturnToPlay, 0, 0)
		}
	}
	startTray(func() { showEditor("", false) }, func(switching bool) bool {
		// Runs on the tray goroutine. The prompt itself runs on the editor's
		// UI thread, so the input loop keeps relaying while it is open.
		if !open.Load() {
			return true
		}
		hwnd := liveEditor.Load()
		if hwnd == 0 {
			return true
		}
		result, _, _ := sendMessage.Call(hwnd, wmAskLeave, uintptr(truth(switching)), 0)
		return result != leaveCancel
	}, updates, func() {
		// An external window close can remove the tray without cancelling
		// the app. Use the editor's usual close prompt for any unsaved work.
		trayClosed.Store(true)
		if hwnd := liveEditor.Load(); hwnd != 0 {
			postMessage.Call(hwnd, wmClose, 0, 0)
		}
		wake()
	})

	slog.Info("Standalone mode started; waiting for Steam Controller")
	checkStartupHealth()
	controllers.findControllers(0)
	for ctx.Err() == nil {
		if trayClosed.Load() && !open.Load() {
			return nil
		}
		now := time.Now()
		currentlyEditing := open.Load() && !minimized.Load()
		// Use the most recent saved snapshot when play resumes. Closing
		// a later unsaved draft must leave this saved snapshot intact.
		var saved *profileSet
		if !currentlyEditing {
			saved = edited.Swap(nil)
		}
		controllers.setEditing(currentlyEditing, saved)
		next := controllers.advance(ctx, now)
		var wait time.Duration
		if !next.IsZero() {
			wait = max(time.Millisecond, time.Until(next)+time.Millisecond-1)
		}
		event, err := events.next(controllers.count != 0, wait)
		if err != nil {
			return fmt.Errorf("wait for controller events: %w", err)
		}
		controllers.handleEvent(event)
	}
	return nil
}

func (s *session) selected() bool {
	return s.group == nil || s.slot == s.group.selected
}

func (s *session) setOutputStatus(status uint32) {
	failedChanged := (s.outputStatus == outputUnavailable) != (status == outputUnavailable)
	s.outputStatus = status
	if s.selected() {
		publishOutputStatus(status)
	}
	if failedChanged && s.group != nil && s.device != nil && s.group.count > 1 {
		s.group.publishPlayers()
	}
}

func (s *session) handleEvent(ev sdl.Event) bool {
	switch e := ev.(type) {
	case *sdl.GamepadButtonEvent:
		if idx, ok := sdlSource[sdl.GamepadButton(e.Button)]; ok && s.accepts(e.Which) {
			if s.editing && s.returnButtons != 0 {
				s.returnButton(idx, e.Down)
			}
			if s.editing && s.selected() {
				s.live.buttons = setLiveBit(s.live.buttons, uint64(1)<<idx, e.Down)
				s.live.publish()
			}
			if m := s.inputMapper(e.Timestamp); m != nil {
				m.setButton(idx, e.Down, time.Now())
			}
			return true
		}
	case *sdl.GamepadAxisEvent:
		if s.accepts(e.Which) {
			axis := sdl.GamepadAxis(e.Axis)
			if s.editing && s.selected() {
				s.live.setAxis(axis, e.Value)
				s.live.publish()
			}
			if m := s.inputMapper(e.Timestamp); m != nil {
				m.setAxis(axis, e.Value, time.Now())
			}
			return true
		}
	case *sdl.GamepadCapSenseEvent:
		if idx, ok := touchSource[e.Sensor]; ok && s.accepts(e.Which) {
			s.live.capsense = setLiveBit(s.live.capsense, uint64(1)<<idx, e.Down)
			if s.editing && s.selected() {
				s.live.publish()
			}
			if m := s.inputMapper(e.Timestamp); m != nil {
				m.setButton(idx, e.Down, time.Now())
			}
			return true
		}
	case *sdl.GamepadTouchpadEvent:
		if s.accepts(uint32(e.Which)) && e.Touchpad >= 0 && e.Touchpad <= 1 && e.Finger == 0 {
			touching := e.Type != sdl.EventTypeGamepadTouchpadUp
			if s.editing && s.selected() {
				s.live.setPad(int(e.Touchpad), touching, e.X, e.Y)
				s.live.publish()
			}
			if m := s.inputMapper(e.Timestamp); m != nil {
				m.setPad(int(e.Touchpad), touching,
					vector{float64(e.X)*2 - 1, float64(e.Y)*2 - 1}, time.Now())
			}
			return true
		}
	case *sdl.GamepadSensorEvent:
		if s.accepts(e.Which) && sdl.SensorType(e.Sensor) == sdl.SensorTypeGyroscope {
			if s.editing && s.selected() {
				publishLiveGyro(e.Data0, e.Data1, e.Data2, e.SensorTimestamp)
			}
			if m := s.inputMapper(e.Timestamp); m != nil {
				m.setGyro(vector{-float64(e.Data1), -float64(e.Data0)}, e.SensorTimestamp, time.Now())
			}
			return true
		}
	case *sdl.JoyBatteryEvent:
		if s.accepts(e.Which) {
			s.recordBattery(e.Timestamp, int(e.State), int(e.Percent))
			return true
		}
	}
	return false
}

func (s *session) accepts(id uint32) bool {
	return s.device != nil && uint32(s.id) == id
}

func (s *session) openController(id sdl.GamepadID) bool {
	if s.device != nil {
		return false
	}
	vendor, product := sdl.GetGamepadVendorForID(id), sdl.GetGamepadProductForID(id)
	if !isSteamController(vendor, product) {
		slog.Debug("Ignoring other controller in Standalone mode", "id", id, "name", sdl.GetGamepadNameForID(id),
			"vendor", fmt.Sprintf("%04X", vendor), "product", fmt.Sprintf("%04X", product))
		return false
	}
	pad, err := sdl.OpenGamepad(id)
	if err != nil {
		slog.Warn("Could not open the Steam Controller", "error", err)
		return false
	}
	s.device, s.id = &input.Device{RealGamepad: pad}, id
	s.setOutputStatus(outputStarting)
	s.nextAttach = time.Now()
	s.resetProfile(s.active)
	if s.editing {
		s.armEditorReturn(s.engine.buttons)
	}
	slog.Info("Opened Steam Controller directly", "vendor", fmt.Sprintf("%04X", pad.Vendor()),
		"product", fmt.Sprintf("%04X", pad.Product()), "id", id)
	return true
}

const standaloneControllers = "0x28de/0x1302,0x28de/0x1303,0x28de/0x1304"

func isSteamController(vendor, product uint16) bool {
	return vendor == 0x28de && (product == 0x1302 || product == 0x1303 || product == 0x1304)
}

func (s *session) closeDevice() {
	s.detachTest()
	s.stopMeter()
	s.battery = batteryMonitor{}
	s.publish(report{})
	if s.cancelAttach != nil {
		s.cancelAttach()
	}
	if s.device != nil {
		s.device.Lock()
		s.device.Close()
		s.device.Unlock()
		s.device = nil
	}
	s.haveSent = false
	s.dirty, s.deadline = false, time.Time{}
	s.nextAttach = time.Time{}
	s.live = liveState{}
	s.lastSet = 0
	s.setOutputStatus(outputReady)
	if s.selected() {
		publishLive(0)
	}
	s.engine = engine{}
}

func (s *session) pollOutput(ctx context.Context, now time.Time) {
	select {
	case result := <-s.attach:
		s.cancelAttach = nil
		if s.device == nil || result.id != s.id || result.physical != s.device {
			if result.virtual != nil {
				_ = result.virtual.Close()
			}
		} else if result.err != nil || result.virtual == nil {
			if s.outputStatus != outputUnavailable {
				slog.Warn("Could not create the virtual Xbox controller. Retrying.", "error", result.err)
			}
			s.setOutputStatus(outputUnavailable)
			s.nextAttach = now.Add(attachRetry)
		} else {
			s.device.Lock()
			s.device.SetViiperDevice(result.virtual)
			s.device.Unlock()
			s.haveSent, s.dirty = false, true
			s.setOutputStatus(outputReady)
			slog.Info("Standalone virtual Xbox controller ready")
			s.workers.Add(1)
			go func(virtual *viiperdevice.Device) {
				defer s.workers.Done()
				select {
				case <-ctx.Done():
				case <-virtual.DeviceCtx.Done():
					s.wake()
				}
			}(result.virtual)
		}
	default:
	}
	if s.device == nil || s.cancelAttach != nil {
		return
	}
	if virtual := s.device.ViiperDevice; virtual != nil {
		if !virtual.IsClosed() {
			return
		}
		if s.nextAttach.IsZero() {
			s.setOutputStatus(outputStarting)
			s.nextAttach = now.Add(attachRetry)
		}
	}
	if s.nextAttach.IsZero() || now.Before(s.nextAttach) {
		return
	}
	s.nextAttach = time.Time{}
	id, physical := s.id, s.device
	attachCtx, cancel := context.WithTimeout(ctx, attachTimeout)
	s.cancelAttach = cancel
	created, failed := s.bridge.CreateDevice(attachCtx, id, string(viiperdevice.DeviceTypeXbox360))
	s.workers.Add(1)
	go func() {
		defer s.workers.Done()
		defer cancel()
		var result attachResult
		result.id, result.physical = id, physical
		select {
		case result.virtual = <-created:
		case result.err = <-failed:
		case <-attachCtx.Done():
			// The bridge owns the device until we receive it. A timed-out
			// attempt still needs to clear cancelAttach and schedule a retry.
			if ctx.Err() != nil {
				return
			}
			result.err = attachCtx.Err()
		}
		// Only one attempt is outstanding. Shutdown drains this buffered
		// result after the workers stop, including a device won in a race.
		s.attach <- result
		s.wake()
	}()
}

func (s *session) resetProfile(index int) {
	s.dirty, s.deadline = true, time.Time{}
	s.publish(report{})
	s.lastSet = 0
	s.active = index
	s.engine = newEngineWithCalibration(*s.profiles.at(index), s.profiles.Calibration[s.slot])
	if s.device == nil {
		return
	}
	s.device.ReduceGameVibration(s.profiles.at(index).GameRumbleReduction)
	pad := s.device.RealGamepad
	for i := range s.engine.raw {
		s.engine.raw[i] = pad.GetAxis(sdl.GamepadAxis(i))
	}
	if !s.editing {
		s.engine.restoreModifiers(pad, s.live.capsense, time.Now())
	}
	s.configureGyro()
}

type modifierReader interface {
	GetButton(sdl.GamepadButton) bool
	GetTouchpadFinger(touchpad, finger int) (ok, down bool, x, y, pressure float32)
}

// Restore a fresh gameplay engine after editing or changing foreground games.
// An input already held can activate a momentary set. It is never a new
// press for a toggle or a tap to send when the player finally lets go.
func (e *engine) restoreModifiers(pad modifierReader, capsense uint64, now time.Time) {
	held := capsense
	for button, idx := range sdlSource {
		if bit := uint64(1) << idx; e.modifierMask&bit != 0 && pad.GetButton(button) {
			held |= bit
		}
	}
	for side, stages := range triggerInputs {
		// Resuming a profile should never turn an old gesture into a
		// desktop key, a mouse movement, or a new trigger stage.
		if ok, down, _, _, _ := pad.GetTouchpadFinger(side, 0); ok && down {
			held |= livePadTouch[side]
			e.waitForNeutral[leftPad+side] = true
		}
		// Like setAxis, use the base thresholds even if a set overrides them.
		a := e.layouts[0].axis[leftTrigger+side]
		e.waitForNeutral[leftTrigger+side] = int(e.raw[4+side])*100 >= max(1, a.softThreshold()-3)*math.MaxInt16
		for i, threshold := range [2]int{a.softThreshold(), a.Threshold} {
			if threshold > 0 && int(e.raw[4+side])*100 >= threshold*math.MaxInt16 {
				held |= uint64(1) << stages[i]
			}
		}
	}
	e.held = held & e.modifierMask
	e.consumed = e.held
	for i := range e.switches {
		s := &e.switches[i]
		if !s.latch && e.held&s.mask == s.mask {
			s.armed, s.due = true, now.Add(s.delay)
		}
	}
	e.updateSwitches(now)
	for i := leftStick; i <= rightStick; i++ {
		target := e.axis[i].Target
		e.waitForNeutral[i] = (target == targetDPad || target == targetMouse) && !e.centered(i)
	}
}

func (s *session) configureGyro() {
	s.calibratingGyro = s.editing && s.selected() && calibrationWantsGyro()
	pad := s.device.RealGamepad
	if pad != nil && pad.HasSensor(sdl.SensorTypeGyroscope) {
		want := s.calibratingGyro || !s.editing && s.engine.usesGyro() || s.editing && s.test != nil && s.test.usesGyro()
		if pad.SensorEnabled(sdl.SensorTypeGyroscope) != want && !pad.SetSensorEnabled(sdl.SensorTypeGyroscope, want) {
			slog.Warn("Could not change Steam Controller gyro reporting", "enabled", want)
		}
	}
}

func (s *session) publish(out report) {
	if s.device != nil {
		if virtual := s.device.ViiperDevice; virtual != nil && !virtual.IsClosed() && (!s.haveSent || s.sent != out.pad) {
			s.sent, s.haveSent = out.pad, true
			*virtual.State() = &s.sent
			virtual.QueueStateSend()
		}
	}
	previous := s.last
	s.last = out
	if previous.keys != out.keys || previous.mouse != out.mouse {
		if s.group != nil {
			s.group.mergeDesktop()
		} else {
			updateKeyboardMouse(previous, out)
		}
	}
}
