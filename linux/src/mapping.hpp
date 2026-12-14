#pragma once

#include "controls.hpp"
#include "profile.hpp"

#include <array>
#include <cstdint>
#include <optional>
#include <vector>

namespace padrelay {

struct TouchpadInput {
    bool touching = false;
    float x = 0.5f;  // 0.0 (left) .. 1.0 (right)
    float y = 0.5f;  // 0.0 (top)  .. 1.0 (bottom)
};

// Raw 2026 Steam Controller frame sampled from SDL3 or simulator
struct RawControllerFrame {
    // Physical buttons indexed by ButtonSource (0..LPadClick); synthetic bits are derived internally
    std::array<bool, kButtonSourceCount> buttons{};

    // SDL3 gamepad axes: sticks [-32768..32767], triggers [0..32767]
    int16_t left_x = 0;
    int16_t left_y = 0;
    int16_t right_x = 0;
    int16_t right_y = 0;
    int16_t left_trigger = 0;
    int16_t right_trigger = 0;

    // Left (0) and Right (1) trackpads
    TouchpadInput left_pad{};
    TouchpadInput right_pad{};

    // Gyroscope angular velocity in rad/s (x=pitch, y=yaw, z=roll)
    float gyro_x = 0.0f;
    float gyro_y = 0.0f;
    float gyro_z = 0.0f;
};

// Output state for Linux uinput Xbox 360 virtual controller
struct XboxReport {
    uint16_t buttons = 0;  // XboxButtonBit mask (includes D-pad bits for convenience)
    int16_t left_x = 0;    // -32768..32767
    int16_t left_y = 0;    // -32768..32767 (negative=up, positive=down)
    int16_t right_x = 0;   // -32768..32767
    int16_t right_y = 0;   // -32768..32767
    uint8_t left_trigger = 0;   // 0..255
    uint8_t right_trigger = 0;  // 0..255
    int8_t hat_x = 0;      // -1 (left), 0, +1 (right)
    int8_t hat_y = 0;      // -1 (up), 0, +1 (down)

    bool operator==(const XboxReport& other) const = default;
};

class MappingEngine {
public:
    explicit MappingEngine(Profile profile = Profile::defaults());

    void set_profile(Profile profile);
    const Profile& profile() const { return profile_; }

    // Reset all latched toggles, rapid timers, and action set state
    void reset_state();

    // True if base profile or any action set routes gyro to an output
    bool uses_gyro() const;

    // Evaluate one frame at monotonic time now_ms
    XboxReport update(const RawControllerFrame& frame, uint64_t now_ms);

    // Returns the earliest future wakeup timestamp (ms) needed for Rapid timers, if any
    std::optional<uint64_t> next_wakeup_ms() const;

    // Currently active set index: 0 = base profile, 1..N = ActionSet index + 1
    int active_set() const { return active_set_; }

private:
    struct CompiledLayout {
        std::array<ButtonBinding, kButtonSourceCount> buttons{};
        std::array<AxisConfig, kAxisSourceCount> axes{};
    };

    struct ButtonRuntime {
        bool prev_raw = false;
        bool toggle_on = false;
        bool rapid_high = false;
        uint64_t next_edge_ms = 0;
    };

    void compile();
    int resolve_active_set(const std::array<bool, kButtonSourceCount>& raw_inputs);
    bool is_modifier_source(ButtonSource src) const;

    Profile profile_;
    std::vector<CompiledLayout> layouts_;  // [0] = base, [1..] = sets
    int active_set_ = 0;

    std::array<ButtonRuntime, kButtonSourceCount> runtime_{};
    std::vector<bool> prev_set_trigger_;
    std::vector<bool> latched_set_;
};

}  // namespace padrelay
