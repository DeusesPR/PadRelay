package steam

import (
	"fmt"
	"log/slog"
	"os"
	"path"
	"strconv"
	"strings"

	"padrelay.local/padrelay/helper"
	"padrelay.local/padrelay/steam/vdf"
)

// MarkerEnvVar holds the app ID of PadRelay's marker shortcut.
const MarkerEnvVar = "PADRELAY_MARKER_ID"

// MarkerShortcutName is the name of the shortcut PadRelay creates in Steam.
const MarkerShortcutName = "PadRelay Marker"

// MarkerLaunchOptions identifies PadRelay's own shortcut among all non-Steam shortcuts.
const MarkerLaunchOptions = "--marker"

// ResolveMarker returns the app ID of PadRelay's marker shortcut, or 0 when none exists.
func ResolveMarker(steamDir string, steamUserID uint32) (appID uint32, resolvedDir string, err error) {
	if steamDir == "" {
		steamDir, err = steamPath()
		if err != nil {
			return 0, "", fmt.Errorf("could not detect Steam path: %w", err)
		}
	}
	if steamUserID == 0 {
		steamUserID, err = ActiveUserID()
		if err != nil || steamUserID == 0 {
			return 0, steamDir, fmt.Errorf("could not detect active Steam user: %w", err)
		}
	}
	shortcutsPath, err := ShortcutsPath(steamDir, steamUserID)
	if err != nil {
		return 0, steamDir, fmt.Errorf("could not locate shortcuts.vdf: %w", err)
	}
	appID, err = MarkerAppID(shortcutsPath)
	if err != nil {
		return 0, steamDir, fmt.Errorf("could not read shortcuts.vdf: %w", err)
	}
	return appID, steamDir, nil
}

// SetMarkerEnv exports the environment Steam Input and the overlay read at load time.
func SetMarkerEnv(steamDir string, steamUserID uint32) error {
	markerAppID, steamDir, err := ResolveMarker(steamDir, steamUserID)
	if err != nil {
		slog.Error("Failed to look up the PadRelay marker shortcut", "error", err)
		return err
	}
	if markerAppID == 0 {
		return ErrMarkerNotFound
	}

	// avoid showing ingame status in steam
	_ = os.Setenv("SteamClientLaunch", "0")
	_ = os.Setenv("SteamAppId", "0")
	_ = os.Setenv(MarkerEnvVar, strconv.FormatUint(uint64(markerAppID), 10))
	gameID := (uint64(markerAppID) << 32) | (2 << 24)
	_ = os.Setenv("SteamGameId", strconv.FormatUint(gameID, 10))
	_ = os.Setenv("SteamOverlayGameId", strconv.FormatUint(gameID, 10))
	_ = os.Setenv("SteamPath", steamDir)
	_ = os.Setenv("SteamVirtualGamepadInfo", path.Join(steamDir, "config", "virtualgamepadinfo.txt"))

	return nil
}

// MarkerAppID reads shortcuts.vdf and returns PadRelay's marker app ID, or 0.
func MarkerAppID(shortcutsPath string) (uint32, error) {
	file, err := os.Open(shortcutsPath)
	if err != nil {
		return 0, err
	}
	defer file.Close() //nolint:errcheck

	vdfData, err := vdf.Read(file)
	if err != nil {
		return 0, err
	}

	runningPath, err := helper.GetOwnExecutablePath()
	if err != nil {
		return 0, err
	}
	return MarkerAppIDFromData(vdfData, runningPath), nil
}

// MarkerAppIDFromData finds the shortcut whose exe contains exePath and whose
// launch options contain --marker. Other shortcuts are never matched.
func MarkerAppIDFromData(vdfData map[string]any, exePath string) uint32 {
	exePath = strings.ToLower(strings.ReplaceAll(exePath, "\\", "/"))

	shortcutsArray, ok := vdfData["shortcuts"].(map[string]any)
	if !ok {
		return 0
	}

	for _, shortcut := range shortcutsArray {
		shortcutMap, ok := shortcut.(map[string]any)
		if !ok {
			continue
		}

		var pathValue, argsValue, appIDValue any
		for key, value := range shortcutMap {
			switch {
			case strings.EqualFold(key, "exe"):
				pathValue = value
			case strings.EqualFold(key, "LaunchOptions"):
				argsValue = value
			case strings.EqualFold(key, "appid"):
				appIDValue = value
			}
		}

		pathStr, ok := pathValue.(string)
		if !ok {
			continue
		}
		argsStr, ok := argsValue.(string)
		if !ok {
			continue
		}

		if !strings.Contains(strings.ToLower(strings.ReplaceAll(pathStr, "\\", "/")), exePath) ||
			!strings.Contains(strings.ToLower(argsStr), MarkerLaunchOptions) {
			continue
		}
		if appIDValue == nil {
			return 0
		}
		parsedID, parseErr := strconv.ParseUint(fmt.Sprint(appIDValue), 10, 32)
		if parseErr != nil {
			return 0
		}
		return uint32(parsedID)
	}
	return 0
}
