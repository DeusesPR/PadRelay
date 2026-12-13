package cefpayloads

import (
	_ "embed"
	"text/template"

	"padrelay.local/padrelay/config"
	steamcef "padrelay.local/padrelay/steam/cefinject"
)

type OpenConfiguratorArgs struct {
	AppID uint32 `json:"appId"`
}

type OpenConfiguratorExecutor interface {
	steamcef.Executor[*OpenConfiguratorArgs, *struct{}]
}

//go:embed templates/open_configurator.js.tmpl
var openConfiguratorJSTmpl string
var openConfiguratorJS = template.Must(
	template.New("openConfigurator").
		Delims("<<%", "%>>").Parse(openConfiguratorJSTmpl),
)

func NewOpenConfigurator(cfg *config.Steam) OpenConfiguratorExecutor {
	return steamcef.NewExecutor[*OpenConfiguratorArgs, *struct{}](cfg, openConfiguratorJS)
}
