// Only for the private diskless Wayland guest. Establish a native pointer
// on a compositor with no physical seat and walk a fixed set of editor controls.
#define _POSIX_C_SOURCE 200809L
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <time.h>
#include <unistd.h>
#include <linux/input.h>
#include <sys/ioctl.h>
#include <xkbcommon/xkbcommon.h>
#include "keyboard.h"
#include "pointer.h"

static struct zwlr_virtual_pointer_manager_v1 *manager;
static struct zwp_virtual_keyboard_manager_v1 *keyboards;
static struct wl_seat *seat;

static void add(void *data, struct wl_registry *registry, uint32_t name,
                const char *interface, uint32_t version) {
    (void)data;
    (void)version;
    const struct wl_interface *api = &zwlr_virtual_pointer_manager_v1_interface;
    if (!strcmp(api->name, interface)) {
        manager = wl_registry_bind(registry, name, api, 1);
    } else if (!strcmp(interface, zwp_virtual_keyboard_manager_v1_interface.name)) {
        keyboards = wl_registry_bind(registry, name, &zwp_virtual_keyboard_manager_v1_interface, 1);
    } else if (!strcmp(interface, wl_seat_interface.name)) {
        seat = wl_registry_bind(registry, name, &wl_seat_interface, 1);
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

// A headless compositor has no physical keyboard. Advertise an ordinary
// keymap so the editor gets native wl_keyboard.enter and leave notifications.
// The fixture never sends a key.
static int keep_seat(struct wl_display *display) {
    if (!seat || !keyboards) return 4;
    struct xkb_context *ctx = xkb_context_new(XKB_CONTEXT_NO_FLAGS);
    if (!ctx) return 4;
    struct xkb_keymap *map = xkb_keymap_new_from_names(ctx, NULL, XKB_KEYMAP_COMPILE_NO_FLAGS);
    if (!map) return 4;
    char *keys = xkb_keymap_get_as_string(map, XKB_KEYMAP_FORMAT_TEXT_V1);
    FILE *fp = tmpfile();
    if (!keys || !fp) return 4;
    const size_t n = strlen(keys) + 1;
    if (fwrite(keys, 1, n, fp) != n || fflush(fp)) return 4;
    struct zwp_virtual_keyboard_v1 *kb =
        zwp_virtual_keyboard_manager_v1_create_virtual_keyboard(keyboards, seat);
    zwp_virtual_keyboard_v1_keymap(kb, WL_KEYBOARD_KEYMAP_FORMAT_XKB_V1, fileno(fp), n);
    if (wl_display_roundtrip(display) < 0) return 4;
    fclose(fp);
    free(keys);
    xkb_keymap_unref(map);
    xkb_context_unref(ctx);
    puts("Seat ready");
    fflush(stdout);
    while (wl_display_dispatch(display) >= 0) {}
    return 0;
}

static int check_button(const char *device, int held) {
    FILE *file = fopen(device, "rb");
    if (!file) return 5;
    for (int i = 0; i < 100; i++) {
        uint8_t bits[KEY_CNT / 8] = {0};
        if (ioctl(fileno(file), EVIOCGKEY(sizeof(bits)), bits) < 0) return 5;
        if (!!(bits[BTN_A / 8] & (1u << (BTN_A % 8))) == held) {
            fclose(file);
            return 0;
        }
        nanosleep(&(struct timespec){.tv_nsec = 50000000}, NULL);
    }
    fprintf(stderr, "Expected Xbox A to be %s\n", held ? "pressed" : "released");
    fclose(file);
    return 5;
}

int main(int argc, char **argv) {
    char line[4096];
    FILE *boot = fopen("/proc/cmdline", "r");
    if (!boot || !fgets(line, sizeof line, boot) || !strstr(line, " padrelay_qa_guest=1")
        || getuid() != 1000 || !getenv("WLR_BACKENDS") || strcmp(getenv("WLR_BACKENDS"), "headless")) {
        return 1;
    }
    fclose(boot);
    if (argc == 3 && (!strcmp(argv[1], "up") || !strcmp(argv[1], "down"))) {
        return check_button(argv[2], !strcmp(argv[1], "down"));
    }
    struct wl_display *display = wl_display_connect(NULL);
    if (!display) return 2;
    struct wl_registry *registry = wl_display_get_registry(display);
    struct wl_registry_listener listener = {.global = add, .global_remove = remove_global};
    wl_registry_add_listener(registry, &listener, NULL);
    if (wl_display_roundtrip(display) < 0 || !manager) return 3;
    if (argc == 2 && !strcmp(argv[1], "seat")) return keep_seat(display);
    if (argc != 1) return 1;
    struct zwlr_virtual_pointer_v1 *mouse =
        zwlr_virtual_pointer_manager_v1_create_virtual_pointer(manager, NULL);
    flush(display, mouse);
    // View, Use as a set shortcut, Edit buttons, L4, Xbox X, Rapid, Save changes.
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
