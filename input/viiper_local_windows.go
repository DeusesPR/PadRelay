package input

import (
	"log/slog"

	"github.com/Alia5/VIIPER/padrelayembed"
	"github.com/Alia5/VIIPER/viiperclient"
)

func startLocalVIIPER() (*viiperclient.Client, string, *viiperembed.Host, func(), error) {
	return viiperembed.StartHost(slog.Default().With("component", "VIIPER"), true)
}
