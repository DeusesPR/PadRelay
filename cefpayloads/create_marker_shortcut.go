package cefpayloads

import (
	_ "embed"
	"text/template"

	"padrelay.local/padrelay/config"
	steamcef "padrelay.local/padrelay/steam/cefinject"
)

type CreateMarkerShortcutArgs struct {
	ExePath string `json:"ExePath"`
}

type CreateMarkerShortcutExecutor interface {
	steamcef.Executor[*CreateMarkerShortcutArgs, uint32]
}

//go:embed templates/create_marker_shortcut.js.tmpl
var createMarkerShortcutJSTmpl string
var createMarkerShortcutJS = template.Must(
	template.New("createMarkerShortcut").
		Delims("<<%", "%>>").Parse(createMarkerShortcutJSTmpl),
)

func NewCreateMarkerShortcut(cfg *config.Steam) CreateMarkerShortcutExecutor {
	return steamcef.NewExecutor[*CreateMarkerShortcutArgs, uint32](cfg, createMarkerShortcutJS)
}
