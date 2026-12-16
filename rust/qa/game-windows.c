// Run only beside the isolated QA SDL build. Feed a real PadRelay Xbox
// button report to SDL's virtual driver in place of the system XInput driver.
#include <SDL3/SDL.h>
#include <stdio.h>
#include <stdlib.h>

static void require(bool ok)
{
    if (!ok) {
        fprintf(stderr, "Game client error: %s\n", SDL_GetError());
        exit(1);
    }
}

static SDL_Joystick *attach(Uint16 vendor, Uint16 product, const char *name, Uint16 buttons)
{
    SDL_VirtualJoystickDesc desc;
    SDL_INIT_INTERFACE(&desc);
    desc.type = SDL_JOYSTICK_TYPE_GAMEPAD;
    desc.name = name;
    desc.vendor_id = vendor;
    desc.product_id = product;
    desc.nbuttons = 15;
    desc.naxes = 6;
    SDL_Joystick *joy = SDL_OpenJoystick(SDL_AttachVirtualJoystick(&desc));
    require(joy != NULL);
    require(SDL_SetJoystickVirtualButton(joy, 0, (buttons & 0x1000) != 0));
    require(SDL_SetJoystickVirtualButton(joy, 1, (buttons & 0x2000) != 0));
    return joy;
}

static void read_all(void)
{
    for (int i = 0; i < 10; ++i) SDL_PumpEvents();
    int count = 0;
    SDL_JoystickID *ids = SDL_GetGamepads(&count);
    require(ids != NULL);
    for (int i = 0; i < count; ++i) {
        SDL_Gamepad *pad = SDL_OpenGamepad(ids[i]);
        require(pad != NULL);
        SDL_PumpEvents();
        printf("%04x:%04x A=%d B=%d\n", SDL_GetGamepadVendorForID(ids[i]),
               SDL_GetGamepadProductForID(ids[i]),
               SDL_GetGamepadButton(pad, SDL_GAMEPAD_BUTTON_SOUTH),
               SDL_GetGamepadButton(pad, SDL_GAMEPAD_BUTTON_EAST));
        SDL_CloseGamepad(pad);
    }
    SDL_free(ids);
}

__declspec(dllimport) int PadRelay_SetReadLock(const char *, Uint16, int);
__declspec(dllimport) SDL_hid_device *PadRelay_OpenHaptics(const char *);

static void check_sound_ports(void)
{
    for (int i = 0; i < 10; ++i) SDL_PumpEvents();
    int count = 0;
    SDL_JoystickID *ids = SDL_GetGamepads(&count);
    require(ids && count == 4);
    for (int i = 0; i < count; ++i) {
        SDL_Gamepad *pad = SDL_OpenGamepad(ids[i]);
        require(pad != NULL);
        const char *path = SDL_GetGamepadPath(pad);
        Uint16 pid = SDL_GetGamepadProduct(pad);
        require(path && PadRelay_SetReadLock(path, pid, 1) == 1);
        for (int pass = 0; pass < 2; ++pass) {
            SDL_hid_device *sound = PadRelay_OpenHaptics(path);
            require(sound != NULL);
            const unsigned char test[] = {0x86, 2, 2, 11};
            unsigned char reply[64] = {0};
            require(SDL_hid_write(sound, test, sizeof(test)) == (int)sizeof(test));
            for (int j = 0; j < 5; ++j) SDL_PumpEvents();
            require(SDL_hid_read_timeout(sound, reply, sizeof(reply), 0) == 3);
            require(reply[0] == 0x44 && reply[1] == 0x37 && reply[2] == 0x11);
            require(SDL_hid_read_timeout(sound, reply, sizeof(reply), 0) == 0);
            require(SDL_GetGamepadButton(pad, SDL_GAMEPAD_BUTTON_SOUTH));
            SDL_hid_close(sound);
        }
        require(PadRelay_SetReadLock(path, pid, 0) == 1);
        SDL_CloseGamepad(pad);
    }
    SDL_free(ids);
    puts("Protected audio replies and simultaneous input passed on all four transports.");
}

int main(int argc, char **argv)
{
    if (argc != 2 || !SDL_strstr(SDL_GetRevision(), "PadRelay-Simulated-HID")) return 2;
    require(SDL_Init(SDL_INIT_GAMEPAD));
    if (SDL_strcmp(argv[1], "--sound-ports") == 0) {
        check_sound_ports();
        SDL_Quit();
        return 0;
    }
    SDL_Joystick *other = attach(0x1234, 0xabcd, "Other Player", 0);
    for (int i = 0; i < 2; ++i) {
        SDL_Joystick *xbox = attach(0x045e, 0x028e, "Xbox 360 Controller", (Uint16)atoi(argv[1]));
        read_all();
        SDL_JoystickID id = SDL_GetJoystickID(xbox);
        SDL_CloseJoystick(xbox);
        require(SDL_DetachVirtualJoystick(id));
        SDL_PumpEvents();
    }
    SDL_CloseJoystick(other);
    SDL_Quit();
    return 0;
}
