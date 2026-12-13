package main

import (
	"os"
	"path/filepath"
	"slices"
	"strings"
	"testing"

	"github.com/alecthomas/kong"
)

func TestYAMLConfig(t *testing.T) {
	var flags struct {
		NoSteam bool
		Steam   struct {
			InstallDir   string
			UserID       uint32
			WaitForLogin bool
		} `embed:"" prefix:"steam."`
		GyroPassthrough bool `default:"true"`
		Filter          []string
		LogLevel        string `name:"log.level"`
		LogFile         string `name:"log.file"`
	}
	config := "no-steam: true\n" +
		"steam:\n  install-dir: 'C:\\Games\\Steam'\n  user_id: 4294967295\n  waitForLogin: true\n" +
		"gyro_passthrough: false\nfilter: [buttons, dpad]\nlog.level: info\nlog.file: padrelay.log\n"
	file := filepath.Join(t.TempDir(), "padrelay.yaml")
	if err := os.WriteFile(file, []byte(config), 0600); err != nil {
		t.Fatal(err)
	}
	parser, err := kong.New(&flags, kong.Configuration(yamlConfig, file))
	if err != nil {
		t.Fatal(err)
	}
	if _, err := parser.Parse([]string{"--log.level=debug"}); err != nil {
		t.Fatal(err)
	}
	if !flags.NoSteam || flags.GyroPassthrough || flags.Steam.InstallDir != "C:\\Games\\Steam" || flags.Steam.UserID != 4294967295 || !flags.Steam.WaitForLogin {
		t.Fatalf("wrong YAML settings: %+v", flags)
	}
	if flags.LogLevel != "debug" || flags.LogFile != "padrelay.log" || !slices.Equal(flags.Filter, []string{"buttons", "dpad"}) {
		t.Fatalf("lost dotted settings, CLI precedence or list values: %+v", flags)
	}
}

func TestYAMLConfigErrors(t *testing.T) {
	for _, doc := range []string{"steam: [", "- not a mapping", "steam.user-id: 1\nsteam:\n  user_id: 2\n"} {
		if _, err := yamlConfig(strings.NewReader(doc)); err == nil {
			t.Errorf("expected an error for %q", doc)
		}
	}
	if r, err := yamlConfig(strings.NewReader("# Comment only\n")); err != nil || r != nil {
		t.Fatalf("empty YAML should leave all defaults alone: %v, %v", r, err)
	}
}
