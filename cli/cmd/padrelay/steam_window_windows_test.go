package padrelay

import (
	"context"
	"runtime"
	"slices"
	"testing"
	"time"

	"padrelay.local/padrelay/sdl"
)

// Exercise the same hidden window and DLL shipped with the installer.
// No Steam login, controller, overlay hook or virtual driver is involved.
func TestSteamInputHiddenWindowWithShippingSDL(t *testing.T) {
	runtime.LockOSThread()
	defer runtime.UnlockOSThread()
	app := &PadRelay{}
	w, renderer, err := app.createWindow()
	if err != nil {
		t.Fatal(err)
	}
	defer sdl.Quit()
	defer w.Destroy()
	defer renderer.Destroy()
	if flags := w.GetWindowFlags(); flags&sdl.WindowFlagHidden == 0 || flags&sdl.WindowFlagVulkan != 0 {
		t.Fatalf("expected a hidden SDL renderer without a Vulkan surface, flags=%#x", flags)
	}
}

func TestStandaloneReturnOpensEditorExactlyOnce(t *testing.T) {
	for _, args := range [][]string{nil, {"--steam.wait-for-login"}, {"--open-editor=false"}, {"--marker", "--open-editor"}, {"run", "--open-editor=false", "--steam.wait-for-login"}} {
		var app PadRelay
		app.OpenEditor = true
		returned := standaloneArgs(args)
		active, next := app.launchArgs(returned, false, false)
		if !active || slices.Contains(returned, "--marker") || slices.Contains(returned, "--open-editor=false") {
			t.Fatalf("did not open Standalone from %v, got %v", args, returned)
		}
		if slices.Contains(args, "--steam.wait-for-login") != slices.Contains(next, "--steam.wait-for-login") {
			t.Fatal("lost unrelated flags")
		}
		if again, _ := new(PadRelay).launchArgs(next, false, false); again {
			t.Fatal("repeated editor activation")
		}
	}
}

func TestWaitingForClosedSteamIsCancellable(t *testing.T) {
	ctx, stop := context.WithCancel(t.Context())
	defer stop()
	calls := 0
	if waitForClient(ctx, func() bool { calls++; stop(); return false }, time.Hour) || calls != 1 {
		t.Fatal("ignoring cancellation")
	}
	if !waitForClient(t.Context(), func() bool { calls++; return calls == 3 }, time.Millisecond) {
		t.Fatal("missed Steam starting")
	}
}
