package tray

import (
	"context"
	"log/slog"
	"os"
	"os/exec"
	"runtime"
	"strconv"
	"sync/atomic"

	"fyne.io/systray"
	"padrelay.local/padrelay/assets"
	"padrelay.local/padrelay/autostart"
	"padrelay.local/padrelay/cefpayloads"
	"padrelay.local/padrelay/cmd"
	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/internal/about"
	"padrelay.local/padrelay/internal/firmware"
	"padrelay.local/padrelay/meta"
	"padrelay.local/padrelay/settings"
	"padrelay.local/padrelay/setup"
	"padrelay.local/padrelay/steam"
	"padrelay.local/padrelay/update"
)

// Options configures the tray menu.
type Options struct {
	Context      *cmd.Context
	Settings     settings.Settings
	SettingsPath string
	// OpenProfiles opens the native editor in Standalone mode.
	OpenProfiles   func()
	PlayerProfiles func()
	// UpdateRequests carries explicit PadRelay app checks from the editor.
	UpdateRequests <-chan struct{}
	// UpdateAvailable keeps the editor informed even when Windows silences a balloon.
	UpdateAvailable func(version string)
	// NextAvailable notifies the editor when a newer PadRelay 2 (Rust) release is published.
	NextAvailable func(version string)
	// AnnounceNext runs the post-update PadRelay 2 notice once when launched with --after-update.
	AnnounceNext bool
	// SetupQuit requests a normal Quit after the user accepts in Setup.
	SetupQuit <-chan struct{}
	// ReleaseEditor asks the open editor, if any, whether PadRelay may quit or
	// switch modes. It offers Save, Discard or Cancel for unsaved changes and
	// returns false on Cancel. It runs on the editor's UI thread.
	ReleaseEditor func(switching bool) bool
	// TrayClosed handles a system-initiated close while the app is running.
	TrayClosed func()
	// PrepareSteamInput runs before writing settings or releasing a controller.
	PrepareSteamInput func(ctx context.Context) (bool, error)
	// OpenStandalone switches back to the saved editor after a successful save.
	OpenStandalone func()
	// SetOverlay shows or hides the transparent overlay window.
	SetOverlay func(enabled bool)
	// RestartSteam restarts Steam to finish setup.
	RestartSteam func(ctx context.Context) error
	// LogDir is opened by "Open log folder".
	LogDir string
}

// Tray is the running tray icon.
type Tray struct {
	setupCh  chan setup.Result
	activate chan struct{}
	steamCh  chan SteamState
}

// SteamState enables Steam-specific controls only after their handlers exist.
// The tray and the switch back to Standalone do not depend on a video driver,
// Steam login, a working virtual controller or successful shortcut creation.
type SteamState struct {
	Ready  bool
	Setup  setup.Result
	Status string
	Failed bool
}

func (t *Tray) SetSteamState(ctx context.Context, state SteamState) {
	select {
	case t.steamCh <- state:
	case <-ctx.Done():
	}
}

func (t *Tray) Activate() {
	select {
	case t.activate <- struct{}{}:
	default:
	}
}

// SetSetupResult updates the setup status line and the restart item.
func (t *Tray) SetSetupResult(r setup.Result) {
	select {
	case t.setupCh <- r:
	default:
	}
}

// Run starts the tray icon; it ends when ctx is done.
func Run(ctx context.Context, o Options) *Tray {
	t := &tray{
		Options: o,
		Tray:    &Tray{setupCh: make(chan setup.Result, 4), activate: make(chan struct{}, 1), steamCh: make(chan SteamState, 4)},
		updater: updater{client: update.New(meta.Version)},
	}
	if o.Settings.Standalone {
		if o.OpenProfiles != nil {
			t.tap = make(chan struct{})
			systray.SetOnTapped(func() {
				// The tray loop handles one dialog at a time. Never queue another
				// editor while the mode confirmation is open.
				select {
				case t.tap <- struct{}{}:
				default:
				}
			})
		}
	}
	// SDL may still be waiting for Steam or unable to create a renderer.
	// Always give the tray its own message pump.
	ready := make(chan struct{})
	go func() {
		runtime.LockOSThread()
		defer runtime.UnlockOSThread()
		systray.Run(func() { close(ready) }, func() { t.onExit(ctx) })
	}()
	go t.awaitTray(ctx, ready)
	return t.Tray
}

// Explorer can be unavailable at sign-in or on another Windows desktop.
// Start menu recovery and the installer's Quit request must still work.
// Exactly one goroutine handles mode changes before and after registration.
func (t *tray) awaitTray(ctx context.Context, ready <-chan struct{}) {
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.activate:
			t.handleActivation(ctx)
		case <-t.SetupQuit:
			t.handleQuit()
		case <-ready:
			if ctx.Err() == nil {
				t.onReady(ctx)
			} else {
				systray.Quit()
			}
			return
		}
	}
}

const (
	restartSteamMenuTitle   = "Restart Steam to set up Steam Input…"
	restartSteamMenuTooltip = "Restart Steam with local debugging to create the PadRelay shortcut"
	restartSteamStatusTitle = "Setup: restart Steam with debugging"
	restartSteamBalloonText = "Open the PadRelay tray menu to finish setting up Steam Input."
	restartSteamConfirmText = "Restart Steam to set up Steam Input?\n\n" +
		"Save your game first. This will close Steam.\n\n" +
		"PadRelay needs local debugging to add its shortcut. It will enable debugging now and whenever it starts Steam."
	restartSteamConfirmFlags = uintptr(mbYesNo | mbDefButton2 | mbIconWarning | mbSetForeground | mbTopMost)
)

type tray struct {
	Options
	*Tray
	updater

	tap        chan struct{}
	restarting atomic.Bool
	confirmBox func(text string, flags uintptr) bool
	setStatus  func(string)

	aboutItem          *systray.MenuItem
	statusItem         *systray.MenuItem
	restartSteamItem   *systray.MenuItem
	configuratorItem   *systray.MenuItem
	standaloneItem     *systray.MenuItem
	profilesItem       *systray.MenuItem
	playerProfilesItem *systray.MenuItem
	firmwareItem       *systray.MenuItem
	typeItems          map[string]*systray.MenuItem
	typeMenu           *systray.MenuItem
	steamReady         bool
	gyroItem           *systray.MenuItem
	overlayItem        *systray.MenuItem
	autostartItem      *systray.MenuItem
	logItem            *systray.MenuItem
	quitItem           *systray.MenuItem
}

func (t *tray) onExit(ctx context.Context) {
	if ctx.Err() != nil {
		return
	}
	if t.TrayClosed != nil {
		t.TrayClosed()
		return
	}
	t.Context.QuitFn()
}

func (t *tray) onReady(ctx context.Context) {
	systray.SetIcon(assets.IconICO)
	if t.Settings.Standalone {
		systray.SetTooltip("PadRelay • Standalone\nClick to edit controls. Right-click for settings.")
	} else {
		systray.SetTooltip("PadRelay • Steam Input\nClick to switch back to Standalone mode.")
	}

	t.aboutItem = systray.AddMenuItem("About PadRelay "+meta.Version, "Version, credits and open-source licenses")

	t.standaloneItem = systray.AddMenuItemCheckbox("Standalone mode", "Use the Steam Controller directly without Steam", t.Settings.Standalone)
	if t.OpenProfiles != nil {
		t.profilesItem = systray.AddMenuItem("Controller profiles...", "Edit Standalone bindings and per-game profiles")
		if t.PlayerProfiles != nil {
			t.playerProfilesItem = systray.AddMenuItem("Player profiles…", "Choose saved controls for each player")
		}
	} else {
		t.standaloneItem.SetTitle("Switch to Standalone mode")
		t.addSteamItems()
	}
	t.firmwareItem = systray.AddMenuItem("Controller && puck firmware in Steam…", "Open Steam Settings to check your devices")

	systray.AddSeparator()
	t.autostartItem = systray.AddMenuItemCheckbox("Start with Windows", "", autostart.Enabled())
	t.checkItem = systray.AddMenuItem(checkTitle, "Look for a newer version of the PadRelay app")
	t.autoItem = systray.AddMenuItemCheckbox("Check for PadRelay updates automatically", "Check once a day while PadRelay is running", t.Settings.AutoUpdate)
	t.logItem = systray.AddMenuItem("Open log folder", "")
	t.quitItem = systray.AddMenuItem("Quit", "Exit PadRelay")

	t.run(ctx)
	systray.Quit()
}

func (t *tray) addSteamItems() {
	t.statusItem = systray.AddMenuItem("Steam Input is starting…", "")
	t.statusItem.Disable()
	t.restartSteamItem = systray.AddMenuItem(restartSteamMenuTitle, restartSteamMenuTooltip)
	t.restartSteamItem.Hide()

	systray.AddSeparator()

	typeMenu := systray.AddMenuItem("Controller type", "Type of the emulated controller")
	t.typeMenu = typeMenu
	t.typeItems = map[string]*systray.MenuItem{}
	for _, ct := range config.ControllerTypes {
		t.typeItems[ct] = typeMenu.AddSubMenuItemCheckbox(ct, "", ct == t.Settings.ControllerType)
	}
	t.gyroItem = systray.AddMenuItemCheckbox("Gyro passthrough", "Forward gyro data of supported controllers", t.Settings.GyroPassthrough)
	t.overlayItem = systray.AddMenuItemCheckbox("Enable Steam Overlay",
		"Shows a transparent fullscreen window so the Steam overlay can draw", t.Settings.Overlay)
	t.configuratorItem = systray.AddMenuItem("Edit layout in Steam", "Opens the Steam Input layout editor for the PadRelay marker")
	t.enableSteam(false)
}

func (t *tray) enableSteam(ready bool) {
	t.steamReady = ready
	for _, item := range []*systray.MenuItem{t.typeMenu, t.gyroItem, t.overlayItem, t.configuratorItem} {
		if ready {
			item.Enable()
		} else {
			item.Disable()
		}
	}
}

func (t *tray) applySteamState(s SteamState) {
	if s.Ready {
		t.enableSteam(true)
		t.applySetup(s.Setup)
		return
	}
	t.enableSteam(false)
	t.restartSteamItem.Hide()
	t.statusItem.SetTitle(s.Status)
	t.statusItem.Show()
	if s.Failed {
		t.notify("Steam Input is unavailable", "Choose Switch to Standalone mode in the PadRelay tray menu to keep playing.")
	}
}

func (t *tray) handleActivation(ctx context.Context) {
	if ctx.Err() != nil || t.Settings.Standalone {
		return
	}
	if t.confirm("PadRelay is running in the tray in Steam Input mode.\n\nSwitch to Standalone mode and open your controller profiles?\n\nChoose No to keep Steam Input. Start Steam when you’re ready to play.", mbYesNo|mbDefButton2|mbIconInformation|mbSetForeground) {
		t.handleStandalone(ctx)
	}
}

func (t *tray) run(ctx context.Context) {
	requests := t.UpdateRequests
	firstCheck := t.clock().Add(autoCheckDelay)
	auto := t.autoCheckTimer(firstCheck)
	if t.AnnounceNext && t.client.Enabled() {
		go t.checkUpdates(ctx, postUpdateCheck)
	}
	typeClicks := make(chan string, 4)
	for ct, item := range t.typeItems {
		go func() {
			for {
				select {
				case <-ctx.Done():
					return
				case <-item.ClickedCh:
					typeClicks <- ct
				}
			}
		}()
	}
	for {
		select {
		case <-ctx.Done():
			return
		case <-t.activate:
			t.handleActivation(ctx)
		case s := <-t.steamCh:
			t.applySteamState(s)
		case r := <-t.setupCh:
			if t.steamReady {
				t.applySetup(r)
			}
		case <-clicks(t.aboutItem):
			about.Show(0)
		case ct := <-typeClicks:
			if t.steamReady {
				t.handleControllerType(ct)
			}
		case <-clicks(t.gyroItem):
			if t.steamReady {
				t.handleGyro()
			}
		case <-clicks(t.overlayItem):
			if t.steamReady {
				t.handleOverlay()
			}
		case <-clicks(t.configuratorItem):
			if t.steamReady {
				t.handleConfigurator(ctx)
			}
		case <-clicks(t.restartSteamItem):
			if t.steamReady {
				go t.handleRestartSteam(ctx)
			}
		case <-clicks(t.standaloneItem):
			t.handleStandalone(ctx)
		case <-t.tap:
			t.OpenProfiles()
		case <-clicks(t.profilesItem):
			t.OpenProfiles()
		case <-clicks(t.playerProfilesItem):
			t.PlayerProfiles()
		case <-clicks(t.firmwareItem):
			firmware.Show(0)
		case <-clicks(t.autostartItem):
			t.handleAutostart()
		case <-clicks(t.checkItem):
			go t.checkUpdates(ctx, manualCheck)
		case _, ok := <-requests:
			if !ok {
				requests = nil
				continue
			}
			go t.checkUpdates(ctx, manualCheck)
		case <-auto:
			if ctx.Err() == nil && t.autoCheckDue() {
				go t.checkUpdates(ctx, automaticCheck)
			}
			auto = t.autoCheckTimer(firstCheck)
		case <-clicks(t.autoItem):
			t.handleAutoUpdate()
			auto = t.autoCheckTimer(firstCheck)
		case <-clicks(t.logItem):
			t.handleOpenLogs()
		case <-clicks(t.quitItem):
			t.handleQuit()
		case <-t.SetupQuit:
			t.handleQuit()
		}
	}
}

func clicks(item *systray.MenuItem) <-chan struct{} {
	if item == nil {
		return nil
	}
	return item.ClickedCh
}

func (t *tray) applySetup(r setup.Result) {
	switch r.Outcome {
	case setup.MarkerReady, setup.MarkerCreated:
		t.statusItem.Hide()
		t.restartSteamItem.Hide()
	case setup.NeedsSteamRestart:
		t.setSetupStatus(restartSteamStatusTitle)
		t.statusItem.Show()
		t.restartSteamItem.Show()
		t.notify("PadRelay", restartSteamBalloonText)
	case setup.WaitingForSteam:
		t.setSetupStatus("Setup: waiting for Steam")
		t.statusItem.Show()
		t.restartSteamItem.Hide()
	case setup.Failed:
		t.setSetupStatus("Setup failed, see the log")
		t.statusItem.Show()
		t.restartSteamItem.Hide()
		t.notify("PadRelay", "Setup failed. Open the log folder from the tray menu for details.")
	}
}

// save persists the settings and returns false (after logging) on failure.
func (t *tray) save() bool {
	if err := t.Settings.Save(t.SettingsPath); err != nil {
		slog.Error("Failed to save PadRelay settings", "path", t.SettingsPath, "error", err)
		return false
	}
	slog.Info("Saved PadRelay settings", "path", t.SettingsPath)
	return true
}

func (t *tray) handleStandalone(ctx context.Context) {
	if ctx.Err() != nil {
		return
	}
	if t.Settings.Standalone {
		if t.ReleaseEditor != nil && !t.ReleaseEditor(true) {
			return
		}
		if t.PrepareSteamInput == nil {
			return
		}
		proceed, err := t.PrepareSteamInput(ctx)
		if ctx.Err() != nil {
			return
		}
		if err != nil {
			slog.Error("Could not switch to Steam Input", "error", err)
			Balloon("Still in Standalone", "Open Steam manually and try switching again.")
			return
		}
		if !proceed {
			return
		}
	}
	t.Settings.Standalone = !t.Settings.Standalone
	if !t.save() {
		t.Settings.Standalone = !t.Settings.Standalone
		Balloon("PadRelay", "Could not save the input mode")
		return
	}
	if t.Settings.Standalone && t.OpenStandalone != nil {
		t.OpenStandalone()
	} else {
		t.Context.RestartFn()
	}
}

func (t *tray) handleQuit() {
	if t.ReleaseEditor != nil && !t.ReleaseEditor(false) {
		return
	}
	t.Context.QuitFn()
}

func (t *tray) handleControllerType(ct string) {
	if ct == t.Settings.ControllerType {
		return
	}
	t.Settings.ControllerType = ct
	for name, item := range t.typeItems {
		if name == ct {
			item.Check()
		} else {
			item.Uncheck()
		}
	}
	if t.save() {
		slog.Info("Controller type changed, restarting PadRelay", "type", ct)
		t.Context.RestartFn()
	}
}

func (t *tray) handleGyro() {
	t.Settings.GyroPassthrough = !t.Settings.GyroPassthrough
	if t.Settings.GyroPassthrough {
		t.gyroItem.Check()
	} else {
		t.gyroItem.Uncheck()
	}
	if t.save() {
		slog.Info("Gyro passthrough changed, restarting PadRelay", "enabled", t.Settings.GyroPassthrough)
		t.Context.RestartFn()
	}
}

func (t *tray) handleOverlay() {
	t.Settings.Overlay = !t.Settings.Overlay
	if t.Settings.Overlay {
		t.overlayItem.Check()
	} else {
		t.overlayItem.Uncheck()
	}
	t.Context.Config.Lock()
	t.Context.Config.Fullscreen = t.Settings.Overlay
	t.Context.Config.Unlock()
	t.save()
	t.SetOverlay(t.Settings.Overlay)
}

func (t *tray) handleConfigurator(ctx context.Context) {
	appIDStr := os.Getenv("SteamAppId")
	if appIDStr == "" || appIDStr == "0" {
		appIDStr = os.Getenv(steam.MarkerEnvVar)
	}
	appID, err := strconv.ParseUint(appIDStr, 10, 32)
	if err != nil || appID == 0 {
		slog.Error("Cannot open the layout editor: PadRelay marker shortcut is not set up yet", "value", appIDStr)
		Balloon("PadRelay", "Setup is not finished yet; the layout editor needs the PadRelay Marker shortcut.")
		return
	}
	t.Context.Config.Lock()
	steamCfg := *t.Context.Config.Steam
	t.Context.Config.Unlock()
	_, err = cefpayloads.NewOpenConfigurator(&steamCfg).Execute(ctx, &cefpayloads.OpenConfiguratorArgs{AppID: uint32(appID)})
	if err != nil {
		slog.Error("Failed to open the Steam layout editor", "error", err)
		Balloon("PadRelay", "Could not open the layout editor. Is Steam running with CEF debugging enabled?")
	}
}

func (t *tray) confirm(text string, flags uintptr) bool {
	if t.confirmBox != nil {
		return t.confirmBox(text, flags)
	}
	return showMessageBox(text, flags)
}

func (t *tray) setSetupStatus(s string) {
	if t.setStatus != nil {
		t.setStatus(s)
	} else if t.statusItem != nil {
		t.statusItem.SetTitle(s)
	}
}

func (t *tray) handleRestartSteam(ctx context.Context) {
	if ctx.Err() != nil || t.RestartSteam == nil || !t.restarting.CompareAndSwap(false, true) {
		return
	}
	defer t.restarting.Store(false)
	if t.restartSteamItem != nil {
		t.restartSteamItem.Disable()
		defer t.restartSteamItem.Enable()
	}
	if !t.confirm(restartSteamConfirmText, restartSteamConfirmFlags) || ctx.Err() != nil {
		return
	}
	t.setSetupStatus("Setup: restarting Steam")
	if err := t.RestartSteam(ctx); err != nil {
		if ctx.Err() != nil {
			return
		}
		t.setSetupStatus("Setup: Steam restart failed")
		t.notify("PadRelay", "Steam did not restart: "+err.Error())
		return
	}
	t.setSetupStatus("Setup: finishing")
}

func (t *tray) handleAutostart() {
	want := !t.autostartItem.Checked()
	if err := autostart.Set(want); err != nil {
		slog.Error("Failed to change start with Windows", "error", err)
		return
	}
	if want {
		t.autostartItem.Check()
	} else {
		t.autostartItem.Uncheck()
	}
	slog.Info("Start with Windows changed", "enabled", want)
}

func (t *tray) handleOpenLogs() {
	if err := exec.Command("explorer.exe", t.LogDir).Start(); err != nil {
		slog.Error("Failed to open log folder", "dir", t.LogDir, "error", err)
	}
}
