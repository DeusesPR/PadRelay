// Package diagnose implements `PadRelay --diagnose`.
package diagnose

import (
	"bytes"
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"io"
	"log/slog"
	"os"
	"path/filepath"
	"strings"
	"time"

	"github.com/Alia5/VIIPER/padrelayembed"
	"golang.org/x/sys/windows/registry"
	"padrelay.local/padrelay/config"
	"padrelay.local/padrelay/helper"
	"padrelay.local/padrelay/meta"
	"padrelay.local/padrelay/settings"
	"padrelay.local/padrelay/steam"
)

const usbipKey = `Software\Microsoft\Windows\CurrentVersion\Uninstall\{199505b0-b93d-4521-a8c7-897818e0205a}_is1`

// ReportFile is the name of the report in the data directory.
const ReportFile = "diagnose.txt"

// Run writes the report to stdout and to the data directory, then returns.
func Run(cfg *config.Steam, noSteam bool) error {
	var buf bytes.Buffer
	Report(&buf, cfg, noSteam)
	_, _ = os.Stdout.Write(buf.Bytes())

	dir, err := helper.GetDataDir()
	if err != nil {
		return fmt.Errorf("data directory: %s", problem(err))
	}
	if err := os.MkdirAll(dir, 0o755); err != nil {
		return fmt.Errorf("create data directory: %s", problem(err))
	}
	if err := os.WriteFile(filepath.Join(dir, ReportFile), buf.Bytes(), 0o644); err != nil {
		return fmt.Errorf("write %s: %s", ReportFile, problem(err))
	}
	return nil
}

// Errors may include home directories, Steam account IDs and filenames.
// Describe known causes without copying an arbitrary error into a report.
func problem(err error) string {
	var syntax *json.SyntaxError
	var value *json.UnmarshalTypeError
	switch {
	case errors.Is(err, steam.ErrShortcutsVDFNotFound):
		return "Steam shortcuts file not found"
	case errors.Is(err, os.ErrNotExist):
		return "not found"
	case errors.Is(err, os.ErrPermission):
		return "access denied"
	case errors.Is(err, context.DeadlineExceeded):
		return "timed out"
	case errors.As(err, &syntax), errors.As(err, &value):
		return "invalid JSON settings"
	default:
		return "unavailable"
	}
}

func status(found bool, err error) string {
	if err != nil {
		return problem(err)
	}
	if found {
		return "found"
	}
	return "not found"
}

// Report writes the diagnostic report.
func Report(w io.Writer, cfg *config.Steam, noSteam bool) {
	p := func(format string, args ...any) { fmt.Fprintf(w, format+"\n", args...) }

	p("PadRelay diagnostics")
	p("version:        %s (%s)", meta.Version, meta.Commit)
	p("time:           %s", time.Now().Format(time.RFC3339))
	storageReport(p)

	if noSteam {
		p("steam:          skipped (--no-steam)")
	} else {
		steamReport(p, cfg)
	}

	if v, ok := usbipVersion(); ok {
		p("usbip-win2:     installed, version %s", v)
	} else {
		p("usbip-win2:     NOT installed (the virtual pad will not appear)")
	}

	p("viiper:         %s", viiperStatus())
}

func storageReport(p func(string, ...any)) {
	exe, err := helper.GetOwnExecutablePath()
	local := os.Getenv("LOCALAPPDATA")
	switch {
	case err != nil:
		p("executable:     %s", problem(err))
	case local != "" && strings.EqualFold(exe, filepath.Join(local, "PadRelay", "PadRelay.exe")):
		p("executable:     %s", `%LOCALAPPDATA%\PadRelay\PadRelay.exe`)
	default:
		p("executable:     custom location")
	}
	sp, err := settings.Path()
	if err != nil {
		p("data dir:       %s", problem(err))
		return
	}
	p("data dir:       %s", `%APPDATA%\PadRelay\data`)
	_, exists, err := settings.Load(sp)
	p("settings file:  %s (%s)", settings.FileName, status(exists, err))
}

func steamReport(p func(string, ...any), cfg *config.Steam) {
	dir := cfg.InstallDir
	if dir == "" {
		var err error
		dir, err = steam.ExecuteableDir()
		if err != nil {
			p("steam path:     %s", problem(err))
			return
		}
		p("steam path:     detected")
	} else {
		p("steam path:     configured")
	}
	p("steam running:  %t", steam.ClientRunning())
	steamAccount(p, dir, cfg.UserID)

	filePresent, ferr := steam.CEFRemoteDebugEnableFilePresent(cfg)
	p("cef enable file: %s", status(filePresent, ferr))
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	p("cef reachable:  %t (port %d)", steam.CEFRemoteDebugReachable(ctx, cfg), steam.GetCefDebugPort(ctx))
}

func steamAccount(p func(string, ...any), dir string, userID uint32) {
	var err error
	if userID == 0 {
		userID, err = steam.ActiveUserID()
	}
	p("steam account:  %s", status(userID != 0, err))
	if userID == 0 || err != nil {
		p("marker:         skipped (no active account)")
		return
	}

	appID, _, err := steam.ResolveMarker(dir, userID)
	if appID == 0 && err == nil {
		p("marker:         not found (setup incomplete)")
	} else {
		p("marker:         %s", status(appID != 0, err))
	}
}

func usbipVersion() (string, bool) {
	k, err := registry.OpenKey(registry.LOCAL_MACHINE, usbipKey, registry.QUERY_VALUE|registry.WOW64_64KEY)
	if err != nil {
		return "", false
	}
	defer k.Close() //nolint:errcheck
	v, _, err := k.GetStringValue("DisplayVersion")
	if err != nil {
		return "unknown", true
	}
	return v, true
}

func viiperStatus() string {
	quiet := slog.New(slog.NewTextHandler(io.Discard, nil))
	client, addr, stop, err := viiperembed.Start(quiet, false)
	if err != nil {
		return fmt.Sprintf("cannot start (%s)", problem(err))
	}
	defer stop()
	ctx, cancel := context.WithTimeout(context.Background(), 3*time.Second)
	defer cancel()
	resp, err := client.PingCtx(ctx)
	if err != nil {
		return fmt.Sprintf("started on %s but ping failed (%s)", addr, problem(err))
	}
	return fmt.Sprintf("starts fine (%s %s on %s)", resp.Server, resp.Version, addr)
}
