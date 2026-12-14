#pragma once

#include "controls.hpp"
#include "mapping.hpp"
#include "profile.hpp"

#include <array>
#include <cstdint>
#include <optional>
#include <string>
#include <string_view>
#include <vector>

namespace padrelay {

inline constexpr int kPreviewMaxPlayers = 4;
inline constexpr const char* kPreviewBaseSetLabel = "Base controls";

struct PreviewOptions {
    std::string profile_path;
};

struct PreviewSnapshot {
    int players = 0;
    int player = 1;
    int battery = -1;
    std::vector<std::string> pressed;
    std::vector<std::string> outputs;
    std::string set = kPreviewBaseSetLabel;
    std::array<int, 6> axes{{0, 0, 0, 0, 0, 0}};
    int rapid = 0;
    int count = 0;

    bool operator==(const PreviewSnapshot& other) const = default;
};

enum class PreviewCommandKind : uint8_t {
    None = 0,
    Down,
    Up,
    Reload,
    Player,
    Quit,
    Invalid
};

struct PreviewCommand {
    PreviewCommandKind kind = PreviewCommandKind::None;
    std::string target;
    int player = 1;
    bool has_axis_xy = false;
    int16_t axis_x = 0;
    int16_t axis_y = 0;
};

// Parse a single stdin protocol line for `padrelay preview`.
PreviewCommand parse_preview_command(std::string_view line);

// Escape a string for JSON output (RFC 8259).
std::string escape_json_string(std::string_view text);

// Format a PreviewSnapshot as a compact single-line JSONL object (no trailing newline).
std::string format_preview_json(const PreviewSnapshot& snapshot);

// Pure SDL-independent preview session that runs physical + simulated inputs
// through the real MappingEngine without any hardware or uinput side effects.
class PreviewSession {
public:
    explicit PreviewSession(Profile profile = Profile::defaults());

    void set_profile(Profile profile);
    const Profile& profile() const { return profile_; }

    bool uses_gyro() const;

    int selected_player() const { return selected_player_; }
    bool select_player(int player);

    // Apply simulated `down <control>` / `up <control>` matching controls.cpp names.
    bool apply_control_event(std::string_view name, bool down,
                             bool has_xy = false, int16_t x = 0, int16_t y = 0);
    void clear_simulated_inputs();

    // Update physical controller presence, battery (-1 or 0..100), and raw SDL frame for slot 0..3.
    void set_slot_physical_state(int slot_idx, bool connected, int battery, const RawControllerFrame& frame);
    void reset_slot(int slot_idx);

    // Evaluate the selected player slot (and active physical slots) at monotonic time now_ms.
    PreviewSnapshot evaluate(uint64_t now_ms);

    // Earliest future wakeup timestamp (ms) needed for active Rapid timers, if any.
    std::optional<uint64_t> next_wakeup_ms() const;

private:
    struct SimInputState {
        std::array<bool, kButtonSourceCount> buttons{};
        std::array<bool, kAxisSourceCount> axes{};
        int16_t left_stick_x = 32767;
        int16_t left_stick_y = 0;
        int16_t right_stick_x = 32767;
        int16_t right_stick_y = 0;
    };

    struct RapidButtonTracker {
        bool prev_raw = false;
        bool rapid_high = false;
        uint64_t next_edge_ms = 0;
    };

    struct SlotState {
        SlotState() = default;
        MappingEngine engine;
        bool connected = false;
        bool had_sim = false;
        int battery = -1;
        RawControllerFrame physical_frame{};
        std::array<RapidButtonTracker, kButtonSourceCount> rapid_rt{};
        int active_rapid_hz = 0;
        int rapid_count = 0;
    };

    RawControllerFrame build_merged_frame(const SlotState& slot, bool include_sim) const;
    std::array<bool, kButtonSourceCount> derive_raw_inputs(const RawControllerFrame& frame, int set_idx) const;
    bool is_modifier_source(ButtonSource src) const;
    ButtonBinding effective_binding(ButtonSource src, int set_idx) const;
    XboxReport step_slot(SlotState& slot, const RawControllerFrame& frame, uint64_t now_ms);
    std::vector<std::string> collect_pressed(const RawControllerFrame& phys,
                                             const RawControllerFrame& merged,
                                             bool include_sim) const;
    static std::vector<std::string> collect_outputs(const XboxReport& report);
    std::string active_set_name(int set_idx) const;

    Profile profile_;
    int selected_player_ = 1;
    SimInputState sim_{};
    std::array<SlotState, kPreviewMaxPlayers> slots_;
};

// Run the live offline GUI preview loop (implemented in sdl_relay.cpp).
int run_preview(const PreviewOptions& opts);

}  // namespace padrelay
