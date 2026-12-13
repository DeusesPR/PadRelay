package padrelay

import (
	"context"
	"errors"
	"path/filepath"
	"strings"
	"testing"

	"github.com/alecthomas/kong"
	"golang.org/x/sys/windows"

	"padrelay.local/padrelay/autostart"
	"padrelay.local/padrelay/settings"
)

// Exercise each first-install choice with the Windows shortcut arguments. Replace both mode
// runners before any controller, Steam, tray or graphics work can start.
func TestInstallerModeWithoutSteam(t *testing.T) {
	missing := filepath.Join(t.TempDir(), "NoSteam")
	t.Setenv("PADRELAY_STEAM_INSTALL_DIR", missing)
	t.Setenv("PADRELAY_STEAM_USER_ID", "0")
	t.Setenv("PADRELAY_NO_STEAM", "false")
	t.Setenv("SteamAppId", "")
	t.Setenv("SteamInGameMode", "")
	t.Setenv(SetupRestartedEnv, "")

	for _, tc := range []struct {
		name, args                                string
		installed, standalone, autoUpdate, editor bool
	}{
		{"no settings file", "", false, true, true, true},
		{"sign-in or automatic update", autostart.Args, true, true, true, false},
		{"Start menu or Finish", autostart.Args + " --open-editor", true, true, false, true},
		{"explicit Steam Input", autostart.Args, true, false, true, false},
		{"Steam Input without update checks", autostart.Args, true, false, false, false},
	} {
		t.Run(tc.name, func(t *testing.T) {
			t.Setenv("APPDATA", t.TempDir())
			path, err := settings.Path()
			if err != nil {
				t.Fatal(err)
			}
			want := settings.Default()
			want.Standalone, want.AutoUpdate = tc.standalone, tc.autoUpdate
			if tc.installed {
				if err := want.Save(path); err != nil {
					t.Fatal(err)
				}
			}
			saved, exists, err := settings.Load(path)
			if err != nil || exists != tc.installed || saved != want {
				t.Fatalf("saved=%+v, exists=%t, error=%v", saved, exists, err)
			}
			var cli struct {
				Run PadRelay `cmd:"" default:"withargs"`
			}
			parser, err := kong.New(&cli, kong.Resolvers(settings.Resolver{S: saved}))
			if err != nil {
				t.Fatal(err)
			}
			args := strings.Fields(tc.args)
			if _, err := parser.Parse(args); err != nil {
				t.Fatal(err)
			}
			if cli.Run.NoSteam || cli.Run.InstallDir != missing || cli.Run.WaitForLogin != (tc.args != "") {
				t.Fatal("expected the normal installer flags, a missing Steam directory and no --no-steam override")
			}

			done := errors.New("test session ended")
			calls := 0
			runner := func(direct bool) runMode {
				return func(ctx context.Context, st settings.Settings, app *appSession) error {
					calls++
					if direct != saved.Standalone || app.launchedViaSteam || st != saved || ctx.Err() != nil {
						t.Fatalf("unexpected startup, standalone=%t, via Steam=%t, settings=%+v", direct, app.launchedViaSteam, st)
					}
					want := uint32(windows.WAIT_TIMEOUT)
					if tc.editor {
						want = windows.WAIT_OBJECT_0
					}
					if got, err := windows.WaitForSingleObject(app.instance.activate, 0); err != nil || got != want {
						t.Fatalf("editor event=%d, want=%d, error=%v", got, want, err)
					}
					return done
				}
			}
			err = cli.Run.launch(saved, false, args, testInstanceName(), runner(true), runner(false))
			if calls != 1 || err != done {
				t.Fatalf("mode runner calls=%d, result=%v", calls, err)
			}
		})
	}
}
