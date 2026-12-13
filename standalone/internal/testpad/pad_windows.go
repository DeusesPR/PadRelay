// Package testpad is imported only by Standalone tests. The SDL descriptor is
// defined in C so the tests use the pinned library's alignment and ABI.
package testpad

/*
#cgo CFLAGS: -I${SRCDIR}/../../../deps/SDL/include
#cgo LDFLAGS: -L${SRCDIR}/../../../deps/SDL/build/lib -lSDL3
#include <SDL3/SDL.h>

static SDL_JoystickID attach_test_pad(void) {
    SDL_VirtualJoystickDesc d;
    SDL_INIT_INTERFACE(&d);
    d.type = SDL_JOYSTICK_TYPE_GAMEPAD;
    d.name = "PadRelay test controller";
    d.vendor_id = 0x28de;
    d.product_id = 0x1304;
    d.naxes = SDL_GAMEPAD_AXIS_COUNT;
    d.nbuttons = SDL_GAMEPAD_BUTTON_COUNT;
    return SDL_AttachVirtualJoystick(&d);
}
*/
import "C"

func Initialized() bool { return C.SDL_WasInit(0) != 0 }

// Attach creates a process-local SDL joystick, with no OS device or outputs.
func Attach() uint32 { return uint32(C.attach_test_pad()) }
