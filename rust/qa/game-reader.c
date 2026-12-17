// A separate game, with normal SDL discovery. No PadRelay code or SDL hints.
// Run only inside the diskless UHID guest (qa/kernel-guest.sh).
#include <SDL3/SDL.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>
#include <unistd.h>

static void fail(const char *message)
{
    fprintf(stderr, "Game client: %s (%s)\n", message, SDL_GetError());
    exit(1);
}

static void pump(void)
{
    SDL_Event event;
    while (SDL_PollEvent(&event)) {}
    SDL_UpdateGamepads();
    SDL_Delay(3);
}

static void wait_for(SDL_Gamepad *xbox, SDL_Gamepad *physical, bool pressed)
{
    const int axes[] = {19000, -8000, -22000, -9000, 16384, 24576};
    Uint64 deadline = SDL_GetTicks() + 4000;
    do {
        pump();
        if (!SDL_GamepadConnected(xbox) || SDL_GetGamepadButton(xbox, SDL_GAMEPAD_BUTTON_SOUTH))
            fail("lost Xbox or leaked original A into the mapped report");
        bool ok = SDL_GetGamepadButton(xbox, SDL_GAMEPAD_BUTTON_EAST) == pressed;
        if (physical)
            ok &= SDL_GetGamepadButton(physical, SDL_GAMEPAD_BUTTON_SOUTH) == pressed;
        for (int i = 0; i < 6; ++i) {
            int value = SDL_GetGamepadAxis(xbox, (SDL_GamepadAxis)i);
            ok &= pressed ? abs(value - axes[i]) < 260 : abs(value) < 6;
        }
        if (ok) return;
    } while (SDL_GetTicks() < deadline);
    fail(pressed ? "missing press or analog motion" : "stuck on release");
}

// Keep the same game process through a full controller power cycle. In
// particular the HID source must stay hidden when SDL runs discovery again.
static SDL_Gamepad *reconnect(SDL_Gamepad *old)
{
    Uint64 deadline = SDL_GetTicks() + 8000;
    while (SDL_GamepadConnected(old)) {
        pump();
        if (SDL_GetTicks() >= deadline) fail("Xbox stayed connected");
    }
    SDL_CloseGamepad(old);
    puts("vacant");
    if (getchar() != '\n') fail("missing ready signal");
    deadline = SDL_GetTicks() + 8000;
    SDL_Gamepad *pad = NULL;
    Uint64 settle = 0;
    do {
        pump();
        int count = 0;
        SDL_JoystickID *ids = SDL_GetGamepads(&count);
        if (!ids) fail("reconnect enumeration");
        if (count > 1) {
            for (int i = 0; i < count; ++i) {
                fprintf(stderr, "Game client: SDL id %u, VID/PID %04x:%04x\n",
                        ids[i], SDL_GetGamepadVendorForID(ids[i]), SDL_GetGamepadProductForID(ids[i]));
            }
            fail("duplicate after reconnect");
        }
        if (count == 1) {
            if (SDL_GetGamepadVendorForID(ids[0]) != 0x045e ||
                SDL_GetGamepadProductForID(ids[0]) != 0x028e)
                fail("raw controller after reconnect");
            if (!pad) {
                pad = SDL_OpenGamepad(ids[0]);
                if (!pad) fail("reopen gamepad");
                settle = SDL_GetTicks() + 500;
            }
        }
        SDL_free(ids);
        if (pad && SDL_GetTicks() >= settle) return pad;
    } while (SDL_GetTicks() < deadline);
    fail("no replacement Xbox");
    return NULL;
}

int main(int argc, char **argv)
{
    if (getuid() != 1000 || argc != 2) return 2;
    bool baseline = strcmp(argv[1], "baseline") == 0;
    setvbuf(stdout, NULL, _IOLBF, 0);
    if (!SDL_Init(SDL_INIT_GAMEPAD)) fail("init");
    for (int i = 0; i < 12; ++i) pump();
    int count = 0;
    SDL_JoystickID *ids = SDL_GetGamepads(&count);
    if (!ids) fail("enumeration");
    SDL_Gamepad *xbox = NULL, *physical = NULL;
    for (int i = 0; i < count; ++i) {
        Uint16 vendor = SDL_GetGamepadVendorForID(ids[i]);
        Uint16 product = SDL_GetGamepadProductForID(ids[i]);
        SDL_Gamepad *pad = SDL_OpenGamepad(ids[i]);
        if (!pad) fail("open gamepad");
        if (vendor == 0x045e && product == 0x028e && !xbox) xbox = pad;
        else if (vendor == 0x28de && product == 0x1303 && !physical) physical = pad;
        else fail("duplicate or unexpected gamepad");
    }
    SDL_free(ids);
    if (!xbox) fail("missing virtual Xbox");
    puts("open");
    wait_for(xbox, physical, true);
    fprintf(stderr, "SDL %d %s: %d pad(s), physical A=%d, mapped B=1, six axes OK\n",
            SDL_GetVersion(), argv[1], count, physical != NULL);
    if (baseline != (physical != NULL)) fail("wrong physical input visibility");
    puts("pressed");
    wait_for(xbox, physical, false);
    puts("neutral");
    if (!SDL_RumbleGamepad(xbox, 43000, 17000, 225)) fail("rumble");
    Uint64 deadline = SDL_GetTicks() + 400;
    do { pump(); } while (SDL_GetTicks() < deadline);
    puts("feedback");
    if (!strcmp(argv[1], "allowlist") || !strcmp(argv[1], "automatic")) {
        xbox = reconnect(xbox);
        wait_for(xbox, NULL, false);
        puts("open");
        wait_for(xbox, NULL, true);
        puts("pressed");
        wait_for(xbox, NULL, false);
        fprintf(stderr, "Same game after reconnect: one Xbox, mapped B, six axes and release OK\n");
    }
    if (physical) SDL_CloseGamepad(physical);
    SDL_CloseGamepad(xbox);
    SDL_Quit();
    return 0;
}
