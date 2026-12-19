package padrelay

import (
	"slices"
	"testing"

	"github.com/alecthomas/kong"
)

func TestEditorLaunchArgs(t *testing.T) {
	const wait = "--steam.wait-for-login"
	quiet := []string{"--open-editor=false"}
	for _, tc := range []struct {
		name                       string
		args, restart              []string
		steam, setup, config, want bool
	}{
		{name: "double click", want: true, restart: quiet},
		{name: "sign-in or updater", args: []string{wait}, restart: []string{wait}},
		{name: "Start menu", args: []string{wait, "--open-editor"}, restart: []string{wait}, want: true},
		{name: "explicit run", args: []string{"run", "--open-editor=true", wait}, restart: []string{"run", wait}, want: true},
		{name: "disabled", args: quiet, restart: quiet},
		{name: "Steam launch", args: []string{"--open-editor"}, steam: true, restart: quiet},
		{name: "plain Steam launch", steam: true, restart: quiet},
		{name: "setup restart", args: []string{"--open-editor"}, setup: true, restart: quiet},
		{name: "sign-in with configuration", args: []string{wait}, restart: []string{wait}, config: true},
		{name: "post-update launch", args: []string{wait, "--after-update"}, restart: []string{wait}},
	} {
		t.Run(tc.name, func(t *testing.T) {
			parse := func(args []string) PadRelay {
				t.Helper()
				var cli struct {
					Run PadRelay `cmd:"" default:"withargs"`
				}
				parser, err := kong.New(&cli)
				if err != nil {
					t.Fatal(err)
				}
				if _, err := parser.Parse(args); err != nil {
					t.Fatal(err)
				}
				return cli.Run
			}
			initial := parse(tc.args)
			if tc.config {
				initial.OpenEditor = true
			}
			activate, args := initial.launchArgs(tc.args, tc.steam, tc.setup)
			if activate != tc.want || !slices.Equal(args, tc.restart) {
				t.Fatalf("activate=%t, restart=%q", activate, args)
			}
			restarted := parse(args)
			if again, _ := restarted.launchArgs(args, false, false); again {
				t.Fatal("mode restart would activate the editor again")
			}
		})
	}
}
