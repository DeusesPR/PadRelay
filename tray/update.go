package tray

import (
	"context"
	"fmt"
	"log/slog"
	"os"
	"os/exec"
	"path/filepath"
	"strings"
	"sync"
	"syscall"
	"time"
	"unsafe"

	"fyne.io/systray"
	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/update"
)

const (
	autoCheckDelay    = 30 * time.Second
	checkTitle        = "Check for PadRelay updates"
	failureText       = "Couldn’t check for PadRelay updates. Try again later."
	installerArgs     = "/SILENT /SUPPRESSMSGBOXES /NORESTART /UPDATE"
	mbYesNo           = 0x4
	mbIconWarning     = 0x30
	mbIconInformation = 0x40
	mbDefButton2      = 0x100
	mbSetForeground   = 0x10000
	mbTopMost         = 0x40000
	idYes             = 6
)

type checkMode uint8

const (
	noCheck checkMode = iota
	automaticCheck
	manualCheck
	postUpdateCheck
)

// updater holds the update state of the tray. The function fields are seams so
// tests never show dialogs, start processes or touch the network.
type updater struct {
	client *update.Client

	// A manual click can join an automatic check while its HTTP request
	// is in progress. The mutex protects active, pending and pendingNext.
	mtx         sync.Mutex
	active      checkMode
	pending     *update.Info
	pendingNext *update.NextRelease

	now        func() time.Time
	msgBox     func(text string, yesNo bool) bool
	balloon    func(title, text string)
	setTitle   func(string)
	startProc  func(path string, args string) error
	openURL    func(url string) error
	tempDir    string
	checkItem  *systray.MenuItem
	autoItem   *systray.MenuItem
	downloadFn func(ctx context.Context, info *update.Info) (string, error)
}

func (t *tray) clock() time.Time {
	if t.now != nil {
		return t.now()
	}
	return time.Now()
}

func (t *tray) say(text string) {
	t.ask(text, false)
}

func (t *tray) ask(text string, yesNo bool) bool {
	if t.msgBox != nil {
		return t.msgBox(text, yesNo)
	}
	return messageBox(text, yesNo)
}

func (t *tray) notify(title, text string) {
	if t.balloon != nil {
		t.balloon(title, text)
		return
	}
	Balloon(title, text)
}

func (t *tray) setCheckTitle(s string) {
	if t.setTitle != nil {
		t.setTitle(s)
	} else if t.checkItem != nil {
		t.checkItem.SetTitle(s)
	}
}

func (t *tray) openPage(target string) error {
	if t.openURL != nil {
		return t.openURL(target)
	}
	return openExternalURL(target)
}

func openExternalURL(target string) error {
	if !strings.HasPrefix(target, "https://github.com/") {
		return fmt.Errorf("refusing unexpected update URL %q", target)
	}
	p, err := windows.UTF16PtrFromString(target)
	if err != nil {
		return err
	}
	return windows.ShellExecute(0, nil, p, nil, nil, windows.SW_SHOWNORMAL)
}

func (t *tray) notifyAvailable(legacyVersion, nextVersion string) {
	switch {
	case legacyVersion != "":
		if t.UpdateAvailable != nil {
			t.UpdateAvailable(legacyVersion)
		}
		if t.NextAvailable != nil {
			t.NextAvailable("")
		}
		t.setCheckTitle(fmt.Sprintf("Update PadRelay to v%s…", legacyVersion))
	case nextVersion != "":
		if t.UpdateAvailable != nil {
			t.UpdateAvailable("")
		}
		if t.NextAvailable != nil {
			t.NextAvailable(nextVersion)
		}
		t.setCheckTitle(fmt.Sprintf("Get PadRelay %s (new Rust edition)…", nextVersion))
	default:
		if t.UpdateAvailable != nil {
			t.UpdateAvailable("")
		}
		if t.NextAvailable != nil {
			t.NextAvailable("")
		}
		t.setCheckTitle(checkTitle)
	}
}

// The tray waits for one deadline, even if PadRelay runs for weeks.
// Returning nil disables the select case until the user opts back in.
func (t *tray) autoCheckTimer(firstCheck time.Time) <-chan time.Time {
	if !t.Settings.AutoUpdate || !t.client.Enabled() {
		return nil
	}
	return time.After(t.autoCheckDelayUntil(firstCheck))
}

func (t *tray) autoCheckDelayUntil(firstCheck time.Time) time.Duration {
	now := t.clock()
	wait := max(0, firstCheck.Sub(now))
	if last := t.Settings.LastUpdateCheck; last != 0 {
		prev := time.Unix(last, 0)
		if !update.Due(prev, now) {
			wait = max(wait, update.CheckInterval-now.Sub(prev))
		}
	}
	return wait
}

// The tray loop owns all settings changes.
// Record the attempt before starting work so failures are throttled too.
func (t *tray) autoCheckDue() bool {
	if !t.Settings.AutoUpdate || !t.client.Enabled() {
		return false
	}
	now := t.clock()
	if last := t.Settings.LastUpdateCheck; last != 0 && !update.Due(time.Unix(last, 0), now) {
		return false
	}
	t.Settings.LastUpdateCheck = now.Unix()
	t.save()
	return true
}

// The editor and the tray share one check, prompt and installer. A click
// during an automatic check upgrades the silent check to an interactive one.
func (t *tray) checkUpdates(ctx context.Context, mode checkMode) {
	if ctx.Err() != nil {
		return
	}
	t.mtx.Lock()
	if t.active != noCheck {
		if mode == manualCheck {
			t.active = manualCheck
		}
		t.mtx.Unlock()
		return
	}
	t.active = mode
	t.mtx.Unlock()

	// Always revalidate against the release feed so a withdrawn release is
	// never offered or installed from stale state.
	res, err := t.client.CheckAll(ctx)
	var info *update.Info
	var next *update.NextRelease
	if res != nil {
		info, next = res.Legacy, res.Next
	}

	// Publish a result and release a silent check in the same lock. A late
	// click either receives this result or starts its own interactive check.
	t.mtx.Lock()
	firstLegacy := err == nil && info != nil && (t.pending == nil || t.pending.Version != info.Version)
	clearedLegacy := err == nil && info == nil && t.pending != nil
	firstNext := err == nil && next != nil && (t.pendingNext == nil || t.pendingNext.Version != next.Version)
	clearedNext := err == nil && next == nil && t.pendingNext != nil
	if err == nil {
		t.pending = info
		t.pendingNext = next
	}
	mode = t.active
	if mode == automaticCheck {
		t.active = noCheck
	}
	t.mtx.Unlock()
	if ctx.Err() == nil && err == nil {
		switch {
		case info != nil && firstLegacy:
			t.notifyAvailable(info.Version, "")
		case info == nil && next != nil && (firstNext || clearedLegacy):
			t.notifyAvailable("", next.Version)
		case info == nil && next == nil && (clearedLegacy || clearedNext):
			t.notifyAvailable("", "")
		}
	}
	if mode == automaticCheck {
		if err != nil {
			slog.Info("Automatic PadRelay update check failed", "error", err)
		} else if info != nil && firstLegacy && ctx.Err() == nil {
			t.notify("PadRelay", fmt.Sprintf("PadRelay v%s is available", info.Version))
		} else if info == nil && next != nil && firstNext && ctx.Err() == nil {
			t.notify("PadRelay 2 is available", fmt.Sprintf("PadRelay %s (rewritten in Rust) is now available. Open the tray menu or Updates to get it.", next.Version))
		}
		return
	}

	if mode == postUpdateCheck {
		switch {
		case ctx.Err() != nil || !t.client.Enabled():
		case err == nil && info != nil:
			if t.ask(fmt.Sprintf("PadRelay v%s is available. Update now?", info.Version), true) {
				if ctx.Err() == nil && t.installUpdate(ctx, info) {
					return
				}
			}
		case err == nil && next != nil:
			msg := fmt.Sprintf("PadRelay Legacy has been updated to v%s.\n\nPadRelay %s is now available — a full rewrite in Rust.\n\nPadRelay 2 installs side-by-side and can import your profiles from Guide → Bring over Legacy profiles. (Keep Legacy if you use Steam Input mode.)\n\nOpen the PadRelay %s download page?", trimV(t.client.Current), next.Version, next.Version)
			if t.ask(msg, true) {
				if err := t.openPage(next.PageURL); err != nil {
					slog.Warn("Could not open PadRelay 2 download page", "error", err)
					t.say("Couldn’t open the PadRelay download page. Visit github.com/DeusesPR/PadRelay/releases.")
				}
			}
		default:
			msg := fmt.Sprintf("PadRelay Legacy has been updated to v%s.\n\nPadRelay 2 (a full rewrite in Rust) is now available. PadRelay 2 installs side-by-side and can import your profiles from Guide → Bring over Legacy profiles. (Keep Legacy if you use Steam Input mode.)\n\nOpen the PadRelay releases page?", trimV(t.client.Current))
			if t.ask(msg, true) {
				if err := t.openPage(t.client.ReleasesPageURL()); err != nil {
					slog.Warn("Could not open PadRelay releases page", "error", err)
					t.say("Couldn’t open the PadRelay download page. Visit github.com/DeusesPR/PadRelay/releases.")
				}
			}
		}
		t.mtx.Lock()
		t.active = noCheck
		t.mtx.Unlock()
		return
	}

	switch {
	case ctx.Err() != nil:
		// The app is closing. Don't put up a dialog during shutdown.
	case !t.client.Enabled():
		t.say("Update checks are unavailable in this development build of PadRelay.")
	case err != nil:
		slog.Warn("Manual PadRelay update check failed", "error", err)
		t.say(failureText)
	case info != nil:
		if t.ask(fmt.Sprintf("PadRelay v%s is available. Update now?", info.Version), true) {
			if ctx.Err() == nil && t.installUpdate(ctx, info) {
				return // Keep the installer exclusive until the app exits.
			}
		}
	case next != nil:
		msg := fmt.Sprintf("PadRelay %s is now available — a full rewrite in Rust.\n\nPadRelay Legacy v%s is up to date. PadRelay 2 installs side-by-side and can import your profiles from Guide → Bring over Legacy profiles. (Keep Legacy if you use Steam Input mode.)\n\nOpen the PadRelay %s download page?", next.Version, trimV(t.client.Current), next.Version)
		if t.ask(msg, true) {
			if err := t.openPage(next.PageURL); err != nil {
				slog.Warn("Could not open PadRelay 2 download page", "error", err)
				t.say("Couldn’t open the PadRelay download page. Visit github.com/DeusesPR/PadRelay/releases.")
			}
		}
	default:
		t.say(fmt.Sprintf("PadRelay v%s is up to date.", trimV(t.client.Current)))
	}
	t.mtx.Lock()
	t.active = noCheck
	t.mtx.Unlock()
}

func trimV(s string) string {
	if len(s) > 0 && s[0] == 'v' {
		return s[1:]
	}
	return s
}

// installUpdate downloads and verifies the installer, lets the editor prompt
// for unsaved changes, starts the installer and quits PadRelay.
func (t *tray) installUpdate(ctx context.Context, info *update.Info) bool {
	download := t.downloadFn
	if download == nil {
		download = func(ctx context.Context, info *update.Info) (string, error) {
			return t.client.Download(ctx, info, t.tempDir)
		}
	}
	t.notify("PadRelay", "Downloading the PadRelay update…")
	path, err := download(ctx, info)
	if err != nil {
		// A removed or replaced asset can leave a stale URL or digest.
		// Clear the cached release and badge so the next click rechecks cleanly.
		t.mtx.Lock()
		t.pending = nil
		t.pendingNext = nil
		t.mtx.Unlock()
		slog.Error("Update download failed", "version", info.Version, "error", err)
		if ctx.Err() == nil {
			t.notifyAvailable("", "")
			t.say("Couldn’t download the PadRelay update. Try again later.")
		}
		return false
	}
	// Until setup takes over, clean up only our file and its empty folder.
	started := false
	defer func() {
		if !started {
			_ = os.Remove(path)
			_ = os.Remove(filepath.Dir(path))
		}
	}()
	if ctx.Err() != nil || t.ReleaseEditor != nil && !t.ReleaseEditor(false) {
		return false
	}
	start := t.startProc
	if start == nil {
		start = startInstaller
	}
	if ctx.Err() != nil {
		return false
	}
	if err := start(path, installerArgs); err != nil {
		slog.Error("Could not start the installer", "path", path, "error", err)
		t.say("Couldn’t start the PadRelay installer. Try again later.")
		return false
	}
	started = true
	slog.Info("Update installer started, quitting", "version", info.Version)
	t.Context.QuitFn()
	return true
}

func startInstaller(path, args string) error {
	cmd := exec.Command(path)
	cmd.SysProcAttr = &syscall.SysProcAttr{CmdLine: `"` + path + `" ` + args}
	if err := cmd.Start(); err != nil {
		return err
	}
	// A failed handle release cannot undo a successful process launch.
	if err := cmd.Process.Release(); err != nil {
		slog.Warn("Could not release PadRelay installer handle", "error", err)
	}
	return nil
}

func (t *tray) handleAutoUpdate() {
	t.Settings.AutoUpdate = !t.Settings.AutoUpdate
	on := t.Settings.AutoUpdate
	t.save()
	if t.autoItem != nil {
		if on {
			t.autoItem.Check()
		} else {
			t.autoItem.Uncheck()
		}
	}
}

var pMessageBox = user32.NewProc("MessageBoxW")

func messageBox(text string, yesNo bool) bool {
	flags := uintptr(mbIconInformation | mbSetForeground | mbTopMost)
	if yesNo {
		flags |= mbYesNo
	}
	return showMessageBox(text, flags)
}

func showMessageBox(text string, flags uintptr) bool {
	t16, _ := syscall.UTF16PtrFromString(text)
	c16, _ := syscall.UTF16PtrFromString("PadRelay")
	r, _, _ := pMessageBox.Call(0, uintptr(unsafe.Pointer(t16)), uintptr(unsafe.Pointer(c16)), flags)
	return r == idYes
}
