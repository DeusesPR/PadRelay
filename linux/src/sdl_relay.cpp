#include "sdl_relay.hpp"

#include "mapping.hpp"
#include "preview.hpp"
#include "profile.hpp"
#include "uinput_xbox.hpp"
#include "version.hpp"

#include <SDL3/SDL.h>

#include <algorithm>
#include <array>
#include <cerrno>
#include <chrono>
#include <csignal>
#include <cstdio>
#include <cstring>
#include <fcntl.h>
#include <filesystem>
#include <fstream>
#include <iomanip>
#include <iostream>
#include <memory>
#include <poll.h>
#include <sstream>
#include <unistd.h>
#include <vector>


namespace padrelay {

namespace {

volatile std::sig_atomic_t g_stop_requested = 0;
volatile std::sig_atomic_t g_reload_requested = 0;

void handle_signal(int sig) {
    if (sig == SIGHUP) {
        g_reload_requested = 1;
    } else {
        g_stop_requested = 1;
    }
}

void install_signal_handlers() {
    g_stop_requested = 0;
    g_reload_requested = 0;
    struct sigaction sa{};
    sa.sa_handler = handle_signal;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = 0;
    sigaction(SIGINT, &sa, nullptr);
    sigaction(SIGTERM, &sa, nullptr);
    sigaction(SIGHUP, &sa, nullptr);
}

uint64_t monotonic_ms() {
    using namespace std::chrono;
    return static_cast<uint64_t>(duration_cast<milliseconds>(steady_clock::now().time_since_epoch()).count());
}

const char* transport_label(uint16_t vendor, uint16_t product) {
    if (vendor != 0x28de) return "Unknown";
    switch (product) {
        case 0x1302: return "USB-C wired";
        case 0x1303: return "Bluetooth LE";
        case 0x1304: return "Wireless Puck (Proteus)";
        case 0x1305: return "Wireless Puck (Nereid)";
        default:     return "Valve HID";
    }
}

std::string format_power_state(SDL_Gamepad* pad) {
    int percent = -1;
    const SDL_PowerState st = SDL_GetGamepadPowerInfo(pad, &percent);
    switch (st) {
        case SDL_POWERSTATE_ON_BATTERY:
            return percent >= 0 ? ("battery " + std::to_string(percent) + "%") : "on battery";
        case SDL_POWERSTATE_CHARGING:
            return percent >= 0 ? ("charging " + std::to_string(percent) + "%") : "charging";
        case SDL_POWERSTATE_CHARGED:
            return "charged";
        case SDL_POWERSTATE_NO_BATTERY:
            return "wired";
        default:
            return "power unknown";
    }
}

bool is_steam_triton_id(uint16_t vendor, uint16_t product) {
    return vendor == 0x28de &&
           (product == 0x1302 || product == 0x1303 || product == 0x1304 || product == 0x1305);
}

bool init_sdl_triton(std::string* error_out) {
    // Only monitor 2026 Steam Controller USB/Puck/BLE devices so our own virtual
    // Xbox 360 uinput gamepads and unrelated controllers are never captured.
    SDL_SetHintWithPriority(SDL_HINT_GAMECONTROLLER_IGNORE_DEVICES_EXCEPT,
                            kSteamTritonDevicesFilter, SDL_HINT_OVERRIDE);
    SDL_SetHint(SDL_HINT_JOYSTICK_HIDAPI, "1");
    SDL_SetHint(SDL_HINT_JOYSTICK_HIDAPI_STEAM, "1");
    SDL_SetHint(SDL_HINT_JOYSTICK_ALLOW_BACKGROUND_EVENTS, "1");

    if (!SDL_Init(SDL_INIT_GAMEPAD)) {
        if (error_out) {
            *error_out = std::string("SDL_Init(SDL_INIT_GAMEPAD) failed: ") + SDL_GetError();
        }
        return false;
    }
    return true;
}

struct ButtonSdlPair {
    ButtonSource src;
    SDL_GamepadButton sdl_btn;
};

constexpr std::array<ButtonSdlPair, 22> kSdlButtonMap = {{
    {ButtonSource::A,         SDL_GAMEPAD_BUTTON_SOUTH},
    {ButtonSource::B,         SDL_GAMEPAD_BUTTON_EAST},
    {ButtonSource::X,         SDL_GAMEPAD_BUTTON_WEST},
    {ButtonSource::Y,         SDL_GAMEPAD_BUTTON_NORTH},
    {ButtonSource::LB,        SDL_GAMEPAD_BUTTON_LEFT_SHOULDER},
    {ButtonSource::RB,        SDL_GAMEPAD_BUTTON_RIGHT_SHOULDER},
    {ButtonSource::LS,        SDL_GAMEPAD_BUTTON_LEFT_STICK},
    {ButtonSource::RS,        SDL_GAMEPAD_BUTTON_RIGHT_STICK},
    {ButtonSource::Back,      SDL_GAMEPAD_BUTTON_BACK},
    {ButtonSource::Start,     SDL_GAMEPAD_BUTTON_START},
    {ButtonSource::Guide,     SDL_GAMEPAD_BUTTON_GUIDE},
    {ButtonSource::Up,        SDL_GAMEPAD_BUTTON_DPAD_UP},
    {ButtonSource::Down,      SDL_GAMEPAD_BUTTON_DPAD_DOWN},
    {ButtonSource::Left,      SDL_GAMEPAD_BUTTON_DPAD_LEFT},
    {ButtonSource::Right,     SDL_GAMEPAD_BUTTON_DPAD_RIGHT},
    {ButtonSource::R4,        SDL_GAMEPAD_BUTTON_RIGHT_PADDLE1},
    {ButtonSource::L4,        SDL_GAMEPAD_BUTTON_LEFT_PADDLE1},
    {ButtonSource::R5,        SDL_GAMEPAD_BUTTON_RIGHT_PADDLE2},
    {ButtonSource::L5,        SDL_GAMEPAD_BUTTON_LEFT_PADDLE2},
    {ButtonSource::Quick,     SDL_GAMEPAD_BUTTON_MISC1},
    {ButtonSource::RPadClick, SDL_GAMEPAD_BUTTON_MISC2},
    {ButtonSource::LPadClick, SDL_GAMEPAD_BUTTON_TOUCHPAD},
}};

struct ControllerSlot {
    SDL_JoystickID id = 0;
    SDL_Gamepad* gamepad = nullptr;
    UInputXboxPad uinput;
    MappingEngine engine;
    RawControllerFrame last_frame{};
    float gyro[3] = {0.0f, 0.0f, 0.0f};
    bool gyro_enabled = false;
    uint16_t vendor = 0;
    uint16_t product = 0;
    int last_reported_set = 0;

    bool active() const { return gamepad != nullptr; }

    void sync_gyro_setting() {
        if (!gamepad) return;
        const bool want = engine.uses_gyro();
        if (want != gyro_enabled) {
            if (SDL_SetGamepadSensorEnabled(gamepad, SDL_SENSOR_GYRO, want)) {
                gyro_enabled = want;
            }
            if (!want) {
                gyro[0] = gyro[1] = gyro[2] = 0.0f;
            }
        }
    }

    RawControllerFrame sample_frame() const {
        RawControllerFrame f{};
        if (!gamepad) return f;

        for (const auto& entry : kSdlButtonMap) {
            f.buttons[static_cast<std::size_t>(entry.src)] =
                SDL_GetGamepadButton(gamepad, entry.sdl_btn);
        }

        f.left_x = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_LEFTX);
        f.left_y = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_LEFTY);
        f.right_x = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_RIGHTX);
        f.right_y = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_RIGHTY);
        f.left_trigger = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_LEFT_TRIGGER);
        f.right_trigger = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_RIGHT_TRIGGER);

        bool down = false;
        float x = 0.5f, y = 0.5f, pressure = 0.0f;
        if (SDL_GetGamepadTouchpadFinger(gamepad, 0, 0, &down, &x, &y, &pressure)) {
            f.left_pad.touching = down;
            f.left_pad.x = x;
            f.left_pad.y = y;
        }
        down = false;
        x = 0.5f;
        y = 0.5f;
        pressure = 0.0f;
        if (SDL_GetGamepadTouchpadFinger(gamepad, 1, 0, &down, &x, &y, &pressure)) {
            f.right_pad.touching = down;
            f.right_pad.x = x;
            f.right_pad.y = y;
        }

        if (gyro_enabled) {
            f.gyro_x = gyro[0];
            f.gyro_y = gyro[1];
            f.gyro_z = gyro[2];
        }
        return f;
    }

    void close() {
        uinput.close();
        if (gamepad) {
            if (gyro_enabled) {
                SDL_SetGamepadSensorEnabled(gamepad, SDL_SENSOR_GYRO, false);
                gyro_enabled = false;
            }
            SDL_CloseGamepad(gamepad);
            gamepad = nullptr;
        }
        id = 0;
        vendor = 0;
        product = 0;
        gyro[0] = gyro[1] = gyro[2] = 0.0f;
        last_reported_set = 0;
        last_frame = {};
        engine.reset_state();
    }
};

std::filesystem::file_time_type get_mtime_safe(const std::string& path, bool* exists) {
    std::error_code ec;
    if (!std::filesystem::exists(path, ec)) {
        if (exists) *exists = false;
        return {};
    }
    if (exists) *exists = true;
    const auto t = std::filesystem::last_write_time(path, ec);
    return ec ? std::filesystem::file_time_type{} : t;
}

}  // namespace

int run_relay(const RelayOptions& opts) {
    if (geteuid() == 0) {
        std::cerr << "[padrelay] warning: running as root is unnecessary and discouraged.\n"
                  << "[padrelay] install udev rules once with 'sudo ./setup-udev.sh', then run padrelay as your regular user.\n";
    }

    const int max_players = std::clamp(opts.max_players, 1, 4);
    const std::string profile_path = opts.profile_path.empty() ? default_profile_path() : opts.profile_path;

    Profile active_profile = Profile::defaults();
    {
        const auto loaded = load_profile_file(profile_path);
        if (!loaded.ok) {
            std::cerr << "[padrelay] profile error (" << profile_path << "): " << loaded.error << "\n";
            return 1;
        }
        active_profile = loaded.profile;
    }

    std::string sdl_err;
    if (!init_sdl_triton(&sdl_err)) {
        std::cerr << "[padrelay] " << sdl_err << "\n";
        return 1;
    }

    install_signal_handlers();

    std::vector<std::unique_ptr<ControllerSlot>> slots;
    slots.reserve(static_cast<std::size_t>(max_players));
    for (int i = 0; i < max_players; ++i) {
        auto slot = std::make_unique<ControllerSlot>();
        slot->engine.set_profile(active_profile);
        slots.push_back(std::move(slot));
    }

    auto find_slot_by_id = [&](SDL_JoystickID id) -> int {
        for (int i = 0; i < max_players; ++i) {
            if (slots[static_cast<std::size_t>(i)]->active() &&
                slots[static_cast<std::size_t>(i)]->id == id) {
                return i;
            }
        }
        return -1;
    };

    auto open_controller = [&](SDL_JoystickID id) {
        if (find_slot_by_id(id) >= 0) {
            return;
        }
        const uint16_t vid = SDL_GetGamepadVendorForID(id);
        const uint16_t pid = SDL_GetGamepadProductForID(id);
        if (!is_steam_triton_id(vid, pid)) {
            if (opts.verbose) {
                std::cout << "[padrelay] ignoring non-Triton device "
                          << std::hex << std::setfill('0') << std::setw(4) << vid << ":"
                          << std::setw(4) << pid << std::dec << "\n";
            }
            return;
        }

        int free_idx = -1;
        for (int i = 0; i < max_players; ++i) {
            if (!slots[static_cast<std::size_t>(i)]->active()) {
                free_idx = i;
                break;
            }
        }
        if (free_idx < 0) {
            std::cerr << "[padrelay] all " << max_players << " virtual controller slots are in use.\n";
            return;
        }

        SDL_Gamepad* pad = SDL_OpenGamepad(id);
        if (!pad) {
            std::cerr << "[padrelay] failed to open Steam Controller (id=" << id << "): "
                      << SDL_GetError() << "\n";
            return;
        }

        auto& slot = *slots[static_cast<std::size_t>(free_idx)];
        std::string uerr;
        if (!slot.uinput.open(&uerr)) {
            std::cerr << "[padrelay] " << uerr << "\n";
            SDL_CloseGamepad(pad);
            return;
        }

        slot.id = id;
        slot.gamepad = pad;
        slot.vendor = vid;
        slot.product = pid;
        slot.engine.set_profile(active_profile);
        slot.sync_gyro_setting();

        const char* name = SDL_GetGamepadName(pad);
        std::cout << "[padrelay] Slot " << (free_idx + 1) << " connected: "
                  << (name ? name : "Steam Controller")
                  << " [" << std::hex << std::setfill('0') << std::setw(4) << vid
                  << ":" << std::setw(4) << pid << std::dec << ", "
                  << transport_label(vid, pid) << ", "
                  << format_power_state(pad) << "] -> virtual Xbox 360";
        if (!slot.uinput.sysname().empty()) {
            std::cout << " (" << slot.uinput.sysname() << ")";
        }
        std::cout << "\n" << std::flush;
    };

    auto close_controller = [&](SDL_JoystickID id) {
        const int idx = find_slot_by_id(id);
        if (idx < 0) return;
        slots[static_cast<std::size_t>(idx)]->close();
        std::cout << "[padrelay] Slot " << (idx + 1)
                  << " disconnected (virtual Xbox 360 removed).\n" << std::flush;
    };

    auto apply_profile_reload = [&]() {
        const auto loaded = load_profile_file(profile_path);
        if (!loaded.ok) {
            std::cerr << "[padrelay] keeping previous profile; reload failed: " << loaded.error << "\n";
            return;
        }
        active_profile = loaded.profile;
        for (auto& slot : slots) {
            slot->engine.set_profile(active_profile);
            slot->sync_gyro_setting();
        }
        std::cout << "[padrelay] reloaded profile '" << active_profile.name
                  << "' from " << profile_path << "\n" << std::flush;
    };

    std::cout << "[padrelay] " << kAppName << " " << PADRELAY_LINUX_VERSION
              << " ready (profile: " << active_profile.name
              << ", path: " << profile_path
              << ", max players: " << max_players << ").\n"
              << "[padrelay] waiting for 2026 Steam Controller over USB-C, wireless puck, or Bluetooth... (Ctrl+C to stop)\n"
              << std::flush;

    // Open any already-connected controllers
    int initial_count = 0;
    if (SDL_JoystickID* ids = SDL_GetGamepads(&initial_count)) {
        for (int i = 0; i < initial_count; ++i) {
            open_controller(ids[i]);
        }
        SDL_free(ids);
    }

    bool profile_exists = false;
    auto last_mtime = get_mtime_safe(profile_path, &profile_exists);
    uint64_t next_mtime_check_ms = monotonic_ms() + 500;

    while (!g_stop_requested) {
        if (g_reload_requested) {
            g_reload_requested = 0;
            apply_profile_reload();
            last_mtime = get_mtime_safe(profile_path, &profile_exists);
        }

        const uint64_t now = monotonic_ms();
        if (opts.watch_profile && now >= next_mtime_check_ms) {
            next_mtime_check_ms = now + 500;
            bool exists_now = false;
            const auto mtime_now = get_mtime_safe(profile_path, &exists_now);
            if (exists_now != profile_exists || (exists_now && mtime_now != last_mtime)) {
                profile_exists = exists_now;
                last_mtime = mtime_now;
                apply_profile_reload();
            }
        }

        int wait_ms = 100;
        for (const auto& slot : slots) {
            if (!slot->active()) continue;
            if (const auto wake = slot->engine.next_wakeup_ms()) {
                if (*wake <= now) {
                    wait_ms = 1;
                } else {
                    const int delta = static_cast<int>(std::min<uint64_t>(*wake - now, 4));
                    wait_ms = std::min(wait_ms, std::max(1, delta));
                }
            } else {
                // Active controller: poll rumble & SDL events promptly (~4ms = 250Hz fallback)
                wait_ms = std::min(wait_ms, 4);
            }
        }

        SDL_Event ev;
        bool had_event = SDL_WaitEventTimeout(&ev, wait_ms);
        while (had_event) {
            switch (ev.type) {
                case SDL_EVENT_GAMEPAD_ADDED:
                    open_controller(ev.gdevice.which);
                    break;
                case SDL_EVENT_GAMEPAD_REMOVED:
                    close_controller(ev.gdevice.which);
                    break;
                case SDL_EVENT_GAMEPAD_BUTTON_DOWN:
                case SDL_EVENT_GAMEPAD_BUTTON_UP: {
                    // Preserve quick taps when SDL queues both edges in one pump.
                    const int idx = find_slot_by_id(ev.gbutton.which);
                    if (idx < 0) break;
                    auto& slot = *slots[static_cast<std::size_t>(idx)];
                    for (const auto& entry : kSdlButtonMap) {
                        if (entry.sdl_btn != ev.gbutton.button) continue;
                        slot.last_frame.buttons[static_cast<std::size_t>(entry.src)] = ev.gbutton.down;
                        const auto report = slot.engine.update(slot.last_frame, monotonic_ms());
                        slot.uinput.submit(report, nullptr);
                        break;
                    }
                    break;
                }
                case SDL_EVENT_GAMEPAD_SENSOR_UPDATE:
                    if (ev.gsensor.sensor == SDL_SENSOR_GYRO) {
                        const int idx = find_slot_by_id(ev.gsensor.which);
                        if (idx >= 0) {
                            auto& s = *slots[static_cast<std::size_t>(idx)];
                            s.gyro[0] = ev.gsensor.data[0];
                            s.gyro[1] = ev.gsensor.data[1];
                            s.gyro[2] = ev.gsensor.data[2];
                        }
                    }
                    break;
                case SDL_EVENT_QUIT:
                    g_stop_requested = 1;
                    break;
                default:
                    break;
            }
            had_event = SDL_PollEvent(&ev);
        }

        const uint64_t frame_ms = monotonic_ms();
        for (int i = 0; i < max_players; ++i) {
            auto& slot = *slots[static_cast<std::size_t>(i)];
            if (!slot.active()) continue;

            slot.last_frame = slot.sample_frame();
            const XboxReport report = slot.engine.update(slot.last_frame, frame_ms);

            if (opts.verbose && slot.engine.active_set() != slot.last_reported_set) {
                slot.last_reported_set = slot.engine.active_set();
                std::cout << "[padrelay] Slot " << (i + 1) << " active set -> "
                          << (slot.last_reported_set == 0
                                  ? "base"
                                  : active_profile.sets[static_cast<std::size_t>(slot.last_reported_set - 1)].name)
                          << "\n" << std::flush;
            }

            std::string submit_err;
            if (!slot.uinput.submit(report, &submit_err)) {
                std::cerr << "[padrelay] Slot " << (i + 1) << " uinput write failed: " << submit_err << "\n";
            }

            const RumbleState rumble = slot.uinput.poll_rumble(frame_ms, active_profile.rumble_scale);
            if (rumble.changed) {
                SDL_RumbleGamepad(slot.gamepad, rumble.low_frequency, rumble.high_frequency, rumble.duration_ms);
            }
        }
    }

    std::cout << "[padrelay] shutting down cleanly...\n";
    for (auto& slot : slots) {
        slot->close();
    }
    SDL_Quit();
    return 0;
}

int list_devices() {
    std::string sdl_err;
    if (!init_sdl_triton(&sdl_err)) {
        std::cerr << "[padrelay] " << sdl_err << "\n";
        return 1;
    }

    // Pump once so HIDAPI enumerates USB/puck/BLE devices cleanly
    SDL_UpdateGamepads();

    int count = 0;
    SDL_JoystickID* ids = SDL_GetGamepads(&count);
    int found = 0;
    if (ids) {
        for (int i = 0; i < count; ++i) {
            const uint16_t vid = SDL_GetGamepadVendorForID(ids[i]);
            const uint16_t pid = SDL_GetGamepadProductForID(ids[i]);
            if (!is_steam_triton_id(vid, pid)) continue;
            ++found;
            SDL_Gamepad* pad = SDL_OpenGamepad(ids[i]);
            const char* name = pad ? SDL_GetGamepadName(pad) : "Steam Controller";
            std::cout << found << ". " << (name ? name : "Steam Controller")
                      << "  [" << std::hex << std::setfill('0') << std::setw(4) << vid
                      << ":" << std::setw(4) << pid << std::dec << "]"
                      << "  " << transport_label(vid, pid);
            if (pad) {
                std::cout << "  (" << format_power_state(pad) << ")";
                SDL_CloseGamepad(pad);
            }
            std::cout << "\n";
        }
        SDL_free(ids);
    }

    if (found == 0) {
        std::cout << "No 2026 Steam Controllers detected.\n"
                  << "Connect via USB-C, wireless puck, or Bluetooth and verify permissions with 'padrelay doctor'.\n";
    }

    SDL_Quit();
    return 0;
}

int run_doctor(const std::string& profile_path) {
    bool all_ok = true;
    const std::string prof = profile_path.empty() ? default_profile_path() : profile_path;

    std::cout << "PadRelay Linux diagnostics (" << PADRELAY_LINUX_VERSION << ")\n";
    std::cout << "--------------------------------------------------\n";

    // 1. Non-root check
    if (geteuid() == 0) {
        std::cout << "[WARN] Running as root (euid=0). PadRelay should run as a normal user.\n";
    } else {
        std::cout << "[OK]   Running without root (uid=" << geteuid() << ").\n";
    }

    // 2. /dev/uinput check
    const char* uinput_path = nullptr;
    if (access("/dev/uinput", F_OK) == 0) {
        uinput_path = "/dev/uinput";
    } else if (access("/dev/input/uinput", F_OK) == 0) {
        uinput_path = "/dev/input/uinput";
    }
    if (!uinput_path) {
        std::cout << "[FAIL] /dev/uinput not found. Load kernel module: sudo modprobe uinput\n";
        all_ok = false;
    } else if (access(uinput_path, R_OK | W_OK) != 0) {
        std::cout << "[FAIL] No read/write permission on " << uinput_path
                  << ". Run once: sudo ./setup-udev.sh\n";
        all_ok = false;
    } else {
        std::cout << "[OK]   " << uinput_path << " is readable and writable.\n";
    }

    // 3. udev rule check
    if (access("/etc/udev/rules.d/60-padrelay.rules", F_OK) == 0) {
        std::cout << "[OK]   /etc/udev/rules.d/60-padrelay.rules is installed.\n";
    } else {
        std::cout << "[WARN] /etc/udev/rules.d/60-padrelay.rules not installed (run 'sudo ./setup-udev.sh').\n";
    }

    // 4. Inspect /sys/class/hidraw for Valve 28de devices
    int valve_hidraw = 0;
    int inaccessible_hidraw = 0;
    std::error_code ec;
    if (std::filesystem::exists("/sys/class/hidraw", ec)) {
        for (const auto& entry : std::filesystem::directory_iterator("/sys/class/hidraw", ec)) {
            const auto uevent_path = entry.path() / "device" / "uevent";
            std::ifstream in(uevent_path);
            if (!in) continue;
            std::string line;
            bool is_valve_triton = false;
            while (std::getline(in, line)) {
                const std::string lower = to_lower_ascii(line);
                if (lower.find("hid_id=") == 0 && lower.find("28de") != std::string::npos &&
                    (lower.find("1302") != std::string::npos ||
                     lower.find("1303") != std::string::npos ||
                     lower.find("1304") != std::string::npos ||
                     lower.find("1305") != std::string::npos)) {
                    is_valve_triton = true;
                    break;
                }
            }
            if (is_valve_triton) {
                ++valve_hidraw;
                const std::string devnode = "/dev/" + entry.path().filename().string();
                if (access(devnode.c_str(), R_OK | W_OK) != 0) {
                    ++inaccessible_hidraw;
                    std::cout << "[FAIL] Valve Steam Controller hidraw node " << devnode
                              << " is not writable by current user.\n";
                    all_ok = false;
                }
            }
        }
    }
    if (valve_hidraw > 0 && inaccessible_hidraw == 0) {
        std::cout << "[OK]   Found " << valve_hidraw << " accessible Valve 2026 Steam Controller hidraw node(s).\n";
    } else if (valve_hidraw == 0) {
        std::cout << "[INFO] No Valve 2026 Steam Controller hidraw nodes currently plugged in.\n";
    }

    // 5. Profile check
    const auto loaded = load_profile_file(prof);
    if (!loaded.ok) {
        std::cout << "[FAIL] Profile invalid (" << prof << "): " << loaded.error << "\n";
        all_ok = false;
    } else {
        std::cout << "[OK]   Profile '" << loaded.profile.name << "' valid (" << prof << ").\n";
    }

    // 6. SDL3 runtime check
    const int ver = SDL_GetVersion();
    std::cout << "[OK]   Pinned SDL " << SDL_VERSIONNUM_MAJOR(ver) << "."
              << SDL_VERSIONNUM_MINOR(ver) << "." << SDL_VERSIONNUM_MICRO(ver)
              << " (" << SDL_GetRevision() << ")\n";

    std::string sdl_err;
    if (init_sdl_triton(&sdl_err)) {
        SDL_UpdateGamepads();
        int count = 0;
        if (SDL_JoystickID* ids = SDL_GetGamepads(&count)) {
            std::cout << "[INFO] SDL3 detected " << count << " active 2026 Steam Controller(s).\n";
            SDL_free(ids);
        }
        SDL_Quit();
    } else {
        std::cout << "[FAIL] " << sdl_err << "\n";
        all_ok = false;
    }

    std::cout << "--------------------------------------------------\n";
    if (all_ok) {
        std::cout << "All required checks passed.\n";
        return 0;
    }
    std::cout << "One or more checks failed. See messages above.\n";
    return 1;
}

namespace {

struct PreviewSdlSlot {
    SDL_JoystickID id = 0;
    SDL_Gamepad* gamepad = nullptr;
    float gyro[3] = {0.0f, 0.0f, 0.0f};
    bool gyro_enabled = false;
    RawControllerFrame last_frame{};

    bool active() const { return gamepad != nullptr; }

    void sync_gyro(bool want) {
        if (!gamepad) return;
        if (want != gyro_enabled) {
            if (SDL_SetGamepadSensorEnabled(gamepad, SDL_SENSOR_GYRO, want)) {
                gyro_enabled = want;
            }
            if (!want) {
                gyro[0] = gyro[1] = gyro[2] = 0.0f;
            }
        }
    }

    int battery_percent() const {
        if (!gamepad) return -1;
        int percent = -1;
        const SDL_PowerState st = SDL_GetGamepadPowerInfo(gamepad, &percent);
        if (percent >= 0) {
            return std::clamp(percent, 0, 100);
        }
        if (st == SDL_POWERSTATE_CHARGED) {
            return 100;
        }
        return -1;
    }

    RawControllerFrame sample_frame() const {
        RawControllerFrame f{};
        if (!gamepad) return f;

        for (const auto& entry : kSdlButtonMap) {
            f.buttons[static_cast<std::size_t>(entry.src)] =
                SDL_GetGamepadButton(gamepad, entry.sdl_btn);
        }

        f.left_x = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_LEFTX);
        f.left_y = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_LEFTY);
        f.right_x = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_RIGHTX);
        f.right_y = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_RIGHTY);
        f.left_trigger = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_LEFT_TRIGGER);
        f.right_trigger = SDL_GetGamepadAxis(gamepad, SDL_GAMEPAD_AXIS_RIGHT_TRIGGER);

        bool down = false;
        float x = 0.5f, y = 0.5f, pressure = 0.0f;
        if (SDL_GetGamepadTouchpadFinger(gamepad, 0, 0, &down, &x, &y, &pressure)) {
            f.left_pad.touching = down;
            f.left_pad.x = x;
            f.left_pad.y = y;
        }
        down = false;
        x = 0.5f;
        y = 0.5f;
        pressure = 0.0f;
        if (SDL_GetGamepadTouchpadFinger(gamepad, 1, 0, &down, &x, &y, &pressure)) {
            f.right_pad.touching = down;
            f.right_pad.x = x;
            f.right_pad.y = y;
        }

        if (gyro_enabled) {
            f.gyro_x = gyro[0];
            f.gyro_y = gyro[1];
            f.gyro_z = gyro[2];
        }
        return f;
    }

    void close() {
        if (gamepad) {
            if (gyro_enabled) {
                SDL_SetGamepadSensorEnabled(gamepad, SDL_SENSOR_GYRO, false);
                gyro_enabled = false;
            }
            SDL_CloseGamepad(gamepad);
            gamepad = nullptr;
        }
        id = 0;
        gyro[0] = gyro[1] = gyro[2] = 0.0f;
        last_frame = {};
    }
};

bool preview_non_axis_changed(const PreviewSnapshot& a, const PreviewSnapshot& b) {
    return a.players != b.players ||
           a.player != b.player ||
           a.battery != b.battery ||
           a.pressed != b.pressed ||
           a.outputs != b.outputs ||
           a.set != b.set ||
           a.rapid != b.rapid ||
           a.count != b.count;
}

bool preview_significant_axis_change(const std::array<int, 6>& a, const std::array<int, 6>& b) {
    for (std::size_t i = 0; i < 6; ++i) {
        if (a[i] == b[i]) continue;
        if (a[i] == 0 || b[i] == 0) return true;
        if (std::abs(a[i] - b[i]) >= 256) return true;
    }
    return false;
}

}  // namespace

int run_preview(const PreviewOptions& opts) {
    std::signal(SIGPIPE, SIG_IGN);
    install_signal_handlers();
    std::setvbuf(stdout, nullptr, _IOLBF, 0);

    const std::string profile_path = opts.profile_path.empty() ? default_profile_path() : opts.profile_path;
    Profile active_profile = Profile::defaults();
    {
        const auto loaded = load_profile_file(profile_path);
        if (!loaded.ok) {
            std::cerr << "[padrelay] preview profile error: " << loaded.error << "\n";
            return 1;
        }
        active_profile = loaded.profile;
    }

    PreviewSession session(active_profile);

    std::string sdl_err;
    const bool sdl_ready = init_sdl_triton(&sdl_err);
    if (!sdl_ready) {
        std::cerr << "[padrelay] preview SDL unavailable, running offline simulation only: " << sdl_err << "\n";
    }

    std::array<PreviewSdlSlot, kPreviewMaxPlayers> sdl_slots{};

    auto find_slot_by_id = [&](SDL_JoystickID id) -> int {
        for (int i = 0; i < kPreviewMaxPlayers; ++i) {
            if (sdl_slots[static_cast<std::size_t>(i)].active() &&
                sdl_slots[static_cast<std::size_t>(i)].id == id) {
                return i;
            }
        }
        return -1;
    };

    auto sync_all_gyro = [&]() {
        const bool want = session.uses_gyro();
        for (auto& slot : sdl_slots) {
            slot.sync_gyro(want);
        }
    };

    auto open_preview_controller = [&](SDL_JoystickID id) {
        if (!sdl_ready || find_slot_by_id(id) >= 0) {
            return;
        }
        const uint16_t vid = SDL_GetGamepadVendorForID(id);
        const uint16_t pid = SDL_GetGamepadProductForID(id);
        if (!is_steam_triton_id(vid, pid)) {
            return;
        }
        int free_idx = -1;
        for (int i = 0; i < kPreviewMaxPlayers; ++i) {
            if (!sdl_slots[static_cast<std::size_t>(i)].active()) {
                free_idx = i;
                break;
            }
        }
        if (free_idx < 0) {
            return;
        }
        SDL_Gamepad* pad = SDL_OpenGamepad(id);
        if (!pad) {
            return;
        }
        auto& slot = sdl_slots[static_cast<std::size_t>(free_idx)];
        slot.id = id;
        slot.gamepad = pad;
        slot.sync_gyro(session.uses_gyro());
        slot.last_frame = slot.sample_frame();
        session.set_slot_physical_state(free_idx, true, slot.battery_percent(), slot.last_frame);
    };

    auto close_preview_controller = [&](SDL_JoystickID id) {
        const int idx = find_slot_by_id(id);
        if (idx < 0) return;
        sdl_slots[static_cast<std::size_t>(idx)].close();
        session.reset_slot(idx);
    };

    if (sdl_ready) {
        SDL_UpdateGamepads();
        int initial_count = 0;
        if (SDL_JoystickID* ids = SDL_GetGamepads(&initial_count)) {
            for (int i = 0; i < initial_count; ++i) {
                open_preview_controller(ids[i]);
            }
            SDL_free(ids);
        }
    }

    const int orig_stdin_flags = fcntl(STDIN_FILENO, F_GETFL, 0);
    if (orig_stdin_flags >= 0) {
        (void)fcntl(STDIN_FILENO, F_SETFL, orig_stdin_flags | O_NONBLOCK);
    }

    bool quit_requested = false;
    bool has_emitted = false;
    PreviewSnapshot last_emitted{};
    uint64_t last_emit_ms = 0;

    auto maybe_emit = [&](const PreviewSnapshot& snap, uint64_t now_ms, bool force) {
        bool should_emit = !has_emitted || force;
        if (!should_emit) {
            const bool non_axis = preview_non_axis_changed(snap, last_emitted);
            const bool heartbeat = (now_ms >= last_emit_ms) && ((now_ms - last_emit_ms) >= 1000);
            const bool axis_changed = (snap.axes != last_emitted.axes);
            const bool axis_due = axis_changed &&
                                  ((now_ms >= last_emit_ms && (now_ms - last_emit_ms) >= 16) ||
                                   preview_significant_axis_change(snap.axes, last_emitted.axes));
            should_emit = non_axis || heartbeat || axis_due;
        }
        if (!should_emit) {
            return;
        }
        std::cout << format_preview_json(snap) << '\n' << std::flush;
        if (!std::cout.good()) {
            quit_requested = true;
            return;
        }
        last_emitted = snap;
        last_emit_ms = now_ms;
        has_emitted = true;
    };

    auto reload_profile = [&]() {
        const auto loaded = load_profile_file(profile_path);
        if (!loaded.ok) {
            std::cerr << "[padrelay] preview keeping previous profile; reload failed: " << loaded.error << "\n";
            return;
        }
        active_profile = loaded.profile;
        session.set_profile(active_profile);
        sync_all_gyro();
    };

    // Emit initial snapshot immediately at startup.
    {
        const uint64_t now = monotonic_ms();
        maybe_emit(session.evaluate(now), now, true);
    }

    std::string stdin_buf;
    stdin_buf.reserve(512);

    auto process_command_line = [&](std::string_view line) {
        const PreviewCommand cmd = parse_preview_command(line);
        switch (cmd.kind) {
            case PreviewCommandKind::Quit:
                quit_requested = true;
                return;
            case PreviewCommandKind::Reload: {
                reload_profile();
                const uint64_t now = monotonic_ms();
                maybe_emit(session.evaluate(now), now, true);
                return;
            }
            case PreviewCommandKind::Player: {
                if (session.select_player(cmd.player)) {
                    const uint64_t now = monotonic_ms();
                    maybe_emit(session.evaluate(now), now, true);
                }
                return;
            }
            case PreviewCommandKind::Down:
            case PreviewCommandKind::Up: {
                const bool is_down = (cmd.kind == PreviewCommandKind::Down);
                if (session.apply_control_event(cmd.target, is_down,
                                                cmd.has_axis_xy, cmd.axis_x, cmd.axis_y)) {
                    const uint64_t now = monotonic_ms();
                    maybe_emit(session.evaluate(now), now, false);
                }
                return;
            }
            case PreviewCommandKind::None:
            case PreviewCommandKind::Invalid:
            default:
                return;
        }
    };

    auto drain_stdin = [&]() {
        char buf[512];
        bool eof_reached = false;
        for (;;) {
            const ssize_t n = ::read(STDIN_FILENO, buf, sizeof(buf));
            if (n > 0) {
                stdin_buf.append(buf, static_cast<std::size_t>(n));
                std::size_t nl = std::string::npos;
                while (!quit_requested && (nl = stdin_buf.find('\n')) != std::string::npos) {
                    const std::string line = stdin_buf.substr(0, nl);
                    stdin_buf.erase(0, nl + 1);
                    process_command_line(line);
                }
                if (quit_requested) {
                    return;
                }
                // Guard against unbounded line growth without newlines
                if (stdin_buf.size() > 8192) {
                    stdin_buf.clear();
                }
                continue;
            }
            if (n == 0) {
                eof_reached = true;
                break;
            }
            if (errno == EINTR) {
                if (g_stop_requested) {
                    quit_requested = true;
                    return;
                }
                continue;
            }
            if (errno == EAGAIN || errno == EWOULDBLOCK) {
                break;
            }
            // Closed or unreadable stdin -> clean exit
            eof_reached = true;
            break;
        }

        if (eof_reached) {
            if (!quit_requested && !stdin_buf.empty()) {
                const std::string tail = std::move(stdin_buf);
                stdin_buf.clear();
                process_command_line(tail);
            }
            quit_requested = true;
        }
    };

    while (!g_stop_requested && !quit_requested) {
        if (g_reload_requested) {
            g_reload_requested = 0;
            reload_profile();
            const uint64_t now = monotonic_ms();
            maybe_emit(session.evaluate(now), now, true);
        }

        if (sdl_ready) {
            SDL_Event ev;
            while (SDL_PollEvent(&ev)) {
                switch (ev.type) {
                    case SDL_EVENT_GAMEPAD_ADDED:
                        open_preview_controller(ev.gdevice.which);
                        break;
                    case SDL_EVENT_GAMEPAD_REMOVED:
                        close_preview_controller(ev.gdevice.which);
                        break;
                    case SDL_EVENT_GAMEPAD_BUTTON_DOWN:
                    case SDL_EVENT_GAMEPAD_BUTTON_UP: {
                        const int idx = find_slot_by_id(ev.gbutton.which);
                        if (idx < 0) break;
                        auto& slot = sdl_slots[static_cast<std::size_t>(idx)];
                        for (const auto& entry : kSdlButtonMap) {
                            if (entry.sdl_btn != ev.gbutton.button) continue;
                            slot.last_frame.buttons[static_cast<std::size_t>(entry.src)] = ev.gbutton.down;
                            session.set_slot_physical_state(idx, true, slot.battery_percent(), slot.last_frame);
                            if (idx == session.selected_player() - 1) {
                                const uint64_t now = monotonic_ms();
                                maybe_emit(session.evaluate(now), now, false);
                            }
                            break;
                        }
                        break;
                    }
                    case SDL_EVENT_GAMEPAD_SENSOR_UPDATE:
                        if (ev.gsensor.sensor == SDL_SENSOR_GYRO) {
                            const int idx = find_slot_by_id(ev.gsensor.which);
                            if (idx >= 0) {
                                auto& s = sdl_slots[static_cast<std::size_t>(idx)];
                                s.gyro[0] = ev.gsensor.data[0];
                                s.gyro[1] = ev.gsensor.data[1];
                                s.gyro[2] = ev.gsensor.data[2];
                            }
                        }
                        break;
                    case SDL_EVENT_QUIT:
                        g_stop_requested = 1;
                        break;
                    default:
                        break;
                }
            }

            for (int i = 0; i < kPreviewMaxPlayers; ++i) {
                auto& slot = sdl_slots[static_cast<std::size_t>(i)];
                if (!slot.active()) continue;
                slot.last_frame = slot.sample_frame();
                session.set_slot_physical_state(i, true, slot.battery_percent(), slot.last_frame);
            }
        }

        drain_stdin();
        if (g_stop_requested || quit_requested) {
            break;
        }

        const uint64_t now = monotonic_ms();
        maybe_emit(session.evaluate(now), now, false);
        if (g_stop_requested || quit_requested) {
            break;
        }

        bool any_physical = false;
        for (const auto& slot : sdl_slots) {
            if (slot.active()) {
                any_physical = true;
                break;
            }
        }

        int wait_ms = any_physical ? 4 : 25;
        const uint64_t elapsed_since_emit = (now >= last_emit_ms) ? (now - last_emit_ms) : 0;
        const uint64_t until_heartbeat = (elapsed_since_emit >= 1000) ? 0 : (1000 - elapsed_since_emit);
        wait_ms = std::min(wait_ms, static_cast<int>(until_heartbeat));

        if (const auto wake = session.next_wakeup_ms()) {
            if (*wake <= now) {
                wait_ms = 0;
            } else {
                const uint64_t delta = *wake - now;
                wait_ms = std::min(wait_ms, static_cast<int>(std::min<uint64_t>(delta, 25)));
            }
        }

        if (wait_ms > 0) {
            struct pollfd pfd{};
            pfd.fd = STDIN_FILENO;
            pfd.events = POLLIN;
            (void)::poll(&pfd, 1, wait_ms);
        }
    }

    if (orig_stdin_flags >= 0) {
        (void)fcntl(STDIN_FILENO, F_SETFL, orig_stdin_flags);
    }

    for (auto& slot : sdl_slots) {
        slot.close();
    }
    if (sdl_ready) {
        SDL_Quit();
    }
    return 0;
}

}  // namespace padrelay
