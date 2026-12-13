package about

import (
	"errors"
	"os"
	"path/filepath"
	"strings"
	"testing"

	"golang.org/x/sys/windows"
	"padrelay.local/padrelay/meta"
)

func TestNoticeContent(t *testing.T) {
	got := Notice("v1.0.0")
	for _, want := range []string{
		"PadRelay v1.0.0",
		meta.Copyright,
		meta.UpstreamCopyright,
		"GPL-3.0-or-later",
		"without warranty",
		meta.SourceURL,
	} {
		if !strings.Contains(got, want) {
			t.Errorf("Notice() missing %q:\n%s", want, got)
		}
	}
	if got := Notice(""); !strings.HasPrefix(got, "PadRelay\n\n") {
		t.Fatalf("unexpected empty-version heading: %q", got)
	}
}

func TestLicenseDirForExe(t *testing.T) {
	root := t.TempDir()
	exe := filepath.Join(root, "PadRelay.exe")
	if dir := licenseDirForExe(exe); dir != "" {
		t.Fatalf("expected empty dir when licenses folder is absent, got %q", dir)
	}
	licensesPath := filepath.Join(root, "licenses")
	if err := os.WriteFile(licensesPath, []byte("not a dir"), 0600); err != nil {
		t.Fatal(err)
	}
	if dir := licenseDirForExe(exe); dir != "" {
		t.Fatalf("expected empty dir when licenses is a file, got %q", dir)
	}
	if err := os.Remove(licensesPath); err != nil {
		t.Fatal(err)
	}
	if err := os.Mkdir(licensesPath, 0700); err != nil {
		t.Fatal(err)
	}
	if dir := licenseDirForExe(exe); dir != licensesPath {
		t.Fatalf("expected %q, got %q", licensesPath, dir)
	}
}

func TestAboutDialogFlow(t *testing.T) {
	const sampleDir = `C:\App\licenses`
	for _, tc := range []struct {
		name                     string
		dir                      string
		consent, openFails       bool
		wantBoxes, wantOpenCalls int
		wantFallback             bool
	}{
		{name: "no licenses folder", wantBoxes: 1},
		{name: "licenses folder declined", dir: sampleDir, wantBoxes: 1},
		{name: "licenses folder opened", dir: sampleDir, consent: true, wantBoxes: 1, wantOpenCalls: 1},
		{name: "licenses folder open fails", dir: sampleDir, consent: true, openFails: true, wantBoxes: 2, wantOpenCalls: 1, wantFallback: true},
	} {
		t.Run(tc.name, func(t *testing.T) {
			var boxes []string
			var flagsSeen []uint32
			var opened []string
			d := dialog{
				version:    "v1.0.0",
				licenseDir: func() string { return tc.dir },
				message: func(body string, flags uint32) bool {
					boxes = append(boxes, body)
					flagsSeen = append(flagsSeen, flags)
					return tc.consent
				},
				openDir: func(dir string) error {
					opened = append(opened, dir)
					if tc.openFails {
						return errors.New("explorer failed")
					}
					return nil
				},
			}
			d.show()
			if len(boxes) != tc.wantBoxes || len(opened) != tc.wantOpenCalls {
				t.Fatalf("boxes=%d (want %d), opened=%d (want %d)", len(boxes), tc.wantBoxes, len(opened), tc.wantOpenCalls)
			}
			if !strings.Contains(boxes[0], "GPL-3.0-or-later") || !strings.Contains(boxes[0], meta.SourceURL) {
				t.Fatalf("first dialog missing legal info: %q", boxes[0])
			}
			if tc.dir == "" {
				if flagsSeen[0] != windows.MB_ICONINFORMATION || strings.Contains(boxes[0], "Open the licenses folder") {
					t.Fatalf("unexpected dialog without licenses dir: flags=%x body=%q", flagsSeen[0], boxes[0])
				}
			} else {
				wantFlags := uint32(windows.MB_ICONINFORMATION | windows.MB_YESNO | windows.MB_DEFBUTTON2)
				if flagsSeen[0] != wantFlags || !strings.Contains(boxes[0], "Open the licenses folder?") {
					t.Fatalf("unexpected dialog with licenses dir: flags=%x body=%q", flagsSeen[0], boxes[0])
				}
			}
			if tc.wantOpenCalls == 1 && opened[0] != sampleDir {
				t.Fatalf("opened wrong dir %q", opened[0])
			}
			if tc.wantFallback && !strings.Contains(boxes[1], sampleDir) {
				t.Fatalf("fallback missing dir: %q", boxes[1])
			}
		})
	}
}
