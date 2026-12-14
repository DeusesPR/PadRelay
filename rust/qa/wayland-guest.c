// Only for the private diskless Wayland guest. Establish a native pointer
// on a compositor with no physical seat and walk a fixed set of editor controls.
#define _POSIX_C_SOURCE 200809L
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <linux/input-event-codes.h>
#include "pointer.h"

static struct zwlr_virtual_pointer_manager_v1 *manager;

static void add(void *data, struct wl_registry *registry, uint32_t name,
                const char *interface, uint32_t version) {
    (void)data;
    (void)version;
    const struct wl_interface *api = &zwlr_virtual_pointer_manager_v1_interface;
    if (!strcmp(api->name, interface)) {
        manager = wl_registry_bind(registry, name, api, 1);
    }
}

static void remove_global(void *data, struct wl_registry *registry, uint32_t name) {
    (void)data;
    (void)registry;
    (void)name;
}

static uint32_t ms(void) {
    struct timespec ts;
    clock_gettime(CLOCK_MONOTONIC, &ts);
    return ts.tv_sec * 1000u + ts.tv_nsec / 1000000;
}

static void flush(struct wl_display *display, struct zwlr_virtual_pointer_v1 *mouse) {
    zwlr_virtual_pointer_v1_frame(mouse);
    if (wl_display_roundtrip(display) < 0) {
        exit(3);
    }
    nanosleep(&(struct timespec){.tv_nsec = 370000000}, NULL);
}

int main(void) {
    char line[4096];
    FILE *boot = fopen("/proc/cmdline", "r");
    if (!boot || !fgets(line, sizeof line, boot) || !strstr(line, " padrelay_qa_guest=1")
        || getuid() != 1000 || !getenv("WLR_BACKENDS") || strcmp(getenv("WLR_BACKENDS"), "headless")) {
        return 1;
    }
    fclose(boot);
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) return 2;
    struct wl_registry *registry = wl_display_get_registry(display);
    struct wl_registry_listener listener = {.global = add, .global_remove = remove_global};
    wl_registry_add_listener(registry, &listener, NULL);
    if (wl_display_roundtrip(display) < 0 || !manager) return 3;
    struct zwlr_virtual_pointer_v1 *mouse =
        zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, NULL);
    flush(display, mouse);
    // View, Switch sets, Edit buttons, L4, Xbox X, Rapid, Save changes.
    const uint32_t points[][2] = {
        {252,217}, {1185,237}, {1242,609}, {1064,678},
        {1225,385}, {1227,542}, {1125,772}
    };
    for (size_t i = 0; i < sizeof points / sizeof points[0]; i++) {
        zwlr_virtual_pointer_v1_motion_absolute(mouse, ms(), points[i][0], points[i][1], 1360, 810);
        flush(display, mouse);
        zwlr_virtual_pointer_v1_button(mouse, ms(), BTN_LEFT, WL_POINTER_BUTTON_STATE_PRESSED);
        flush(display, mouse);
        zwlr_virtual_pointer_v1_button(mouse, ms(), BTN_LEFT, WL_POINTER_BUTTON_STATE_RELEASED);
        flush(display, mouse);
    }
    zwlr_virtual_pointer_v1_destroy(mouse);
    zwlr_virtual_pointer_manager_v1_destroy(manager);
    wl_registry_destroy(registry);
    wl_display_disconnect(display);
    return 0;
}
