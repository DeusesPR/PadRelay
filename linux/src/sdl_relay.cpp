#include "sdl_relay.hpp"

#include "mapping.hpp"
#include "preview.hpp"
#include "calibration.hpp"
#include "puck_signal.hpp"
#include "profile.hpp"
#include "uinput_desktop.hpp"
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

int query_gamepad_battery_percent(SDL_Gamepad* gamepad) {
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

constexpr std::array<SDL_GamepadCapSenseType, 4> kSdlCapSenseTypes = {{
    SDL_GAMEPAD_CAPSENSE_LEFT_STICK,
    SDL_GAMEPAD_CAPSENSE_RIGHT_STICK,
    SDL_GAMEPAD_CAPSENSE_LEFT_GRIP,
    SDL_GAMEPAD_CAPSENSE_RIGHT_GRIP,
}};

template <typename BtnEnum = ButtonSource>
std::optional<BtnEnum> capsense_to_button_source(int capsense_type) {
    switch (capsense_type) {
        case SDL_GAMEPAD_CAPSENSE_LEFT_STICK:
            if constexpr (requires { BtnEnum::LSTouch; }) {
                return BtnEnum::LSTouch;
            } else {
                return parse_button_source("ls-touch");
            }
        case SDL_GAMEPAD_CAPSENSE_RIGHT_STICK:
            if constexpr (requires { BtnEnum::RSTouch; }) {
                return BtnEnum::RSTouch;
            } else {
                return parse_button_source("rs-touch");
            }
        case SDL_GAMEPAD_CAPSENSE_LEFT_GRIP:
            if constexpr (requires { BtnEnum::LGTouch; }) {
                return BtnEnum::LGTouch;
            } else {
                return parse_button_source("lg-touch");
            }
        case SDL_GAMEPAD_CAPSENSE_RIGHT_GRIP:
            if constexpr (requires { BtnEnum::RGTouch; }) {
                return BtnEnum::RGTouch;
            } else {
                return parse_button_source("rg-touch");
            }
        default:
            return std::nullopt;
    }
}

template <typename FrameT>
void set_frame_gyro_timestamp_ns(FrameT& frame, uint64_t ts_ns) {
    if constexpr (requires { frame.gyro_timestamp_ns = ts_ns; }) {
        frame.gyro_timestamp_ns = ts_ns;
    }
}

void sample_capsense_buttons(SDL_Gamepad* gamepad, RawControllerFrame& frame) {
    if (!gamepad) return;
    for (const SDL_GamepadCapSenseType cs : kSdlCapSenseTypes) {
        if (const auto src = capsense_to_button_source(static_cast<int>(cs))) {
            const auto idx = static_cast<std::size_t>(*src);
            if (idx < frame.buttons.size()) {
                frame.buttons[idx] = SDL_GetGamepadCapSense(gamepad, cs);
            }
        }
    }
}

struct ControllerSlot {
    SDL_JoystickID id = 0;
    SDL_Gamepad* gamepad = nullptr;
    UInputXboxPad uinput;
    MappingEngine engine;
    VibrationMixer vibration;
    RawControllerFrame last_frame{};
    float gyro[3] = {0.0f, 0.0f, 0.0f};
    uint64_t gyro_timestamp_ns = 0;
    bool gyro_enabled = false;
    uint16_t vendor = 0;
    uint16_t product = 0;
    int last_reported_set = 0;
    std::string last_json_set = kRuntimeBaseSetLabel;
    int last_json_battery = -1;

    bool active() const { return gamepad != nullptr; }

    int battery_percent() const {
        return query_gamepad_battery_percent(gamepad);
    }

    void sync_gyro_setting() {
        if (!gamepad) return;
        const bool want = engine.uses_gyro();
        if (want != gyro_enabled) {
            if (SDL_SetGamepadSensorEnabled(gamepad, SDL_SENSOR_GYRO, want)) {
                gyro_enabled = want;
            }
            if (!want) {
                gyro[0] = gyro[1] = gyro[2] = 0.0f;
                gyro_timestamp_ns = 0;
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
        sample_capsense_buttons(gamepad, f);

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
            set_frame_gyro_timestamp_ns(f, gyro_timestamp_ns);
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
        gyro_timestamp_ns = 0;
        last_reported_set = 0;
        last_frame = {};
        vibration.reset();
        engine.reset_state();
    }
};

}  // namespace

int run_relay(const RelayOptions& opts) {
    const int max_players = std::clamp(opts.max_players, 1, 4);
    std::array<Calibration, 4> calibration{};
    const std::string profile_path = opts.profile_path.empty() ? default_profile_path() : opts.profile_path;

    for (int i = 0; i < max_players; ++i) calibration[i].load(profile_path, i + 1);
    SlotProfileManager profiles;
    {
        std::string prof_err;
        if (!profiles.init(profile_path, max_players, &prof_err)) {
            std::cerr << "[padrelay] profile error (" << profile_path << "): " << prof_err << "\n";
            return 1;
        }
    }
    const bool runtime_mode = profiles.is_runtime_mode();

    if (runtime_mode) {
        std::signal(SIGPIPE, SIG_IGN);
        std::setvbuf(stdout, nullptr, _IOLBF, 0);
    }

    if (geteuid() == 0) {
        std::cerr << "[padrelay] warning: running as root is unnecessary and discouraged.\n"
                  << "[padrelay] install udev rules once with 'sudo ./setup-udev.sh', then run padrelay as your regular user.\n";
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
        slot->engine.set_profile(profiles.slot_profile(i));
        slots.push_back(std::move(slot));
    }

    DesktopStateMerger desktop_merger;
    UInputDesktop desktop_uinput;

    auto any_desktop_opted_in = [&]() -> bool {
        for (int i = 0; i < max_players; ++i) {
            if (engine_uses_desktop_output(slots[static_cast<std::size_t>(i)]->engine)) {
                return true;
            }
        }
        return false;
    };

    auto flush_desktop_output = [&](uint64_t now_ms) {
        const bool opted_in = any_desktop_opted_in();
        const DesktopState merged = desktop_merger.take_merged();
        if (!desktop_uinput.is_open() && !opted_in && merged.empty()) {
            return;
        }
        std::string derr;
        if (!desktop_uinput.submit(merged, now_ms, opted_in, &derr)) {
            if (desktop_uinput.should_log_failure(now_ms)) {
                std::cerr << "[padrelay] desktop uinput output failed: " << derr << "\n";
            }
        } else {
            uint64_t suppressed = 0;
            if (desktop_uinput.take_recovery_notice(&suppressed)) {
                std::cerr << "[padrelay] desktop uinput output recovered";
                if (suppressed > 0) {
                    std::cerr << " (" << suppressed << " suppressed errors)";
                }
                std::cerr << ".\n";
            }
        }
    };

    auto slot_set_label = [&](int idx) -> std::string {
        const auto& slot = *slots[static_cast<std::size_t>(idx)];
        const int set_idx = slot.engine.active_set();
        const Profile& prof = profiles.slot_profile(idx);
        if (set_idx > 0 && static_cast<std::size_t>(set_idx - 1) < prof.sets.size()) {
            return prof.sets[static_cast<std::size_t>(set_idx - 1)].name;
        }
        return kRuntimeBaseSetLabel;
    };

    auto maybe_emit_runtime_status = [&](int idx, bool open_requested, bool force) {
        if (!runtime_mode || idx < 0 || idx >= max_players) {
            return;
        }
        auto& slot = *slots[static_cast<std::size_t>(idx)];
        const std::string cur_set = slot.active() ? slot_set_label(idx) : std::string(kRuntimeBaseSetLabel);
        const int cur_bat = slot.active() ? slot.battery_percent() : -1;

        if (!force && !open_requested &&
            cur_set == slot.last_json_set &&
            cur_bat == slot.last_json_battery) {
            return;
        }

        slot.last_json_set = cur_set;
        slot.last_json_battery = cur_bat;

        RuntimePlayerStatus st;
        st.player = idx + 1;
        st.set = cur_set;
        st.battery = cur_bat;
        st.open = open_requested;
        std::cout << format_runtime_status_json(st) << '\n' << std::flush;
    };

    auto evaluate_and_submit_slot = [&](int idx, uint64_t now_ms, bool log_xbox_errors) {
        auto& slot = *slots[static_cast<std::size_t>(idx)];
        const XboxReport report = slot.engine.update(slot.last_frame, now_ms);

        if (opts.verbose && slot.engine.active_set() != slot.last_reported_set) {
            slot.last_reported_set = slot.engine.active_set();
            const Profile& prof = profiles.slot_profile(idx);
            std::cout << "[padrelay] Slot " << (idx + 1) << " active set -> "
                      << (slot.last_reported_set == 0
                              ? "base"
                              : prof.sets[static_cast<std::size_t>(slot.last_reported_set - 1)].name)
                      << "\n" << std::flush;
        }

        std::string submit_err;
        if (!slot.uinput.submit(report, log_xbox_errors ? &submit_err : nullptr) && log_xbox_errors) {
            std::cerr << "[padrelay] Slot " << (idx + 1) << " uinput write failed: " << submit_err << "\n";
        }

        const DesktopState dstate = extract_engine_desktop_state(slot.engine);
        desktop_merger.update_slot(idx, dstate);
        flush_desktop_output(now_ms);

        const bool open_req = extract_engine_editor_requested(slot.engine);
        maybe_emit_runtime_status(idx, open_req, false);
    };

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
        slot.last_frame = {};
        slot.gyro[0] = slot.gyro[1] = slot.gyro[2] = 0.0f;
        slot.gyro_timestamp_ns = 0;
        slot.last_reported_set = 0;
        slot.vibration.reset();
        slot.engine.set_profile(profiles.slot_profile(free_idx));
        slot.sync_gyro_setting();

        // Release any stale desktop state for this slot on connect/reconnect.
        desktop_merger.clear_slot(free_idx);
        flush_desktop_output(monotonic_ms());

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

        maybe_emit_runtime_status(free_idx, false, true);
    };

    auto close_controller = [&](SDL_JoystickID id) {
        const int idx = find_slot_by_id(id);
        if (idx < 0) return;
        desktop_merger.clear_slot(idx);
        flush_desktop_output(monotonic_ms());
        slots[static_cast<std::size_t>(idx)]->close();
        std::cout << "[padrelay] Slot " << (idx + 1)
                  << " disconnected (virtual Xbox 360 removed).\n" << std::flush;
        maybe_emit_runtime_status(idx, false, true);
    };

    auto apply_profile_reload = [&](bool force_reload) {
        std::vector<std::string> errors;
        const std::vector<int> changed_slots = profiles.poll_reload(force_reload, &errors);
        for (const auto& err : errors) {
            std::cerr << "[padrelay] " << err << "\n";
        }
        if (changed_slots.empty()) {
            return;
        }
        const uint64_t now_ms = monotonic_ms();
        for (int idx : changed_slots) {
            auto& slot = *slots[static_cast<std::size_t>(idx)];
            slot.engine.set_profile(profiles.slot_profile(idx));
            slot.last_reported_set = 0;
            slot.sync_gyro_setting();
            desktop_merger.clear_slot(idx);
            if (slot.active()) {
                maybe_emit_runtime_status(idx, false, false);
            }
        }
        flush_desktop_output(now_ms);

        if (!runtime_mode) {
            std::cout << "[padrelay] reloaded profile '" << profiles.base_profile().name
                      << "' from " << profile_path << "\n" << std::flush;
        } else if (opts.verbose) {
            for (int idx : changed_slots) {
                std::cout << "[padrelay] Slot " << (idx + 1) << " reloaded profile '"
                          << profiles.slot_profile(idx).name << "'\n" << std::flush;
            }
        }
    };

    std::cout << "[padrelay] " << kAppName << " " << PADRELAY_LINUX_VERSION
              << " ready (profile: " << profiles.base_profile().name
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

    int orig_stdin_flags = -1;
    bool stdin_active = false;
    std::string stdin_buf;
    if (runtime_mode) {
        orig_stdin_flags = fcntl(STDIN_FILENO, F_GETFL, 0);
        if (orig_stdin_flags >= 0 && fcntl(STDIN_FILENO, F_SETFL, orig_stdin_flags | O_NONBLOCK) >= 0) {
            stdin_active = true;
            stdin_buf.reserve(256);
        }
    }

    auto process_runtime_stdin_line = [&](std::string_view line, uint64_t now_ms) {
        const auto cmd = parse_runtime_rumble_command(line);
        if (!cmd) {
            return;
        }
        const int idx = cmd->player - 1;
        if (idx < 0 || idx >= max_players) {
            return;
        }
        auto& slot = *slots[static_cast<std::size_t>(idx)];
        if (!slot.active()) {
            return;
        }
        const RumbleState mixed = slot.vibration.trigger_cue(
            cmd->low_frequency, cmd->high_frequency, cmd->duration_ms, now_ms);
        if (mixed.changed) {
            SDL_RumbleGamepad(slot.gamepad, mixed.low_frequency, mixed.high_frequency, mixed.duration_ms);
        }
    };

    auto drain_runtime_stdin = [&](uint64_t now_ms) {
        if (!stdin_active) {
            return;
        }
        char buf[256];
        for (;;) {
            const ssize_t n = ::read(STDIN_FILENO, buf, sizeof(buf));
            if (n > 0) {
                stdin_buf.append(buf, static_cast<std::size_t>(n));
                std::size_t nl = std::string::npos;
                while ((nl = stdin_buf.find('\n')) != std::string::npos) {
                    const std::string line = stdin_buf.substr(0, nl);
                    stdin_buf.erase(0, nl + 1);
                    process_runtime_stdin_line(line, now_ms);
                }
                if (stdin_buf.size() > 4096) {
                    stdin_buf.clear();
                }
                continue;
            }
            if (n == 0) {
                if (!stdin_buf.empty()) {
                    process_runtime_stdin_line(stdin_buf, now_ms);
                    stdin_buf.clear();
                }
                stdin_active = false;
                break;
            }
            if (errno == EINTR) {
                continue;
            }
            if (errno == EAGAIN || errno == EWOULDBLOCK) {
                break;
            }
            stdin_active = false;
            break;
        }
    };

    // If any profile opts into desktop output at startup, open uinput desktop proactively.
    flush_desktop_output(monotonic_ms());

    uint64_t next_mtime_check_ms = monotonic_ms() + 500;

    while (!g_stop_requested) {
        if (g_reload_requested) {
            g_reload_requested = 0;
            apply_profile_reload(true);
        }

        const uint64_t now = monotonic_ms();
        if (opts.watch_profile && now >= next_mtime_check_ms) {
            next_mtime_check_ms = now + 500;
            apply_profile_reload(false);
        }

        if (runtime_mode) {
            drain_runtime_stdin(now);
        }

        int wait_ms = 100;
        for (const auto& slot : slots) {
            if (!slot->active()) continue;
            wait_ms = std::min(wait_ms, 4);
            if (const auto wake = slot->engine.next_wakeup_ms()) {
                if (*wake <= now) {
                    wait_ms = 1;
                } else {
                    const int delta = static_cast<int>(std::min<uint64_t>(*wake - now, 4));
                    wait_ms = std::min(wait_ms, std::max(1, delta));
                }
            }
            if (const auto rwake = slot->vibration.next_wakeup_ms()) {
                if (*rwake <= now) {
                    wait_ms = 1;
                } else {
                    const int delta = static_cast<int>(std::min<uint64_t>(*rwake - now, 4));
                    wait_ms = std::min(wait_ms, std::max(1, delta));
                }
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
                        evaluate_and_submit_slot(idx, monotonic_ms(), false);
                        break;
                    }
                    break;
                }
                case SDL_EVENT_GAMEPAD_CAPSENSE_TOUCH:
                case SDL_EVENT_GAMEPAD_CAPSENSE_RELEASE: {
                    const int idx = find_slot_by_id(ev.gcapsense.which);
                    if (idx < 0) break;
                    if (const auto src = capsense_to_button_source(static_cast<int>(ev.gcapsense.capsense))) {
                        auto& slot = *slots[static_cast<std::size_t>(idx)];
                        const auto btn_idx = static_cast<std::size_t>(*src);
                        if (btn_idx < slot.last_frame.buttons.size()) {
                            slot.last_frame.buttons[btn_idx] = ev.gcapsense.down;
                            evaluate_and_submit_slot(idx, monotonic_ms(), false);
                        }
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
                            s.gyro_timestamp_ns = ev.gsensor.sensor_timestamp
                                                      ? ev.gsensor.sensor_timestamp
                                                      : ev.gsensor.timestamp;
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
        if (runtime_mode) {
            drain_runtime_stdin(frame_ms);
        }

        for (int i = 0; i < max_players; ++i) {
            auto& slot = *slots[static_cast<std::size_t>(i)];
            if (!slot.active()) continue;

            slot.last_frame = slot.sample_frame();
            calibration[i].apply(slot.last_frame);
            evaluate_and_submit_slot(i, frame_ms, true);

            const RumbleState game_rumble =
                slot.uinput.poll_rumble(frame_ms, profiles.slot_profile(i).rumble_scale);
            const RumbleState mixed = slot.vibration.update_game(game_rumble, frame_ms);
            if (mixed.changed) {
                SDL_RumbleGamepad(slot.gamepad, mixed.low_frequency, mixed.high_frequency, mixed.duration_ms);
            }
        }
    }

    if (orig_stdin_flags >= 0) {
        (void)fcntl(STDIN_FILENO, F_SETFL, orig_stdin_flags);
    }

    std::cout << "[padrelay] shutting down cleanly...\n";
    desktop_merger.clear_all();
    desktop_uinput.close();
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
    uint64_t gyro_timestamp_ns = 0;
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
                gyro_timestamp_ns = 0;
            }
        }
    }

    int battery_percent() const {
        return query_gamepad_battery_percent(gamepad);
    }

    RawControllerFrame sample_frame() const {
        RawControllerFrame f{};
        if (!gamepad) return f;

        for (const auto& entry : kSdlButtonMap) {
            f.buttons[static_cast<std::size_t>(entry.src)] =
                SDL_GetGamepadButton(gamepad, entry.sdl_btn);
        }
        sample_capsense_buttons(gamepad, f);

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
            set_frame_gyro_timestamp_ns(f, gyro_timestamp_ns);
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
        gyro_timestamp_ns = 0;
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
    // Preview never opens or emits desktop or Xbox uinput devices.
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
    std::array<PuckSignal, kPreviewMaxPlayers> puck;
    std::array<Calibration, kPreviewMaxPlayers> calibration{};
    std::array<uint64_t, kPreviewMaxPlayers> last_sample{};
    bool calibrating = false;
    auto read_calibration = [&]() {
        for (int index=0; index<kPreviewMaxPlayers; ++index) {
            calibration[index].load(profile_path, index+1);
        }
    };
    read_calibration();
    auto sample = [&](int index) {
        const auto& slot = sdl_slots[index];
        auto adjusted = slot.last_frame;
        calibration[index].apply(adjusted);
        session.set_slot_physical_state(index, true, slot.battery_percent(), adjusted);
        const auto now = SDL_GetTicksNS();
        const auto last = last_sample[index];
        last_sample[index] = now;
        session.set_measurement(index, slot.last_frame, puck[index].sample(now/1000000),
                                last && now > last ? (now-last)/1000.0 : 0.0);
    };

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
        const bool want = calibrating || session.uses_gyro();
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
        puck[free_idx].attach(SDL_GetGamepadPath(pad), SDL_GetGamepadProduct(pad));
        slot.sync_gyro(calibrating || session.uses_gyro());
        slot.last_frame = slot.sample_frame();
        sample(free_idx);
    };

    auto close_preview_controller = [&](SDL_JoystickID id) {
        const int idx = find_slot_by_id(id);
        if (idx < 0) return;
        sdl_slots[static_cast<std::size_t>(idx)].close();
        puck[idx].reset();
        last_sample[idx] = 0;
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
            should_emit = non_axis || heartbeat || axis_due ||
                          (calibrating && snap.connected && now_ms >= last_emit_ms + 16);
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
        read_calibration();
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
        if (line == "calibrate on" || line == "calibrate off") {
            calibrating = line == "calibrate on";
            sync_all_gyro();
            return;
        }
        if (line.starts_with("rumble ")) {
            std::istringstream args{std::string(line.substr(7))};
            int player, low, high, duration;
            if (args >> player >> low >> high >> duration && player >= 1 && player <= kPreviewMaxPlayers &&
                low >= 0 && low <= 65535 && high >= 0 && high <= 65535 && duration >= 0 && duration <= 1000) {
                auto& pad = sdl_slots[player-1];
                if (pad.active()) SDL_RumbleGamepad(pad.gamepad, low, high, duration);
            }
            return;
        }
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
            case PreviewCommandKind::Invalid: {
                if (const auto rumble = parse_runtime_rumble_command(line)) {
                    const int idx = rumble->player - 1;
                    if (idx >= 0 && idx < kPreviewMaxPlayers &&
                        sdl_slots[static_cast<std::size_t>(idx)].active()) {
                        SDL_RumbleGamepad(sdl_slots[static_cast<std::size_t>(idx)].gamepad,
                                          rumble->low_frequency,
                                          rumble->high_frequency,
                                          rumble->duration_ms);
                    }
                }
                return;
            }
            case PreviewCommandKind::None:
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
                            sample(idx);
                            if (idx == session.selected_player() - 1) {
                                const uint64_t now = monotonic_ms();
                                maybe_emit(session.evaluate(now), now, false);
                            }
                            break;
                        }
                        break;
                    }
                    case SDL_EVENT_GAMEPAD_CAPSENSE_TOUCH:
                    case SDL_EVENT_GAMEPAD_CAPSENSE_RELEASE: {
                        const int idx = find_slot_by_id(ev.gcapsense.which);
                        if (idx < 0) break;
                        if (const auto src = capsense_to_button_source(static_cast<int>(ev.gcapsense.capsense))) {
                            auto& slot = sdl_slots[static_cast<std::size_t>(idx)];
                            const auto btn_idx = static_cast<std::size_t>(*src);
                            if (btn_idx < slot.last_frame.buttons.size()) {
                                slot.last_frame.buttons[btn_idx] = ev.gcapsense.down;
                                sample(idx);
                                if (idx == session.selected_player() - 1) {
                                    const uint64_t now = monotonic_ms();
                                    maybe_emit(session.evaluate(now), now, false);
                                }
                            }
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
                                s.gyro_timestamp_ns = ev.gsensor.sensor_timestamp
                                                          ? ev.gsensor.sensor_timestamp
                                                          : ev.gsensor.timestamp;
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
                sample(i);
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
