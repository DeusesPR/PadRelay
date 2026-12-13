package steam

import (
	"context"
	"encoding/json"
	"errors"
	"fmt"
	"log/slog"
	"net/http"
	"os"
	"path/filepath"
	"strings"
	"time"

	"padrelay.local/padrelay/config"
)

const defaultCEFRemoteDebugPort = 8080

type TabInfo struct {
	Description          string `json:"description"`
	DevtoolsFrontendURL  string `json:"devtoolsFrontendUrl"`
	ID                   string `json:"id"`
	Title                string `json:"title"`
	Type                 string `json:"type"`
	URL                  string `json:"url"`
	WebSocketDebuggerURL string `json:"webSocketDebuggerUrl"`
}

func GetCEFTabs(ctx context.Context, cfg *config.Steam) ([]TabInfo, error) {

	remoteDebugPort := uint16(defaultCEFRemoteDebugPort)
	if cfg != nil && cfg.CEFRemoteDebugPort != 0 {
		remoteDebugPort = cfg.CEFRemoteDebugPort
	}

	if remoteDebugPort == defaultCEFRemoteDebugPort || remoteDebugPort == 0 {
		// find if user is running millennium and detect cef debug port
		port := GetCefDebugPort(ctx)
		if port != defaultCEFRemoteDebugPort {
			slog.Info("Likely running millennium...", "CEF Remote port", port)
			remoteDebugPort = port
		}
	}

	url := fmt.Sprintf("http://127.0.0.1:%d/json", remoteDebugPort)
	req, err := http.NewRequestWithContext(ctx, http.MethodGet, url, nil)
	if err != nil {
		return nil, err
	}

	client := &http.Client{Timeout: 1 * time.Second}
	resp, err := client.Do(req)
	if err != nil {
		return nil, err
	}
	defer resp.Body.Close() //nolint:errcheck

	if resp.StatusCode != http.StatusOK {
		return nil, fmt.Errorf("unexpected status code from CEF remote debug endpoint: %d", resp.StatusCode)
	}

	var tabs []TabInfo
	if err := json.NewDecoder(resp.Body).Decode(&tabs); err != nil {
		return nil, err
	}
	// Steam reports its debugger URLs with "localhost"; never resolve that name.
	for i := range tabs {
		tabs[i].WebSocketDebuggerURL = strings.Replace(
			tabs[i].WebSocketDebuggerURL, "ws://localhost:", "ws://127.0.0.1:", 1)
	}

	return tabs, nil
}

func GetCefDebugPort(ctx context.Context) uint16 {
	return getCefDebugPortWindows(ctx)
}

func CEFRemoteDebugReachable(ctx context.Context, cfg *config.Steam) bool {

	tabs, err := GetCEFTabs(ctx, cfg)
	if err != nil {
		slog.Debug("CEF remote debugging not reachable", "error", err)
		return false
	}

	for _, tab := range tabs {
		if strings.HasPrefix(tab.URL, "https://steamloopback.host") {
			return true
		}
	}

	return false
}

func CEFRemoteDebugEnableFilePresent(cfg *config.Steam) (bool, error) {
	steamDir := cfg.InstallDir
	var err error
	if steamDir == "" {
		steamDir, err = steamPath()
		if err != nil {
			slog.Error("Could not determine Steam Path", "error", err)
			return false, err
		}
	}

	_, err = os.Stat(filepath.Join(steamDir, ".cef-enable-remote-debugging"))
	if err == nil {
		return true, nil
	}
	if errors.Is(err, os.ErrNotExist) {
		return false, nil
	}
	slog.Error("Error checking for .cef-enable-remote-debugging file", "error", err)
	return false, err
}

// EnableCefRemoteDebug creates Steam's .cef-enable-remote-debugging file.
// fileCreated is false when the file was already present.
func EnableCefRemoteDebug(cfg *config.Steam) (fileCreated bool, err error) {
	filePresent, err := CEFRemoteDebugEnableFilePresent(cfg)
	if err != nil {
		return false, err
	}
	if filePresent {
		return false, nil
	}
	steamDir := cfg.InstallDir
	if steamDir == "" {
		steamDir, err = ExecuteableDir()
		if err != nil {
			return false, err
		}
	}
	filePath := filepath.Join(steamDir, ".cef-enable-remote-debugging")
	if err = os.WriteFile(filePath, nil, 0o644); err != nil {
		return false, err
	}
	return true, nil
}
