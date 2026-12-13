package sdl

/*
#include <SDL3/SDL_timer.h>
*/
import "C"

// GetTicksNS uses the same monotonic clock as BaseEvent.Timestamp. Sensor
// timestamps, on the other hand, can have a device-specific origin.
func GetTicksNS() uint64 {
	return uint64(C.SDL_GetTicksNS())
}
