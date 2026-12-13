package steam

import "testing"

func shortcut(exe, opts string, appID uint32) map[string]any {
	return map[string]any{"exe": exe, "LaunchOptions": opts, "appid": appID}
}

func TestMarkerAppIDFromData(t *testing.T) {
	const padrelay = `C:\Users\me\AppData\Local\PadRelay\PadRelay.exe`
	data := map[string]any{"shortcuts": map[string]any{
		// A SISR marker must never be matched, even though it has --marker.
		"0": shortcut(`"C:\Program Files\SISR\SISR.exe"`, "--marker", 111),
		// PadRelay without --marker is not the marker.
		"1": shortcut(`"`+padrelay+`"`, "--steam.wait-for-login", 222),
		"2": shortcut(`"`+padrelay+`"`, "--marker", 333),
	}}
	if got := MarkerAppIDFromData(data, padrelay); got != 333 {
		t.Fatalf("PadRelay marker: got %d, want 333", got)
	}
}

func TestMarkerAppIDFromDataIgnoresOtherShortcuts(t *testing.T) {
	const padrelay = `C:\PadRelay\PadRelay.exe`
	data := map[string]any{"shortcuts": map[string]any{
		"0": shortcut(`"C:\SISR\SISR.exe"`, "--marker", 111),
		"1": shortcut(`"C:\Games\game.exe"`, "", 222),
	}}
	if got := MarkerAppIDFromData(data, padrelay); got != 0 {
		t.Fatalf("got %d, want 0", got)
	}
	if got := MarkerAppIDFromData(map[string]any{}, padrelay); got != 0 {
		t.Fatalf("empty data: got %d, want 0", got)
	}
}

func TestMarkerEnvPrefix(t *testing.T) {
	if MarkerEnvVar != "PADRELAY_MARKER_ID" {
		t.Fatalf("unexpected marker env var %q", MarkerEnvVar)
	}
}
