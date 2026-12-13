package autostart

import "testing"

func TestCommandMatchesInstaller(t *testing.T) {
	got := Command(`C:\Users\me\AppData\Local\PadRelay\PadRelay.exe`)
	want := `"C:\Users\me\AppData\Local\PadRelay\PadRelay.exe" --steam.wait-for-login`
	if got != want {
		t.Fatalf("got %s, want %s", got, want)
	}
}
