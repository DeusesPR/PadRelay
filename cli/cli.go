package cli

import (
	"padrelay.local/padrelay/cli/cmd/checkrates"
	"padrelay.local/padrelay/cli/cmd/monitorinput"
	"padrelay.local/padrelay/cli/cmd/padrelay"
	"padrelay.local/padrelay/config"
)

type CLI struct {
	Config       config.Global             `embed:""`
	PadRelay     padrelay.PadRelay         `cmd:"" help:"Run PadRelay (Default)" default:"withargs" name:"run"`
	CheckRates   checkrates.CheckRates     `cmd:"" name:"checkrates" help:"Measure Steam Input polling rate"`
	MonitorInput monitorinput.MonitorInput `cmd:"" name:"inputmon" help:"Log gamepad input changes to console"`
}
