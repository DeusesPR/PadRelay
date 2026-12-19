package padrelay

import (
	"context"
	"log/slog"
	"os"
	"os/exec"
	"os/signal"
	"strings"
	"sync/atomic"
	"syscall"
	"time"

	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/diagnose"
	"padrelay.local/padrelay/event"
	"padrelay.local/padrelay/helper"
	"padrelay.local/padrelay/input"
	"padrelay.local/padrelay/input/steaminputbindings"
	"padrelay.local/padrelay/sdl"
	"padrelay.local/padrelay/settings"
	"padrelay.local/padrelay/setup"
	"padrelay.local/padrelay/standalone"
	"padrelay.local/padrelay/steam"
	"padrelay.local/padrelay/tray"
)

// SetupRestartedEnv is set on the process PadRelay starts after creating the marker.
const SetupRestartedEnv = "PADRELAY_SETUP_RESTARTED"

type PadRelay struct {
	config.RunMisc             `embed:""`
	config.ControllerEmulation `embed:""`
	config.KbMEmuation         `embed:""`
	config.Viiper              `embed:"" prefix:"viiper."`
	config.Window              `embed:"" prefix:"window."`
	config.Steam               `embed:"" prefix:"steam."`
	OpenEditor                 bool `help:"Open or bring forward the Standalone controller editor"`
	AfterUpdate                bool `help:"Show major release notice after an automatic update"`

	lastRenderTime      time.Time
	targetFrameDuration time.Duration

	// overlay is nil or unknown until a Steam overlay state source calls
	// SetOpen; in that case the window keeps rendering at the full rate.
	overlay *overlayGate
}

func (s *PadRelay) Run(cfg config.Global, st settings.Settings) error {
	if cfg.Diagnose {
		return diagnose.Run(&s.Steam, s.NoSteam || st.Standalone)
	}
	return s.launch(st, cfg.Marker, os.Args[1:], instanceName, s.runStandalone, s.runSteamInput)
}

type appSession struct {
	instance          *appInstance
	stop              context.CancelFunc
	restart           atomic.Bool
	restartForSetup   atomic.Bool
	openStandalone    atomic.Bool
	launchedViaSteam  bool
	restartedForSetup bool
}

type runMode func(context.Context, settings.Settings, *appSession) error

// The Start menu and Windows sign-in share --steam.wait-for-login. Keep
// Steam setup and its login wait inside the Steam Input runner.
func (s *PadRelay) launch(st settings.Settings, marker bool, args []string, name string, direct, steamInput runMode) error {
	restartedForSetup := os.Getenv(SetupRestartedEnv) == "1"
	_ = os.Unsetenv(SetupRestartedEnv)
	// Keep the original process environment. Steam mode sets SDL filters
	// and marker identifiers which must not leak into the Standalone editor.
	launchEnv := os.Environ()
	launchedViaSteam, _ := steam.LaunchedViaSteam()
	activate, restartArgs := s.launchArgs(args, marker || launchedViaSteam, restartedForSetup)
	instance, err := acquireInstance(name, activate, allowTrayForeground)
	if err != nil {
		slog.Error("Could not check for a running PadRelay instance", "error", err)
		return err
	}
	if instance == nil {
		slog.Info("PadRelay is already running, exiting")
		return nil
	}
	ctx, stop := context.WithCancel(context.Background())
	app := &appSession{
		instance: instance, stop: stop,
		launchedViaSteam: launchedViaSteam, restartedForSetup: restartedForSetup,
	}
	defer func() {
		instance.close()
		if app.restart.Load() || app.restartForSetup.Load() {
			if app.openStandalone.Load() {
				restartArgs = standaloneArgs(restartArgs)
				launchEnv = append(launchEnv, "SteamAppId=0")
			}
			if err := relaunch(app.restartForSetup.Load() && !app.openStandalone.Load(), restartArgs, launchEnv); err != nil {
				slog.Error("Failed to restart PadRelay", "error", err)
			}
		}
	}()
	sigCh := make(chan os.Signal, 1)
	signal.Notify(sigCh, os.Interrupt, syscall.SIGTERM)
	defer signal.Stop(sigCh)
	go func() {
		select {
		case sig := <-sigCh:
			slog.Warn("Shutting down: received signal", "signal", sig.String())
			stop()
		case <-ctx.Done():
		}
	}()
	defer stop()
	if st.Standalone {
		return direct(ctx, st, app)
	}
	return steamInput(ctx, st, app)
}

func (s *PadRelay) runStandalone(ctx context.Context, st settings.Settings, app *appSession) error {
	logDir, _ := helper.GetDataDir()
	return standalone.Run(ctx, &s.Viiper, func(edit func(), releaseEditor func(bool) bool, updates <-chan struct{}, trayClosed func()) {
		var switching atomic.Bool
		tray.Run(ctx, tray.Options{
			Context: &cmd.Context{
				QuitFn: app.stop,
				RestartFn: func() {
					app.restart.Store(true)
					app.stop()
				},
			},
			Settings: st, SettingsPath: mustSettingsPath(), LogDir: logDir, OpenProfiles: edit, PlayerProfiles: standalone.ShowPlayerProfiles,
			UpdateRequests:  updates,
			UpdateAvailable: standalone.NotifyUpdate,
			NextAvailable:   standalone.NotifyNext,
			AnnounceNext:    s.AfterUpdate,
			SetupQuit:       app.instance.setupQuit,
			TrayClosed:      trayClosed,
			ReleaseEditor: func(changeMode bool) bool {
				if changeMode {
					switching.Store(true)
				}
				allow := releaseEditor(changeMode)
				if changeMode && !allow {
					switching.Store(false)
				}
				return allow
			},
			PrepareSteamInput: func(ctx context.Context) (bool, error) {
				defer switching.Store(false)
				return prepareSteamInput(ctx, setup.RealSteamControl{Config: &s.Steam}, standalone.ConfirmSteamInput)
			},
		})
		app.instance.listen(ctx, func() {
			if !switching.Load() {
				edit()
			}
		})
	})
}

func (s *PadRelay) runSteamInput(ctx context.Context, st settings.Settings, app *appSession) error {
	cmdCtx := &cmd.Context{
		QuitFn: func() {
			slog.Warn("Shutting down: quit requested")
			app.stop()
		},
		RestartFn: func() {
			slog.Warn("Shutting down: restart requested")
			app.restart.Store(true)
			app.stop()
		},
		Config: &cmd.SessionConfig{
			RunMisc:             &s.RunMisc,
			ControllerEmulation: &s.ControllerEmulation,
			KbMEmuation:         &s.KbMEmuation,
			Viiper:              &s.Viiper,
			Window:              &s.Window,
			Steam:               &s.Steam,
		},
	}

	st.ControllerType = s.DefaultControllerType
	st.GyroPassthrough = s.GyroPassthrough
	st.Overlay = s.Fullscreen
	logDir, _ := helper.GetDataDir()
	t := tray.Run(ctx, tray.Options{
		Context:      cmdCtx,
		Settings:     st,
		SettingsPath: mustSettingsPath(),
		AnnounceNext: s.AfterUpdate,
		SetupQuit:    app.instance.setupQuit,
		OpenStandalone: func() {
			app.openStandalone.Store(true)
			cmdCtx.RestartFn()
		},
		SetOverlay: func(enabled bool) { s.setOverlay(cmdCtx, enabled) },
		RestartSteam: func(ctx context.Context) error {
			return setup.RestartSteam(ctx, setup.RealSteamControl{Config: &s.Steam}, setup.DefaultRestartTimings())
		},
		LogDir: logDir,
	})

	app.instance.listen(ctx, t.Activate)
	if !s.NoSteam && !app.launchedViaSteam && !steam.ClientRunning() {
		// The saved mode is never consent to start a closed Steam client.
		// Keep the recovery path and update checks alive while it is absent.
		t.SetSteamState(ctx, tray.SteamState{Status: "Waiting for Steam"})
		if !waitForClient(ctx, steam.ClientRunning, time.Second) {
			return nil
		}
	}
	if ctx.Err() != nil {
		return nil
	}
	runCtx, cancel := context.WithCancel(ctx)
	err := s.steamSession(runCtx, app, t, cmdCtx)
	cancel()
	if err != nil && ctx.Err() == nil {
		slog.Error("Steam Input stopped. The tray is still available", "error", err)
		t.SetSteamState(ctx, tray.SteamState{Failed: true, Status: "Steam Input unavailable - open the log folder for details"})
		<-ctx.Done()
	}
	return nil
}

func (s *PadRelay) steamSession(ctx context.Context, app *appSession, t *tray.Tray, cmdCtx *cmd.Context) error {
	defer s.cleanup()

	if s.MaxFPS == 0 {
		s.targetFrameDuration = 0
	} else {
		s.targetFrameDuration = time.Second / time.Duration(s.MaxFPS)
	}

	SetSDLHintEnv()
	SetSDLHints()

	if s.WaitForLogin && !s.NoSteam && !app.launchedViaSteam {
		t.SetSteamState(ctx, tray.SteamState{Status: "Waiting for Steam sign-in"})
		s.waitForSteam(ctx)
		if ctx.Err() != nil {
			return nil
		}
	}

	// First run: make sure the marker shortcut exists. SetMarkerEnv must run
	// before the overlay and SDL are loaded, so a freshly created marker needs
	// a restart of PadRelay itself.
	markerReady := app.launchedViaSteam
	var setupSvc *setup.Setup
	setupPending := false
	status := setup.Result{Outcome: setup.MarkerReady}
	if !s.NoSteam && !app.launchedViaSteam {
		setupSvc = &setup.Setup{Steam: setup.RealSteam{Config: &s.Steam}, AlreadyRestarted: app.restartedForSetup}
		status = setupSvc.Step(ctx)
		if ctx.Err() != nil {
			return nil
		}
		switch status.Outcome {
		case setup.MarkerReady, setup.MarkerCreated:
			// Step already waited for a new shortcut to be visible. At this
			// point neither the overlay nor SDL video has been initialized.
			markerReady = s.applySteamEnv()
			if !markerReady && status.Outcome == setup.MarkerCreated {
				app.restartForSetup.Store(true)
				return nil
			}
		default:
			setupPending = true
		}
	} else if app.launchedViaSteam {
		slog.Info("Launched via Steam")
	}

	window, renderer, err := s.createWindow()
	if err != nil {
		return err
	}
	defer func() {
		renderer.Destroy()
		window.Destroy()
	}()

	UnhookSteamHid()
	for _, f := range []struct {
		flag sdl.InitFlags
		name string
	}{
		{sdl.InitFlagGamepad, "Gamepad"},
		{sdl.InitFlagSensor, "Sensor"},
		{sdl.InitFlagHaptic, "Haptic"},
	} {
		if err := sdl.InitSubSystem(f.flag); err != nil {
			slog.Error("Failed to initialize SDL subsystem", "subsystem", f.name, "error", err)
			return err
		}
	}

	wakeEvent, err := sdl.RegisterUserEvent()
	if err != nil {
		return err
	}
	wake := func() { sdl.PushUserEvent(wakeEvent) }
	s.overlay = newOverlayGate(wake)
	s.overlay.assumeClosed = idleFPSExplicit()
	stopWake := context.AfterFunc(ctx, wake)
	defer stopWake()
	winDispatcher := cmd.NewWindowDispatcher(wake)

	bindingEnforcer := steaminputbindings.NewEnforcer(s.NoSteam)
	eventRouter := event.NewRouter()
	outputs := input.NewOutputTracker()
	deviceStore, deviceStoreClose := input.NewDeviceStore(s.NoSteam, s.GyroPassthrough, outputs)
	viiperBridge, closeViiper, err := input.NewViiperBridge(ctx, &s.Viiper, outputs)
	if err != nil {
		slog.Error("Failed to start VIIPER", "error", err)
		deviceStoreClose()
		return err
	}
	defer closeViiper()
	defer deviceStoreClose()
	if s.KeyboardMouseEmulation && viiperBridge.IsLoopbackAddress() {
		slog.Warn("Keyboard/mouse emulation requires non-loopback VIIPER address; disabling", "viiperAddress", viiperBridge.ResolvedAddressAndPort())
		s.KeyboardMouseEmulation = false
	}

	cmdCtx.WindowDispatcher = winDispatcher
	cmdCtx.DeviceStore = deviceStore
	cmdCtx.ViiperBridge = viiperBridge
	cmdCtx.BindingEnforcer = bindingEnforcer
	closeHandlers := registerEventHandlers(eventRouter, cmdCtx, window)
	defer closeHandlers()

	if markerReady && !s.NoSteam && !s.AllowSteamDesktopLayout {
		go func() {
			// HACK: attempt to workaround possible bug in Steam where inputs might get stuck
			select {
			case <-ctx.Done():
				return
			case <-time.After(2 * time.Second):
			}
			if !steam.ClientRunning() || ctx.Err() != nil {
				return
			}
			if err := bindingEnforcer.ForceOwnAppID(); err != nil {
				slog.Error("Failed to force SteamInput layout", "error", err)
			}
		}()
	}

	if s.Fullscreen || s.KeyboardMouseEmulation {
		s.setOverlay(cmdCtx, true)
	}
	t.SetSteamState(ctx, tray.SteamState{Ready: true, Setup: status})

	if !s.NoSteam {
		go s.watchSteam(ctx, bindingEnforcer, markerReady && !s.AllowSteamDesktopLayout)
		go s.watchOverlay(ctx, cmdCtx)
	}

	if setupPending {
		go func() {
			res := setupSvc.Watch(ctx, 5*time.Second, t.SetSetupResult)
			if ctx.Err() != nil {
				return
			}
			switch res.Outcome {
			case setup.MarkerReady, setup.MarkerCreated:
				slog.Warn("Shutting down: setup finished, restarting PadRelay to apply the marker shortcut")
				app.restartForSetup.Store(true)
				app.stop()
			}
		}()
	}

	return s.run(ctx, renderer, window, eventRouter, winDispatcher)
}

func mustSettingsPath() string {
	p, err := settings.Path()
	if err != nil {
		slog.Error("Could not determine the settings path", "error", err)
	}
	return p
}

// applySteamEnv exports the marker environment and loads the Steam overlay.
func (s *PadRelay) applySteamEnv() bool {
	slog.Info("Setting Steam marker environment")
	if err := steam.SetMarkerEnv(s.Steam.InstallDir, s.Steam.UserID); err != nil { //nolint:staticcheck
		slog.Error("Failed to set Steam marker environment", "error", err)
		return false
	}
	slog.Info("Loading Steam overlay")
	if err := steam.LoadOverlay(s.Steam.InstallDir); err != nil { //nolint:staticcheck
		slog.Error("Failed to load Steam overlay", "error", err)
	}
	return true
}

// A double-click or Start shortcut brings the editor forward once.
// Sign-in, Steam and automatic restarts stay in the background.
func (s *PadRelay) launchArgs(args []string, steamLaunch, setupRestart bool) (activate bool, restart []string) {
	activate = len(args) == 0 && !steamLaunch && !setupRestart
	for i, arg := range args {
		if arg == "--" {
			return activate, append(restart, args[i:]...)
		}
		if key, _, _ := strings.Cut(arg, "="); key == "--open-editor" {
			activate = s.OpenEditor && !steamLaunch && !setupRestart
			continue
		}
		if key, _, _ := strings.Cut(arg, "="); key == "--after-update" {
			continue
		}
		restart = append(restart, arg)
	}
	if len(restart) == 0 {
		restart = []string{"--open-editor=false"}
	}
	return activate, restart
}

func relaunch(afterSetup bool, args, env []string) error {
	executable, err := os.Executable()
	if err != nil {
		return err
	}
	child := exec.Command(executable, args...)
	child.Env = env
	if afterSetup {
		child.Env = append(child.Env, SetupRestartedEnv+"=1")
	}
	if err := child.Start(); err != nil {
		return err
	}
	return child.Process.Release()
}

// Only the explicit switch back opens profiles. Other restarts stay quiet.
func standaloneArgs(args []string) []string {
	var kept []string
	for i, arg := range args {
		if arg == "--" {
			return append(append(kept, "--open-editor"), args[i:]...)
		}
		if key, _, _ := strings.Cut(arg, "="); key != "--open-editor" && key != "--marker" && key != "--after-update" {
			kept = append(kept, arg)
		}
	}
	return append(kept, "--open-editor")
}

func waitForClient(ctx context.Context, running func() bool, interval time.Duration) bool {
	ticker := time.NewTicker(interval)
	defer ticker.Stop()
	for ctx.Err() == nil {
		if running() {
			return true
		}
		select {
		case <-ctx.Done():
			return false
		case <-ticker.C:
		}
	}
	return false
}

func (s *PadRelay) waitForSteam(ctx context.Context) {
	ctx, cancel := context.WithTimeout(ctx, 25*time.Second)
	defer cancel()
	ticker := time.NewTicker(time.Second)
	defer ticker.Stop()
	for {
		if steam.ClientRunning() {
			if s.Steam.UserID != 0 {
				return
			}
			if id, err := steam.ActiveUserID(); err == nil && id != 0 {
				s.Steam.UserID = id
				return
			}
		}
		select {
		case <-ctx.Done():
			return
		case <-ticker.C:
		}
	}
}

func (s *PadRelay) run(
	ctx context.Context,
	renderer sdl.Renderer,
	window *sdl.Window,
	router event.Router,
	dispatcher cmd.WindowDispatcher,
) error {
	for {
		select {
		case <-ctx.Done():
			return nil
		default:
		}
		hidden := hiddenWindow(window)
		frameDuration := s.targetFrameDuration
		idleBlock := false
		if !hidden && s.overlay != nil && s.overlay.Idle(time.Now()) {
			// Overlay known closed: present at the idle rate, or not at all.
			d, block := idleWait(s.IdleFPS)
			idleBlock = block
			if !block {
				frameDuration = d
			}
		}
		var ev sdl.Event
		if hidden || idleBlock {
			// Nothing to draw: block until an SDL event arrives. Scheduled
			// dispatcher work, overlay state changes and shutdown wake the
			// loop with a user event.
			var err error
			if ev, err = sdl.WaitEvent(); err != nil {
				slog.Warn("Waiting for SDL events failed", "error", err)
				time.Sleep(100 * time.Millisecond)
			}
		} else {
			ev, _ = sdl.WaitEventTimeout(frameDuration)
		}
		if ev != nil {
			s.noteInput(ev)
			router.RouteEvent(ctx, ev)
			s.drainEvents(ctx, router)
		}
		dispatcher.Dispatch(window)
		if hidden || idleBlock || hiddenWindow(window) {
			continue
		}
		if time.Since(s.lastRenderTime) >= frameDuration || ev == nil {
			s.lastRenderTime = time.Now()
			if err := renderer.RenderClear(); err != nil {
				slog.Error("Failed to clear renderer", "error", err)
				return err
			}
			if err := renderer.RenderPresent(); err != nil {
				slog.Error("Failed to present renderer", "error", err)
				return err
			}
		}
	}
}

func hiddenWindow(window *sdl.Window) bool {
	return window.GetWindowFlags()&sdl.WindowFlagHidden != 0
}

// noteInput boosts rendering to full rate on controller button events.
func (s *PadRelay) noteInput(ev sdl.Event) {
	if s.overlay == nil || ev == nil {
		return
	}
	switch ev.Base().Type {
	case sdl.EventTypeGamepadButtonDown, sdl.EventTypeGamepadButtonUp:
		s.overlay.NoteInput(time.Now())
	}
}

func (s *PadRelay) drainEvents(ctx context.Context, router event.Router) {
	for {
		ev, _ := sdl.PollEvent()
		if ev == nil {
			break
		}
		s.noteInput(ev)
		router.RouteEvent(ctx, ev)
	}
}

func (s *PadRelay) cleanup() {
	slog.Info("Shutting down")

	if s.NoSteam || !steam.ClientRunning() {
		return
	}
	if os.Getenv(steam.MarkerEnvVar) == "" {
		return
	}
	if err := helper.OpenURL("steam://forceinputappid/0"); err != nil {
		slog.Error("Failed to reset steam controller config", "error", err)
	}
}
