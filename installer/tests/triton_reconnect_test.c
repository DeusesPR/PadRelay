/*
 * Host regression tests for the patched SDL_hidapi_steam_triton.c driver.
 *
 * Compiled in isolation against an untracked copy of deps/SDL's
 * SDL_hidapi_steam_triton.c after applying installer/patches/triton-reconnect.patch.
 * No real HID devices or system services are accessed.
 */

#include <math.h>
#include <stdbool.h>
#include <stddef.h>
#include <stdint.h>
#include <stdio.h>
#include <stdlib.h>
#include <string.h>

typedef uint8_t Uint8;
typedef int16_t Sint16;
typedef uint16_t Uint16;
typedef uint32_t Uint32;
typedef uint64_t Uint64;
typedef uint32_t SDL_JoystickID;
typedef int SDL_GamepadType;
typedef int SDL_SensorType;
typedef void (*SDL_HintCallback)(void *userdata, const char *name, const char *oldValue, const char *newValue);

#define SDL_JOYSTICK_HIDAPI 1
#define SDL_JOYSTICK_HIDAPI_STEAM_TRITON 1
#define SDL_HIDAPI_DEFAULT true
#define SDL_HINT_JOYSTICK_HIDAPI "SDL_JOYSTICK_HIDAPI"
#define SDL_HINT_JOYSTICK_HIDAPI_STEAM "SDL_HINT_JOYSTICK_HIDAPI_STEAM"

#define USB_VENDOR_VALVE 0x28de
#define USB_PRODUCT_VALVE_STEAM_TRITON 0x1302
#define USB_PRODUCT_VALVE_STEAM_PROTEUS_DONGLE 0x1304
#define USB_PRODUCT_VALVE_STEAM_NEREID_DONGLE 0x1305

#define SDL_JOYSTICK_CAP_RUMBLE 0x00000010
#define SDL_LOG_CATEGORY_INPUT 1
#define SDL_PI_F 3.14159265358979323846f
#define SDL_STANDARD_GRAVITY 9.80665f
#define SDL_NS_PER_US 1000ULL
#define SDL_US_TO_NS(US) (((Uint64)(US)) * SDL_NS_PER_US)

#define SDL_HAT_CENTERED 0x00
#define SDL_HAT_UP       0x01
#define SDL_HAT_RIGHT    0x02
#define SDL_HAT_DOWN     0x04
#define SDL_HAT_LEFT     0x08

enum {
    SDL_GAMEPAD_BUTTON_SOUTH = 0,
    SDL_GAMEPAD_BUTTON_EAST,
    SDL_GAMEPAD_BUTTON_WEST,
    SDL_GAMEPAD_BUTTON_NORTH,
    SDL_GAMEPAD_BUTTON_BACK,
    SDL_GAMEPAD_BUTTON_GUIDE,
    SDL_GAMEPAD_BUTTON_START,
    SDL_GAMEPAD_BUTTON_LEFT_STICK,
    SDL_GAMEPAD_BUTTON_RIGHT_STICK,
    SDL_GAMEPAD_BUTTON_LEFT_SHOULDER,
    SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER,
};

enum {
    SDL_GAMEPAD_AXIS_LEFTX = 0,
    SDL_GAMEPAD_AXIS_LEFTY,
    SDL_GAMEPAD_AXIS_RIGHTX,
    SDL_GAMEPAD_AXIS_RIGHTY,
    SDL_GAMEPAD_AXIS_LEFT_TRIGGER,
    SDL_GAMEPAD_AXIS_RIGHT_TRIGGER,
    SDL_GAMEPAD_AXIS_COUNT
};

enum {
    SDL_GAMEPAD_CAPSENSE_LEFT_STICK = 0,
    SDL_GAMEPAD_CAPSENSE_RIGHT_STICK,
    SDL_GAMEPAD_CAPSENSE_LEFT_GRIP,
    SDL_GAMEPAD_CAPSENSE_RIGHT_GRIP,
};

enum {
    SDL_SENSOR_ACCEL = 1,
    SDL_SENSOR_GYRO = 2,
};

typedef enum {
    SDL_POWERSTATE_ERROR = -1,
    SDL_POWERSTATE_UNKNOWN = 0,
    SDL_POWERSTATE_ON_BATTERY,
    SDL_POWERSTATE_NO_BATTERY,
    SDL_POWERSTATE_CHARGING,
    SDL_POWERSTATE_CHARGED
} SDL_PowerState;

typedef struct SDL_hid_device {
    int id;
} SDL_hid_device;

typedef struct SDL_Joystick {
    SDL_JoystickID instance_id;
    bool open;
    bool poisoned;
    int nbuttons;
    int naxes;
    int nhats;
    int nsensors;
    int ntouchpads;
    int ncapsenses;
    bool buttons[32];
    int button_events;
    Uint8 hat;
    int hat_events;
    bool capsense[8];
    int capsense_events;
    int touchpad_events;
    bool last_touch_down[2];
    float last_touch_x[2];
    float last_touch_y[2];
    int gyro_events;
    Uint64 last_gyro_ts;
    int accel_events;
    Uint64 last_accel_ts;
    int power_events;
    SDL_PowerState battery_state;
    int battery_percent;
} SDL_Joystick;

struct SDL_HIDAPI_DeviceDriver;

typedef struct SDL_HIDAPI_Device {
    char *name;
    Uint16 vendor_id;
    Uint16 product_id;
    struct SDL_HIDAPI_DeviceDriver *driver;
    void *context;
    SDL_hid_device *dev;
    int num_joysticks;
    SDL_JoystickID *joysticks;
} SDL_HIDAPI_Device;

typedef struct SDL_HIDAPI_DeviceDriver {
    const char *name;
    bool enabled;
    void (*RegisterHints)(SDL_HintCallback callback, void *userdata);
    void (*UnregisterHints)(SDL_HintCallback callback, void *userdata);
    bool (*IsEnabled)(void);
    bool (*IsSupportedDevice)(SDL_HIDAPI_Device *device, const char *name, SDL_GamepadType type, Uint16 vendor_id, Uint16 product_id, Uint16 version, int interface_number, int interface_class, int interface_subclass, int interface_protocol);
    bool (*InitDevice)(SDL_HIDAPI_Device *device);
    int (*GetDevicePlayerIndex)(SDL_HIDAPI_Device *device, SDL_JoystickID instance_id);
    void (*SetDevicePlayerIndex)(SDL_HIDAPI_Device *device, SDL_JoystickID instance_id, int player_index);
    bool (*UpdateDevice)(SDL_HIDAPI_Device *device);
    bool (*OpenJoystick)(SDL_HIDAPI_Device *device, SDL_Joystick *joystick);
    bool (*RumbleJoystick)(SDL_HIDAPI_Device *device, SDL_Joystick *joystick, Uint16 low_frequency_rumble, Uint16 high_frequency_rumble);
    bool (*RumbleJoystickTriggers)(SDL_HIDAPI_Device *device, SDL_Joystick *joystick, Uint16 left_rumble, Uint16 right_rumble);
    Uint32 (*GetJoystickCapabilities)(SDL_HIDAPI_Device *device, SDL_Joystick *joystick);
    bool (*SetJoystickLED)(SDL_HIDAPI_Device *device, SDL_Joystick *joystick, Uint8 red, Uint8 green, Uint8 blue);
    bool (*SendJoystickEffect)(SDL_HIDAPI_Device *device, SDL_Joystick *joystick, const void *data, int size);
    bool (*SetJoystickSensorsEnabled)(SDL_HIDAPI_Device *device, SDL_Joystick *joystick, bool enabled);
    void (*CloseJoystick)(SDL_HIDAPI_Device *device, SDL_Joystick *joystick);
    void (*FreeDevice)(SDL_HIDAPI_Device *device);
} SDL_HIDAPI_DeviceDriver;

/* ---------- Fake SDL / HIDAPI runtime ---------- */

typedef struct {
    int len; /* >= 0: packet length, < 0: simulate read error */
    Uint8 data[64];
} QueuedPacket;

typedef struct {
    size_t len;
    Uint8 data[64];
} RecordedWrite;

typedef struct {
    bool joysticks_locked;
    Uint64 ticks_ms;
    Uint64 ticks_ns;

    QueuedPacket rx_queue[64];
    int rx_head;
    int rx_tail;

    int next_write_rc; /* 0 = normal (return len), < 0 = fail with rc */
    int fail_write_count; /* if > 0, fail next N writes then succeed */
    int write_count;
    RecordedWrite writes[64];

    int next_feature_rc; /* 0 = normal (return len), < 0 = fail */
    int feature_count;
    RecordedWrite features[64];

    bool fail_next_connect;
    int connect_count;
    int disconnect_count;
    SDL_JoystickID next_joystick_id;

    SDL_Joystick *active_joystick;
    SDL_Joystick *watch_open_target; /* if non-NULL, synchronously open on Connect */
    bool poison_on_disconnect;
    int poisoned_access_count;
} FakeEnv;

static FakeEnv g_env;

/* Forward declaration so synchronous open/close hooks can call the real driver */
extern SDL_HIDAPI_DeviceDriver SDL_HIDAPI_DriverSteamTriton;

static void env_reset(void)
{
    memset(&g_env, 0, sizeof(g_env));
    g_env.joysticks_locked = true;
    g_env.ticks_ms = 1000;
    g_env.ticks_ns = 1000000000ULL;
    g_env.next_joystick_id = 1;
}

static void env_push_packet(const void *data, int len)
{
    if (g_env.rx_tail >= 64) {
        fprintf(stderr, "rx_queue overflow\n");
        exit(2);
    }
    QueuedPacket *slot = &g_env.rx_queue[g_env.rx_tail++];
    slot->len = len;
    if (len > 0 && data) {
        memcpy(slot->data, data, (size_t)len);
    }
}

static void env_push_read_error(void)
{
    env_push_packet(NULL, -1);
}

static void *SDL_calloc(size_t nmemb, size_t size)
{
    return calloc(nmemb, size);
}

static Uint64 SDL_GetTicks(void)
{
    return g_env.ticks_ms;
}

static Uint64 SDL_GetTicksNS(void)
{
    return g_env.ticks_ns;
}

static void SDL_AssertJoysticksLocked(void)
{
    if (!g_env.joysticks_locked) {
        fprintf(stderr, "SDL_AssertJoysticksLocked failed!\n");
        exit(2);
    }
}

static bool SDL_Unsupported(void)
{
    return false;
}

static const char *SDL_GetError(void)
{
    return "simulated hid error";
}

static void SDL_LogError(int category, const char *fmt, ...)
{
    (void)category;
    (void)fmt;
}

static void SDL_AddHintCallback(const char *name, SDL_HintCallback callback, void *userdata)
{
    (void)name;
    (void)callback;
    (void)userdata;
}

static void SDL_RemoveHintCallback(const char *name, SDL_HintCallback callback, void *userdata)
{
    (void)name;
    (void)callback;
    (void)userdata;
}

static bool SDL_GetHintBoolean(const char *name, bool default_value)
{
    (void)name;
    return default_value;
}

static bool SDL_IsJoystickSteamTriton(Uint16 vendor_id, Uint16 product_id)
{
    return vendor_id == USB_VENDOR_VALVE &&
           (product_id == USB_PRODUCT_VALVE_STEAM_TRITON ||
            product_id == 0x1303 ||
            product_id == USB_PRODUCT_VALVE_STEAM_PROTEUS_DONGLE ||
            product_id == USB_PRODUCT_VALVE_STEAM_NEREID_DONGLE);
}

static void HIDAPI_SetDeviceName(SDL_HIDAPI_Device *device, const char *name)
{
    free(device->name);
    device->name = strdup(name);
}

static int SDL_hid_read(SDL_hid_device *dev, unsigned char *data, size_t length)
{
    (void)dev;
    if (g_env.rx_head >= g_env.rx_tail) {
        return 0;
    }
    QueuedPacket pkt = g_env.rx_queue[g_env.rx_head++];
    if (pkt.len < 0) {
        return pkt.len;
    }
    size_t n = (size_t)pkt.len < length ? (size_t)pkt.len : length;
    memcpy(data, pkt.data, n);
    return (int)n;
}

static int SDL_hid_write(SDL_hid_device *dev, const unsigned char *data, size_t length)
{
    (void)dev;
    if (g_env.write_count < 64) {
        RecordedWrite *w = &g_env.writes[g_env.write_count];
        w->len = length < 64 ? length : 64;
        memcpy(w->data, data, w->len);
    }
    g_env.write_count++;

    if (g_env.fail_write_count > 0) {
        g_env.fail_write_count--;
        return -1;
    }
    if (g_env.next_write_rc < 0) {
        return g_env.next_write_rc;
    }
    return (int)length;
}

static int SDL_hid_send_feature_report(SDL_hid_device *dev, const unsigned char *data, size_t length)
{
    (void)dev;
    if (g_env.feature_count < 64) {
        RecordedWrite *f = &g_env.features[g_env.feature_count];
        f->len = length < 64 ? length : 64;
        memcpy(f->data, data, f->len);
    }
    g_env.feature_count++;

    if (g_env.next_feature_rc < 0) {
        return g_env.next_feature_rc;
    }
    return (int)length;
}

static void init_joystick_struct(SDL_Joystick *joy, SDL_JoystickID id)
{
    memset(joy, 0, sizeof(*joy));
    joy->instance_id = id;
    joy->battery_state = SDL_POWERSTATE_UNKNOWN;
    joy->battery_percent = -1;
}

static bool open_joystick_like_sdl(SDL_HIDAPI_Device *device, SDL_Joystick *joy)
{
    if (device->num_joysticks == 0) {
        return false;
    }
    init_joystick_struct(joy, device->joysticks[0]);
    /* Mirror HIDAPI_JoystickOpen(): drain pending reports before OpenJoystick. */
    device->driver->UpdateDevice(device);
    if (device->num_joysticks == 0) {
        return false;
    }
    if (!device->driver->OpenJoystick(device, joy)) {
        return false;
    }
    joy->open = true;
    g_env.active_joystick = joy;
    return true;
}

static void close_joystick_like_sdl(SDL_HIDAPI_Device *device, SDL_Joystick *joy)
{
    if (joy && joy->open) {
        device->driver->CloseJoystick(device, joy);
        joy->open = false;
        if (g_env.active_joystick == joy) {
            g_env.active_joystick = NULL;
        }
    }
}

static bool HIDAPI_JoystickConnected(SDL_HIDAPI_Device *device, SDL_JoystickID *pJoystickID)
{
    SDL_AssertJoysticksLocked();
    if (g_env.fail_next_connect) {
        g_env.fail_next_connect = false;
        return false;
    }
    SDL_JoystickID id = g_env.next_joystick_id++;
    SDL_JoystickID *arr = (SDL_JoystickID *)realloc(device->joysticks, (size_t)(device->num_joysticks + 1) * sizeof(*arr));
    if (!arr) {
        return false;
    }
    device->joysticks = arr;
    device->joysticks[device->num_joysticks++] = id;
    if (pJoystickID) {
        *pJoystickID = id;
    }
    g_env.connect_count++;

    if (g_env.watch_open_target) {
        SDL_Joystick *target = g_env.watch_open_target;
        g_env.watch_open_target = NULL;
        open_joystick_like_sdl(device, target);
    }
    return true;
}

static void HIDAPI_JoystickDisconnected(SDL_HIDAPI_Device *device, SDL_JoystickID joystickID)
{
    SDL_AssertJoysticksLocked();
    for (int i = 0; i < device->num_joysticks; ++i) {
        if (device->joysticks[i] == joystickID) {
            if (g_env.active_joystick && g_env.active_joystick->instance_id == joystickID) {
                SDL_Joystick *old = g_env.active_joystick;
                device->driver->CloseJoystick(device, old);
                old->open = false;
                if (g_env.poison_on_disconnect) {
                    old->poisoned = true;
                }
                g_env.active_joystick = NULL;
            }
            for (int j = i; j + 1 < device->num_joysticks; ++j) {
                device->joysticks[j] = device->joysticks[j + 1];
            }
            device->num_joysticks--;
            if (device->num_joysticks == 0) {
                free(device->joysticks);
                device->joysticks = NULL;
            }
            g_env.disconnect_count++;
            break;
        }
    }
}

static SDL_Joystick *SDL_GetJoystickFromID(SDL_JoystickID id)
{
    if (g_env.active_joystick && g_env.active_joystick->open && g_env.active_joystick->instance_id == id) {
        return g_env.active_joystick;
    }
    return NULL;
}

static void check_not_poisoned(SDL_Joystick *joystick)
{
    if (!joystick || joystick->poisoned) {
        g_env.poisoned_access_count++;
    }
}

static void SDL_SendJoystickButton(Uint64 timestamp, SDL_Joystick *joystick, Uint8 button, bool down)
{
    (void)timestamp;
    check_not_poisoned(joystick);
    if (!joystick || joystick->poisoned || button >= 32) {
        return;
    }
    if (joystick->buttons[button] != down) {
        joystick->buttons[button] = down;
        joystick->button_events++;
    }
}

static void SDL_SendJoystickCapSense(Uint64 timestamp, SDL_Joystick *joystick, int index, bool down)
{
    (void)timestamp;
    check_not_poisoned(joystick);
    if (!joystick || joystick->poisoned || index < 0 || index >= 8) {
        return;
    }
    if (joystick->capsense[index] != down) {
        joystick->capsense[index] = down;
        joystick->capsense_events++;
    }
}

static void SDL_SendJoystickHat(Uint64 timestamp, SDL_Joystick *joystick, Uint8 hat, Uint8 value)
{
    (void)timestamp;
    (void)hat;
    check_not_poisoned(joystick);
    if (!joystick || joystick->poisoned) {
        return;
    }
    if (joystick->hat != value) {
        joystick->hat = value;
        joystick->hat_events++;
    }
}

static void SDL_SendJoystickAxis(Uint64 timestamp, SDL_Joystick *joystick, Uint8 axis, Sint16 value)
{
    (void)timestamp;
    (void)axis;
    (void)value;
    check_not_poisoned(joystick);
}

static void SDL_SendJoystickTouchpad(Uint64 timestamp, SDL_Joystick *joystick, int touchpad, int finger, bool down, float x, float y, float pressure)
{
    (void)timestamp;
    (void)finger;
    (void)pressure;
    check_not_poisoned(joystick);
    if (!joystick || joystick->poisoned || touchpad < 0 || touchpad >= 2) {
        return;
    }
    joystick->touchpad_events++;
    joystick->last_touch_down[touchpad] = down;
    joystick->last_touch_x[touchpad] = x;
    joystick->last_touch_y[touchpad] = y;
}

static void SDL_SendJoystickSensor(Uint64 timestamp, SDL_Joystick *joystick, SDL_SensorType type, Uint64 sensor_timestamp, const float *data, int num_values)
{
    (void)timestamp;
    (void)data;
    (void)num_values;
    check_not_poisoned(joystick);
    if (!joystick || joystick->poisoned) {
        return;
    }
    if (type == SDL_SENSOR_GYRO) {
        joystick->gyro_events++;
        joystick->last_gyro_ts = sensor_timestamp;
    } else if (type == SDL_SENSOR_ACCEL) {
        joystick->accel_events++;
        joystick->last_accel_ts = sensor_timestamp;
    }
}

static void SDL_SendJoystickPowerInfo(SDL_Joystick *joystick, SDL_PowerState state, int percent)
{
    SDL_AssertJoysticksLocked();
    check_not_poisoned(joystick);
    if (!joystick || joystick->poisoned) {
        return;
    }
    if (state != joystick->battery_state || percent != joystick->battery_percent) {
        joystick->battery_state = state;
        joystick->battery_percent = percent;
        joystick->power_events++;
    }
}

static void SDL_PrivateJoystickAddSensor(SDL_Joystick *joystick, SDL_SensorType type, float rate)
{
    (void)type;
    (void)rate;
    joystick->nsensors++;
}

static void SDL_PrivateJoystickAddTouchpad(SDL_Joystick *joystick, int nfingers)
{
    (void)nfingers;
    joystick->ntouchpads++;
}

static void SDL_PrivateJoystickAddCapSense(SDL_Joystick *joystick, int type)
{
    (void)type;
    joystick->ncapsenses++;
}

/* Pull in the real patched Triton driver directly. */
#include "SDL_hidapi_steam_triton.c"

/* ---------- Packet builders & assertions ---------- */

#define CHECK(cond) do { \
    if (!(cond)) { \
        fprintf(stderr, "FAIL %s:%d: %s\n", __FILE__, __LINE__, #cond); \
        return 1; \
    } \
} while (0)

static void setup_device(SDL_HIDAPI_Device *dev, SDL_hid_device *hid, Uint16 product_id)
{
    memset(dev, 0, sizeof(*dev));
    memset(hid, 0, sizeof(*hid));
    hid->id = 42;
    dev->vendor_id = USB_VENDOR_VALVE;
    dev->product_id = product_id;
    dev->driver = &SDL_HIDAPI_DriverSteamTriton;
    dev->dev = hid;
}

static void cleanup_device(SDL_HIDAPI_Device *dev)
{
    while (dev->num_joysticks > 0) {
        HIDAPI_JoystickDisconnected(dev, dev->joysticks[0]);
    }
    dev->driver->FreeDevice(dev);
    free(dev->context);
    free(dev->name);
    free(dev->joysticks);
    memset(dev, 0, sizeof(*dev));
}

static void queue_wireless(Uint8 report_id, Uint8 state)
{
    Uint8 buf[1 + sizeof(TritonWirelessStatus_t)] = { 0 };
    buf[0] = report_id;
    TritonWirelessStatus_t *w = (TritonWirelessStatus_t *)&buf[1];
    w->state = state;
    env_push_packet(buf, (int)sizeof(buf));
}

static void queue_battery(Uint8 charge_state, Uint8 level)
{
    Uint8 buf[1 + sizeof(TritonBatteryStatus_t)] = { 0 };
    buf[0] = ID_TRITON_BATTERY_STATUS;
    TritonBatteryStatus_t *b = (TritonBatteryStatus_t *)&buf[1];
    b->ucChargeState = charge_state;
    b->ucBatteryLevel = level;
    env_push_packet(buf, (int)sizeof(buf));
}

static void queue_state32(Uint32 buttons, Uint32 imu_ts, short left_x, short left_y, short right_x, short right_y)
{
    Uint8 buf[1 + sizeof(TritonMTUNoQuat_t)] = { 0 };
    buf[0] = ID_TRITON_CONTROLLER_STATE;
    TritonMTUNoQuat_t *r = (TritonMTUNoQuat_t *)&buf[1];
    r->buttons = buttons;
    r->sLeftPadX = left_x;
    r->sLeftPadY = left_y;
    r->sRightPadX = right_x;
    r->sRightPadY = right_y;
    r->imu.timestamp = imu_ts;
    env_push_packet(buf, (int)sizeof(buf));
}

static void queue_state16(Uint32 buttons, Uint16 imu_ts)
{
    Uint8 buf[1 + sizeof(TritonMTUNoQuat32TS_t)] = { 0 };
    buf[0] = ID_TRITON_CONTROLLER_STATE_TIMESTAMP;
    TritonMTUNoQuat32TS_t *r = (TritonMTUNoQuat32TS_t *)&buf[1];
    r->buttons = buttons;
    r->imu.timestamp = imu_ts;
    env_push_packet(buf, (int)sizeof(buf));
}

/* ---------- Regression tests ---------- */

static int test_stale_rumble_cleared_on_reconnect_and_reopen(void)
{
    env_reset();
    SDL_HIDAPI_Device dev;
    SDL_hid_device hid;
    SDL_Joystick j1, j2;
    setup_device(&dev, &hid, USB_PRODUCT_VALVE_STEAM_PROTEUS_DONGLE);
    CHECK(dev.driver->InitDevice(&dev));

    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(open_joystick_like_sdl(&dev, &j1));

    CHECK(dev.driver->RumbleJoystick(&dev, &j1, 0x8000, 0x4000));
    CHECK(g_env.write_count == 1);
    OutputReportMsg *msg = (OutputReportMsg *)g_env.writes[0].data;
    CHECK(g_env.writes[0].len == HID_RUMBLE_OUTPUT_REPORT_BYTES);
    CHECK(msg->report_id == ID_OUT_REPORT_HAPTIC_RUMBLE);
    CHECK(msg->payload.hapticRumble.left.speed == 0x8000);
    CHECK(msg->payload.hapticRumble.right.speed == 0x4000);

    /* Normal 40ms resend while connected. */
    g_env.ticks_ms += TRITON_RUMBLE_RESEND_INTERVAL_MS;
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.write_count == 2);

    /* Queued Disconnect + Connect before UpdateDevice: must NOT send stale rumble before draining disconnect. */
    g_env.ticks_ms += TRITON_RUMBLE_RESEND_INTERVAL_MS + 10;
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateDisconnect);
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.write_count == 2);
    CHECK(dev.dev == &hid); /* receiver transport preserved */

    /* Open new occupant and advance clock: zero stale rumble resends. */
    CHECK(open_joystick_like_sdl(&dev, &j2));
    CHECK(j2.instance_id != j1.instance_id);
    g_env.ticks_ms += 200;
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.write_count == 2);

    /* Close + Reopen without disconnect (e.g. infinite rumble): also clears rumble state. */
    CHECK(dev.driver->RumbleJoystick(&dev, &j2, 0x5555, 0x2222));
    CHECK(g_env.write_count == 3);
    close_joystick_like_sdl(&dev, &j2);
    CHECK(open_joystick_like_sdl(&dev, &j2));
    g_env.ticks_ms += 200;
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.write_count == 3);

    cleanup_device(&dev);
    return 0;
}

static int test_failed_rumble_writes_stop_replays(void)
{
    env_reset();
    SDL_HIDAPI_Device dev;
    SDL_hid_device hid;
    SDL_Joystick j1;
    setup_device(&dev, &hid, USB_PRODUCT_VALVE_STEAM_PROTEUS_DONGLE);
    CHECK(dev.driver->InitDevice(&dev));

    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(open_joystick_like_sdl(&dev, &j1));

    /* Case A: initial rumble write fails -> must not replay. */
    g_env.fail_write_count = 1;
    CHECK(!dev.driver->RumbleJoystick(&dev, &j1, 0x9000, 0x1000));
    CHECK(g_env.write_count == 1);
    g_env.ticks_ms += 100;
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.write_count == 1);

    /* Case B: initial write succeeds, replay fails -> must stop further replays. */
    CHECK(dev.driver->RumbleJoystick(&dev, &j1, 0x9000, 0x1000));
    CHECK(g_env.write_count == 2);
    g_env.fail_write_count = 1;
    g_env.ticks_ms += TRITON_RUMBLE_RESEND_INTERVAL_MS;
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.write_count == 3); /* attempted replay, failed */
    g_env.ticks_ms += 200;
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.write_count == 3); /* no further replays */

    /* Case C: stop write fails -> must also clear active rumble and stop replays. */
    CHECK(dev.driver->RumbleJoystick(&dev, &j1, 0x4000, 0x4000));
    CHECK(g_env.write_count == 4);
    g_env.fail_write_count = 1;
    CHECK(!dev.driver->RumbleJoystick(&dev, &j1, 0, 0));
    CHECK(g_env.write_count == 5);
    g_env.ticks_ms += 200;
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.write_count == 5);

    /* Case D: rumble on disconnected slot does not write to HID. */
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateDisconnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(!dev.driver->RumbleJoystick(&dev, &j1, 0x1234, 0x5678));
    CHECK(g_env.write_count == 5);

    cleanup_device(&dev);
    return 0;
}

static int test_first_buttons_touch_and_lizard_reset(void)
{
    env_reset();
    SDL_HIDAPI_Device dev;
    SDL_hid_device hid;
    SDL_Joystick j1, j2;
    setup_device(&dev, &hid, USB_PRODUCT_VALVE_STEAM_PROTEUS_DONGLE);
    CHECK(dev.driver->InitDevice(&dev));

    /* Test Lizard disable at t = 0 does not spam on repeated polls at t = 0. */
    g_env.ticks_ms = 0;
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(open_joystick_like_sdl(&dev, &j1));
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.feature_count == 1);
    CHECK(g_env.features[0].len == HID_FEATURE_REPORT_BYTES);
    CHECK(g_env.features[0].data[0] == 1);
    {
        FeatureReportMsg *fmsg = (FeatureReportMsg *)(g_env.features[0].data + 1);
        CHECK(fmsg->header.type == ID_SET_SETTINGS_VALUES);
        CHECK(fmsg->payload.setSettingsValues.settings[0].settingNum == SETTING_LIZARD_MODE);
        CHECK(fmsg->payload.setSettingsValues.settings[0].settingValue == LIZARD_MODE_OFF);
    }
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.feature_count == 1);

    /* Occupant 1 holds A + D-pad Up + Left Stick CapSense + both touchpads down. */
    Uint32 held = TRITON_LBUTTON_A | TRITON_LBUTTON_DPAD_UP | TRITON_LEFT_JOYSTICK_TOUCH |
                  TRITON_LEFT_TOUCHPAD_TOUCH | TRITON_RIGHT_TOUCHPAD_TOUCH;
    queue_state32(held, 1000, 16384, -16384, -8192, 8192);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(j1.buttons[SDL_GAMEPAD_BUTTON_SOUTH]);
    CHECK(j1.hat == SDL_HAT_UP);
    CHECK(j1.capsense[SDL_GAMEPAD_CAPSENSE_LEFT_STICK]);
    CHECK(j1.touchpad_events == 2);

    /* Disconnect Occupant 1, connect Occupant 2 within 500ms (< 3000ms Lizard period). */
    g_env.ticks_ms = 500;
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateDisconnect);
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(open_joystick_like_sdl(&dev, &j2));

    /* Occupant 2 sends same buttons (without touchpads down) on its very first packet. */
    Uint32 same_buttons = TRITON_LBUTTON_A | TRITON_LBUTTON_DPAD_UP | TRITON_LEFT_JOYSTICK_TOUCH;
    queue_state32(same_buttons, 2000, 0, 0, 0, 0);
    CHECK(dev.driver->UpdateDevice(&dev));

    /* First buttons/hat/capsense MUST be delivered (not swallowed by stale last_button_state). */
    CHECK(j2.buttons[SDL_GAMEPAD_BUTTON_SOUTH]);
    CHECK(j2.hat == SDL_HAT_UP);
    CHECK(j2.capsense[SDL_GAMEPAD_CAPSENSE_LEFT_STICK]);
    /* No phantom touchpad lift from Occupant 1's stale touch state. */
    CHECK(j2.touchpad_events == 0);
    /* Lizard disable MUST run immediately for Occupant 2 despite < 3000ms elapsed. */
    CHECK(g_env.feature_count == 2);

    /* Reopen without disconnect also resets buttons, touch, and Lizard timer. */
    queue_state32(held, 3000, 12000, 12000, -12000, -12000);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(j2.touchpad_events == 2);
    close_joystick_like_sdl(&dev, &j2);
    g_env.ticks_ms = 700;
    CHECK(open_joystick_like_sdl(&dev, &j2));
    queue_state32(same_buttons, 4000, 0, 0, 0, 0);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(j2.buttons[SDL_GAMEPAD_BUTTON_SOUTH]);
    CHECK(j2.hat == SDL_HAT_UP);
    CHECK(j2.touchpad_events == 0);
    CHECK(g_env.feature_count == 3);

    cleanup_device(&dev);
    return 0;
}

static int test_imu_16bit_wrap_and_sensor_reset(void)
{
    env_reset();
    SDL_HIDAPI_Device dev;
    SDL_hid_device hid;
    SDL_Joystick j1, j2;
    setup_device(&dev, &hid, USB_PRODUCT_VALVE_STEAM_PROTEUS_DONGLE);
    CHECK(dev.driver->InitDevice(&dev));

    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(open_joystick_like_sdl(&dev, &j1));
    CHECK(dev.driver->SetJoystickSensorsEnabled(&dev, &j1, true));

    /* 16-bit wrap: 65500 -> 20 => delta = 56 ticks * 32us = 1,792,000 ns. */
    queue_state16(0, 65500);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(j1.gyro_events == 1 && j1.accel_events == 1);
    Uint64 ts1 = j1.last_gyro_ts;

    queue_state16(0, 20);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(j1.gyro_events == 2 && j1.accel_events == 2);
    Uint64 ts2 = j1.last_gyro_ts;
    CHECK((ts2 - ts1) == 56ULL * 32ULL * 1000ULL);

    /* 16-bit wrap across 0xFFFF -> 0x0000: delta = 1 tick * 32us = 32,000 ns. */
    queue_state16(0, 0xFFFF);
    CHECK(dev.driver->UpdateDevice(&dev));
    Uint64 ts3 = j1.last_gyro_ts;
    queue_state16(0, 0x0000);
    CHECK(dev.driver->UpdateDevice(&dev));
    Uint64 ts4 = j1.last_gyro_ts;
    CHECK((ts4 - ts3) == 32000ULL);

    /* 32-bit wrap across 0xFFFFFFF0 -> 0x00000010: delta = 32us = 32,000 ns. */
    queue_state32(0, 0xFFFFFFF0u, 0, 0, 0, 0);
    CHECK(dev.driver->UpdateDevice(&dev));
    Uint64 ts5 = j1.last_gyro_ts;
    queue_state32(0, 0x00000010u, 0, 0, 0, 0);
    CHECK(dev.driver->UpdateDevice(&dev));
    Uint64 ts6 = j1.last_gyro_ts;
    CHECK((ts6 - ts5) == 32000ULL);

    /* Record a specific tick before disconnect to verify tick reset on next occupant. */
    queue_state16(0, 40000);
    CHECK(dev.driver->UpdateDevice(&dev));
    Uint64 j1_final_ts = j1.last_gyro_ts;
    CHECK(j1_final_ts > 40000ULL * 32000ULL);

    /* Disconnect and reconnect Occupant 2: sensors must start disabled. */
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateDisconnect);
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(open_joystick_like_sdl(&dev, &j2));

    queue_state16(0, 40000);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(j2.gyro_events == 0 && j2.accel_events == 0);

    /* Enable sensors on Occupant 2: same tick (40000) must NOT be dropped and timestamp must start fresh. */
    CHECK(dev.driver->SetJoystickSensorsEnabled(&dev, &j2, true));
    queue_state16(0, 40000);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(j2.gyro_events == 1 && j2.accel_events == 1);
    CHECK(j2.last_gyro_ts == 40000ULL * 32000ULL);

    cleanup_device(&dev);
    return 0;
}

static int test_mixed_burst_clears_old_joystick_pointer(void)
{
    env_reset();
    g_env.poison_on_disconnect = true;
    SDL_HIDAPI_Device dev;
    SDL_hid_device hid;
    SDL_Joystick j1, j2, j3;
    setup_device(&dev, &hid, USB_PRODUCT_VALVE_STEAM_NEREID_DONGLE);
    CHECK(dev.driver->InitDevice(&dev));

    queue_wireless(ID_TRITON_WIRELESS_STATUS_X, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(open_joystick_like_sdl(&dev, &j1));

    /* Single burst: State(A for J1), Disconnect(J1 poisoned), State(B -> auto-connect J2), Battery(80%). */
    queue_state32(TRITON_LBUTTON_A, 100, 0, 0, 0, 0);
    queue_wireless(ID_TRITON_WIRELESS_STATUS_X, k_ETritonWirelessStateDisconnect);
    queue_state32(TRITON_LBUTTON_B, 200, 0, 0, 0, 0);
    queue_battery(k_EChargeStateDischarging, 80);

    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.poisoned_access_count == 0);
    CHECK(j1.buttons[SDL_GAMEPAD_BUTTON_SOUTH]);
    CHECK(!j1.buttons[SDL_GAMEPAD_BUTTON_EAST]);
    CHECK(j1.power_events == 0);
    CHECK(dev.num_joysticks == 1);
    CHECK(dev.joysticks[0] != j1.instance_id);

    /* Opening J2 immediately receives the cached 80% battery from the connected slot. */
    CHECK(open_joystick_like_sdl(&dev, &j2));
    CHECK(j2.power_events == 1);
    CHECK(j2.battery_state == SDL_POWERSTATE_ON_BATTERY);
    CHECK(j2.battery_percent == 80);

    /* Burst: [Disconnect(J2 poisoned), Battery(55% on disconnected slot)] -> neither J2 nor cache gets 55%. */
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateDisconnect);
    queue_battery(k_EChargeStateDischarging, 55);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.poisoned_access_count == 0);
    CHECK(j2.battery_percent == 80);

    /* Burst with Connect -> synchronous event-watch open of J3 (draining pre-open Battery(91%)). */
    g_env.watch_open_target = &j3;
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    queue_battery(k_EChargeStateCharging, 91);

    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(g_env.poisoned_access_count == 0);
    CHECK(j3.open);
    CHECK(j3.battery_state == SDL_POWERSTATE_CHARGING);
    CHECK(j3.battery_percent == 91);

    /* Subsequent state packet delivers cleanly to J3. */
    queue_state32(TRITON_LBUTTON_Y, 300, 0, 0, 0, 0);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(j3.buttons[SDL_GAMEPAD_BUTTON_NORTH]);

    /* Read error disconnects slot, resets state, and preserves receiver transport handle. */
    env_push_read_error();
    CHECK(!dev.driver->UpdateDevice(&dev));
    CHECK(dev.num_joysticks == 0);
    CHECK(dev.dev == &hid);
    CHECK(g_env.poisoned_access_count == 0);

    cleanup_device(&dev);
    return 0;
}

static int test_battery_caching_and_no_invented_unknowns(void)
{
    env_reset();
    SDL_HIDAPI_Device dev;
    SDL_hid_device hid;
    SDL_Joystick j1, j2, j3;
    setup_device(&dev, &hid, USB_PRODUCT_VALVE_STEAM_PROTEUS_DONGLE);
    CHECK(dev.driver->InitDevice(&dev));

    /* Battery on disconnected slot must be ignored (not cached). */
    queue_battery(k_EChargeStateDischarging, 55);
    CHECK(dev.driver->UpdateDevice(&dev));

    /* Fresh connect without battery packet -> OpenJoystick must NOT invent unknown reading. */
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(open_joystick_like_sdl(&dev, &j1));
    CHECK(j1.power_events == 0);
    CHECK(j1.battery_state == SDL_POWERSTATE_UNKNOWN);
    CHECK(j1.battery_percent == -1);

    /* Unknown charge state packet while open at default (UNKNOWN, -1) does not invent 0%. */
    queue_battery(k_EChargeStateReset, 0);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(j1.power_events == 0);
    CHECK(j1.battery_percent == -1);

    /* Valid live battery packet while open updates joystick AND cache. */
    queue_battery(k_EChargeStateCharging, 64);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(j1.power_events == 1);
    CHECK(j1.battery_state == SDL_POWERSTATE_CHARGING);
    CHECK(j1.battery_percent == 64);

    /* Reopen same still-connected slot preserves fresh cached battery. */
    close_joystick_like_sdl(&dev, &j1);
    CHECK(open_joystick_like_sdl(&dev, &j1));
    CHECK(j1.power_events == 1);
    CHECK(j1.battery_state == SDL_POWERSTATE_CHARGING);
    CHECK(j1.battery_percent == 64);

    /* Disconnect clears cached battery -> new occupant without battery gets no reading. */
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateDisconnect);
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(open_joystick_like_sdl(&dev, &j2));
    CHECK(j2.power_events == 0);
    CHECK(j2.battery_state == SDL_POWERSTATE_UNKNOWN);
    CHECK(j2.battery_percent == -1);

    /* Battery arriving during pre-open UpdateDevice drain inside OpenJoystick is cached & delivered. */
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateDisconnect);
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    queue_battery(k_EChargeStateChargingDone, 100);
    CHECK(open_joystick_like_sdl(&dev, &j3));
    CHECK(j3.power_events == 1);
    CHECK(j3.battery_state == SDL_POWERSTATE_CHARGED);
    CHECK(j3.battery_percent == 100);

    /* Valid battery followed by unknown (SrcValidate) before Open clears cache instead of replaying stale or unknown. */
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateDisconnect);
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    queue_battery(k_EChargeStateDischarging, 77);
    queue_battery(k_EChargeStateSrcValidate, 0);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(open_joystick_like_sdl(&dev, &j3));
    CHECK(j3.power_events == 0);
    CHECK(j3.battery_state == SDL_POWERSTATE_UNKNOWN);
    CHECK(j3.battery_percent == -1);

    cleanup_device(&dev);
    return 0;
}

static int test_connect_failure_and_wired_init(void)
{
    env_reset();
    SDL_HIDAPI_Device dev;
    SDL_hid_device hid;
    SDL_Joystick j1;
    setup_device(&dev, &hid, USB_PRODUCT_VALVE_STEAM_PROTEUS_DONGLE);
    CHECK(dev.driver->InitDevice(&dev));

    /* Failed HIDAPI_JoystickConnected must not leave ctx->connected stuck true. */
    g_env.fail_next_connect = true;
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(dev.num_joysticks == 0);

    /* Subsequent connect succeeds cleanly. */
    queue_wireless(ID_TRITON_WIRELESS_STATUS, k_ETritonWirelessStateConnect);
    CHECK(dev.driver->UpdateDevice(&dev));
    CHECK(dev.num_joysticks == 1);
    cleanup_device(&dev);

    /* Wired Triton connects during InitDevice and caches pre-open battery. */
    env_reset();
    setup_device(&dev, &hid, USB_PRODUCT_VALVE_STEAM_TRITON);
    CHECK(dev.driver->InitDevice(&dev));
    CHECK(dev.num_joysticks == 1);
    queue_battery(k_EChargeStateCharging, 88);
    CHECK(open_joystick_like_sdl(&dev, &j1));
    CHECK(j1.power_events == 1);
    CHECK(j1.battery_state == SDL_POWERSTATE_CHARGING);
    CHECK(j1.battery_percent == 88);
    cleanup_device(&dev);
    return 0;
}

int main(void)
{
    struct {
        const char *name;
        int (*fn)(void);
    } tests[] = {
        { "stale_rumble_cleared_on_reconnect_and_reopen", test_stale_rumble_cleared_on_reconnect_and_reopen },
        { "failed_rumble_writes_stop_replays", test_failed_rumble_writes_stop_replays },
        { "first_buttons_touch_and_lizard_reset", test_first_buttons_touch_and_lizard_reset },
        { "imu_16bit_wrap_and_sensor_reset", test_imu_16bit_wrap_and_sensor_reset },
        { "mixed_burst_clears_old_joystick_pointer", test_mixed_burst_clears_old_joystick_pointer },
        { "battery_caching_and_no_invented_unknowns", test_battery_caching_and_no_invented_unknowns },
        { "connect_failure_and_wired_init", test_connect_failure_and_wired_init },
    };

    for (size_t i = 0; i < sizeof(tests) / sizeof(tests[0]); ++i) {
        if (tests[i].fn() != 0) {
            fprintf(stderr, "FAILED: %s\n", tests[i].name);
            return 1;
        }
        printf("PASS: %s\n", tests[i].name);
    }

    printf("All %zu Triton reconnect regression tests passed.\n", sizeof(tests) / sizeof(tests[0]));
    return 0;
}
