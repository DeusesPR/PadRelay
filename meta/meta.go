package meta

import (
	"fmt"
	"runtime/debug"
	"time"
)

const (
	Name              = "PadRelay"
	Copyright         = "© 2026 PadRelay contributors"
	UpstreamCopyright = "Based on SISR and VIIPER © 2025–2026 Peter Repukat"
	License           = "GNU General Public License, version 3 or later (GPL-3.0-or-later)"
	Warranty          = "PadRelay comes without warranty. You can use, share and modify it under the GPL."
	SourceURL         = "https://github.com/DeusesPR/PadRelay"
)

var (
	Version = ""
	Commit  = ""
	Date    = ""
)

func Description() string {
	return describe(Version, Commit, Date)
}

func describe(version, commit, date string) string {
	if commit != "" && commit != "unknown" {
		version += " (" + commit + ")"
	}
	if date != "" && date != "unknown" {
		version += " · " + date
	}
	return fmt.Sprintf("PadRelay %s\nUse a Steam Controller as an Xbox controller on Windows.\n\n%s. %s.\n%s\n%s\n%s",
		version, Copyright, UpstreamCopyright, License, Warranty, SourceURL)
}

func init() {
	if info, ok := debug.ReadBuildInfo(); ok {
		if Version == "" {
			Version = info.Main.Version
			if Version == "" || Version == "(devel)" {
				Version = "dev"
			}
		}
		for _, setting := range info.Settings {
			switch setting.Key {
			case "vcs.revision":
				if Commit == "" {
					if len(setting.Value) > 7 {
						Commit = setting.Value[:7]
					} else {
						Commit = setting.Value
					}
				}
			case "vcs.time":
				if Date == "" {
					if t, err := time.Parse(time.RFC3339, setting.Value); err == nil {
						Date = t.Format("2006-01-02")
					} else {
						Date = setting.Value
					}
				}
			}
		}
	}
	if Version == "" {
		Version = "dev"
	}
	if Commit == "" {
		Commit = "unknown"
	}
	if Date == "" {
		Date = "unknown"
	}
}
