#include <SDL3/SDL_mouse.h>

int padrelaySetWindowRelativeMouseModeBridge(void *window, int enabled) {
	return SDL_SetWindowRelativeMouseMode((SDL_Window *)window, enabled != 0) ? 1 : 0;
}

int padrelayGetWindowRelativeMouseModeBridge(void *window) {
	return SDL_GetWindowRelativeMouseMode((SDL_Window *)window) ? 1 : 0;
}
