package cefpayloads

import (
	_ "embed"
	"text/template"

	"padrelay.local/padrelay/config"
	steamcef "padrelay.local/padrelay/steam/cefinject"
)

// OverlayCallbackArgs carries the loopback URL the payload POSTs "1"/"0" to
// when the Steam overlay opens or closes.
type OverlayCallbackArgs struct {
	URL string `json:"url"`
}

type OverlayCallbackExecutor interface {
	steamcef.Executor[*OverlayCallbackArgs, *string]
}

//go:embed templates/overlay_callback.js.tmpl
var overlayCallbackJSTmpl string
var overlayCallbackJS = template.Must(
	template.New("overlayCallback").
		Delims("<<%", "%>>").Parse(overlayCallbackJSTmpl),
)

func NewOverlayCallback(cfg *config.Steam) OverlayCallbackExecutor {
	return steamcef.NewExecutor[*OverlayCallbackArgs, *string](cfg, overlayCallbackJS)
}
