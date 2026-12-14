#pragma once

#include "mapping.hpp"
#include "preview.hpp"
#include "profile.hpp"
#include "uinput_xbox.hpp"

#include <array>
#include <cstdint>
#include <filesystem>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace padrelay {

inline constexpr int kDesktopMaxPlayers = 4;
inline constexpr const char* kRuntimeProfileFilename = "runtime.conf";
inline constexpr const char* kRuntimeBaseSetLabel = "Base controls";

// Mouse button & scroll bitmask matching MappingEngine DesktopReport::mouse_buttons.
enum DesktopMouseBit : uint8_t {
    kDesktopMouseLeft    = 1u << 0,
    kDesktopMouseRight   = 1u << 1,
    kDesktopMouseMiddle  = 1u << 2,
    kDesktopMouseBack    = 1u << 3,
    kDesktopMouseForward = 1u << 4,
    kDesktopWheelUp      = 1u << 5,
    kDesktopWheelDown    = 1u << 6,
    kDesktopHeldMouseMask = 0x1Fu,
};

struct DesktopUInputDeviceSpec {
    uint16_t bustype = 0;
    uint16_t vendor = 0;
    uint16_t product = 0;
    uint16_t version = 0;
    const char* name = "";
};

DesktopUInputDeviceSpec desktop_uinput_spec();

// Translate a Windows Virtual-Key ID (1..255, e.g. 65 -> KEY_A, 160 -> KEY_LEFTSHIFT)
// to a Linux evdev KEY_* code. Returns 0 (KEY_RESERVED) if unmapped.
uint16_t desktop_vk_to_evdev(uint16_t vk);

// True if evdev_code is a keyboard modifier (Shift, Ctrl, Alt, Meta).
bool is_modifier_evdev_key(uint16_t evdev_code);

// Translate mouse button bit index (0..4) to Linux evdev BTN_LEFT..BTN_EXTRA (0 if invalid).
uint16_t mouse_button_bit_to_evdev(int bit_index);

// Sorted, deduplicated list of all evdev KEY_* and BTN_* codes advertised by UInputDesktop.
const std::vector<uint16_t>& all_desktop_evdev_keys();

// Parse action tokens such as "key-65", "mouse-left", "wheel-up".
std::optional<uint8_t> parse_desktop_key_action(std::string_view action_id);
std::optional<uint8_t> parse_desktop_mouse_action(std::string_view action_id);
bool is_desktop_action_id(std::string_view action_id);

// Per-player or merged 4-player desktop state.
struct DesktopState {
    std::array<uint64_t, 4> keys{};  // 256-bit Windows VK bitmap
    uint8_t mouse_buttons = 0;       // DesktopMouseBit mask
    int32_t dx = 0;                  // Relative X motion delta
    int32_t dy = 0;                  // Relative Y motion delta
    int32_t wheel = 0;               // Vertical wheel ticks (+up, -down)

    bool operator==(const DesktopState& other) const = default;

    void set_vk(uint8_t vk, bool down = true) {
        const std::size_t word = static_cast<std::size_t>(vk) / 64u;
        const uint64_t mask = 1ULL << (static_cast<unsigned>(vk) % 64u);
        if (down) {
            keys[word] |= mask;
        } else {
            keys[word] &= ~mask;
        }
    }

    bool test_vk(uint8_t vk) const {
        const std::size_t word = static_cast<std::size_t>(vk) / 64u;
        const uint64_t mask = 1ULL << (static_cast<unsigned>(vk) % 64u);
        return (keys[word] & mask) != 0;
    }

    void set_mouse(uint8_t mask, bool down = true) {
        if (down) {
            mouse_buttons = static_cast<uint8_t>(mouse_buttons | mask);
        } else {
            mouse_buttons = static_cast<uint8_t>(mouse_buttons & ~mask);
        }
    }

    bool any_held() const {
        return (keys[0] | keys[1] | keys[2] | keys[3]) != 0 ||
               (mouse_buttons & kDesktopHeldMouseMask) != 0;
    }

    bool empty() const {
        return !any_held() && mouse_buttons == 0 && dx == 0 && dy == 0 && wheel == 0;
    }
};

// Apply a string action ID ("key-65", "mouse-left", "wheel-up", etc.) onto DesktopState.
bool apply_desktop_action(DesktopState& state, std::string_view action_id, bool active = true);

// Merges 4 independent player DesktopStates so shared keys/buttons remain held until
// every holding player releases (or disconnects/reconnects), while summing motion & wheel deltas.
class DesktopStateMerger {
public:
    DesktopStateMerger() = default;

    void update_slot(int slot_idx, const DesktopState& next);
    void clear_slot(int slot_idx);
    void clear_all();

    const DesktopState& slot_state(int slot_idx) const;
    bool any_held() const;

    DesktopState peek_merged() const;
    DesktopState take_merged();

private:
    std::array<DesktopState, kDesktopMaxPlayers> slots_{};
    int32_t pending_dx_ = 0;
    int32_t pending_dy_ = 0;
    int32_t pending_wheel_ = 0;
};

// Pure diff-based DesktopState -> Linux evdev event encoder (unit-testable without /dev/uinput).
// Releases old keys/buttons before pressing new ones, presses modifiers first, and releases modifiers last.
class DesktopUInputEncoder {
public:
    DesktopUInputEncoder() = default;

    struct Snapshot {
        std::array<uint64_t, 12> evdev_keys{};  // 768-bit active evdev key bitmap
        uint8_t mouse_buttons = 0;

        bool operator==(const Snapshot& other) const = default;
    };

    bool encode(const DesktopState& next, std::vector<EvdevEvent>& out);
    void reset();

    bool has_active_outputs() const;
    Snapshot snapshot() const { return last_; }
    void restore(const Snapshot& snap) { last_ = snap; }

private:
    Snapshot last_{};
};

// Native Linux /dev/uinput virtual keyboard + mouse output device for opted-in desktop bindings.
class UInputDesktop {
public:
    static constexpr uint64_t kRetryCooldownMs = 3000;
    static constexpr uint64_t kLogCooldownMs = 10000;

    UInputDesktop() = default;
    ~UInputDesktop();

    UInputDesktop(const UInputDesktop&) = delete;
    UInputDesktop& operator=(const UInputDesktop&) = delete;

    bool open(std::string* error_out = nullptr);
    void close();
    bool is_open() const { return fd_ >= 0; }
    const std::string& sysname() const { return sysname_; }

    // Submits merged desktop state. Lazily opens /dev/uinput only when opted_in is true or state is non-empty.
    bool submit(const DesktopState& state, uint64_t now_ms = 0, bool opted_in = true, std::string* error_out = nullptr);

    // Releases all currently active desktop keys and mouse buttons.
    bool release_all(std::string* error_out = nullptr);

    // Failure & recovery diagnostics
    bool degraded() const { return degraded_; }
    uint64_t failure_count() const { return failure_count_; }
    const std::string& last_error() const { return last_error_; }
    bool should_log_failure(uint64_t now_ms);
    bool take_recovery_notice(uint64_t* suppressed_out = nullptr);

    // Isolated testing hooks (never invoke ioctl UI_DEV_DESTROY on test fds)
    void set_device_paths_for_testing(std::vector<std::string> paths);
    void attach_fd_for_testing(int fd, bool owns_fd = true);

private:
    void record_failure(std::string msg);
    void record_success();
    void close_fd_raw(bool send_release);

    int fd_ = -1;
    bool is_test_fd_ = false;
    bool owns_fd_ = true;
    std::string sysname_;
    std::vector<std::string> custom_paths_;

    DesktopUInputEncoder encoder_;
    std::vector<EvdevEvent> scratch_events_;

    bool degraded_ = false;
    bool recovered_pending_ = false;
    uint64_t failure_count_ = 0;
    uint64_t suppressed_logs_ = 0;
    uint64_t recovered_suppressed_ = 0;
    uint64_t next_open_retry_ms_ = 0;
    uint64_t next_log_ms_ = 0;
    std::string last_error_;
};

// Runtime ("runtime.conf") per-player profile, status JSON, and haptic cue helpers
bool is_runtime_profile_path(const std::string& profile_path);
std::string sibling_player_profile_path(const std::string& runtime_profile_path, int slot_idx);

class SlotProfileManager {
public:
    SlotProfileManager() = default;

    bool init(const std::string& profile_path, int max_players, std::string* error_out = nullptr);

    // Checks mtimes for base profile and (if runtime.conf) optional player1.conf..player4.conf.
    // Returns indices (0..max_players-1) of slots whose effective profile reloaded; unrelated slots are untouched.
    std::vector<int> poll_reload(bool force_reload = false, std::vector<std::string>* errors_out = nullptr);

    const Profile& base_profile() const { return base_profile_; }
    const Profile& slot_profile(int slot_idx) const;
    bool slot_has_override(int slot_idx) const;
    bool is_runtime_mode() const { return runtime_mode_; }
    int max_players() const { return max_players_; }

private:
    struct FileStamp {
        bool exists = false;
        std::filesystem::file_time_type mtime{};
    };

    static FileStamp stat_file(const std::string& path);

    std::string base_path_;
    bool runtime_mode_ = false;
    int max_players_ = kDesktopMaxPlayers;
    Profile base_profile_ = Profile::defaults();
    FileStamp base_stamp_{};

    std::array<std::string, kDesktopMaxPlayers> player_paths_{};
    std::array<FileStamp, kDesktopMaxPlayers> player_stamps_{};
    std::array<bool, kDesktopMaxPlayers> has_override_{};
    std::array<Profile, kDesktopMaxPlayers> slot_profiles_{
        Profile::defaults(), Profile::defaults(), Profile::defaults(), Profile::defaults()};
};

struct RuntimePlayerStatus {
    int player = 1;
    std::string set = kRuntimeBaseSetLabel;
    int battery = -1;
    bool open = false;

    bool operator==(const RuntimePlayerStatus& other) const = default;
};

std::string format_runtime_status_json(const RuntimePlayerStatus& status);

struct RuntimeRumbleCommand {
    int player = 1;
    uint16_t low_frequency = 0;
    uint16_t high_frequency = 0;
    uint32_t duration_ms = 0;

    bool operator==(const RuntimeRumbleCommand& other) const = default;
};

std::optional<RuntimeRumbleCommand> parse_runtime_rumble_command(std::string_view line);

// Mixes game FF_RUMBLE with short runtime haptic cues so muting game vibration does not mute cues
// and expiring cues restore ongoing game rumble.
class VibrationMixer {
public:
    VibrationMixer() = default;

    RumbleState update_game(const RumbleState& game_delta, uint64_t now_ms);
    RumbleState trigger_cue(uint16_t low, uint16_t high, uint32_t duration_ms, uint64_t now_ms);
    RumbleState tick(uint64_t now_ms);
    std::optional<uint64_t> next_wakeup_ms() const;
    void reset();

private:
    RumbleState apply(uint64_t now_ms, bool force);

    uint16_t game_low_ = 0;
    uint16_t game_high_ = 0;
    uint32_t game_dur_ms_ = 0;

    uint16_t cue_low_ = 0;
    uint16_t cue_high_ = 0;
    uint64_t cue_until_ms_ = 0;

    uint16_t sent_low_ = 0;
    uint16_t sent_high_ = 0;
};

// C++20 integration adapters for MappingEngine desktop/editor extensions in mapping.hpp
template <typename EngineT>
bool engine_uses_desktop_output(const EngineT& engine) {
    if constexpr (requires { static_cast<bool>(engine.uses_desktop_output()); }) {
        return static_cast<bool>(engine.uses_desktop_output());
    } else if constexpr (requires { static_cast<bool>(engine.uses_desktop()); }) {
        return static_cast<bool>(engine.uses_desktop());
    } else {
        return false;
    }
}

template <typename EngineT>
DesktopState extract_engine_desktop_state(EngineT& engine) {
    DesktopState out{};
    if constexpr (requires { engine.desktop_report(); }) {
        const auto& rep = engine.desktop_report();
        out.keys = rep.keys;
        out.mouse_buttons = rep.mouse_buttons;
        if constexpr (requires { rep.wheel_ticks; }) {
            out.wheel = static_cast<int32_t>(rep.wheel_ticks);
        } else if constexpr (requires { rep.wheel; }) {
            out.wheel = static_cast<int32_t>(rep.wheel);
        }
    } else if constexpr (requires { engine.desktop_state(); }) {
        const auto& rep = engine.desktop_state();
        out.keys = rep.keys;
        out.mouse_buttons = rep.mouse_buttons;
        if constexpr (requires { rep.wheel_ticks; }) {
            out.wheel = static_cast<int32_t>(rep.wheel_ticks);
        } else if constexpr (requires { rep.wheel; }) {
            out.wheel = static_cast<int32_t>(rep.wheel);
        }
    }
    if constexpr (requires { engine.take_mouse_motion(); }) {
        const auto motion = engine.take_mouse_motion();
        out.dx = static_cast<int32_t>(motion.dx);
        out.dy = static_cast<int32_t>(motion.dy);
    } else if constexpr (requires { engine.take_motion(); }) {
        const auto motion = engine.take_motion();
        out.dx = static_cast<int32_t>(motion.dx);
        out.dy = static_cast<int32_t>(motion.dy);
    }
    return out;
}

template <typename EngineT>
bool extract_engine_editor_requested(EngineT& engine) {
    if constexpr (requires { static_cast<bool>(engine.take_editor_requested()); }) {
        return static_cast<bool>(engine.take_editor_requested());
    } else if constexpr (requires { static_cast<bool>(engine.take_editor_request()); }) {
        return static_cast<bool>(engine.take_editor_request());
    } else if constexpr (requires { static_cast<bool>(engine.take_open_editor()); }) {
        return static_cast<bool>(engine.take_open_editor());
    } else {
        return false;
    }
}

}  // namespace padrelay
