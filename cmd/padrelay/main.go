package main

import (
	"fmt"
	"log/slog"
	"os"
	"path/filepath"
	"runtime/debug"
	"strings"
	"unicode/utf8"

	"github.com/alecthomas/kong"
	kongtoml "github.com/alecthomas/kong-toml"

	"padrelay.local/padrelay/cli"
	"padrelay.local/padrelay/helper"
	"padrelay.local/padrelay/logging"
	"padrelay.local/padrelay/meta"
	"padrelay.local/padrelay/settings"
	"padrelay.local/padrelay/steam"
	"padrelay.local/padrelay/windows"
)

func main() {
	// PadRelay is a GUI-subsystem program; show output when started from a terminal.
	windows.AttachParentConsole()

	dataDir, dataErr := helper.GetDataDir()
	if dataErr == nil {
		_ = os.MkdirAll(dataDir, 0o755)
		// Fatal errors and panics that bypass the logger end up here.
		if f, err := os.OpenFile(filepath.Join(dataDir, "crash.log"), os.O_CREATE|os.O_APPEND|os.O_WRONLY, 0o644); err == nil {
			_ = debug.SetCrashOutput(f, debug.CrashOptions{})
		}
	}

	userCfg := findUserConfig(os.Args[1:])
	jsonPaths, yamlPaths, tomlPaths := configCandidatePaths(userCfg)

	options := []kong.Option{
		kong.Name(meta.Name),
		kong.Description(meta.Description()),
		kong.UsageOnError(),
		kong.Configuration(kong.JSON, jsonPaths...),
		kong.Configuration(yamlConfig, yamlPaths...),
		kong.Configuration(kongtoml.Loader, tomlPaths...),
	}
	// Options saved from the tray menu act as defaults; flags and env still win.
	saved := settings.Default()
	if p, err := settings.Path(); err == nil {
		if s, exists, err := settings.Load(p); err == nil && exists {
			saved = s
			options = append(options, kong.Resolvers(settings.Resolver{S: s}))
		}
	}

	var cli cli.CLI
	parser := kong.Must(&cli, options...)
	expandOneCharacterAliases(parser.Model, os.Args[1:])
	ctx, err := parser.Parse(os.Args[1:])
	parser.FatalIfErrorf(err)

	if cli.Config.Log.File == "" { // nolint
		if dataErr != nil {
			fmt.Fprintln(os.Stderr, "failed to determine PadRelay data directory:", dataErr)
		} else {
			cli.Config.Log.File = filepath.Join(dataDir, "PadRelay.log") // nolint
		}
	}
	if cli.Config.Log.File != "" { // nolint
		_ = os.MkdirAll(filepath.Dir(cli.Config.Log.File), 0o755) // nolint
	}

	level := cli.Config.Log.Level // nolint
	if level == "" {
		level = "warn"
		if setupIncomplete(&cli, saved, steam.ResolveMarker) {
			level = "info"
		}
	}
	_, closeFiles, err := logging.SetupLogger(level, cli.Config.Log.File) // nolint
	if err != nil {
		fmt.Fprintln(os.Stderr, "failed to setup logger:", err)
		os.Exit(2)
	}
	defer func() {
		for _, c := range closeFiles {
			_ = c.Close()
		}
	}()
	// Log panics before the process dies, at any log level.
	defer func() {
		if r := recover(); r != nil {
			slog.Error("PadRelay crashed", "panic", fmt.Sprint(r), "stack", string(debug.Stack()))
			for _, c := range closeFiles {
				_ = c.Close()
			}
			panic(r)
		}
	}()
	// Arguments can include a VIIPER password, a Steam ID or personal paths.
	slog.Warn("PadRelay starting", "version", meta.Version, "pid", os.Getpid(), "logLevel", level)

	ctx.Bind(cli.Config, saved)

	err = ctx.Run()
	if err != nil {
		slog.Error("PadRelay exited with an error", "error", err)
	} else {
		slog.Warn("PadRelay exiting", "pid", os.Getpid())
	}
	ctx.FatalIfErrorf(err)
}

// Selecting the startup log level must not probe Steam on a Standalone PC.
func setupIncomplete(c *cli.CLI, saved settings.Settings, resolveMarker func(string, uint32) (uint32, string, error)) bool {
	if saved.Standalone || c.PadRelay.NoSteam {
		return false
	}
	if launched, _ := steam.LaunchedViaSteam(); launched {
		return false
	}
	id, _, err := resolveMarker(c.PadRelay.Steam.InstallDir, c.PadRelay.Steam.UserID)
	return err != nil || id == 0
}

func expandOneCharacterAliases(model *kong.Application, args []string) {
	longNames := map[string]string{}
	_ = kong.Visit(model, func(node kong.Visitable, next kong.Next) error {
		flag, ok := node.(*kong.Flag)
		if ok {
			for _, alias := range flag.Aliases {
				if utf8.RuneCountInString(alias) == 1 {
					longNames["--"+alias] = "--" + flag.Name
				}
			}
		}
		return next(nil)
	})
	for i, arg := range args {
		name, _, _ := strings.Cut(arg, "=")
		longName, ok := longNames[name]
		if ok {
			args[i] = longName + strings.TrimPrefix(arg, name)
		}
	}
}

func findUserConfig(args []string) string {
	for i, a := range args {
		if strings.HasPrefix(a, "--config=") {
			return a[len("--config="):]
		}
		if a == "--config" && i+1 < len(args) {
			return args[i+1]
		}
	}
	return os.Getenv("PADRELAY_CONFIG")
}

func configCandidatePaths(userPath string) (jsonPaths, yamlPaths, tomlPaths []string) {
	add := func(slice *[]string, p string) { *slice = append(*slice, p) }

	if userPath != "" {
		switch ext := filepath.Ext(userPath); ext {
		case ".json":
			add(&jsonPaths, userPath)
		case ".yaml", ".yml":
			add(&yamlPaths, userPath)
		case ".toml":
			add(&tomlPaths, userPath)
		default:
			add(&jsonPaths, userPath)
		}
	}

	wd, _ := os.Getwd()
	for _, base := range []string{"padrelay", "config"} {
		add(&jsonPaths, filepath.Join(wd, base+".json"))
		add(&yamlPaths, filepath.Join(wd, base+".yaml"))
		add(&yamlPaths, filepath.Join(wd, base+".yml"))
		add(&tomlPaths, filepath.Join(wd, base+".toml"))
	}

	return
}
