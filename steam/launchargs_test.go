package steam

import (
	"bytes"
	"errors"
	"log/slog"
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"padrelay.local/padrelay/config"
)

func TestMergeCEFArgKeepsUserOptions(t *testing.T) {
	user := []string{"-silent", "-cef-disable-gpu", "-cef-disable-gpu-compositing"}
	got := mergeCEFArg(user, true)
	want := append(slices.Clone(user), "-cef-enable-debugging")
	if !slices.Equal(got, want) {
		t.Fatalf("got %v, want %v", got, want)
	}
	if len(user) != 3 {
		t.Fatalf("input slice modified: %v", user)
	}
}

func TestMergeCEFArgNotDuplicated(t *testing.T) {
	got := mergeCEFArg([]string{"-silent", "-cef-enable-debugging"}, true)
	if !slices.Equal(got, []string{"-silent", "-cef-enable-debugging"}) {
		t.Fatalf("got %v", got)
	}
	if got := mergeCEFArg([]string{"-silent"}, false); !slices.Equal(got, []string{"-silent"}) {
		t.Fatalf("got %v", got)
	}
}

func TestCleanClientArgs(t *testing.T) {
	got := cleanClientArgs([]string{"-silent", "steam://open/main", "-shutdown", "-cef-disable-gpu"})
	if !slices.Equal(got, []string{"-silent", "-cef-disable-gpu"}) {
		t.Fatalf("got %v", got)
	}
}

func TestCEFRemoteDebugEnableFilePresentIsReadOnly(t *testing.T) {
	dir := t.TempDir()
	cfg := &config.Steam{InstallDir: dir}
	enableFile := filepath.Join(dir, ".cef-enable-remote-debugging")

	present, err := CEFRemoteDebugEnableFilePresent(cfg)
	if err != nil || present {
		t.Fatalf("got present=%v err=%v, want false nil", present, err)
	}
	if _, err := os.Stat(enableFile); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("probe created enable file: err=%v", err)
	}

	if err := os.WriteFile(enableFile, []byte("keep"), 0o644); err != nil {
		t.Fatal(err)
	}
	present, err = CEFRemoteDebugEnableFilePresent(cfg)
	if err != nil || !present {
		t.Fatalf("got present=%v err=%v, want true nil", present, err)
	}
	data, err := os.ReadFile(enableFile)
	if err != nil || string(data) != "keep" {
		t.Fatalf("existing enable file changed: data=%q err=%v", data, err)
	}
}

func TestStartClientUsesConsentAndDoesNotLogArgs(t *testing.T) {
	t.Setenv("AppData", t.TempDir())
	steamDir := t.TempDir()

	origRunning := readRunningClientArgs
	origAutostart := readAutostartClientArgs
	origStart := startClientProcess
	origLogger := slog.Default()
	t.Cleanup(func() {
		readRunningClientArgs = origRunning
		readAutostartClientArgs = origAutostart
		startClientProcess = origStart
		slog.SetDefault(origLogger)
		launchArgsMu.Lock()
		launchArgs, haveArgs = nil, false
		launchArgsMu.Unlock()
	})

	var logBuf bytes.Buffer
	slog.SetDefault(slog.New(slog.NewTextHandler(&logBuf, &slog.HandlerOptions{Level: slog.LevelDebug})))

	readRunningClientArgs = func() ([]string, bool) {
		return []string{"-silent", "-login", "-secret-token-123"}, true
	}
	readAutostartClientArgs = func() []string { return nil }

	var launched [][]string
	startClientProcess = func(dir string, args []string) error {
		if dir != steamDir {
			t.Fatalf("unexpected steamDir %q", dir)
		}
		launched = append(launched, slices.Clone(args))
		return nil
	}

	RememberClientArgs()
	cfg := &config.Steam{InstallDir: steamDir}

	if err := StartClient(cfg); err != nil {
		t.Fatal(err)
	}
	if len(launched) != 1 || slices.Contains(launched[0], cefDebugArg) {
		t.Fatalf("without consent, got args %v", launched)
	}

	if err := AllowPadRelayCEFLaunch(); err != nil {
		t.Fatal(err)
	}
	if err := StartClient(cfg); err != nil {
		t.Fatal(err)
	}
	wantWithConsent := []string{"-silent", "-login", "-secret-token-123", cefDebugArg}
	if len(launched) != 2 || !slices.Equal(launched[1], wantWithConsent) {
		t.Fatalf("with consent, got %v, want %v", launched[1], wantWithConsent)
	}

	enableFile := filepath.Join(steamDir, ".cef-enable-remote-debugging")
	if _, err := os.Stat(enableFile); !errors.Is(err, os.ErrNotExist) {
		t.Fatalf("StartClient or consent created enable file: err=%v", err)
	}

	logs := logBuf.String()
	for _, secret := range []string{"-secret-token-123", "-login", "-silent"} {
		if strings.Contains(logs, secret) {
			t.Fatalf("launch arg %q leaked into logs: %s", secret, logs)
		}
	}
}
