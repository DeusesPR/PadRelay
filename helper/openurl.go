package helper

import (
	"log/slog"
	"os/exec"
	"strings"
)

// OpenURL hands url to the Windows shell (used for steam:// URLs).
func OpenURL(url string) error {
	slog.Debug("Opening URL", "url", url)
	e := exec.Command("rundll32.exe", "url.dll,FileProtocolHandler", strings.ReplaceAll(url, "&", "^&"))
	if err := e.Start(); err != nil {
		return err
	}
	return e.Wait()
}
