package diagnose

import (
	"context"
	"encoding/binary"
	"errors"
	"fmt"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"padrelay.local/padrelay/helper"
	"padrelay.local/padrelay/settings"
)

func TestStorageReportOmitsPersonalPaths(t *testing.T) {
	root := filepath.Join(t.TempDir(), "Example Player")
	t.Setenv("APPDATA", root)
	t.Setenv("LOCALAPPDATA", root)
	filename, err := settings.Path()
	if err != nil || !strings.HasPrefix(filename, root+string(os.PathSeparator)) {
		t.Fatal("settings must be isolated in the test directory")
	}
	if err := os.MkdirAll(filepath.Dir(filename), 0o700); err != nil {
		t.Fatal(err)
	}
	for _, tc := range []struct{ contents, want string }{
		{"", "not found"}, {"{", "invalid JSON settings"}, {"{}", "found"},
	} {
		if tc.contents != "" {
			if err := os.WriteFile(filename, []byte(tc.contents), 0o600); err != nil {
				t.Fatal(err)
			}
		}
		var buf strings.Builder
		storageReport(func(format string, args ...any) { fmt.Fprintf(&buf, format+"\n", args...) })
		got := buf.String()
		if strings.Contains(got, "Example Player") || strings.Contains(got, ":\\") ||
			!strings.Contains(got, "%APPDATA%") || !strings.Contains(got, "padrelay.json ("+tc.want+")") {
			t.Fatal("report included a personal path or lost the settings status")
		}
	}
}

func TestSteamAccountOmitsIdentifiers(t *testing.T) {
	root := filepath.Join(t.TempDir(), "Example Player")
	dir := filepath.Join(root, "userdata", "12345", "config")
	if err := os.MkdirAll(dir, 0o700); err != nil {
		t.Fatal(err)
	}
	exe, err := helper.GetOwnExecutablePath()
	if err != nil {
		t.Fatal(err)
	}
	// Construct a single synthetic Steam shortcut for the test executable.
	data := []byte("\x00shortcuts\x00\x000\x00\x01exe\x00" + exe + "\x00\x01LaunchOptions\x00--marker\x00\x02appid\x00")
	data = binary.LittleEndian.AppendUint32(data, 67890)
	data = append(data, 8, 8, 8)
	if err := os.WriteFile(filepath.Join(dir, "shortcuts.vdf"), data, 0o600); err != nil {
		t.Fatal(err)
	}
	var buf strings.Builder
	steamAccount(func(format string, args ...any) { fmt.Fprintf(&buf, format+"\n", args...) }, root, 12345)
	got := buf.String()
	if strings.Contains(got, "12345") || strings.Contains(got, "67890") || strings.Contains(got, "Example Player") ||
		!strings.Contains(got, "steam account:  found") || !strings.Contains(got, "marker:         found") {
		t.Fatal("report included a Steam identifier or lost the lookup result")
	}
}

func TestDiagnosticErrorHidesPrivateDetails(t *testing.T) {
	for cause, want := range map[error]string{
		os.ErrPermission: "access denied", os.ErrNotExist: "not found",
		context.DeadlineExceeded: "timed out", errors.New("private detail"): "unavailable",
	} {
		err := fmt.Errorf("account 12345 at C:\\Users\\Example Player: %w", cause)
		if got := status(false, err); got != want {
			t.Errorf("wanted a generic %q status", want)
		}
	}
}
